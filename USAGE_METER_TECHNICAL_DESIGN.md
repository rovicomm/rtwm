# Technical Design: Usage Meter Integration for winmgr

## Architecture Overview

The usage meter integration follows winmgr's existing architecture patterns:
- Pure Rust logic behind a trait abstraction (`Sys`)
- Configuration via TOML
- Canvas-based rendering (same as the bar)
- Event-driven main loop

### Components

```
┌─────────────────────────────────────────────────────────────┐
│                    Usage Meter System                        │
├─────────────────────────────────────────────────────────────┤
│  ┌──────────────┐  ┌──────────────┐  ┌──────────────────┐  │
│  │   Fetcher    │  │   Renderer   │  │   Display Window │  │
│  │              │  │              │  │                   │  │
│  │ • OAuth      │  │ • Rings      │  │ • Desktop Win     │  │
│  │ • Token Mgmt │  │ • Fire Effect│  │ • Tray Icon       │  │
│  │ • Rate Limit │  │ • Celebrate  │  │                   │  │
│  └──────┬───────┘  └──────┬───────┘  └─────────┬─────────┘  │
│         │                 │                    │             │
│         └─────────────────┼────────────────────┘             │
│                           │                                  │
│                  ┌────────▼────────┐                         │
│                  │   Config        │                         │
│                  │   [usage]       │                         │
│                  └────────┬────────┘                         │
└───────────────────────────┼──────────────────────────────────┘
                            │
                    ┌───────▼───────┐
                    │  Main Loop    │
                    │ (wm.rs)       │
                    └───────────────┘
```

## Detailed Design

### 1. Usage Data Model (`src/usage.rs`)

```rust
use std::sync::{Arc, Mutex};
use chrono::{DateTime, Utc, Duration};
use serde::{Deserialize, Serialize};

/// Raw response from Anthropic's usage endpoint
#[derive(Debug, Deserialize)]
pub struct RawUsage {
    five_hour: Option<FiveHour>,
    seven_day: Option<SevenDay>,
}

#[derive(Debug, Deserialize)]
struct FiveHour {
    utilization: Option<f64>,
    resets_at: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SevenDay {
    utilization: Option<f64>,
    resets_at: Option<String>,
}

/// Processed usage data for display
#[derive(Debug, Clone)]
pub struct UsageData {
    /// 5-hour session percentage (0-100)
    pub five_pct: f32,
    /// When the 5-hour window resets
    pub five_reset: Option<DateTime<Utc>>,
    /// 7-day weekly percentage (0-100)
    pub week_pct: f32,
    /// When the 7-day window resets
    pub week_reset: Option<DateTime<Utc>>,
}

impl UsageData {
    /// Format reset time for display
    pub fn format_reset(&self, now: DateTime<Utc>) -> String {
        match self.five_reset {
            None => "unknown".to_string(),
            Some(reset) => {
                let secs = (reset - now).num_seconds();
                if secs <= 0 {
                    "soon".to_string()
                } else if secs < 3600 {
                    format!("in {}m", secs / 60 + if secs % 60 == 0 { 0 } else { 1 })
                } else if secs < 86400 {
                    let (h, m) = duration_secs_to_hm(secs);
                    format!("in {}h {}m", h, m)
                } else {
                    reset.format("%a %d %b %H:%M").to_string()
                }
            }
        }
    }
}

/// Authentication state
#[derive(Debug, Clone)]
pub struct AuthState {
    /// Path to credentials file
    pub credentials_path: String,
    /// Source of the token (cached, OAuth, etc.)
    pub source: String,
    /// Seconds until expiration
    pub expires_in: Option<u64>,
}

/// Errors that can occur
#[derive(Debug)]
pub enum UsageError {
    AuthFailed(String),
    RateLimited(u64), // retry after in seconds
    Network(std::io::Error),
    ApiError(String),
    NotAuthenticated,
}

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UsageError::AuthFailed(msg) => write!(f, "Authentication failed: {}", msg),
            UsageError::RateLimited(secs) => write!(f, "Rate limited, retry after {}s", secs),
            UsageError::Network(err) => write!(f, "Network error: {}", err),
            UsageError::ApiError(msg) => write!(f, "API error: {}", msg),
            UsageError::NotAuthenticated => write!(f, "Not authenticated with Claude Code"),
        }
    }
}

impl std::error::Error for UsageError {}
```

### 2. Configuration (`src/config.rs` - additions)

```rust
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Usage {
    /// Enable the usage meter window and bar display
    pub enabled: bool,
    /// Poll interval in milliseconds (minimum 30s due to API limits)
    #[serde(alias = "poll_interval")]
    pub poll_interval_ms: u64,
    /// Burn rate (%/hour) threshold that triggers fire animation
    pub fire_rate: u8,
    /// Time window (seconds) over which burn rate is measured
    pub fire_window_seconds: u64,
    /// Seconds to show celebration GIF when a window resets
    pub reset_celebration_seconds: u64,
    /// Size of the desktop usage window in pixels
    #[serde(default = "default_window_size")]
    pub window_size: i32,
    /// Window title text
    #[serde(default = "default_window_title")]
    pub window_title: String,
}

fn default_window_size() -> i32 { 240 }
fn default_window_title() -> String { "Claude Usage".to_string() }

impl Default for Usage {
    fn default() -> Self {
        Self {
            enabled: false,  // opt-in by default
            poll_interval_ms: 120_000,  // 2 minutes
            fire_rate: 40,
            fire_window_seconds: 600,
            reset_celebration_seconds: 6,
            window_size: 240,
            window_title: "Claude Usage".into(),
        }
    }
}

/// Extend Config struct to include usage field
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    // ... existing fields ...
    pub usage: Usage,  // NEW
}
```

### 3. Authentication Module (`src/usage/auth.rs`)

```rust
use std::fs;
use std::path::{Path, PathBuf};
use serde_json::Value;
use windows::Win32::Security::CredentialVault::*;

const CREDENTIALS_FILE: &str = r"%USERPROFILE%\.claude\.credentials.json";
const CRED_APP_ID: &str = "winmgr.claude-usage";

pub fn credentials_path() -> PathBuf {
    std::env::var("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".claude")
        .join("credentials.json")
}

/// Get the OAuth access token from cached credentials
pub fn get_access_token() -> Result<String, UsageError> {
    let path = credentials_path();
    if !path.exists() {
        return Err(UsageError::NotAuthenticated);
    }
    
    let content = fs::read_to_string(&path)
        .map_err(|e| UsageError::AuthFailed(format!("Cannot read credentials: {}", e)))?;
    
    let data: Value = serde_json::from_str(&content)
        .map_err(|e| UsageError::AuthFailed(format!("Invalid JSON: {}", e)))?;
    
    // Extract token - Claude Code stores it in a specific format
    if let Some(access_token) = data.get("access_token").and_then(|v| v.as_str()) {
        Ok(access_token.to_string())
    } else if let Some(ref tokens) = data.get("tokens") {
        // Handle array of tokens
        if let Some(token) = tokens.iter().find_map(|v| v.as_str()) {
            Ok(token.to_string())
        } else {
            Err(UsageError::NotAuthenticated)
        }
    } else {
        Err(UsageError::NotAuthenticated)
    }
}

/// Check if the token is still valid (not expired)
pub fn is_token_valid(token: &str) -> Result<bool, UsageError> {
    // Parse token expiration from metadata if available
    // For simplicity, we'll check by calling the API with a test request
    // or by checking stored expiry time
    
    Ok(true)  // Simplified - would need proper token validation
}

/// Refresh authentication if needed
pub fn ensure_authenticated() -> Result<String, UsageError> {
    let mut token = get_access_token()?;
    
    if !is_token_valid(&token)? {
        // Need to re-authenticate
        // This would require launching Claude Code or using OAuth flow
        return Err(UsageError::NotAuthenticated);
    }
    
    Ok(token)
}

/// Invalidate cached token (logout)
pub fn logout() -> Result<(), UsageError> {
    let path = credentials_path();
    if path.exists() {
        // Remove from Windows Credential Manager and local file
        // Simplified - actual implementation would need to handle both
        fs::remove_file(&path)?;
    }
    
    // Also remove from Credential Manager
    unsafe {
        let app_id = w!(CRED_APP_ID);
        let target = w!(CRED_APP_ID);
        let creds: Vec<_> = CredentialReadW(None, Some(app_id), Some(target))
            .into_iter()
            .filter_map(|r| r.ok())
            .collect();
        
        for cred in creds {
            let _ = CredentialDeleteW(Some(cred));
        }
    }
    
    Ok(())
}

/// Get authentication status for display
pub fn auth_status() -> AuthState {
    let path = credentials_path();
    let source = if path.exists() { "cached" } else { "none" };
    
    // Would need to parse expiry from token or metadata
    let expires_in = None;  // Simplified
    
    AuthState {
        credentials_path: path.to_string_lossy().to_string(),
        source,
        expires_in,
    }
}
```

### 4. Fetcher Module (`src/usage/fetch.rs`)

```rust
use std::time::{SystemTime, UNIX_EPOCH};

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const BETA_HEADER: &str = "oauth-2025-04-20";

pub struct Fetcher {
    token: String,
}

impl Fetcher {
    pub fn new() -> Result<Self, UsageError> {
        let token = ensure_authenticated()?;
        Ok(Self { token })
    }
    
    /// Fetch usage data from Anthropic API
    pub fn fetch(&self) -> Result<UsageData, UsageError> {
        // Make HTTP request to Anthropic API
        let response = self.request()?;
        
        // Parse and convert to UsageData
        Ok(parse_usage(response)?)
    }
    
    /// Check burn rate over the fire window
    pub fn check_fire_rate(&self, usage: &UsageData) -> bool {
        if self.token.fire_rate == 0 {
            return false;
        }
        
        // Calculate average %/hour over fire_window_seconds
        // Compare to fire_rate threshold
        // Return true if burning too fast (triggers fire animation)
        
        false  // Simplified
    }
    
    fn request(&self) -> Result<RawUsage, UsageError> {
        // Use reqwest or similar for HTTP
        // Handle rate limiting with Retry-After header
        
        todo!()
    }
}

/// Parse raw API response into UsageData
fn parse_usage(raw: RawUsage) -> Result<UsageData, UsageError> {
    let five = raw.five_hour.map_or_else(
        || FiveHour { utilization: Some(0.0), resets_at: None },
        |f| f
    );
    
    let week = raw.seven_day.map_or_else(
        || SevenDay { utilization: Some(0.0), resets_at: None },
        |s| s
    );
    
    Ok(UsageData {
        five_pct: five.utilization.unwrap_or(0.0) as f32,
        five_reset: parse_reset_time(five.resets_at)?,
        week_pct: week.utilization.unwrap_or(0.0) as f32,
        week_reset: parse_reset_time(week.resets_at)?,
    })
}

fn parse_reset_time(reset_str: Option<String>) -> Result<Option<DateTime<Utc>>, UsageError> {
    reset_str.map_or(Ok(None), |s| {
        // Parse ISO 8601 datetime string
        DateTime::parse_from_rfc3339(&s)
            .map(|dt| dt.with_timezone(&Utc))
            .map_err(|_| UsageError::ApiError("Invalid reset time".to_string()))
    }).map(Some)
}
```

### 5. Renderer Module (`src/usage/render.rs`)

```rust
use crate::draw::{Canvas, Rgba};

pub fn draw_usage_meter(
    canvas: &mut Canvas,
    five_pct: f32,
    five_reset: &str,
    week_pct: f32,
    week_reset: &str,
    show_fire: bool,
) {
    // Clear canvas
    canvas.clear();
    
    // Draw background (dark)
    canvas.fill_rect(0.0, 0.0, 240.0, 240.0, Rgba([0.1, 0.15, 0.25, 1.0]));
    
    // Draw title
    draw_text(canvas, "Claude Usage", 10.0, 8.0, 20.0, Rgba([0.9, 0.9, 0.95, 1.0]));
    
    // Draw 5-hour ring
    let five_color = if show_fire {
        Rgba([1.0, 0.3, 0.0, 1.0])  // Orange/red for fire
    } else {
        Rgba([0.2, 0.8, 0.4, 1.0])  // Green for normal
    };
    
    draw_usage_ring(
        canvas,
        50, 100, five_pct, five_reset,
        five_color,
    );
    
    // Draw 7-day ring
    let week_color = if week_pct > 90 {
        Rgba([1.0, 0.2, 0.2, 1.0])  // Red for high usage
    } else {
        Rgba([0.3, 0.6, 1.0, 1.0])  // Blue for normal
    };
    
    draw_usage_ring(
        canvas,
        50, 120, week_pct, week_reset,
        week_color,
    );
}

fn draw_usage_ring(
    canvas: &mut Canvas,
    cx: f32, cy: f32, radius: f32, pct: f32, reset: &str, color: Rgba,
) {
    // Draw outer circle (background)
    canvas.stroke_circle(cx, cy, radius + 5.0, 1.0, Rgba([0.3, 0.35, 0.45, 1.0]));
    
    // Draw progress arc
    let start_angle = -std::f32::consts::FRAC_PI_2; // Start at top (-90 degrees)
    let end_angle = start_angle + (std::f32::consts::PI * 2.0 * pct / 100.0);
    
    canvas.stroke_arc(
        cx, cy, radius,
        start_angle, end_angle,
        3.0, color,
    );
    
    // Draw center text (percentage)
    draw_text(canvas, format!("{:.0}%", pct), cx, cy, 24.0, Rgba([0.95, 0.95, 1.0, 1.0]));
    
    // Draw reset time below
    draw_text(canvas, reset, cx, cy + radius + 8.0, 10.0, Rgba([0.6, 0.6, 0.7, 1.0]));
}

fn draw_text(
    canvas: &mut Canvas,
    text: &str, x: f32, y: f32, size: f32, color: Rgba,
) {
    // Create font (would use existing font handling from bar.rs)
    let face = "Segoe UI".encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    
    // Draw text using GDI (similar to bar.rs implementation)
    // Simplified - actual implementation would use the existing Dib/present pattern
}

/// Draw fire animation overlay
pub fn draw_fire_overlay(canvas: &mut Canvas, intensity: f32) {
    // Gradient from center outward
    let cx = 100.0;
    let cy = 100.0;
    
    for dy in -40..=40 {
        for dx in -40..=40 {
            let dist = ((dx as f32).powi(2) + (dy as f32).powi(2)).sqrt();
            if dist < 50.0 {
                let alpha = (1.0 - dist / 50.0) * intensity;
                canvas.fill_rect(cx as i32 + dx, cy as i32 + dy, 1, 1, 
                    Rgba([1.0, 0.5, 0.0, alpha]));
            }
        }
    }
}

/// Draw celebration animation for reset
pub fn draw_celebration(canvas: &mut Canvas) {
    // Simple "YESSS" text with confetti effect
    canvas.fill_rect(60, 80, 120, 40, Rgba([1.0, 0.8, 0.0, 1.0]));
    
    draw_text(canvas, "YESSSS!", 100.0, 100.0, 20.0, Rgba([0.0, 0.9, 0.3, 1.0]));
}
```

### 6. Display Window (`src/usage/window.rs`)

```rust
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;
use std::sync::Arc;

pub struct UsageWindow {
    hwnd: HWND,
    canvas: Canvas,
    width: i32,
    height: i32,
}

impl UsageWindow {
    pub fn create(title: &str, size: (i32, i32)) -> Option<Self> {
        let (width, height) = size;
        
        unsafe {
            // Get module handle
            let hinst = GetModuleHandleW(None).ok()?;
            
            // Register window class
            let wc = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: hinst.into(),
                lpszClassName: w!("UsageMeterWindow"),
                ..Default::default()
            };
            
            RegisterClassW(&wc).ok()?;
            
            // Create window centered on screen
            let center = get_screen_center();
            let rect = RECT {
                left: center.0 - width / 2,
                top: center.1 - height / 2,
                right: center.0 + width / 2,
                bottom: center.1 + height / 2,
            };
            
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("UsageMeterWindow"),
                wide(title),
                WS_OVERLAPPEDWINDOW & !WS_THICKFRAME & !WS_MAXIMIZEBOX,
                rect.left, rect.top, width, height,
                None, None, Some(hinst.into()), None,
            ).ok()?;
            
            // Show window
            ShowWindow(hwnd, SW_SHOW);
            
            Some(Self { hwnd, canvas: Canvas::new(width as _, height as _), 
                      width, height })
        }
    }
    
    pub fn update(&mut self, usage: &crate::usage::UsageData) {
        // Calculate fire rate
        let show_fire = self.fetcher.check_fire_rate(usage);
        
        // Render to canvas
        let reset_now = chrono::Utc::now();
        crate::usage::render::draw_usage_meter(
            &mut self.canvas,
            usage.five_pct,
            &reset_now.format("%H:%M"),  // Simplified
            usage.week_pct,
            &reset_now.format("%H:%M"),
            show_fire,
        );
        
        // Present to screen
        present(&self.hwnd, &self.canvas, 0, 0);
    }
    
    pub fn hide(&self) {
        unsafe { ShowWindow(self.hwnd, SW_HIDE); }
    }
    
    pub fn show(&self) {
        unsafe { ShowWindow(self.hwnd, SW_SHOW); }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_CLOSE => LRESULT(1),  // Allow close
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn get_screen_center() -> (i32, i32) {
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    SystemParametersInfoW(
        SPI_GETWORKAREA, 0, &mut rc as *mut _ as _, 0
    ).ok();
    
    ((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
```

### 7. Main Integration (`src/main.rs` - additions)

```rust
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub struct Wm {
    // ... existing fields ...
    
    /// Usage meter state
    pub usage_meter: Option<UsageMeter>,
    pub usage_window: Option<UsageWindow>,
    pub usage_changed: bool,  // Trigger bar redraw
    
    /// Timer for polling usage data
    poll_usage_until: Mutex<Option<u64>>,
}

impl Wm {
    pub fn new(cfg: Config, sys: &mut dyn Sys) -> Self {
        let mut wm = Wm::default();
        
        // Initialize usage meter if enabled
        if cfg.usage.enabled {
            wm.usage_meter = Some(Arc::new(UsageMeter::new(&cfg.usage)));
            
            // Create desktop window
            wm.usage_window = UsageWindow::create(
                &cfg.usage.window_title,
                (cfg.usage.window_size, cfg.usage.window_size),
            );
        }
        
        wm
    }
    
    /// Handle usage meter tick event
    pub fn on_usage_tick(&mut self, sys: &mut dyn Sys) {
        if let Some(ref mut meter) = self.usage_meter {
            if let Ok(usage) = meter.fetch() {
                // Update window display
                if let Some(ref mut window) = self.usage_window {
                    window.update(&usage);
                }
                
                // Mark bar as changed (if integrated)
                self.usage_changed = true;
            }
        }
    }
    
    /// Start usage meter polling thread
    pub fn start_usage_polling(&mut self) {
        let meter = self.usage_meter.clone();
        
        thread::spawn(move || {
            let mut last_poll = Instant::now();
            
            loop {
                // Wait until next poll time
                let now = Instant::now();
                let interval = Duration::from_millis(120_000);  // Default
                
                if now.duration_since(last_poll) > interval {
                    if let Some(ref m) = meter {
                        // Fetch and update (non-blocking)
                        let _ = m.fetch_in_background();
                    }
                    last_poll = Instant::now();
                }
                
                thread::sleep(Duration::from_millis(100));  // Check every 100ms
            }
        });
    }
}

/// Usage meter controller
pub struct UsageMeter {
    cfg: Usage,
    last_poll: Mutex<Option<Instant>>,
    data: Arc<Mutex<Option<crate::usage::UsageData>>>,
    fire_active: Arc<Mutex<bool>>,
}

impl UsageMeter {
    pub fn new(cfg: &Usage) -> Self {
        Self {
            cfg: cfg.clone(),
            last_poll: Mutex::new(None),
            data: Default::default(),
            fire_active: Default::default(),
        }
    }
    
    /// Fetch usage (blocking)
    pub fn fetch(&self) -> Result<crate::usage::UsageData, crate::usage::UsageError> {
        let mut last_poll = self.last_poll.lock().unwrap();
        let now = Instant::now();
        
        // Enforce minimum poll interval
        if let Some(ref prev) = *last_poll {
            if now.duration_since(*prev).as_secs() < 30 {
                return Ok(self.data.lock().unwrap().clone().unwrap_or_default());
            }
        }
        
        last_poll.replace(now);
        
        // Fetch from API
        let fetcher = crate::usage::fetcher::Fetcher::new()?;
        let usage = fetcher.fetch()?;
        
        // Update stored data
        *self.data.lock().unwrap() = Some(usage.clone());
        
        Ok(usage)
    }
    
    /// Fetch in background (non-blocking)
    pub fn fetch_in_background(&self) {
        let meter = self.clone();
        thread::spawn(move || {
            if let Ok(usage) = meter.fetch() {
                // Notify main thread via shared state or event
                // This would need a proper synchronization mechanism
            }
        });
    }
    
    /// Check if fire animation should be shown
    pub fn should_show_fire(&self, usage: &crate::usage::UsageData) -> bool {
        self.cfg.fire_rate == 0 ||  // Disabled
            fetcher.check_burn_rate(usage, &self.cfg)
    }
}

impl Clone for UsageMeter {
    fn clone(&self) -> Self {
        Self {
            cfg: self.cfg.clone(),
            last_poll: self.last_poll.clone(),
            data: Arc::clone(&self.data),
            fire_active: Arc::clone(&self.fire_active),
        }
    }
}
```

### 8. CLI Commands (`src/main.rs` - additions)

```rust
impl Wm {
    /// CLI command: fetch usage and print
    pub fn cmd_usage_fetch(&mut self) -> Result<(), String> {
        if let Some(ref meter) = self.usage_meter {
            match meter.fetch() {
                Ok(usage) => {
                    println!("5h session {:5.1f}%  resets {}", 
                        usage.five_pct, usage.format_reset(chrono::Utc::now()));
                    println!("7d weekly  {:5.1f}%  resets {}", 
                        usage.week_pct, usage.format_reset(chrono::Utc::now()));
                }
                Err(e) => eprintln!("Error: {}", e),
            }
        } else {
            Err("Usage meter not enabled".into())
        }
    }
    
    /// CLI command: enable usage meter window
    pub fn cmd_usage_enable(&mut self) -> Result<(), String> {
        if let Some(ref mut window) = self.usage_window {
            window.show();
            println!("Usage meter window shown");
            
            // Start polling thread
            self.start_usage_polling();
        } else {
            Err("Usage meter not configured".into())
        }
    }
    
    /// CLI command: disable usage meter window
    pub fn cmd_usage_disable(&mut self) -> Result<(), String> {
        if let Some(ref mut window) = self.usage_window {
            window.hide();
            println!("Usage meter window hidden");
        }
        
        // Stop polling thread (would need proper thread handling)
        Ok(())
    }
    
    /// CLI command: show auth status
    pub fn cmd_usage_auth(&self) -> Result<(), String> {
        let status = crate::usage::auth::auth_status();
        println!("credentials: {}", status.credentials_path);
        println!("     source: {}", status.source);
        if let Some(secs) = status.expires_in {
            let (h, m) = std::time::Duration::from_secs(secs).as_hours() as u64 / 3600;
            println!(" expires in: {}h {}m", h, secs % 3600 / 60);
        }
        Ok(())
    }
}
```

## Implementation Notes

### Error Handling Strategy
- Network failures: Show "Offline" indicator with last known data
- Auth failures: Clear error message prompting user to run `claude` once
- Rate limiting: Respect Retry-After header, show retry countdown
- API changes: Log warnings, continue with cached data

### Performance Considerations
- Poll interval minimum 30s (API limit)
- Debounce UI updates to avoid excessive redraws
- Background polling thread with main thread notification
- Canvas rendering only when data changes

### Security
- Never store tokens in plain text config
- Use Windows Credential Manager for token storage
- Validate all API responses before use
- Handle token expiration gracefully

## Testing Approach

1. **Mock the Anthropic API** - Use `mockall` crate
2. **Unit tests** - Test parsing, formatting, rendering
3. **Integration tests** - End-to-end with mock server
4. **Manual testing** - Real account verification

## Migration Path

Users can enable the feature incrementally:
1. Add `[usage]` section to config (disabled by default)
2. Run `winmgr usage fetch` to test
3. Run `winmgr usage enable` when ready
4. Adjust settings as needed

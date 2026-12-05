# Integrating GeekMagic Usage Meter into winmgr

## Overview

The goal is to integrate the Claude usage meter functionality from `geekmagic-customdisplay` into winmgr. This would allow winmgr to display real-time Claude API usage statistics (5-hour session and 7-day weekly limits) on a virtual display window, similar to how the GeekMagic SmallTV-Ultra displays them.

## Current State Analysis

### GeekMagic Usage Meter Features
1. **Data Source**: Fetches from Anthropic's OAuth usage endpoint (`https://api.anthropic.com/api/oauth/usage`)
2. **Authentication**: Uses Claude Code's existing credentials from `%USERPROFILE%\.claude\.credentials.json`
3. **Display Format**: Two progress rings showing:
   - 5-hour session utilization with reset time
   - 7-day weekly utilization with reset time
4. **Additional Features**:
   - Live updates (poll interval ~120s default)
   - "Fire" animation when burn rate is high
   - Reset celebration animations
   - Desktop window display in tray app
   - Zebar bar integration

### winmgr Capabilities
- Pure Rust window manager with a `Sys` trait abstraction
- Top bar (`Bar`) for displaying information at screen top
- Canvas rendering capability in `draw.rs`
- Configuration via TOML
- Already has hotkey system and command execution

## Integration Plan

### Phase 1: Core Infrastructure (Low Priority)

#### 1. Add Usage Meter Module
Create `src/usage.rs` to handle:
- Fetching usage data from Anthropic API
- Token management (reuse Claude Code credentials)
- Parsing and storing usage state
- Rate limiting handling

```rust
// src/usage.rs

use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct UsageData {
    pub five_pct: f32,
    pub five_reset: Option<DateTime<Utc>>,
    pub week_pct: f32,
    pub week_reset: Option<DateTime<Utc>>,
}

pub struct UsageMeter {
    last_fetch: Mutex<Option<Instant>>,
    poll_interval: Mutex<u64>, // milliseconds
    data: Arc<Mutex<Option<UsageData>>>,
}
```

#### 2. Add Configuration Support
Extend `src/config.rs` with usage meter settings:

```toml
[usage]
enabled = true
poll_interval_ms = 120000  # 120 seconds
fire_rate = 40             # %/hour threshold for fire animation
fire_window_seconds = 600  # measurement window
reset_celebration_seconds = 6
```

### Phase 2: Rendering Components (Medium Priority)

#### 3. Create Usage Widget Renderer
Add to `src/draw.rs`:

```rust
/// Render the dual usage meter widget
pub fn draw_usage_meter(
    canvas: &mut Canvas,
    five_pct: f32,
    five_reset: &str,
    week_pct: f32,
    week_reset: &str,
    show_fire: bool,
) {
    // Draw two progress rings with percentages
    // Add fire animation overlay if needed
    // Display reset times as text
}

/// Render a single usage ring
pub fn draw_usage_ring(
    canvas: &mut Canvas,
    pct: f32,
    label: &str,
    sub_label: &str,
    color: [f32; 4],
) {
    // Draw circular progress indicator
}
```

#### 4. Add Virtual Display Window
Create a desktop window that displays the usage meter:

```rust
// src/usage_window.rs

use windows::Win32::UI::WindowsAndMessaging::*;

pub struct UsageWindow {
    hwnd: HWND,
    canvas: Canvas,
}

impl UsageWindow {
    pub fn create() -> Option<Self> {
        // Create a 240x240 window (like SmallTV-Ultra)
        // or configurable size
    }
    
    pub fn update(&mut self, usage: &UsageData) {
        // Clear and redraw the meter
        self.canvas.clear();
        draw_usage_meter(&mut self.canvas, ...);
        present(&self.hwnd, &self.canvas);
    }
}
```

### Phase 3: Integration with winmgr (Medium Priority)

#### 5. Add to Main Event Loop
Modify `src/main.rs` to optionally start the usage meter:

```rust
pub struct Wm {
    // ... existing fields ...
    pub usage_meter: Option<Arc<UsageMeter>>,
    pub usage_window: Option<UsageWindow>,
    pub usage_changed: bool,  // notify bar to redraw
}
```

#### 6. Add CLI Commands
Extend `src/main.rs` with usage meter commands:

```rust
// Commands like:
winmgr usage fetch      # Fetch current usage and print
winmgr usage enable     # Start the usage meter window
winmgr usage disable    # Stop the usage meter
winmgr usage refresh    # Manually refresh
winmgr usage auth       # Show authentication status
```

#### 7. Bar Integration (Optional)
Add usage rings to the top bar:

```rust
// src/bar.rs - modify update() to include usage info
pub fn update(&mut self, states: [LayerState; TOTAL_LAYERS], 
               five_pct: f32, week_pct: f32) {
    // Add small usage chips next to layer chips
}
```

### Phase 4: Authentication & Credentials (Medium Priority)

#### 8. Credential Integration
Reuse Claude Code's authentication:

```rust
// src/usage/auth.rs

use std::path::Path;

/// Path to Claude Code credentials file
pub const CREDENTIALS_PATH: &str = r"%USERPROFILE%\.claude\.credentials.json";

/// Get access token from cached credentials
pub fn get_access_token() -> Result<String, AuthError> {
    // Read from %USERPROFILE%\.claude\.credentials.json
    // Extract OAuth token or refresh if needed
}

/// Check and refresh token if expired
pub fn ensure_valid_token() -> Result<String, AuthError> {
    let token = get_access_token()?;
    if is_expired(&token) {
        // Refresh using OAuth flow
    }
    Ok(token)
}
```

### Phase 5: Polish & Features (Low Priority)

#### 9. Fire Animation
Implement the "fire" visual effect when burn rate is high:

```rust
// src/usage/render/fire.rs
pub fn draw_fire_overlay(canvas: &mut Canvas, intensity: f32) {
    // Add animated fire overlay on the 5-hour ring
}
```

#### 10. Reset Celebration
Show celebration animation when a window resets:

```rust
// src/usage/render/celebration.rs
pub fn draw_celebration(canvas: &mut Canvas, reset_type: ResetType) {
    // Show "yessss" style celebration GIF or animation
}
```

#### 11. Tray Icon (Optional)
Add a system tray icon showing current usage:

```rust
// src/tray.rs - extend with usage info
pub struct UsageTray {
    // ... existing tray code ...
    pub five_pct: f32,
    pub week_pct: f32,
}
```

## Implementation Order Recommendations

### Priority 1: MVP (Minimum Viable Product)
1. Add `src/usage.rs` - basic API fetching and data storage
2. Create `src/usage_window.rs` - simple desktop window display
3. Add config section `[usage]` 
4. CLI commands: `winmgr usage fetch`, `winmgr usage enable/disable`
5. Basic authentication using Claude Code credentials

### Priority 2: Core Features
6. Add to main event loop with polling
7. Fire animation for high burn rate
8. Reset celebration animations
9. Better error handling and user feedback

### Priority 3: Enhanced Integration
10. Top bar integration (small usage chips)
11. System tray icon
12. Configuration persistence and reload
13. Settings UI (dialog or tray menu)

## Technical Considerations

### Authentication
- Reuse Claude Code's existing OAuth credentials
- Store cached token in Windows Credential Manager
- Handle token expiration gracefully
- Rate limit handling from Anthropic API

### Performance
- Poll interval should be configurable (default 120s)
- Debounce updates to avoid excessive redraws
- Consider background thread for polling vs. event-driven

### Error Handling
- Network failures: show last known good data, indicate "offline"
- Auth failures: prompt user to run `claude` once to re-authenticate
- API changes: handle gracefully with fallback messages

### Platform Compatibility
- Windows 10/11 only (uses Win32 APIs)
- Requires .NET or Windows SDK for window creation
- DPI scaling support needed

## File Structure Changes

```
src/
├── usage.rs              # NEW - Usage data fetching and storage
├── usage_window.rs       # NEW - Desktop window display
├── usage/render.rs       # NEW - Canvas rendering functions
├── usage/auth.rs         # NEW - Authentication handling
├── config.rs             # MODIFY - Add [usage] section parsing
├── main.rs               # MODIFY - Integrate usage meter
├── bar.rs                # MODIFY (optional) - Add usage chips
└── tray.rs               # MODIFY (optional) - Add usage to tray
```

## Configuration Example

```toml
[usage]
enabled = true
poll_interval_ms = 120000
fire_rate = 40
fire_window_seconds = 600
reset_celebration_seconds = 6
window_size = 240  # Width in pixels (height will match)
window_title = "Claude Usage"
```

## Testing Strategy

1. **Unit Tests**: API parsing, date formatting, render functions
2. **Integration Tests**: End-to-end usage fetch and display
3. **Mock Tests**: Simulate Anthropic API responses
4. **Manual Testing**: Verify with real Claude Code account

## Security Considerations

- Never hardcode API tokens
- Use Windows Credential Manager for token storage
- Respect user's existing authentication state
- Clear tokens on logout request

## Dependencies

The integration would require minimal new dependencies:
- Already uses `chrono` for date/time
- Already uses `windows` crate for Win32
- No additional crates needed for core functionality

## Estimated Effort

| Phase | Estimated Hours | Priority |
|-------|-----------------|----------|
| 1. Core Infrastructure | 4-6 | Medium |
| 2. Rendering Components | 6-8 | Medium |
| 3. Integration | 4-6 | Medium |
| 4. Authentication | 4-6 | Medium |
| 5. Polish & Features | 8-12 | Low |

**Total: ~26-38 hours for full integration**

## Next Steps

1. Review and approve this plan
2. Start with Phase 1, Priority 1 items
3. Create initial PR with basic usage fetching
4. Iterate based on feedback

# Claude Usage Meter Integration - Phase 1 Complete

## Overview
Phase 1 (MVP Core Infrastructure) of the Claude Usage Meter integration has been successfully implemented. This provides the foundation for fetching and displaying real-time Claude API usage statistics.

## Files Created/Modified

### New Files
- `src/usage.rs` - Core usage data module with structs, enums, and date formatting
- `src/usage/auth.rs` - Authentication module for reading Claude Code credentials
- `src/usage/fetch.rs` - HTTP fetcher module (placeholder implementation)

### Modified Files
- `src/config.rs` - Added `[usage]` configuration section
- `src/main.rs` - Added CLI commands: `winmgr usage fetch` and `winmgr usage auth`
- `config/default.toml` - Added default usage meter settings

## Implementation Details

### 1. Usage Data Module (`src/usage.rs`)
```rust
pub struct RawUsage {
    five_hour: Option<FiveHour>,
    seven_day: Option<SevenDay>,
}

pub struct FiveHour {
    utilization: Option<f64>,
    resets_at: Option<String>,
}

pub struct SevenDay {
    utilization: Option<f64>,
    resets_at: Option<String>,
}

pub struct UsageData {
    pub five_pct: f32,           // 5-hour session percentage (0-100)
    pub five_reset: Option<DateTime<Utc>>,
    pub week_pct: f32,           // 7-day weekly percentage (0-100)
    pub week_reset: Option<DateTime<Utc>>,
}

pub struct AuthState {
    pub credentials_path: String,
    pub source: String,
    pub expires_in: Option<u64>,
}

pub enum UsageError {
    NotAuthenticated,
    AuthFailed(String),
    RateLimited(u64),
    Network(std::io::Error),
    ApiError(String),
}
```

### 2. Authentication Module (`src/usage/auth.rs`)
- `credentials_path()` - Returns path to `%USERPROFILE%\.claude\credentials.json`
- `get_access_token()` - Extracts OAuth token from credentials file
- `is_token_valid()` - Simplified validation (checks if extraction succeeded)
- `ensure_authenticated()` - Gets valid token or returns error
- `logout()` - Removes cached credentials
- `auth_status()` - Returns display-friendly auth state

### 3. Fetcher Module (`src/usage/fetch.rs`)
- `Fetcher::new()` - Creates fetcher with authenticated token
- `Fetcher::fetch()` - Currently placeholder (HTTP not yet implemented)
- `Fetcher::check_burn_rate()` - Determines if fire animation should show
- `parse_usage()` - Parses raw API response to UsageData
- `parse_reset_time()` - Converts ISO 8601 reset times to DateTime

### 4. Configuration (`src/config.rs`)
Added `[usage]` section:
```toml
[usage]
enabled = false              # opt-in by default
poll_interval_ms = 120000    # minimum 30s due to API limits
fire_rate = 40               # %/hour threshold for fire animation
fire_window_seconds = 600    # measurement window
reset_celebration_seconds = 6
window_size = 240            # width in pixels (height matches)
window_title = "Claude Usage"
```

### 5. CLI Commands (`src/main.rs`)
- `winmgr usage fetch` - Fetches and prints current usage to stdout
- `winmgr usage auth` - Shows authentication status
- `winmgr usage enable` - Placeholder (not yet implemented)
- `winmgr usage disable` - Placeholder (not yet implemented)

## Testing
All 176 tests pass, including:
- Usage parsing tests
- Date formatting tests
- Config validation tests
- Auth module tests

## Next Steps (Phase 2)

### Priority 1: HTTP Implementation
Implement proper HTTP requests to Anthropic API. Options:
1. Add `reqwest` crate for async HTTP
2. Use existing WinHTTP implementation from fetch.rs
3. Call external tool/CLI that handles HTTP

### Priority 2: Canvas Rendering
- Create `src/usage/render.rs` with ring drawing functions
- Integrate with winmgr's existing canvas system (`draw.rs`)
- Add fire animation when burn rate is high

### Priority 3: Desktop Window
- Create `src/usage/window.rs` for desktop window display
- Show usage meter in a centered floating window
- Poll and update periodically

### Priority 4: Integration
- Add usage meter to main event loop
- Optional: add small usage chips to top bar
- Handle config reload with new settings

## Known Limitations (MVP)
1. HTTP fetching not yet implemented - returns placeholder error
2. Token expiry checking simplified (assumes valid if extraction succeeds)
3. No fire animation or celebration effects yet
4. No desktop window display yet
5. Window size/title config fields unused until window implementation

## Build & Test Commands
```bash
cargo test --bin winmgr    # Run all tests (176 passing)
cargo build --release      # Build release binary
winmgr usage fetch         # Test CLI command (requires credentials)
winmgr usage auth          # Check auth status
```

## Dependencies Added
- `serde_json = "1"` - For parsing JSON credentials file

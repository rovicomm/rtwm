# rtwm Agent Notes

rtwm is the Rovicomm Tiling Window Manager, a tiling window manager for Windows 11 (formerly winmgr; `config::migrate_legacy` and `LEGACY_VALUE` in `autostart.rs` carry old installs over). Core logic is pure Rust behind a `Sys` trait; Win32 code lives in `platform.rs`.

## Build & Test

```bash
cargo build --release    # MSVC toolchain recommended
cargo test               # unit tests against fake desktop (wm_tests.rs)
```

Optional self-contained build without Visual Studio tools:

```bash
rustup toolchain install stable-x86_64-pc-windows-gnullvm
rustup override set stable-x86_64-pc-windows-gnullvm
cargo build --release
```

## Architecture

- **`src/main.rs`**: CLI entrypoint. Subcommands: `run`, `dump`, `dump-taskbar`, `rescue`, `install-autostart`, `uninstall-autostart`, `send <command>`, `usage fetch|auth`, `test-window`.
- **`src/wm.rs`**: Window manager state machine (monitors, layers, tiling tree, focus). Pure logic, tested in `wm_tests.rs`.
- **`src/platform.rs`**: Win32 implementation of the `Sys` trait. Only this file touches Win32 APIs.
- **`src/classify.rs`**: Window classification policy (tile/float/ignore). Testable without Win32.
- **`src/tree.rs`**: Tiling layout tree (splits windows 50/50 by default).
- **`src/pinned.rs`**: Taskbar pin routing to layers.
- **`src/bar.rs`**, **`src/taskbar.rs`**, **`src/tray.rs`**: UI components (top bar, taskbar button, tray icon). The tray menu's About submenu takes the version and repository link from `Cargo.toml`.
- **`src/draw.rs`**: Software canvas for the bar and the focus highlight. `glow_rounded_rect` must leave the interior untouched: the highlight draws it around a whole window.
- **`src/usage.rs`**, **`src/usage/`**: Claude usage meter. `auth.rs` reads Claude Code's token (read only), `fetch.rs` makes the HTTPS request. Drawn by `bar.rs` as a segment after the clock.

## Key Heuristics & Delays

| Behavior | Value / Rule |
|----------|--------------|
| New window settle delay before tiling | 400ms (`floating.settle_ms`) |
| Retile app that moved itself after tiling | 100ms delay, then re-apply tile if it hasn't moved again within 1500ms |
| Terminal opened via alt+shift+enter floats for | 8 seconds (`TERMINAL_HINT_MS`) |
| After display change, settle time before trusting window positions | 3000ms (`DISPLAY_SETTLE_MS`) |

## Windows Classification Order

1. **Ignore**: invisible, child windows, tool windows, no-activate, cloaked, shell/system classes (see `IGNORE_CLASSES` in `classify.rs`), zero size, untitled top-level windows.
2. **Float**: owned windows, dialog/installer classes (`#32770`, `MsiDialog*`, `TWizardForm`), modal frame, always-on-top, captionless popups, non-resizable, no maximize box, installer processes (`msiexec.exe`, `.tmp` Inno Setup, `setup*`, `install*`, `unins*`).
3. **Tile**: everything else (main windows with caption, resizable, maximizable).

## Configuration

Config file: `%APPDATA%\rtwm\config.toml` (created on first run). Reload with `alt+shift+r`. Errors are rejected; previous settings persist.

Key sections:
- `[general]`: gaps, hide_method (`behind`/`offscreen`/`hide`)
- `[bar]`: top bar visibility and style
- `[floating]`: settle_ms, min_tile_width/height, on_self_move (`float`/`retile`)
- `[pinned]`: taskbar pin routing to layers
- `[usage]`: Claude usage meter in the bar (enabled, poll_interval_ms, warn_percent). Off by default.
- `[[rules]]`: per-app overrides (action: `ignore`/`float`/`tile`, layer)

## Common Issues & Gotchas

### Pinned app routing breaks after Windows update
Uses UI Automation to read taskbar pins. If Windows changes the taskbar structure, clicking pins stops routing until rtwm is updated. `Win+N` keeps working because it doesn't depend on UI Automation.

### Administrator windows float
Windows denies moving windows of elevated processes. They float instead of tiling.

### Offscreen windows after kill
If rtwm is killed while windows are hidden off-screen, run `rtwm rescue` to bring them back.

### Usage meter
The request blocks, so it runs on a worker thread (`request_usage` in `app.rs`) and hands its answer to the main thread through `USAGE_RESULT` plus a wake-up message. Never call `usage::fetch_now` from the main thread: it owns the keyboard hook. The endpoint is undocumented and the token belongs to Claude Code, so every failure only changes what the bar shows (`usage ?`) and is logged once. The token file is `%USERPROFILE%\.claude\.credentials.json`, key `claudeAiOauth.accessToken`.

### Shipped default config
`config/default.toml` is embedded and written on first run. Every key in it must exist in `config.rs` (sections reject unknown keys) and match the built-in defaults; `shipped_default_file_parses_and_matches_builtin_defaults` checks this.

### DPI scaling
Hidden windows keep the scale factor of the nearest monitor when parked. Parking spots must be clearly nearer to their home monitor than any other.

## Testing

```bash
# Run a test window for debugging
cargo run -- test-window "Test Title" 200 200

# Inspect current state
rtwm dump              # list windows with tile/float verdicts
rtwm dump-taskbar      # taskbar pin -> layer mapping
rtwm send focus_workspace 3  # send command to running instance
```

## Platform Abstraction Pattern

All OS access goes through the `Sys` trait in `wm.rs`. This keeps logic testable:

```rust
pub trait Sys {
    fn now_ms(&self) -> u64;
    fn info(&self, win: WinId) -> Option<WindowInfo>;
    fn frame_rect(&self, win: WinId) -> Option<Rect>;
    // ... more methods
}
```

`platform.rs` implements `WinSys`; tests use a fake implementation.

## Log File

`%LOCALAPPDATA%\rtwm\rtwm.log`

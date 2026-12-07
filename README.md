# rtwm

The Rovicomm Tiling Window Manager: a small tiling window manager for Windows 11, in the spirit of GlazeWM + Zebar.

- **Layers**: ten per monitor (keys 1..9, 0), like virtual desktops but managed by rtwm.
- **Stash**: park a window with `alt+shift+s` and recall it on top of anything with `alt+s`.
- **Tiling**: a new window takes half of the focused window's space.
- **Top bar**: a small translucent pill at the top centre of every monitor showing that monitor's layers and the date and time, drawn over your windows.
- **Focus highlight**: a thin glowing blue outline around the active window.
- **Pinned apps**: the app pinned at taskbar position N opens on layer N of the primary monitor.
- **Hands off**: dialogs, popups, installers and save/close prompts are never tiled, moved or resized.

## Running

```
rtwm                      start (also: rtwm run)
rtwm install-autostart    start at sign-in
rtwm help                 all commands
```

Exit with `alt+shift+e` or the tray icon. Exiting puts every window back where it was.

With `hide_method = "offscreen"`, if rtwm is ever killed while windows are hidden on other layers, run `rtwm rescue` to bring them back on screen.

## Keys

| Keys | Action |
| --- | --- |
| `alt+1` .. `alt+0` | Show layer 1..9, 0 on the primary monitor |
| `ctrl+alt+1` .. `ctrl+alt+0` | Show layer 1..9, 0 on the second monitor |
| `alt+shift+1` .. `alt+shift+0` | Move the focused window to that layer of the primary monitor and follow it |
| `ctrl+alt+shift+1` .. `ctrl+alt+shift+0` | The same, on the second monitor |
| `alt+v` | Toggle the split between side by side and stacked |
| `alt+h/j/k/l` or arrows | Focus left / down / up / right (crosses to the next monitor at the edge) |
| `alt+shift+h/j/k/l` or arrows | Move the window left / down / up / right |
| `alt+n` / `alt+p` | Focus the next / previous window on the layer, floats included |
| `alt+t` | Float the window centred above the others (60% of the width, 80% of the height), and back |
| `alt+shift+enter` | Open a new terminal as a centred float on the current layer; `alt+t` tiles it |
| `alt+f` | Full screen: fill the whole monitor, and back |
| `alt+s` | Draw the stashed windows on top of the current ones, or put them away |
| `alt+shift+s` | Stash the window out of sight; on a stashed window, bring it back |
| `alt+w` | Close the window |
| `alt+comma` / `alt+period` | Focus previous / next monitor |
| `alt+shift+comma` / `alt+shift+period` | Move the window to the previous / next monitor |
| `alt+ctrl+h/l/j/k` | Resize narrower / wider / taller / shorter |
| `alt+shift+b` | Balance all splits to 50/50 |
| `alt+shift+t` | Retile (pick up any windows that were missed) |
| `alt+shift+r` | Reload the configuration |
| `alt+shift+e` | Exit and restore all windows |

With one monitor the Ctrl forms act on that monitor too, and with more than two they mean the first one that is not the primary, left to right. Set `alt_picks_screen = false` under `[general]` to have `alt+N` act on the focused monitor instead, which you will want if your keyboard layout types characters with AltGr and a digit (Windows reads AltGr as Ctrl+Alt).

With the mouse: drag a tiled window onto another to swap them, drag it to the other monitor to move it there (it lands on the monitor the pointer is on when you let go; a floating window keeps the spot you dropped it at), drag a window edge to resize the split. Click a layer number in a monitor's bar to switch that monitor to it.

`alt+shift+left click` moves the focused window's nearest left or right edge to the pointer: click 80 pixels into a window to make it 80 wide. A tiled window trades the space with its neighbour (an edge on the screen border cannot move, so the other one does); a floating window is resized on its own. A tiled window that is alone on its layer takes the new width and stays centred; click at the screen edge to make it fill the layer again. While this is on, apps never receive `alt+shift+click`, which some use themselves (column selection in VS Code, for example). Turn it off with `resize_click = false` under `[mouse]`.

`Win+number` is never captured. Windows keeps handling it; rtwm only watches it to know which layer the app belongs on.

## Stash

The stash is a place to park a window for quick recall. It is not a layer you switch to: recalled windows are drawn on top of whatever you are looking at, like an `alt+t` float, and nothing underneath moves.

- `alt+shift+s` stashes the focused window. It goes out of sight and you stay where you are.
- `alt+s` draws the stashed windows centred on top of the current layer, on the monitor you are on, and focuses the newest. `alt+s` again puts them away.
- On a stashed window, `alt+shift+s` or `alt+t` brings it back into the layer that is showing, and `alt+shift+number` sends it to that layer.
- Switching layers while the stash is showing leaves it on top. Several stashed windows are stepped so each stays reachable; `alt+n` moves between them.
- The bar shows the stash as `S`: marked when it holds something, highlighted while it is showing.

## How windows are treated

**Tiled**: ordinary main windows, meaning unowned, with a title bar, resizable and maximizable.

**Floating** (never moved or resized, stay on top of tiles):
- anything owned by another window: save/close prompts, file pickers, property sheets
- dialog and installer windows, and installer processes (`msiexec`, `*setup*`, `*install*`)
- windows that cannot be resized or maximized, always-on-top windows, captionless popups
- windows that open smaller than 500 x 350
- windows Windows will not let rtwm move (apps running as administrator)

**New windows are left alone for a moment** (400 ms by default) so the app can place itself, then they are tiled. If an app moves itself after that, rtwm puts it back once. If it insists, it becomes floating.

Maximized and fullscreen windows are left alone and return to their tile when restored.

`alt+t` overrides the decision either way: a tiled window becomes a centred float kept above the tiles, and any floating window goes into the tiling. Rules in the config make a choice permanent.

## Pinned apps

The app at taskbar position N belongs on layer N of the primary monitor (position 10 is layer 0).

- **Win+N** on an app that is not running: its new window goes to layer N and the primary monitor switches there.
- **Win+N** on a running app: it is focused, and its layer is shown. The window is not moved.
- **Clicking a pinned icon** works the same way, using the taskbar order read at startup and every 30 seconds.
- Only an app's **first** window is routed, so a second browser window opens where you are. Set `route = "all_windows"` to route every window.
- When rtwm **starts**, already-open windows of pinned apps are sent to their layers (`route_existing`).
- Apps that are only running, not pinned, are not routed.

`rtwm dump-taskbar` shows the mapping rtwm sees. Apps are matched by their taskbar app id, so two profiles of the same browser pinned separately go to separate layers.

## Signature

Released exes are signed with a self-signed certificate, `CN=Rovicomm` ([assets/rtwm-signing.cer](assets/rtwm-signing.cer), SHA-1 thumbprint `52911BC20CF2008875A8720E2202B080A017485C`). Windows does not know this certificate, so SmartScreen still warns and the exe shows as from an unknown publisher until you trust it. Each release has `rtwm-signing.cer` next to `rtwm.exe`. To trust it for your account, download both and run in PowerShell, in that folder:

```powershell
Import-Certificate -FilePath rtwm-signing.cer -CertStoreLocation Cert:\CurrentUser\Root
Import-Certificate -FilePath rtwm-signing.cer -CertStoreLocation Cert:\CurrentUser\TrustedPublisher
(Get-AuthenticodeSignature rtwm.exe).Status   # Valid
```

Only do this if the thumbprint matches: it makes Windows accept anything signed with that key.

## Configuration

`%APPDATA%\rtwm\config.toml` is created on first run, with every option commented. `rtwm config-path` prints the location, and the tray menu opens it. The tray menu also has an About entry with the version and a link to the repository.

**Settings...** in the tray menu (or `rtwm settings`) opens a small window for the common options: gaps, the bar's and the highlight's look, the usage meter, the mouse resize. Save writes them into the same file, leaving your comments and everything else in it alone, and rtwm takes them into use at once. Key bindings, rules and the rest are set in the file.

rtwm used to be called winmgr. On its first start it copies `%APPDATA%\winmgr\config.toml` if there is no rtwm configuration yet. If winmgr was set to start at sign-in, run `rtwm install-autostart` once: it replaces the old entry.

A file with an error is rejected with a message, and the previous settings stay in effect.

```toml
[general]
inner_gap = 8
outer_gap = 8
square_corners = true     # square corners on the windows rtwm manages (and on the highlight)

[bar]
reserve_space = true      # keep windows below the bar instead of drawing it over them
square = true             # a rectangular bar instead of a pill
bold = false              # regular weight text
occupied_dot = false      # no dot under layers with windows; their number changes colour instead

[highlight]
color = "#2ab4ff"
width = 2
glow = 8                  # 0 for a plain line
square = true             # square corners

[terminal]
command = "wt.exe -w new" # what alt+shift+enter starts
window_exe = "WindowsTerminal.exe"
float = true              # false: tile it like any other window

[floating]
center_width = 0.6        # size of an alt+t float
center_height = 0.8

[pinned.overrides]
"msedge.exe" = 1          # always layer 1, whatever the taskbar order

[[rules]]
exe = "Taskmgr.exe"
action = "float"          # "ignore" | "float" | "tile"

[[rules]]
exe = "Spotify.exe"
layer = 9

[usage]
enabled = true            # Claude usage meter in the bar (off by default)
show_5h = true            # which of its two figures to show
show_7d = false
show_label = true         # and which parts of each: the name "5h",
show_percent = true       # the percentage "25%",
show_gauge = false        # the small level bar

[mouse]
resize_click = false      # give alt+shift+click back to apps

[keybindings]
"alt+enter" = "toggle_floating"
"alt+v" = "none"          # remove a default binding
```

## Claude usage meter

With `[usage] enabled = true` the bar shows, after the clock, how much of the Claude 5-hour and 7-day limits is used, each with a small gauge. A figure at or above `warn_percent` (80) turns orange. `rtwm usage fetch` prints the same figures with the time until each resets, and `rtwm usage auth` says whether a usable token was found.

It is off by default because of how it gets the figures: it reads the sign-in token Claude Code keeps in `%USERPROFILE%\.claude\.credentials.json` and sends it to `api.anthropic.com`, every `poll_interval_ms` (two minutes; at least 30 seconds). rtwm never writes or renews the token: when it has expired the bar shows `usage ?` until `claude` has been run again. The reason for a failure is in the log.

## Diagnostics

- `rtwm dump` lists every window with its verdict (tile / float / ignore) and the reason.
- `rtwm dump-taskbar` lists taskbar positions and the layer each maps to.
- `rtwm send <command>` runs a command in the running instance, for example `rtwm send focus_workspace 3`.
- `rtwm usage fetch` and `rtwm usage auth` test the usage meter without the bar.
- The log is at `%LOCALAPPDATA%\rtwm\rtwm.log`.

## Known limits

- Windows of apps running as administrator cannot be moved; they float.
- Windows on hidden layers are sent behind the layer that is showing and keep their place. They show through the gaps between tiles, and in full on a layer with nothing in front of them. They stay in the taskbar and Alt-Tab; activating one, or clicking a part that shows, brings its layer up. Set `hide_method = "offscreen"` to move them just past the screen edge instead, or `"hide"` to hide them outright.
- Windows' own Snap (Win+arrows, snap layouts) fights with tiling. Turning Snap off in Settings is recommended.
- Pinned routing reads the taskbar through UI Automation. If a Windows update changes the taskbar's structure, clicking pins stops routing until rtwm is updated; Win+N keeps working because it does not depend on that.

## Building

Rust stable. With the usual MSVC toolchain:

```
cargo build --release
cargo test
```

Without Visual Studio Build Tools, the self-contained LLVM toolchain also works:

```
rustup toolchain install stable-x86_64-pc-windows-gnullvm
rustup override set stable-x86_64-pc-windows-gnullvm
cargo build --release
```

The logic (tiling tree, layers, window classification, routing, config) is pure Rust behind a small `Sys` trait and is covered by unit tests against a fake desktop. Only `platform.rs`, `app.rs`, `bar.rs`, `highlight.rs`, `taskbar.rs`, `tray.rs` and `settings/window.rs` touch Win32.

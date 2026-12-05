//! winmgr: a small tiling window manager for Windows 11 with per-monitor
//! layers, a top bar, and pinned-app routing.

// No console window when started at login or from Explorer. When started from
// a terminal, output is attached to that terminal (see `attach_console`).
#![windows_subsystem = "windows"]

mod app;
mod autostart;
mod bar;
mod classify;
mod config;
mod draw;
mod geometry;
mod highlight;
mod keys;
mod logging;
mod pinned;
mod platform;
mod taskbar;
mod tray;
mod tree;
mod usage;
mod wm;
#[cfg(test)]
mod wm_tests;

use std::path::PathBuf;

use classify::{classify, Policy};

const HELP: &str = "\
winmgr - tiling window manager with per-monitor layers

USAGE
  winmgr [run] [--config <file>] [--no-bar] [--only <exe>]
  winmgr dump [--all]          list monitors and windows with tile/float verdicts
  winmgr dump-taskbar [--tree] show which taskbar position maps to which layer
  winmgr send <command>        run a command in the running winmgr, e.g. send focus_workspace 2
  winmgr rescue                bring back windows stranded off-screen
  winmgr install-autostart     start winmgr when you sign in
  winmgr uninstall-autostart
  winmgr usage fetch           fetch and print current Claude usage
  winmgr usage auth            show authentication status
  winmgr config-path           print the configuration file location
  winmgr help

OPTIONS
  --config <file>  use this configuration file
  --no-bar         run without the top bar
  --only <exe>     manage only windows of this exe (for testing), e.g. notepad.exe

Default keys: alt+1..0 switch layer, alt+shift+1..0 move window to layer
(on the primary monitor; add ctrl for the second monitor: ctrl+alt+2 shows
its layer 2, ctrl+alt+shift+2 sends the focused window there),
alt+v toggle split direction, alt+h/j/k/l focus, alt+shift+h/j/k/l move,
alt+n / alt+p next / previous window, alt+t float centred and back,
alt+shift+enter new floating terminal, alt+f full screen and back,
alt+s show / put away stashed windows (drawn on top), alt+shift+s stash
the window (or bring a stashed one back), alt+w close,
alt+shift+r reload, alt+shift+e exit.
";

/// A GUI-subsystem program has no console of its own. Borrow the parent's so
/// the command-line subcommands can print when run from a terminal. Output
/// that is already redirected (pipes, files) is left alone.
fn attach_console() {
    use windows::core::w;
    use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Console::{
        AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE,
        STD_OUTPUT_HANDLE,
    };
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
            return;
        }
        for which in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let current = GetStdHandle(which);
            if current
                .as_ref()
                .is_ok_and(|h| !h.is_invalid() && !h.0.is_null())
            {
                continue;
            }
            if let Ok(con) = CreateFileW(
                w!("CONOUT$"),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                Default::default(),
                None,
            ) {
                let _ = SetStdHandle(which, con);
            }
        }
    }
}

fn init_com() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

fn dump(all: bool) {
    init_com();
    println!("MONITORS");
    for (i, m) in platform::monitors().iter().enumerate() {
        println!(
            "  [{i}] {} {}  {}x{} at ({},{})  work area {}x{} at ({},{})  scale {}%",
            m.device,
            if m.primary { "primary" } else { "       " },
            m.rect.w,
            m.rect.h,
            m.rect.x,
            m.rect.y,
            m.work.w,
            m.work.h,
            m.work.x,
            m.work.y,
            m.dpi * 100 / 96
        );
    }
    println!("\nWINDOWS (topmost first)");
    let policy = Policy::default();
    for win in platform::top_level_windows() {
        let Some(info) = platform::info(win) else {
            continue;
        };
        let verdict = classify(&info, &policy);
        if verdict.is_ignore() && !all {
            continue;
        }
        let frame = platform::frame_rect(win).unwrap_or_default();
        let kind = if verdict.is_tile() {
            "TILE  "
        } else if verdict.is_float() {
            "FLOAT "
        } else {
            "IGNORE"
        };
        let state = if platform::is_minimized(win) {
            " minimized"
        } else if platform::is_maximized(win) {
            " maximized"
        } else {
            ""
        };
        println!(
            "  {kind} {:#010x}  {:<24} {:?}  [{}]{}",
            win,
            classify::exe_name(&info.exe),
            info.title.chars().take(48).collect::<String>(),
            verdict.reason(),
            state
        );
        println!(
            "         class={:?} app_id={:?} frame={}x{} at ({},{}) style={:#010x} ex={:#010x} owner={:#x}",
            info.class, info.app_id, frame.w, frame.h, frame.x, frame.y, info.style, info.ex_style, info.owner
        );
    }
}

fn dump_taskbar(tree: bool) {
    init_com();
    println!("PINNED SHORTCUTS");
    for s in taskbar::pinned_shortcuts() {
        println!("  {:?} -> {:?}", s.name, s.target);
    }
    println!("\nTASKBAR BUTTONS (position = Win+number)");
    match taskbar::pins() {
        Ok(list) => {
            for (i, (b, pin)) in list.iter().enumerate() {
                let layer = if i < 10 && pin.pinned {
                    format!("layer {}", keys::layer_label(i))
                } else if i < 10 {
                    "not pinned, not routed".to_string()
                } else {
                    "beyond Win+0, not routed".to_string()
                };
                println!(
                    "  {:>2}. {:<45} {}\n      app id: {}\n      exe:    {}",
                    i + 1,
                    b.name,
                    layer,
                    pin.app_id,
                    pin.exe.as_deref().unwrap_or("(matched by app id only)")
                );
            }
        }
        Err(e) => println!("  could not read the taskbar: {e}"),
    }
    if tree {
        println!("\nRAW TASKBAR ELEMENTS");
        match taskbar::dump_tree() {
            Ok(lines) => lines.iter().for_each(|l| println!("  {l}")),
            Err(e) => println!("  {e}"),
        }
    }
}

fn option_value(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let command = args
        .first()
        .filter(|a| !a.starts_with("--"))
        .map(String::as_str)
        .unwrap_or("run");
    attach_console();

    let code = match command {
        "run" => {
            let opts = app::Options {
                config_path: option_value(&args, "--config")
                    .map(PathBuf::from)
                    .unwrap_or_else(config::default_path),
                only_exe: option_value(&args, "--only"),
                no_bar: has("--no-bar"),
            };
            logging::init();
            match app::run(opts) {
                Ok(()) => 0,
                Err(e) => {
                    log!("cannot start: {e}");
                    eprintln!("winmgr: {e}");
                    2
                }
            }
        }
        "dump" => {
            dump(has("--all"));
            0
        }
        "dump-taskbar" => {
            dump_taskbar(has("--tree"));
            0
        }
        "rescue" => {
            let n = platform::rescue_offscreen();
            println!("{n} window(s) brought back on screen");
            0
        }
        "install-autostart" => match autostart::install() {
            Ok(cmd) => {
                println!("winmgr will start when you sign in: {cmd}");
                0
            }
            Err(e) => {
                eprintln!("winmgr: could not install autostart: {e}");
                1
            }
        },
        "uninstall-autostart" => match autostart::uninstall() {
            Ok(()) => {
                println!("autostart removed");
                0
            }
            Err(e) => {
                eprintln!("winmgr: could not remove autostart: {e}");
                1
            }
        },
        "send" => {
            let text = args[1..].join(" ");
            match app::send_command(&text) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("winmgr: {e}");
                    1
                }
            }
        }
        "test-window" => {
            let title = args.get(1).cloned().unwrap_or_else(|| "winmgr test".into());
            let num = |i: usize, d: i32| args.get(i).and_then(|a| a.parse().ok()).unwrap_or(d);
            app::test_window(
                &title,
                num(2, 200),
                num(3, 200),
                has("--dialog"),
                has("--activate"),
            );
            0
        }
        "usage" => {
            let subcommand = args.get(1).map(String::as_str).unwrap_or("help");
            match subcommand {
                "fetch" => {
                    // Fetch usage and print to stdout
                    init_com();
                    match crate::usage::auth::ensure_authenticated() {
                        Ok(_) => {
                            let fetcher = crate::usage::fetch::Fetcher::new().unwrap_or_else(|e| {
                                eprintln!("Auth error: {}", e);
                                std::process::exit(1);
                            });
                            match fetcher.fetch() {
                                Ok(usage) => {
                                    let now = chrono::Utc::now();
                                    println!(
                                        "5h session {:>5.1}%  resets {}",
                                        usage.five_pct,
                                        usage.format_reset_short(now)
                                    );
                                    println!(
                                        "7d weekly  {:>5.1}%  resets {}",
                                        usage.week_pct,
                                        usage.format_reset_short(now)
                                    );
                                }
                                Err(e) => {
                                    eprintln!("Error: {}", e);
                                    std::process::exit(1);
                                }
                            }
                        }
                        Err(e) => {
                            eprintln!("Auth error: {}", e);
                            std::process::exit(1);
                        }
                    }
                    0
                }
                "auth" => {
                    // Show authentication status
                    init_com();
                    let status = crate::usage::auth::auth_status();
                    println!("credentials: {}", status.credentials_path);
                    println!("     source: {}", status.source);
                    if let Some(secs) = status.expires_in {
                        let dur = std::time::Duration::from_secs(secs);
                        let h = dur.as_secs() / 3600;
                        let m = (dur.as_secs() % 3600) / 60;
                        println!(" expires in: {}h {}m", h, m);
                    }
                    println!();
                    println!("To authenticate, run 'claude' once.");
                    0
                }
                "enable" | "disable" => {
                    // Placeholder for start/stop window (can be implemented later)
                    println!("Usage meter {} is not yet available in CLI.", subcommand);
                    println!("Enable usage meter by adding [usage] section to config.toml with enabled = true");
                    0
                }
                "help" | "" => {
                    println!("winmgr usage commands:");
                    println!("  winmgr usage fetch    Fetch and print current Claude usage");
                    println!("  winmgr usage auth     Show authentication status");
                    println!("  winmgr usage enable   Enable the usage meter window (not yet implemented)");
                    println!("  winmgr usage disable  Disable the usage meter window (not yet implemented)");
                    0
                }
                other => {
                    eprintln!("winmgr: unknown usage subcommand '{}'", other);
                    1
                }
            }
        }
        "config-path" => {
            println!("{}", config::default_path().display());
            0
        }
        "help" | "-h" | "/?" => {
            print!("{HELP}");
            0
        }
        other => {
            eprintln!("winmgr: unknown command '{other}'\n\n{HELP}");
            1
        }
    };
    std::process::exit(code);
}

//! The running application: message loop, system hooks and timers.
//!
//! Everything runs on one thread. Hook callbacks can fire re-entrantly (while
//! rtwm is in the middle of moving a window), so they never touch the
//! window-manager state. They only append to a queue and post a wake-up
//! message; the queue is drained from the message loop.
//!
//! Two helpers have threads of their own and only post to the main one: the
//! usage meter's request, and the mouse hook, which must answer every pointer
//! movement at once and so cannot wait for the main thread.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentThreadId};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW,
    GetMessageW, KillTimer, MessageBoxW, PeekMessageW, PostMessageW, PostQuitMessage,
    PostThreadMessageW, RegisterClassW, RegisterWindowMessageW, SendMessageTimeoutW, SetTimer,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT,
    MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, SMTO_ABORTIFHUNG,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COPYDATA, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_ENDSESSION, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_QUERYENDSESSION,
    WM_QUIT, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_SYSKEYDOWN, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW,
};

use crate::autostart;
use crate::bar::Bar;
use crate::config::{self, Config};
use crate::highlight::Highlight;
use crate::keys::{
    digit_for_vk, layer_index_for_digit, parse_command, Command, Hotkey, Screen, MOD_ALT, MOD_CTRL,
    MOD_SHIFT, MOD_WIN,
};
use crate::log;
use crate::pinned::Pin;
use crate::platform::{self, HideMethod, WinSys};
use crate::settings::window as settings;
use crate::taskbar;
use crate::tray;
use crate::tree::WinId;
use crate::usage::{self, Meter, UsageData, UsageError};
use crate::wm::{Event, Outcome, Wm};

const WM_WAKE: u32 = WM_APP + 1;
/// From the mouse hook's thread: alt+shift+click at screen x (`wparam`), y.
/// `WM_APP + 2` is the tray icon's.
const WM_MOUSE_RESIZE: u32 = WM_APP + 3;
/// Marks a WM_COPYDATA payload as a rtwm command string.
const COPYDATA_COMMAND: usize = 0x574D_4752;
const TIMER_TICK: usize = 1;
const TIMER_DISPLAY: usize = 2;
const TIMER_PINS: usize = 3;
const TIMER_USAGE: usize = 4;
const DISPLAY_DEBOUNCE_MS: u32 = 500;
const PINS_REFRESH_MS: u32 = 30_000;

// WinEvent constants.
const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_SYSTEM_MOVESIZESTART: u32 = 0x000A;
const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000B;
const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const EVENT_OBJECT_DESTROY: u32 = 0x8001;
const EVENT_OBJECT_SHOW: u32 = 0x8002;
const EVENT_OBJECT_HIDE: u32 = 0x8003;
const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
const EVENT_OBJECT_CLOAKED: u32 = 0x8017;
const EVENT_OBJECT_UNCLOAKED: u32 = 0x8018;
const WINEVENT_OUTOFCONTEXT: u32 = 0;
const WINEVENT_SKIPOWNPROCESS: u32 = 2;
const OBJID_WINDOW: i32 = 0;
const LLKHF_INJECTED: u32 = 0x10;
const LLMHF_INJECTED: u32 = 0x1;
const WS_CHILD: u32 = 0x4000_0000;
/// An unassigned virtual key, sent to stop a lone Alt or Win release from
/// opening a menu after rtwm swallowed the other key of the chord.
const VK_MASK: u16 = 0xE8;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Msg {
    Event(Event),
    Command(Command),
}

#[derive(Default)]
struct KeyTable {
    map: HashMap<Hotkey, Command>,
    /// Keys whose key-down was swallowed; their key-up is swallowed too.
    swallowed: HashSet<u32>,
    pinned_enabled: bool,
    /// Layer keys act on the primary monitor, with Ctrl added on the second.
    alt_picks_screen: bool,
}

struct App {
    wm: Wm,
    sys: WinSys,
    /// One bar per monitor, with the device name of the monitor it sits on.
    bars: Vec<(String, Bar)>,
    highlight: Option<Highlight>,
    config_path: PathBuf,
    no_bar: bool,
    /// What the bars show of the usage meter; `None` while it is switched off.
    meter: Option<Meter>,
    /// The last usage error logged, so a repeating one is logged once.
    usage_error: Option<UsageError>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static QUEUE: RefCell<VecDeque<Msg>> = const { RefCell::new(VecDeque::new()) };
    static KEYS: RefCell<KeyTable> = RefCell::new(KeyTable::default());
}

/// Test aid (RTWM_ACCEPT_INJECTED=1): react to synthetic key presses too.
static ACCEPT_INJECTED: AtomicBool = AtomicBool::new(false);

/// Answer of the usage worker thread, waiting for the main thread.
static USAGE_RESULT: Mutex<Option<Result<UsageData, UsageError>>> = Mutex::new(None);
/// A usage request is under way.
static USAGE_BUSY: AtomicBool = AtomicBool::new(false);

/// Id of the thread running the mouse hook, 0 while there is none.
static MOUSE_THREAD: AtomicU32 = AtomicU32::new(0);

/// The hidden main window, readable from other threads (console handler).
static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);

pub struct Options {
    pub config_path: PathBuf,
    /// Debug aid: manage only windows of this exe name.
    pub only_exe: Option<String>,
    pub no_bar: bool,
}

fn main_hwnd() -> HWND {
    platform::hwnd(MAIN_HWND.load(Ordering::Relaxed))
}

fn wake() {
    unsafe {
        let _ = PostMessageW(Some(main_hwnd()), WM_WAKE, WPARAM(0), LPARAM(0));
    }
}

fn push(msg: Msg) {
    QUEUE.with(|q| {
        let mut q = q.borrow_mut();
        // Location changes arrive in floods; one pending per window is enough.
        if matches!(msg, Msg::Event(Event::LocationChanged(_))) && q.back() == Some(&msg) {
            return;
        }
        q.push_back(msg);
    });
    wake();
}

// --------------------------------------------------------------------- hooks

unsafe extern "system" fn win_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW || id_child != 0 || hwnd.is_invalid() {
        return;
    }
    let win: WinId = hwnd.0 as isize;
    let ev = match event {
        EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED => {
            // Controls inside windows fire this too; only top-level windows matter.
            if platform::styles(win).0 & WS_CHILD != 0 {
                return;
            }
            Event::Shown(win)
        }
        EVENT_OBJECT_HIDE | EVENT_OBJECT_CLOAKED => Event::Hidden(win),
        EVENT_OBJECT_DESTROY => Event::Destroyed(win),
        EVENT_SYSTEM_FOREGROUND => Event::Foreground(win),
        EVENT_SYSTEM_MINIMIZESTART => Event::MinimizeStart(win),
        EVENT_SYSTEM_MINIMIZEEND => Event::MinimizeEnd(win),
        EVENT_SYSTEM_MOVESIZESTART => Event::MoveSizeStart(win),
        EVENT_SYSTEM_MOVESIZEEND => Event::MoveSizeEnd(win),
        EVENT_OBJECT_LOCATIONCHANGE => Event::LocationChanged(win),
        _ => return,
    };
    push(Msg::Event(ev));
}

fn key_down(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0 }
}

fn current_mods() -> u8 {
    let mut m = 0;
    if key_down(0x12) {
        m |= MOD_ALT;
    }
    if key_down(0x10) {
        m |= MOD_SHIFT;
    }
    if key_down(0x11) {
        m |= MOD_CTRL;
    }
    if key_down(0x5B) || key_down(0x5C) {
        m |= MOD_WIN;
    }
    m
}

fn layer_command(cmd: Command) -> bool {
    matches!(
        cmd,
        Command::FocusWorkspace(_) | Command::MoveToWorkspace(_)
    )
}

/// The command a chord stands for. With `alt_picks_screen`, a layer key acts
/// on the primary monitor and the same chord with Ctrl added acts on the
/// second one. A chord bound with Ctrl in the config is taken as written.
fn resolve_chord(
    map: &HashMap<Hotkey, Command>,
    alt_picks_screen: bool,
    mods: u8,
    vk: u32,
) -> Option<Command> {
    let mut found = map.get(&Hotkey { mods, vk }).copied();
    if alt_picks_screen && mods & MOD_ALT != 0 {
        let screen = if mods & MOD_CTRL == 0 {
            Some(Screen::Primary)
        } else if found.is_none() {
            found = map
                .get(&Hotkey {
                    mods: mods & !MOD_CTRL,
                    vk,
                })
                .copied()
                .filter(|c| layer_command(*c));
            Some(Screen::Secondary)
        } else {
            None
        };
        if let Some(screen) = screen {
            found = found.map(|cmd| match cmd {
                Command::FocusWorkspace(layer) => Command::FocusLayerOn(screen, layer),
                Command::MoveToWorkspace(layer) => Command::MoveToLayerOn(screen, layer),
                other => other,
            });
        }
    }
    found
}

fn is_modifier(vk: u32) -> bool {
    matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

fn send_mask_key() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(VK_MASK),
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    unsafe {
        SendInput(
            &[key(Default::default()), key(KEYEVENTF_KEYUP)],
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

/// Low-level keyboard hook. It must return quickly: it only looks the chord
/// up and queues the command.
unsafe extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(None, code, wp, lp);
    }
    let kb = &*(lp.0 as *const KBDLLHOOKSTRUCT);
    let injected = kb.flags.0 & LLKHF_INJECTED != 0 && !ACCEPT_INJECTED.load(Ordering::Relaxed);
    if injected || is_modifier(kb.vkCode) || kb.vkCode == VK_MASK as u32 {
        return CallNextHookEx(None, code, wp, lp);
    }
    let vk = kb.vkCode;
    let down = wp.0 as u32 == WM_KEYDOWN || wp.0 as u32 == WM_SYSKEYDOWN;
    let swallow = KEYS.with(|k| {
        let Ok(mut k) = k.try_borrow_mut() else {
            return false;
        };
        if !down {
            return k.swallowed.remove(&vk);
        }
        let mods = current_mods();
        if mods == 0 {
            return false;
        }
        // Win+digit starts a pinned app. Let Windows handle it, just take note.
        if mods == MOD_WIN && k.pinned_enabled {
            if let Some(layer) = digit_for_vk(vk).and_then(layer_index_for_digit) {
                push(Msg::Event(Event::WinDigit(layer)));
            }
            return false;
        }
        let found = resolve_chord(&k.map, k.alt_picks_screen, mods, vk);
        match found {
            Some(cmd) => {
                k.swallowed.insert(vk);
                push(Msg::Command(cmd));
                if mods & (MOD_ALT | MOD_WIN) != 0 {
                    send_mask_key();
                }
                true
            }
            None => false,
        }
    });
    if swallow {
        LRESULT(1)
    } else {
        CallNextHookEx(None, code, wp, lp)
    }
}

thread_local! {
    /// On the mouse hook's thread: the button press was swallowed, so its
    /// release is too.
    static CLICK_SWALLOWED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Low-level mouse hook, on its own thread. Every pointer movement on the
/// system waits for it, so it does nothing but spot alt+shift+left click and
/// tell the main thread where it happened.
unsafe extern "system" fn mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wp.0 as u32;
        if msg == WM_LBUTTONDOWN {
            let ms = &*(lp.0 as *const MSLLHOOKSTRUCT);
            let injected =
                ms.flags & LLMHF_INJECTED != 0 && !ACCEPT_INJECTED.load(Ordering::Relaxed);
            if !injected && current_mods() == MOD_ALT | MOD_SHIFT {
                CLICK_SWALLOWED.with(|c| c.set(true));
                let _ = PostMessageW(
                    Some(main_hwnd()),
                    WM_MOUSE_RESIZE,
                    WPARAM(ms.pt.x as isize as usize),
                    LPARAM(ms.pt.y as isize),
                );
                // Or releasing Alt would open the window's menu.
                send_mask_key();
                return LRESULT(1);
            }
        } else if msg == WM_LBUTTONUP && CLICK_SWALLOWED.with(|c| c.replace(false)) {
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

/// Install the mouse hook (`on`) or take it out again. It only exists while
/// the click that resizes is switched on, so nobody pays for it otherwise.
fn set_mouse_hook(on: bool) {
    let running = MOUSE_THREAD.load(Ordering::Acquire);
    if on == (running != 0) {
        return;
    }
    if !on {
        MOUSE_THREAD.store(0, Ordering::Release);
        unsafe {
            let _ = PostThreadMessageW(running, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        return;
    }
    // The thread reports its id once it can be posted to.
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("mouse".into())
        .spawn(move || unsafe {
            let mut msg = MSG::default();
            // Creates this thread's message queue.
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            let hook = GetModuleHandleW(None)
                .ok()
                .and_then(|h| SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), Some(h.into()), 0).ok());
            let _ = tx.send(hook.map(|_| GetCurrentThreadId()));
            let Some(hook) = hook else { return };
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
            let _ = UnhookWindowsHookEx(hook);
        });
    match spawned.ok().and_then(|_| rx.recv().ok().flatten()) {
        Some(id) => MOUSE_THREAD.store(id, Ordering::Release),
        None => log!("could not install the mouse hook; alt+shift+click does nothing"),
    }
}

unsafe extern "system" fn console_ctrl(_kind: u32) -> BOOL {
    // Runs on another thread: ask the main thread to shut down cleanly.
    let _ = PostMessageW(Some(main_hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0));
    BOOL(1)
}

// ------------------------------------------------------------- main window

thread_local! {
    static TASKBAR_CREATED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static QUITTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_WAKE => {
            drain();
            LRESULT(0)
        }
        WM_MOUSE_RESIZE => {
            push(Msg::Command(Command::ResizeEdgeTo(wp.0 as isize as i32)));
            LRESULT(0)
        }
        WM_TIMER => {
            match wp.0 {
                TIMER_TICK => {
                    let _ = KillTimer(Some(hwnd), TIMER_TICK);
                    push(Msg::Event(Event::Tick));
                }
                TIMER_DISPLAY => {
                    let _ = KillTimer(Some(hwnd), TIMER_DISPLAY);
                    push(Msg::Event(Event::DisplayChanged));
                }
                TIMER_PINS => {
                    SetTimer(Some(hwnd), TIMER_PINS, PINS_REFRESH_MS, None);
                    refresh_pins();
                }
                // Periodic; the request itself runs on a worker thread.
                TIMER_USAGE => request_usage(),
                _ => {}
            }
            LRESULT(0)
        }
        // These are sent, so they can arrive while rtwm is busy. Only arm a
        // timer here; the real work happens from the message loop.
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            SetTimer(Some(hwnd), TIMER_DISPLAY, DISPLAY_DEBOUNCE_MS, None);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_COPYDATA => {
            // `rtwm send <command>` from another process. This is a sent
            // message, so only queue the command here.
            let Some(cds) = (lp.0 as *const COPYDATASTRUCT).as_ref() else {
                return LRESULT(0);
            };
            if cds.dwData == COPYDATA_COMMAND && !cds.lpData.is_null() && cds.cbData < 1024 {
                let bytes =
                    std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
                if let Ok(text) = std::str::from_utf8(bytes) {
                    if let Ok(cmd) = parse_command(text) {
                        push(Msg::Command(cmd));
                        return LRESULT(1);
                    }
                }
            }
            LRESULT(0)
        }
        tray::WM_TRAY => {
            // Left or right click on the notification-area icon.
            let event = (lp.0 & 0xFFFF) as u32;
            if event == WM_RBUTTONUP || event == WM_LBUTTONUP {
                match tray::menu(hwnd) {
                    Some(tray::Choice::Reload) => push(Msg::Command(Command::Reload)),
                    Some(tray::Choice::Retile) => push(Msg::Command(Command::Retile)),
                    Some(tray::Choice::Exit) => push(Msg::Command(Command::Exit)),
                    Some(tray::Choice::Settings) => {
                        if let Some(path) = with_app(|app| app.config_path.clone()) {
                            if let Err(e) = settings::open(&path, settings_saved) {
                                // Most likely a mistake in the file: show it
                                // and open the file to be put right.
                                message_box(&format!(
                                    "The settings cannot be shown:\n\n{e}\n\nThe configuration file will open instead."
                                ));
                                tray::open_file(&path);
                            }
                            // rtwm hears nothing about its own windows taking
                            // focus; this takes the outline off the last one.
                            wake();
                        }
                    }
                    Some(tray::Choice::EditConfig) => {
                        if let Some(path) = with_app(|app| app.config_path.clone()) {
                            tray::open_file(&path);
                        }
                    }
                    Some(tray::Choice::OpenLog) => tray::open_file(&crate::logging::path()),
                    Some(tray::Choice::OpenRepository) => tray::open_repository(),
                    None => {}
                }
            }
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wp.0 != 0 {
                shutdown();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            shutdown();
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => {
            if msg != 0 && msg == TASKBAR_CREATED.with(|t| t.get()) {
                // Explorer restarted: the taskbar was rebuilt.
                tray::add(hwnd);
                SetTimer(Some(hwnd), TIMER_PINS, 3000, None);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| {
        let mut a = a.try_borrow_mut().ok()?;
        a.as_mut().map(f)
    })
}

/// Process everything the hooks queued.
fn drain() {
    take_usage_result();
    while let Some(msg) = QUEUE.with(|q| q.borrow_mut().pop_front()) {
        let outcome = with_app(|app| match msg {
            Msg::Event(ev) => {
                let layout = |app: &App| {
                    app.wm
                        .monitors
                        .iter()
                        .map(|m| m.info.clone())
                        .collect::<Vec<_>>()
                };
                let before = (ev == Event::DisplayChanged).then(|| layout(app));
                app.wm.handle_event(&mut app.sys, ev);
                if let Some(before) = before {
                    let after = layout(app);
                    if before != after {
                        let list: Vec<String> = after
                            .iter()
                            .map(|m| {
                                let primary = if m.primary { " primary" } else { "" };
                                format!(
                                    "{} {}x{} at ({},{}){primary}",
                                    m.device, m.rect.w, m.rect.h, m.rect.x, m.rect.y
                                )
                            })
                            .collect();
                        log!("display changed: {}", list.join(", "));
                        // A bar for every monitor there is now.
                        app.make_bars();
                    }
                }
                if let Event::Destroyed(win) = ev {
                    platform::forget(win);
                }
                Outcome::Continue
            }
            Msg::Command(cmd) => app.wm.handle_command(&mut app.sys, cmd),
        });
        match outcome {
            Some(Outcome::Exit) => {
                shutdown();
                return;
            }
            Some(Outcome::Reload) => reload(),
            _ => {}
        }
    }
    after_dispatch();
}

/// Arm the timer for whatever the window manager is waiting on and keep the
/// bar current.
fn after_dispatch() {
    with_app(|app| {
        if let Some(due) = app.wm.next_deadline() {
            let wait = due.saturating_sub(platform::now_ms()).clamp(1, 60_000) as u32;
            unsafe {
                SetTimer(Some(main_hwnd()), TIMER_TICK, wait, None);
            }
        }
        app.refresh_bar();
        app.refresh_highlight();
    });
}

impl App {
    fn refresh_bar(&mut self) {
        let fg = platform::foreground();
        let shell = fg == 0
            || matches!(
                platform::class_name(fg).as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd"
            );
        let fg_frame = if shell {
            None
        } else {
            platform::frame_rect(fg)
        };
        for (device, bar) in &mut self.bars {
            let Some(mon) = self
                .wm
                .monitors
                .iter()
                .position(|m| m.info.device == *device)
            else {
                bar.hide();
                continue;
            };
            let info = &self.wm.monitors[mon].info;
            bar.set_monitor(info);
            // Step aside for a fullscreen window on the bar's monitor.
            let r = info.rect;
            let fullscreen = fg_frame.is_some_and(|f| {
                f.x <= r.x && f.y <= r.y && f.right() >= r.right() && f.bottom() >= r.bottom()
            });
            if fullscreen {
                bar.hide();
            } else {
                // Each bar shows the layers of its own monitor.
                let layer_states = self.wm.layer_states(mon);
                bar.update(layer_states, self.meter);
                if self.wm.changed {
                    bar.raise();
                }
            }
        }
        self.wm.changed = false;
    }

    /// Outline the focused window, if it is one rtwm manages and it is
    /// actually in front and not maximized or fullscreen.
    fn refresh_highlight(&mut self) {
        let Some(hl) = self.highlight.as_mut() else {
            return;
        };
        let wm = &self.wm;
        let target = wm.focused.and_then(|win| {
            let w = wm.windows.get(&win)?;
            if w.minimized
                || w.cloaked
                || platform::foreground() != win
                || platform::is_minimized(win)
                || platform::is_maximized(win)
            {
                return None;
            }
            let frame = platform::frame_rect_raw(win)?;
            let mon = &wm.monitors[wm.monitor_at(frame.center())].info;
            if frame.w >= mon.rect.w && frame.h >= mon.rect.h {
                return None;
            }
            Some((win, frame, mon.dpi))
        });
        hl.update(target);
    }

    fn make_highlight(&mut self) {
        self.highlight = None;
        let cfg = &self.wm.cfg;
        if cfg.highlight.enabled {
            // Square windows get a square outline, whatever its own setting.
            let square = cfg.highlight.square || cfg.general.square_corners;
            self.highlight = Highlight::create(&cfg.highlight, square);
            if self.highlight.is_none() {
                log!("could not create the focus highlight window");
            }
        }
    }

    /// Put a bar on every monitor.
    fn make_bars(&mut self) {
        self.bars.clear();
        if self.no_bar || !self.wm.cfg.bar.enabled {
            return;
        }
        for m in &self.wm.monitors {
            match Bar::create(
                &self.wm.cfg.bar,
                &self.wm.cfg.usage,
                &m.info,
                bar_clicked,
                bar_tick,
            ) {
                Some(bar) => self.bars.push((m.info.device.clone(), bar)),
                None => log!("could not create the bar window for {}", m.info.device),
            }
        }
    }
}

fn bar_clicked(bar: isize, layer: usize) {
    // The click acts on the monitor whose bar it was.
    let mon = with_app(|app| {
        let device = &app.bars.iter().find(|(_, b)| b.id() == bar)?.0;
        app.wm
            .monitors
            .iter()
            .position(|m| m.info.device == *device)
    })
    .flatten();
    let Some(mon) = mon else { return };
    // The last chip is the stash, which is toggled rather than switched to.
    if layer == crate::keys::SCRATCH {
        push(Msg::Command(Command::ToggleScratchAt(mon)));
    } else {
        push(Msg::Command(Command::FocusLayerAt(mon, layer)));
    }
}

/// The settings window wrote the configuration file: take it into use.
fn settings_saved() {
    push(Msg::Command(Command::Reload));
}

fn bar_tick() {
    // Only the clock needs refreshing; do it from the message loop.
    wake();
}

/// Ask for the usage figures on a worker thread. The answer is picked up by
/// `take_usage_result` once the thread wakes the message loop.
fn request_usage() {
    if USAGE_BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new().name("usage".into()).spawn(|| {
        let result = usage::fetch_now();
        *USAGE_RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
        USAGE_BUSY.store(false, Ordering::Release);
        wake();
    });
    if spawned.is_err() {
        USAGE_BUSY.store(false, Ordering::Release);
    }
}

/// Take the worker's answer, if there is one, into the bar's meter.
fn take_usage_result() {
    let Some(result) = USAGE_RESULT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    else {
        return;
    };
    with_app(|app| {
        // Switched off while the request was under way.
        if app.meter.is_none() {
            return;
        }
        let poll = app.wm.cfg.usage.poll_interval_ms;
        let (meter, wait) = match &result {
            Ok(data) => (Meter::of(data), poll),
            Err(e) => {
                // A passing problem keeps the last figures on screen.
                let passing = matches!(e, UsageError::Network(_) | UsageError::RateLimited(_));
                let meter = match app.meter {
                    Some(m @ Meter::Values { .. }) if passing => m,
                    _ => Meter::Failed,
                };
                let wait = match e {
                    UsageError::RateLimited(secs) => poll.max((*secs).min(3600) as u32 * 1000),
                    _ => poll,
                };
                (meter, wait)
            }
        };
        let error = result.err();
        if error != app.usage_error {
            match &error {
                Some(e) => log!("usage meter: {e}"),
                None => log!("usage meter: working again"),
            }
            app.usage_error = error;
        }
        app.meter = Some(meter);
        unsafe {
            SetTimer(Some(main_hwnd()), TIMER_USAGE, wait, None);
        }
    });
}

/// Start or stop the usage meter as the configuration says.
fn apply_usage_config() {
    let enabled = with_app(|app| {
        let cfg = &app.wm.cfg.usage;
        // With both figures hidden there is nothing to ask for, and the
        // token is left alone.
        let enabled = cfg.active();
        if enabled {
            app.meter.get_or_insert(Meter::Waiting);
            unsafe {
                SetTimer(Some(main_hwnd()), TIMER_USAGE, cfg.poll_interval_ms, None);
            }
        } else {
            app.meter = None;
            app.usage_error = None;
            unsafe {
                let _ = KillTimer(Some(main_hwnd()), TIMER_USAGE);
            }
        }
        enabled
    });
    if enabled == Some(true) {
        request_usage();
    }
}

fn apply_config_side_effects(cfg: &Config) {
    platform::set_hide_method(match cfg.general.hide_method.as_str() {
        "hide" => HideMethod::Hide,
        "offscreen" => HideMethod::Offscreen,
        _ => HideMethod::Behind,
    });
    let map = cfg.keymap().unwrap_or_default();
    KEYS.with(|k| {
        let mut k = k.borrow_mut();
        k.map = map;
        k.pinned_enabled = cfg.pinned.enabled;
        k.alt_picks_screen = cfg.general.alt_picks_screen;
    });
    set_mouse_hook(cfg.mouse.resize_click);
}

/// Read which app sits at which taskbar position.
fn refresh_pins() {
    let enabled = with_app(|app| app.wm.cfg.pinned.enabled).unwrap_or(false);
    if !enabled {
        return;
    }
    // Reading the taskbar talks to Explorer; do it without holding the state.
    match taskbar::pins() {
        Ok(list) => {
            let pins: Vec<Pin> = list.into_iter().map(|(_, p)| p).collect();
            with_app(|app| {
                let before = app.wm.router.pin_count();
                app.wm.router.set_pins(&pins);
                if app.wm.router.pin_count() != before {
                    log!(
                        "taskbar: {} pinned apps mapped to layers",
                        app.wm.router.pin_count()
                    );
                }
            });
        }
        Err(e) => log!("taskbar could not be read ({e}); Win+number routing still works"),
    }
}

fn message_box(text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(wide.as_ptr()),
            w!("rtwm"),
            MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
        );
    }
}

fn reload() {
    let Some(path) = with_app(|app| app.config_path.clone()) else {
        return;
    };
    match Config::load(&path) {
        Ok(cfg) => {
            apply_config_side_effects(&cfg);
            with_app(|app| {
                app.wm.set_config(&mut app.sys, cfg);
                app.make_bars();
                app.make_highlight();
            });
            apply_usage_config();
            refresh_pins();
            log!("configuration reloaded from {}", path.display());
        }
        Err(e) => {
            log!("configuration error, keeping the previous settings: {e}");
            message_box(&format!(
                "The configuration has an error and was not applied:\n\n{e}"
            ));
        }
    }
}

/// Put every window back and stop.
fn shutdown() {
    if QUITTING.with(|q| q.replace(true)) {
        return;
    }
    set_mouse_hook(false);
    settings::close();
    let restored = with_app(|app| {
        app.bars.clear();
        app.highlight = None;
        app.wm.restore_all(&mut app.sys);
    });
    if restored.is_none() {
        // State is busy (re-entrant call): fall back to the global records.
        platform::emergency_restore();
    }
    tray::remove(main_hwnd());
    log!("exiting, windows restored");
    unsafe {
        let _ = DestroyWindow(main_hwnd());
    }
}

/// Run the window manager until exit. Returns an error if it cannot start.
pub fn run(opts: Options) -> Result<(), String> {
    unsafe {
        // One instance only: two would fight over every window.
        let _mutex =
            CreateMutexW(None, false, w!("Local\\rtwm-instance")).map_err(|e| e.to_string())?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Err("rtwm is already running".into());
        }
        // The same under the old name. Holding it also keeps a winmgr.exe
        // that is started later (from its sign-in entry, say) from running.
        let _legacy_mutex = CreateMutexW(None, false, w!("Local\\winmgr-instance"))
            .map_err(|e| e.to_string())?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Err(
                "winmgr, as rtwm was called before, is still running. Exit it, then start rtwm."
                    .into(),
            );
        }
        match autostart::migrate_legacy() {
            Ok(Some(command)) => {
                log!("removed winmgr's sign-in entry; rtwm starts at sign-in ({command})")
            }
            Ok(None) => {}
            Err(e) => log!("could not replace the winmgr sign-in entry: {e}"),
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        ACCEPT_INJECTED.store(
            std::env::var_os("RTWM_ACCEPT_INJECTED").is_some(),
            Ordering::Relaxed,
        );

        // Configuration.
        // First start after the rename from winmgr: keep the user's settings.
        if opts.config_path == config::default_path() {
            match config::migrate_legacy(&config::legacy_path(), &opts.config_path) {
                Ok(true) => log!(
                    "copied the winmgr configuration to {}",
                    opts.config_path.display()
                ),
                Ok(false) => {}
                Err(e) => log!("could not copy the winmgr configuration: {e}"),
            }
        }
        match config::ensure_exists(&opts.config_path) {
            Ok(true) => log!(
                "wrote default configuration to {}",
                opts.config_path.display()
            ),
            Ok(false) => {}
            Err(e) => log!("could not write the default configuration: {e}"),
        }
        let cfg = match Config::load(&opts.config_path) {
            Ok(c) => c,
            Err(e) => {
                log!("configuration error, using defaults: {e}");
                message_box(&format!(
                    "The configuration has an error; rtwm is using defaults:\n\n{e}"
                ));
                Config::default()
            }
        };
        apply_config_side_effects(&cfg);

        // Hidden main window: receives wake-ups, timers and display changes.
        let hinst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class = w!("rtwm_msg");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class,
            w!("rtwm"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| format!("could not create the main window: {e}"))?;
        MAIN_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
        TASKBAR_CREATED.with(|t| t.set(RegisterWindowMessageW(w!("TaskbarCreated"))));

        // Whatever happens, never leave windows hidden or moved.
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            platform::emergency_restore();
            log!("panic: {info}");
            default_hook(info);
        }));
        let _ = SetConsoleCtrlHandler(Some(console_ctrl), true);

        // Take over the existing windows.
        let mut sys = WinSys;
        let mut wm = Wm::new(cfg, &mut sys);
        wm.only_exe = opts.only_exe.as_ref().map(|s| s.to_ascii_lowercase());
        // Learn the taskbar order first so open pinned apps land on their layers.
        if wm.cfg.pinned.enabled {
            match taskbar::pins() {
                Ok(list) => {
                    let pins: Vec<Pin> = list.into_iter().map(|(_, p)| p).collect();
                    wm.router.set_pins(&pins);
                    log!(
                        "taskbar: {} pinned apps mapped to layers",
                        wm.router.pin_count()
                    );
                }
                Err(e) => log!("taskbar could not be read ({e}); Win+number routing still works"),
            }
        }
        wm.adopt_all(&mut sys);
        log!(
            "started: {} monitors, {} windows managed ({} tiled)",
            wm.monitors.len(),
            wm.windows.len(),
            wm.windows.values().filter(|w| !w.floating).count()
        );
        let mut app = App {
            wm,
            sys,
            bars: Vec::new(),
            highlight: None,
            config_path: opts.config_path,
            no_bar: opts.no_bar,
            meter: None,
            usage_error: None,
        };
        app.make_bars();
        app.make_highlight();

        APP.with(|a| *a.borrow_mut() = Some(app));
        apply_usage_config();
        SetTimer(Some(hwnd), TIMER_PINS, PINS_REFRESH_MS, None);
        tray::add(hwnd);

        // Hooks. Each range is separate so unrelated events never wake us.
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ];
        let event_hooks: Vec<HWINEVENTHOOK> = ranges
            .iter()
            .map(|(lo, hi)| SetWinEventHook(*lo, *hi, None, Some(win_event), 0, 0, flags))
            .collect();
        let kb_hook: Option<HHOOK> =
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), Some(hinst.into()), 0).ok();
        if kb_hook.is_none() {
            log!("could not install the keyboard hook; hotkeys are disabled");
        }
        after_dispatch();

        // Message loop.
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            // The settings window, when open, handles Tab, Enter and Esc.
            if settings::is_dialog_message(&msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        set_mouse_hook(false);
        for h in event_hooks {
            let _ = UnhookWinEvent(h);
        }
        if let Some(h) = kb_hook {
            let _ = UnhookWindowsHookEx(h);
        }
        // In case the loop ended without a clean shutdown.
        platform::emergency_restore();
        APP.with(|a| *a.borrow_mut() = None);
    }
    Ok(())
}

/// Send a command (same syntax as the key bindings) to the running rtwm.
pub fn send_command(text: &str) -> Result<(), String> {
    parse_command(text)?;
    unsafe {
        let hwnd = FindWindowW(w!("rtwm_msg"), PCWSTR::null())
            .map_err(|_| "rtwm is not running".to_string())?;
        let cds = COPYDATASTRUCT {
            dwData: COPYDATA_COMMAND,
            cbData: text.len() as u32,
            lpData: text.as_ptr() as *mut std::ffi::c_void,
        };
        let mut result = 0usize;
        let sent = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&cds as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG,
            2000,
            Some(&mut result),
        );
        if sent.0 == 0 {
            return Err("rtwm did not respond".into());
        }
        if result == 0 {
            return Err("rtwm rejected the command".into());
        }
    }
    Ok(())
}

/// Open a plain test window (used to try rtwm out without touching real
/// apps). `dialog` adds an owned, fixed-size prompt on top of it.
pub fn test_window(title: &str, x: i32, y: i32, dialog: bool, activate: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        ShowWindow, CW_USEDEFAULT, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, WS_CAPTION,
        WS_OVERLAPPEDWINDOW, WS_POPUP, WS_SYSMENU, WS_VISIBLE,
    };
    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_DESTROY {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else {
            return;
        };
        let class = w!("rtwm_test");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: hinst.into(),
            lpszClassName: class,
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(6isize as *mut _), // COLOR_WINDOW + 1
            ..Default::default()
        };
        RegisterClassW(&wc);
        let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let _ = CW_USEDEFAULT;
        let Ok(main) = CreateWindowExW(
            Default::default(),
            class,
            PCWSTR(wide.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            900,
            600,
            None,
            None,
            Some(hinst.into()),
            None,
        ) else {
            return;
        };
        // Real apps take focus when they open; `activate` imitates that.
        let _ = ShowWindow(
            main,
            if activate {
                SW_SHOWNORMAL
            } else {
                SW_SHOWNOACTIVATE
            },
        );
        if dialog {
            let dtitle: Vec<u16> = format!("{title} prompt")
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let _ = CreateWindowExW(
                Default::default(),
                class,
                PCWSTR(dtitle.as_ptr()),
                WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
                x + 200,
                y + 150,
                420,
                180,
                Some(main),
                None,
                Some(hinst.into()),
                None,
            );
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::MOD_SHIFT;

    fn map() -> HashMap<Hotkey, Command> {
        let mut m = HashMap::new();
        m.insert(
            Hotkey {
                mods: MOD_ALT,
                vk: 0x32,
            },
            Command::FocusWorkspace(1),
        );
        m.insert(
            Hotkey {
                mods: MOD_ALT | MOD_SHIFT,
                vk: 0x32,
            },
            Command::MoveToWorkspace(1),
        );
        m.insert(
            Hotkey {
                mods: MOD_ALT,
                vk: 0x4C,
            },
            Command::Close,
        );
        m.insert(
            Hotkey {
                mods: MOD_ALT | MOD_CTRL,
                vk: 0x4C,
            },
            Command::Retile,
        );
        m.insert(
            Hotkey {
                mods: MOD_ALT | MOD_CTRL,
                vk: 0x33,
            },
            Command::FocusWorkspace(7),
        );
        m
    }

    #[test]
    fn layer_keys_name_the_screen() {
        let m = map();
        let (ctrl, shift) = (MOD_ALT | MOD_CTRL, MOD_ALT | MOD_SHIFT);
        assert_eq!(
            resolve_chord(&m, true, MOD_ALT, 0x32),
            Some(Command::FocusLayerOn(Screen::Primary, 1))
        );
        assert_eq!(
            resolve_chord(&m, true, shift, 0x32),
            Some(Command::MoveToLayerOn(Screen::Primary, 1))
        );
        assert_eq!(
            resolve_chord(&m, true, ctrl, 0x32),
            Some(Command::FocusLayerOn(Screen::Secondary, 1))
        );
        assert_eq!(
            resolve_chord(&m, true, ctrl | MOD_SHIFT, 0x32),
            Some(Command::MoveToLayerOn(Screen::Secondary, 1))
        );
    }

    #[test]
    fn other_chords_are_taken_as_written() {
        let m = map();
        // Ctrl only stands for the second screen on layer keys.
        assert_eq!(resolve_chord(&m, true, MOD_ALT, 0x4C), Some(Command::Close));
        assert_eq!(
            resolve_chord(&m, true, MOD_ALT | MOD_CTRL, 0x4C),
            Some(Command::Retile)
        );
        assert_eq!(resolve_chord(&m, true, MOD_ALT | MOD_CTRL, 0x57), None);
        // A layer key bound with Ctrl in the config keeps its meaning.
        assert_eq!(
            resolve_chord(&m, true, MOD_ALT | MOD_CTRL, 0x33),
            Some(Command::FocusWorkspace(7))
        );
    }

    #[test]
    fn without_alt_picks_screen_nothing_is_translated() {
        let m = map();
        assert_eq!(
            resolve_chord(&m, false, MOD_ALT, 0x32),
            Some(Command::FocusWorkspace(1))
        );
        assert_eq!(resolve_chord(&m, false, MOD_ALT | MOD_CTRL, 0x32), None);
    }
}

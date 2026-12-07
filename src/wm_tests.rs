//! Behaviour tests for the window manager against a fake desktop.

use std::collections::HashMap;

use crate::classify::WindowInfo;
use crate::config::Config;
use crate::geometry::{Direction, Rect, Side};
use crate::keys::{Command, Screen};
use crate::tree::WinId;
use crate::wm::{Event, LayerState, MonitorInfo, Outcome, Sys, Wm};

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_POPUP_CAPTION: u32 = 0x8000_0000 | 0x00C0_0000;

#[derive(Debug, Clone)]
struct FakeWin {
    info: WindowInfo,
    frame: Rect,
    cloaked: bool,
    minimized: bool,
    maximized: bool,
    remembered: Option<Rect>,
    restored: bool,
    min_w: i32,
    set_rect_calls: u32,
    /// The system refuses to move this window (elevated process).
    immovable: bool,
    topmost: bool,
    /// Asked to be drawn with square corners.
    square: bool,
}

#[derive(Default)]
struct Fake {
    now: u64,
    wins: HashMap<WinId, FakeWin>,
    order: Vec<WinId>,
    fg: WinId,
    mons: Vec<MonitorInfo>,
    desktop_focused: u32,
    closed: Vec<WinId>,
    launched: Vec<String>,
    /// Where the pointer is, when a test cares.
    cursor: Option<(i32, i32)>,
    /// How often rtwm asked for the hidden windows to be put out of sight again.
    reseated: u32,
    /// Windows brought back into view, in the order rtwm asked for them.
    shown: Vec<WinId>,
}

impl Fake {
    /// The real machine: primary 2048x1152 at the origin, a 1920x1080 monitor
    /// to its left, each with a 48 px taskbar.
    fn two_monitors() -> Self {
        Self {
            mons: vec![
                MonitorInfo {
                    device: r"\\.\DISPLAY3".into(),
                    rect: Rect::new(0, 0, 2048, 1152),
                    work: Rect::new(0, 0, 2048, 1104),
                    primary: true,
                    dpi: 96,
                },
                MonitorInfo {
                    device: r"\\.\DISPLAY2".into(),
                    rect: Rect::new(-1920, 0, 1920, 1080),
                    work: Rect::new(-1920, 0, 1920, 1032),
                    primary: false,
                    dpi: 96,
                },
            ],
            ..Default::default()
        }
    }

    fn add(&mut self, id: WinId, info: WindowInfo) {
        let frame = info.rect;
        self.wins.insert(
            id,
            FakeWin {
                info,
                frame,
                cloaked: false,
                minimized: false,
                maximized: false,
                remembered: None,
                restored: false,
                min_w: 0,
                set_rect_calls: 0,
                immovable: false,
                topmost: false,
                square: false,
            },
        );
        self.order.insert(0, id);
    }

    fn frame(&self, id: WinId) -> Rect {
        self.wins[&id].frame
    }

    fn cloaked(&self, id: WinId) -> bool {
        self.wins[&id].cloaked
    }
}

impl Sys for Fake {
    fn now_ms(&self) -> u64 {
        self.now
    }
    fn info(&self, win: WinId) -> Option<WindowInfo> {
        self.wins.get(&win).map(|w| {
            let mut i = w.info.clone();
            i.rect = w.frame;
            i
        })
    }
    fn frame_rect(&self, win: WinId) -> Option<Rect> {
        self.wins.get(&win).map(|w| w.frame)
    }
    fn is_minimized(&self, win: WinId) -> bool {
        self.wins.get(&win).is_some_and(|w| w.minimized)
    }
    fn is_maximized(&self, win: WinId) -> bool {
        self.wins.get(&win).is_some_and(|w| w.maximized)
    }
    fn foreground(&self) -> WinId {
        self.fg
    }
    fn cursor_pos(&self) -> Option<(i32, i32)> {
        self.cursor
    }
    fn monitors(&self) -> Vec<MonitorInfo> {
        self.mons.clone()
    }
    fn top_level_windows(&self) -> Vec<WinId> {
        self.order.clone()
    }
    fn remember(&mut self, win: WinId) {
        if let Some(w) = self.wins.get_mut(&win) {
            w.remembered = Some(w.frame);
        }
    }
    fn set_rect(&mut self, win: WinId, rect: Rect) -> bool {
        if let Some(w) = self.wins.get_mut(&win) {
            if w.immovable {
                return false;
            }
            w.frame = Rect {
                w: rect.w.max(w.min_w),
                ..rect
            };
            w.maximized = false;
            w.set_rect_calls += 1;
        }
        true
    }
    fn cloak(&mut self, win: WinId, on: bool) {
        if let Some(w) = self.wins.get_mut(&win) {
            w.cloaked = on;
            if !on {
                self.shown.push(win);
            }
        }
    }
    fn reseat_hidden(&mut self) {
        self.reseated += 1;
    }
    fn focus(&mut self, win: WinId) {
        self.fg = win;
    }
    fn set_topmost(&mut self, win: WinId, on: bool) {
        if let Some(w) = self.wins.get_mut(&win) {
            w.topmost = on;
        }
    }
    fn focus_desktop(&mut self) {
        self.fg = 0;
        self.desktop_focused += 1;
    }
    fn close(&mut self, win: WinId) {
        self.closed.push(win);
    }
    fn launch(&mut self, command: &str) {
        self.launched.push(command.to_string());
    }
    fn restore(&mut self, win: WinId) {
        if let Some(w) = self.wins.get_mut(&win) {
            if let Some(r) = w.remembered {
                w.frame = r;
            }
            w.restored = true;
        }
    }
    fn set_square_corners(&mut self, win: WinId, on: bool) {
        if let Some(w) = self.wins.get_mut(&win) {
            w.square = on;
        }
    }
}

fn main_window(exe: &str, at: Rect) -> WindowInfo {
    WindowInfo {
        class: "MainClass".into(),
        exe: exe.into(),
        app_id: String::new(),
        title: "A window".into(),
        style: WS_OVERLAPPEDWINDOW,
        ex_style: 0,
        has_owner: false,
        owner: 0,
        visible: true,
        cloaked: false,
        rect: at,
    }
}

fn dialog(owner: WinId, at: Rect) -> WindowInfo {
    WindowInfo {
        class: "#32770".into(),
        exe: r"C:\Windows\notepad.exe".into(),
        app_id: String::new(),
        title: "Notepad".into(),
        style: WS_POPUP_CAPTION,
        ex_style: 0,
        has_owner: true,
        owner,
        visible: true,
        cloaked: false,
        rect: at,
    }
}

const ON_PRIMARY: Rect = Rect::new(300, 200, 900, 700);
const ON_LEFT: Rect = Rect::new(-1500, 200, 900, 700);
const NOTEPAD: &str = r"C:\Windows\notepad.exe";
const EDGE: &str = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";

fn setup() -> (Wm, Fake) {
    let mut sys = Fake::two_monitors();
    let wm = Wm::new(Config::default(), &mut sys);
    (wm, sys)
}

/// Open a window the way the OS would: it appears, takes focus, and after the
/// settle delay rtwm picks it up.
fn open(wm: &mut Wm, sys: &mut Fake, id: WinId, info: WindowInfo) {
    sys.add(id, info);
    sys.fg = id;
    wm.handle_event(sys, Event::Shown(id));
    wm.handle_event(sys, Event::Foreground(id));
    sys.now += 400;
    wm.handle_event(sys, Event::Tick);
    wm.handle_event(sys, Event::Foreground(id));
}

fn activate(wm: &mut Wm, sys: &mut Fake, id: WinId) {
    sys.fg = id;
    wm.handle_event(sys, Event::Foreground(id));
}

fn close(wm: &mut Wm, sys: &mut Fake, id: WinId, next_fg: WinId) {
    sys.wins.remove(&id);
    sys.order.retain(|w| *w != id);
    sys.fg = next_fg;
    wm.handle_event(sys, Event::Destroyed(id));
    if next_fg != 0 {
        wm.handle_event(sys, Event::Foreground(next_fg));
    }
}

// Primary tiling area with defaults: work 2048x1104, outer gap 8. The bar is
// drawn over the windows, so no space is kept free for it.
const AREA: Rect = Rect::new(8, 8, 2032, 1088);

#[test]
fn first_window_fills_the_tiling_area() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    assert_eq!(wm.tiling_area(0), AREA);
    assert_eq!(sys.frame(1), AREA);
}

#[test]
fn new_window_splits_the_focused_window_in_half() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(NOTEPAD, ON_PRIMARY));
    let (a, b) = (sys.frame(1), sys.frame(2));
    assert_eq!(a.w, b.w);
    assert_eq!(a.w + 8 + b.w, AREA.w);
    assert_eq!((a.h, b.h), (AREA.h, AREA.h));
    assert!(a.x < b.x);

    // Third window halves only the focused one (window 2), stacked since the
    // tile is now taller than wide.
    open(&mut wm, &mut sys, 3, main_window(NOTEPAD, ON_PRIMARY));
    assert_eq!(sys.frame(1), a);
    let (b2, c) = (sys.frame(2), sys.frame(3));
    assert_eq!(b2.x, c.x);
    assert_eq!(b2.h + 8 + c.h, AREA.h);
    assert_eq!(b2.w, b.w);
}

#[test]
fn window_is_left_alone_during_the_settle_delay() {
    let (mut wm, mut sys) = setup();
    sys.add(1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_event(&mut sys, Event::Shown(1));
    assert_eq!(wm.next_deadline(), Some(400));
    sys.now = 399;
    wm.handle_event(&mut sys, Event::Tick);
    assert_eq!(
        sys.frame(1),
        ON_PRIMARY,
        "not touched before the delay ends"
    );
    assert!(wm.windows.is_empty());
    // The app places itself during the delay; that position is what gets remembered.
    sys.wins.get_mut(&1).unwrap().frame = Rect::new(50, 60, 1000, 800);
    sys.now = 400;
    wm.handle_event(&mut sys, Event::Tick);
    assert_eq!(sys.frame(1), AREA);
    assert_eq!(sys.wins[&1].remembered, Some(Rect::new(50, 60, 1000, 800)));
    assert_eq!(wm.next_deadline(), None);
}

#[test]
fn window_that_vanishes_during_settle_is_dropped() {
    let (mut wm, mut sys) = setup();
    sys.add(1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_event(&mut sys, Event::Shown(1));
    sys.wins.remove(&1);
    wm.handle_event(&mut sys, Event::Destroyed(1));
    sys.now = 1000;
    wm.handle_event(&mut sys, Event::Tick);
    assert!(wm.windows.is_empty());
}

#[test]
fn save_prompt_floats_and_never_gets_a_tile() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    let before = (sys.frame(1), sys.frame(2));

    let prompt_at = Rect::new(800, 450, 420, 180);
    open(&mut wm, &mut sys, 3, dialog(1, prompt_at));

    assert_eq!(
        sys.frame(3),
        prompt_at,
        "the prompt keeps its size and position"
    );
    assert_eq!(sys.wins[&3].set_rect_calls, 0, "rtwm never moves a float");
    assert_eq!(
        (sys.frame(1), sys.frame(2)),
        before,
        "the layout is unchanged"
    );
    assert!(wm.windows[&3].floating);
    assert!(!wm.monitors[0].layers[0].tree.contains(3));

    // Closing the prompt changes nothing either.
    close(&mut wm, &mut sys, 3, 1);
    assert_eq!((sys.frame(1), sys.frame(2)), before);
}

#[test]
fn installers_small_and_fixed_size_windows_float() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    let full = sys.frame(1);

    open(
        &mut wm,
        &mut sys,
        2,
        main_window(r"C:\Users\x\Downloads\AppSetup.exe", ON_PRIMARY),
    );
    let mut fixed = main_window(
        r"C:\Windows\System32\calc.exe",
        Rect::new(100, 100, 600, 500),
    );
    fixed.style &= !0x0004_0000; // no resize border
    open(&mut wm, &mut sys, 3, fixed);
    open(
        &mut wm,
        &mut sys,
        4,
        main_window(NOTEPAD, Rect::new(100, 100, 300, 200)),
    );

    for id in [2, 3, 4] {
        assert!(wm.windows[&id].floating, "window {id} should float");
        assert_eq!(sys.wins[&id].set_rect_calls, 0);
    }
    assert_eq!(
        sys.frame(1),
        full,
        "the tiled window still has the whole area"
    );
}

#[test]
fn switching_layers_hides_and_shows_windows() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::FocusWorkspace(1));
    assert!(sys.cloaked(1));
    assert_eq!(wm.monitors[0].active, 1);
    assert_eq!(sys.fg, 0, "an empty layer gives focus to the desktop");
    assert_eq!(wm.focused, None);

    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    assert_eq!(wm.windows[&2].layer, 1);
    assert_eq!(sys.frame(2), AREA, "alone on its layer");

    wm.handle_command(&mut sys, Command::FocusWorkspace(0));
    assert!(!sys.cloaked(1));
    assert!(sys.cloaked(2));
    assert_eq!(sys.fg, 1);
}

#[test]
fn a_layer_comes_back_tiles_first_then_floats() {
    // Each window shown can land on top of the one before it, so the order
    // decides what ends up in front.
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 7, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 5, main_window(EDGE, ON_PRIMARY));
    open(
        &mut wm,
        &mut sys,
        3,
        main_window(NOTEPAD, Rect::new(100, 100, 300, 200)),
    );
    assert!(wm.windows[&3].floating);
    assert_eq!(wm.monitors[0].layers[0].last_focused, Some(5));

    wm.handle_command(&mut sys, Command::FocusWorkspace(1));
    sys.shown.clear();
    wm.handle_command(&mut sys, Command::FocusWorkspace(0));
    assert_eq!(
        sys.shown,
        vec![7, 5, 3],
        "tiles, the last focused one last, then the float"
    );
}

#[test]
fn move_to_layer_moves_the_window_and_follows_it() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::MoveToWorkspace(2));

    assert_eq!(wm.windows[&2].layer, 2);
    assert_eq!(wm.monitors[0].active, 2, "focus follows the window");
    assert!(!sys.cloaked(2));
    assert!(sys.cloaked(1));
    assert_eq!(sys.frame(2), AREA);
    assert_eq!(sys.fg, 2);

    // Going back, window 1 has the whole layer to itself.
    wm.handle_command(&mut sys, Command::FocusWorkspace(0));
    assert_eq!(sys.frame(1), AREA);
    assert!(sys.cloaked(2));
}

#[test]
fn owned_dialogs_travel_with_their_window() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(
        &mut wm,
        &mut sys,
        2,
        dialog(1, Rect::new(800, 450, 420, 180)),
    );
    activate(&mut wm, &mut sys, 1);
    wm.handle_command(&mut sys, Command::MoveToWorkspace(4));
    assert_eq!(wm.windows[&2].layer, 4);
    assert!(!sys.cloaked(2));
    wm.handle_command(&mut sys, Command::FocusWorkspace(0));
    assert!(sys.cloaked(1) && sys.cloaked(2));
}

#[test]
fn layers_are_independent_per_monitor() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    // Focus the left monitor, then open a window there.
    wm.handle_command(&mut sys, Command::FocusMonitor(-1));
    assert_eq!(wm.focused_monitor, 1);
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_LEFT));
    assert_eq!(wm.windows[&2].monitor, 1);
    assert_eq!(
        sys.frame(2),
        Rect::new(-1912, 8, 1904, 1016),
        "it fills the left monitor"
    );

    wm.handle_command(&mut sys, Command::FocusWorkspace(3));
    assert_eq!(wm.monitors[1].active, 3);
    assert_eq!(wm.monitors[0].active, 0, "the primary is unaffected");
    assert!(sys.cloaked(2));
    assert!(!sys.cloaked(1));
}

#[test]
fn a_window_its_app_hides_on_a_hidden_layer_is_dropped() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::FocusWorkspace(2));
    assert!(sys.cloaked(1) && sys.cloaked(2));

    // rtwm's own hiding reports a hide too: the window is kept.
    wm.handle_event(&mut sys, Event::Hidden(1));
    assert!(wm.windows.contains_key(&1));

    // The app hides its window for real (a copy dialog that finished).
    sys.wins.get_mut(&2).unwrap().info.visible = false;
    wm.handle_event(&mut sys, Event::Hidden(2));
    assert!(!wm.windows.contains_key(&2));
    assert!(!sys.cloaked(2), "rtwm's own hiding is undone");

    // Back on its layer nothing invisible is focused or laid out.
    wm.handle_command(&mut sys, Command::FocusWorkspace(0));
    assert_eq!(wm.focused, Some(1));
    assert_eq!(sys.frame(1), Rect::new(8, 8, 2032, 1088));
}

#[test]
fn a_layer_key_can_name_its_screen_wherever_focus_is() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::FocusMonitor(-1));
    assert_eq!(wm.focused_monitor, 1);

    // alt+3: the primary, although focus is on the other monitor.
    wm.handle_command(&mut sys, Command::FocusLayerOn(Screen::Primary, 2));
    assert_eq!((wm.monitors[0].active, wm.monitors[1].active), (2, 0));
    assert_eq!(wm.focused_monitor, 0);
    assert!(sys.cloaked(1));

    // ctrl+alt+5: the secondary, although focus is now on the primary.
    wm.handle_command(&mut sys, Command::FocusLayerOn(Screen::Secondary, 4));
    assert_eq!((wm.monitors[0].active, wm.monitors[1].active), (2, 4));
    assert_eq!(wm.focused_monitor, 1);
}

#[test]
fn a_window_can_be_sent_to_a_layer_of_the_other_screen() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::MoveToLayerOn(Screen::Secondary, 3));

    assert_eq!((wm.windows[&2].monitor, wm.windows[&2].layer), (1, 3));
    assert_eq!(wm.monitors[1].active, 3, "the view follows the window");
    assert_eq!(wm.monitors[0].active, 0, "the primary stays on its layer");
    assert_eq!(
        sys.frame(2),
        Rect::new(-1912, 8, 1904, 1016),
        "alone on that layer"
    );
    assert_eq!(
        sys.frame(1),
        AREA,
        "the window left behind takes the freed space"
    );
    assert!(!sys.cloaked(1) && !sys.cloaked(2));
    assert_eq!((sys.fg, wm.focused_monitor), (2, 1));

    // And back without Ctrl, onto another layer of the primary.
    wm.handle_command(&mut sys, Command::MoveToLayerOn(Screen::Primary, 6));
    assert_eq!((wm.windows[&2].monitor, wm.windows[&2].layer), (0, 6));
    assert_eq!(wm.monitors[0].active, 6);
    assert_eq!(sys.frame(2), AREA);
    assert!(sys.cloaked(1));
}

#[test]
fn a_float_sent_to_the_other_screen_keeps_its_spot_there() {
    let (mut wm, mut sys) = setup();
    open(
        &mut wm,
        &mut sys,
        1,
        main_window(NOTEPAD, Rect::new(100, 150, 300, 200)),
    );
    assert!(wm.windows[&1].floating);
    wm.handle_command(&mut sys, Command::MoveToLayerOn(Screen::Secondary, 1));
    assert_eq!(wm.windows[&1].monitor, 1);
    assert_eq!(sys.frame(1), Rect::new(-1820, 150, 300, 200));
}

#[test]
fn with_one_monitor_both_screens_are_that_monitor() {
    let mut sys = Fake::two_monitors();
    sys.mons.truncate(1);
    let mut wm = Wm::new(Config::default(), &mut sys);
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::FocusLayerOn(Screen::Secondary, 2));
    assert_eq!(wm.monitors[0].active, 2);
    wm.handle_command(&mut sys, Command::FocusLayerOn(Screen::Primary, 0));
    wm.handle_command(&mut sys, Command::MoveToLayerOn(Screen::Secondary, 5));
    assert_eq!((wm.windows[&1].monitor, wm.windows[&1].layer), (0, 5));
}

#[test]
fn activating_a_hidden_window_brings_its_layer_up() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::FocusWorkspace(5));
    assert!(sys.cloaked(1));
    sys.now += 5000;
    // Taskbar click, Alt-Tab or Win+N on the hidden window.
    activate(&mut wm, &mut sys, 1);
    assert_eq!(wm.monitors[0].active, 0);
    assert!(!sys.cloaked(1));
    assert_eq!(wm.focused, Some(1));
}

#[test]
fn closing_a_window_does_not_yank_you_to_another_layer() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::FocusWorkspace(1));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    sys.now += 5000;
    // Closing window 2 makes Windows activate window 1, which is on a hidden layer.
    close(&mut wm, &mut sys, 2, 1);
    assert_eq!(wm.monitors[0].active, 1, "still on layer 2");
    assert!(sys.cloaked(1));
    assert_eq!(
        sys.fg, 0,
        "focus went to the desktop, not the hidden window"
    );
}

#[test]
fn closing_a_tiled_window_gives_its_space_to_the_sibling_and_focuses_it() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    close(&mut wm, &mut sys, 2, 0);
    assert_eq!(sys.frame(1), AREA);
    assert_eq!(sys.fg, 1);
    assert_eq!(wm.focused, Some(1));
}

#[test]
fn stale_foreground_events_are_ignored() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::FocusWorkspace(1));
    sys.now += 5000;
    // A queued event for window 1 arrives although it is no longer foreground.
    wm.handle_event(&mut sys, Event::Foreground(1));
    assert_eq!(wm.monitors[0].active, 1);
}

#[test]
fn win_number_sends_the_new_window_to_that_layer_on_the_primary() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    // The user is working on the left monitor.
    wm.handle_command(&mut sys, Command::FocusMonitor(-1));
    open(&mut wm, &mut sys, 2, main_window(NOTEPAD, ON_LEFT));
    assert_eq!(wm.focused_monitor, 1);

    // Win+3 launches the third pinned app; its window opens wherever it likes.
    wm.handle_event(&mut sys, Event::WinDigit(2));
    open(&mut wm, &mut sys, 3, main_window(EDGE, ON_LEFT));

    let w = &wm.windows[&3];
    assert_eq!(
        (w.monitor, w.layer),
        (0, 2),
        "layer 3 of the primary monitor"
    );
    assert_eq!(
        wm.monitors[0].active, 2,
        "the primary switched to that layer"
    );
    assert_eq!(sys.frame(3), AREA);
    assert!(sys.cloaked(1), "layer 1 of the primary is now hidden");
    assert!(!sys.cloaked(2), "the left monitor is untouched");
    assert_eq!(wm.monitors[1].active, 0);
}

#[test]
fn win_number_on_a_running_app_just_focuses_it() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::FocusWorkspace(4));
    sys.now += 5000;
    wm.handle_event(&mut sys, Event::WinDigit(7));
    activate(&mut wm, &mut sys, 1); // Windows activates the existing Edge window
    assert_eq!(wm.windows[&1].layer, 0, "the window is not moved");
    assert_eq!(wm.monitors[0].active, 0);
    // The hint is spent: an unrelated window opens on the current layer.
    open(&mut wm, &mut sys, 2, main_window(NOTEPAD, ON_PRIMARY));
    assert_eq!(wm.windows[&2].layer, 0);
}

#[test]
fn expired_hint_leaves_the_window_on_the_current_layer() {
    let (mut wm, mut sys) = setup();
    wm.handle_event(&mut sys, Event::WinDigit(6));
    sys.now += 6000;
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    assert_eq!(wm.windows[&1].layer, 0);
}

#[test]
fn pin_order_routes_first_window_but_not_the_second() {
    let (mut wm, mut sys) = setup();
    wm.router.set_pin_order(&[None, Some(EDGE.into())]);
    open(&mut wm, &mut sys, 1, main_window(EDGE, ON_PRIMARY)); // mouse click on the pin
    assert_eq!(wm.windows[&1].layer, 1);
    assert_eq!(wm.monitors[0].active, 1);
    wm.handle_command(&mut sys, Command::FocusWorkspace(5));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY)); // Ctrl+N style second window
    assert_eq!(
        wm.windows[&2].layer, 5,
        "second window stays where the user is"
    );
}

#[test]
fn app_that_moves_itself_is_put_back_once_then_left_alone() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    let own = Rect::new(100, 100, 800, 600);

    sys.wins.get_mut(&1).unwrap().frame = own;
    wm.handle_event(&mut sys, Event::LocationChanged(1));
    assert_eq!(sys.frame(1), own, "not fixed instantly");
    sys.now += 100;
    wm.handle_event(&mut sys, Event::Tick);
    assert_eq!(sys.frame(1), AREA, "put back once");

    sys.now += 200;
    sys.wins.get_mut(&1).unwrap().frame = own;
    wm.handle_event(&mut sys, Event::LocationChanged(1));
    assert!(wm.windows[&1].floating, "it insisted, so it floats");
    sys.now += 500;
    wm.handle_event(&mut sys, Event::Tick);
    assert_eq!(sys.frame(1), own, "and keeps its own position");
}

#[test]
fn our_own_moves_are_not_mistaken_for_self_moves() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    for _ in 0..5 {
        wm.handle_event(&mut sys, Event::LocationChanged(1));
    }
    assert!(!wm.windows[&1].floating);
    assert_eq!(wm.next_deadline(), None);
}

#[test]
fn minimum_size_is_accepted_not_fought() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    sys.add(2, main_window(EDGE, ON_PRIMARY));
    sys.wins.get_mut(&2).unwrap().min_w = 1400; // refuses to be as narrow as half the screen
    sys.fg = 2;
    wm.handle_event(&mut sys, Event::Shown(2));
    sys.now += 400;
    wm.handle_event(&mut sys, Event::Tick);
    assert_eq!(sys.frame(2).w, 1400);
    let calls = sys.wins[&2].set_rect_calls;
    wm.handle_event(&mut sys, Event::LocationChanged(2));
    sys.now += 1000;
    wm.handle_event(&mut sys, Event::Tick);
    assert_eq!(sys.wins[&2].set_rect_calls, calls, "no repeated attempts");
    assert!(!wm.windows[&2].floating);
}

#[test]
fn maximize_is_left_alone_and_restoring_returns_to_the_tile() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    let tile = sys.frame(2);
    {
        let w = sys.wins.get_mut(&2).unwrap();
        w.maximized = true;
        w.frame = Rect::new(0, 0, 2048, 1104);
    }
    wm.handle_event(&mut sys, Event::LocationChanged(2));
    sys.now += 1000;
    wm.handle_event(&mut sys, Event::Tick);
    assert_eq!(sys.frame(2), Rect::new(0, 0, 2048, 1104));
    {
        let w = sys.wins.get_mut(&2).unwrap();
        w.maximized = false;
        w.frame = Rect::new(300, 300, 700, 500);
    }
    wm.handle_event(&mut sys, Event::LocationChanged(2));
    assert_eq!(sys.frame(2), tile);
    assert!(!wm.windows[&2].floating);
}

#[test]
fn fullscreen_is_left_alone() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(EDGE, ON_PRIMARY));
    sys.wins.get_mut(&1).unwrap().frame = Rect::new(0, 0, 2048, 1152);
    wm.handle_event(&mut sys, Event::LocationChanged(1));
    sys.now += 1000;
    wm.handle_event(&mut sys, Event::Tick);
    assert_eq!(sys.frame(1), Rect::new(0, 0, 2048, 1152));
}

#[test]
fn minimize_frees_the_tile_and_restore_takes_one_again() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    sys.wins.get_mut(&2).unwrap().minimized = true;
    wm.handle_event(&mut sys, Event::MinimizeStart(2));
    assert_eq!(sys.frame(1), AREA);
    sys.wins.get_mut(&2).unwrap().minimized = false;
    wm.handle_event(&mut sys, Event::MinimizeEnd(2));
    assert_eq!(sys.frame(1).w + 8 + sys.frame(2).w, AREA.w);
}

#[test]
fn a_float_adopted_minimized_is_listed_once_when_it_comes_back() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    let float = WindowInfo {
        has_owner: false,
        owner: 0,
        ..dialog(0, ON_PRIMARY)
    };
    sys.add(2, float);
    sys.wins.get_mut(&2).unwrap().minimized = true;
    wm.handle_event(&mut sys, Event::Shown(2));
    sys.now += 400;
    wm.handle_event(&mut sys, Event::Tick);
    assert!(wm.windows[&2].floating && wm.windows[&2].minimized);
    sys.wins.get_mut(&2).unwrap().minimized = false;
    wm.handle_event(&mut sys, Event::MinimizeEnd(2));
    let w = &wm.windows[&2];
    let listed = &wm.monitors[w.monitor].layers[w.layer].floating;
    assert_eq!(listed.iter().filter(|f| **f == 2).count(), 1, "{listed:?}");
}

#[test]
fn dragging_a_window_onto_another_swaps_them() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    let (left, right) = (sys.frame(1), sys.frame(2));
    wm.handle_event(&mut sys, Event::MoveSizeStart(1));
    let dropped = Rect {
        x: right.x + 50,
        y: right.y + 40,
        ..left
    };
    sys.wins.get_mut(&1).unwrap().frame = dropped;
    wm.handle_event(&mut sys, Event::LocationChanged(1)); // ignored mid-drag
    assert_eq!(sys.frame(1), dropped);
    wm.handle_event(&mut sys, Event::MoveSizeEnd(1));
    assert_eq!(sys.frame(1), right);
    assert_eq!(sys.frame(2), left);
    assert!(!wm.windows[&1].floating);
}

#[test]
fn dragging_to_another_monitor_moves_the_window_there() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_event(&mut sys, Event::MoveSizeStart(2));
    let f = sys.frame(2);
    sys.wins.get_mut(&2).unwrap().frame = Rect {
        x: -1500,
        y: 100,
        ..f
    };
    wm.handle_event(&mut sys, Event::MoveSizeEnd(2));
    assert_eq!(wm.windows[&2].monitor, 1);
    assert_eq!(sys.frame(2), Rect::new(-1912, 8, 1904, 1016));
    assert_eq!(sys.frame(1), AREA);
}

#[test]
fn a_window_that_rescales_on_the_way_to_another_monitor_still_moves_there() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_event(&mut sys, Event::MoveSizeStart(2));
    // The other monitor has another scale: the app resizes itself as it crosses.
    let f = sys.frame(2);
    sys.wins.get_mut(&2).unwrap().frame = Rect::new(-1500, 100, f.w * 4 / 5, f.h * 4 / 5);
    sys.cursor = Some((-1400, 110));
    wm.handle_event(&mut sys, Event::MoveSizeEnd(2));
    assert_eq!(wm.windows[&2].monitor, 1);
    assert_eq!(sys.frame(2), Rect::new(-1912, 8, 1904, 1016));
    assert_eq!(sys.frame(1), AREA, "the split it left is not resized");
}

#[test]
fn a_drag_ends_on_the_monitor_under_the_pointer() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_event(&mut sys, Event::MoveSizeStart(1));
    // A wide tile held by its right end: most of it is still on the primary.
    let f = sys.frame(1);
    sys.wins.get_mut(&1).unwrap().frame = Rect {
        x: -400,
        y: 100,
        ..f
    };
    sys.cursor = Some((-20, 110));
    wm.handle_event(&mut sys, Event::MoveSizeEnd(1));
    assert_eq!(wm.windows[&1].monitor, 1);
    assert_eq!(wm.focused_monitor, 1);
    assert_eq!(sys.frame(1), Rect::new(-1912, 8, 1904, 1016));
}

#[test]
fn a_float_dragged_to_another_monitor_belongs_to_it() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::FocusLayerOn(Screen::Secondary, 2));
    activate(&mut wm, &mut sys, 1);
    wm.handle_command(&mut sys, Command::ToggleFloating);
    assert!(wm.windows[&1].floating);
    wm.handle_event(&mut sys, Event::MoveSizeStart(1));
    let dropped = Rect::new(-1500, 100, 800, 600);
    sys.wins.get_mut(&1).unwrap().frame = dropped;
    sys.cursor = Some((-1200, 110));
    wm.handle_event(&mut sys, Event::MoveSizeEnd(1));
    assert_eq!(
        (wm.windows[&1].monitor, wm.windows[&1].layer),
        (1, 2),
        "the layer showing there"
    );
    assert_eq!(sys.frame(1), dropped, "it stays where it was dropped");
    // It now comes and goes with that monitor's layers, not the primary's.
    wm.handle_command(&mut sys, Command::FocusLayerOn(Screen::Primary, 5));
    assert!(!sys.cloaked(1));
    wm.handle_command(&mut sys, Command::FocusLayerOn(Screen::Secondary, 0));
    assert!(sys.cloaked(1));
}

#[test]
fn a_click_on_a_bar_acts_on_its_monitor() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    assert_eq!(wm.focused_monitor, 0);
    wm.handle_command(&mut sys, Command::FocusLayerAt(1, 3));
    assert_eq!(wm.monitors[1].active, 3);
    assert_eq!(wm.monitors[0].active, 0, "the primary is unaffected");
    assert_eq!(wm.focused_monitor, 1);
    wm.handle_command(&mut sys, Command::FocusLayerAt(0, 2));
    assert_eq!(wm.monitors[0].active, 2);
    // The stash chip of the left monitor's bar shows the stash there.
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::MoveToScratch);
    wm.handle_command(&mut sys, Command::ToggleScratchAt(1));
    assert!(wm.monitors[1].stash_shown && !wm.monitors[0].stash_shown);
    assert_eq!(wm.windows[&2].monitor, 1);
    wm.handle_command(&mut sys, Command::ToggleScratchAt(1));
    assert!(!wm.monitors[1].stash_shown);
    // A monitor that is gone by the time the click is handled.
    wm.handle_command(&mut sys, Command::FocusLayerAt(7, 1));
}

#[test]
fn sending_to_the_second_screen_works_without_a_focus_record() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.focused = None;
    wm.handle_command(&mut sys, Command::MoveToLayerOn(Screen::Secondary, 1));
    assert_eq!((wm.windows[&1].monitor, wm.windows[&1].layer), (1, 1));
    assert_eq!(sys.frame(1), Rect::new(-1912, 8, 1904, 1016));
    assert_eq!(wm.monitors[1].active, 1);
}

#[test]
fn resizing_an_edge_moves_the_split() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    let before = sys.frame(1);
    wm.handle_event(&mut sys, Event::MoveSizeStart(1));
    sys.wins.get_mut(&1).unwrap().frame = Rect {
        w: before.w + 200,
        ..before
    };
    wm.handle_event(&mut sys, Event::MoveSizeEnd(1));
    let (a, b) = (sys.frame(1), sys.frame(2));
    assert!(a.w > before.w + 150, "window 1 grew");
    assert_eq!(a.w + 8 + b.w, AREA.w, "window 2 gave up the space");
    assert!(!wm.windows[&1].floating);
}

#[test]
fn focus_and_move_commands() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::Focus(Side::Left));
    assert_eq!(sys.fg, 1);
    let (a, b) = (sys.frame(1), sys.frame(2));
    wm.handle_command(&mut sys, Command::Move(Side::Right));
    assert_eq!((sys.frame(1), sys.frame(2)), (b, a));

    // At the left edge, focus crosses to the left monitor.
    activate(&mut wm, &mut sys, 2);
    wm.handle_command(&mut sys, Command::Focus(Side::Left));
    assert_eq!(wm.focused_monitor, 1);
    // And moving a window off the left edge sends it to that monitor.
    activate(&mut wm, &mut sys, 2);
    wm.handle_command(&mut sys, Command::Move(Side::Left));
    assert_eq!(wm.windows[&2].monitor, 1);
    assert_eq!(sys.frame(1), AREA);
}

#[test]
fn toggle_direction_restacks_the_pair() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::ToggleDirection);
    let (a, b) = (sys.frame(1), sys.frame(2));
    assert_eq!(a.x, b.x);
    assert_eq!(a.w, AREA.w);
    assert_eq!(a.h + 8 + b.h, AREA.h);
}

#[test]
fn toggle_direction_with_one_window_sets_the_next_split() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::ToggleDirection);
    assert_eq!(wm.monitors[0].layers[0].next_dir, Some(Direction::Vertical));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    assert_eq!(
        sys.frame(1).x,
        sys.frame(2).x,
        "stacked instead of side by side"
    );
    // The choice held for that one split: the third window halves the wide
    // lower tile the usual way, side by side.
    assert_eq!(wm.monitors[0].layers[0].next_dir, None);
    open(&mut wm, &mut sys, 3, main_window(TERMINAL, ON_PRIMARY));
    assert_eq!(sys.frame(2).y, sys.frame(3).y);
    assert_ne!(sys.frame(2).x, sys.frame(3).x);
}

#[test]
fn toggle_direction_on_an_empty_layer_waits_for_the_second_window() {
    let (mut wm, mut sys) = setup();
    wm.handle_command(&mut sys, Command::ToggleDirection);
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    assert_eq!(sys.frame(1), AREA, "one window has nothing to split");
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    assert_eq!(sys.frame(1).x, sys.frame(2).x, "stacked");
}

#[test]
fn toggle_floating_both_ways() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::ToggleFloating);
    assert!(wm.windows[&2].floating);
    assert_eq!(sys.frame(1), AREA);
    wm.handle_command(&mut sys, Command::ToggleFloating);
    assert!(!wm.windows[&2].floating);
    assert_eq!(sys.frame(1).w + 8 + sys.frame(2).w, AREA.w);
}

#[test]
fn close_reload_exit_commands() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    assert_eq!(
        wm.handle_command(&mut sys, Command::Close),
        Outcome::Continue
    );
    assert_eq!(sys.closed, vec![1]);
    assert_eq!(
        wm.handle_command(&mut sys, Command::Reload),
        Outcome::Reload
    );
    assert_eq!(wm.handle_command(&mut sys, Command::Exit), Outcome::Exit);
}

#[test]
fn adopting_existing_windows_keeps_them_on_their_monitor() {
    let mut sys = Fake::two_monitors();
    sys.add(1, main_window(NOTEPAD, ON_PRIMARY));
    sys.add(2, main_window(EDGE, ON_LEFT));
    sys.add(3, dialog(1, Rect::new(500, 500, 400, 200)));
    let mut hidden = main_window(NOTEPAD, ON_PRIMARY);
    hidden.visible = false;
    sys.add(4, hidden);
    sys.fg = 2;
    let mut wm = Wm::new(Config::default(), &mut sys);
    wm.adopt_all(&mut sys);
    assert_eq!(wm.windows.len(), 3);
    assert_eq!(wm.windows[&1].monitor, 0);
    assert_eq!(wm.windows[&2].monitor, 1);
    assert_eq!(sys.frame(1), AREA);
    assert_eq!(sys.frame(3), Rect::new(500, 500, 400, 200));
    assert_eq!(wm.focused, Some(2));
    assert_eq!(wm.focused_monitor, 1);
}

#[test]
fn restore_all_shows_everything_and_puts_windows_back() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::FocusWorkspace(1));
    open(
        &mut wm,
        &mut sys,
        2,
        main_window(EDGE, Rect::new(400, 300, 1000, 700)),
    );
    assert!(sys.cloaked(1));
    wm.restore_all(&mut sys);
    assert!(!sys.cloaked(1) && !sys.cloaked(2));
    assert_eq!(sys.frame(1), ON_PRIMARY);
    assert_eq!(sys.frame(2), Rect::new(400, 300, 1000, 700));
}

#[test]
fn unplugging_a_monitor_moves_its_windows_to_the_primary() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::FocusMonitor(-1));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_LEFT));
    sys.mons.truncate(1);
    wm.handle_event(&mut sys, Event::DisplayChanged);
    assert_eq!(wm.monitors.len(), 1);
    assert_eq!(wm.windows[&2].monitor, 0);
    assert_eq!(sys.frame(1).w + 8 + sys.frame(2).w, AREA.w);
    // Plugging it back in puts its window back on it.
    sys.mons = Fake::two_monitors().mons;
    wm.handle_event(&mut sys, Event::DisplayChanged);
    assert_eq!(wm.monitors.len(), 2);
    assert_eq!(wm.windows[&2].monitor, 1);
    assert_eq!(sys.frame(2), LEFT_AREA);
    assert_eq!(sys.frame(1), AREA);
}

const LEFT_AREA: Rect = Rect::new(-1912, 8, 1904, 1016);

/// What Windows reports while the primary monitor is switched off: the left
/// monitor alone, now primary and at the origin.
fn left_monitor_alone() -> Vec<MonitorInfo> {
    vec![MonitorInfo {
        device: r"\\.\DISPLAY2".into(),
        rect: Rect::new(0, 0, 1920, 1080),
        work: Rect::new(0, 0, 1920, 1032),
        primary: true,
        dpi: 96,
    }]
}

#[test]
fn a_monitor_that_switches_off_and_on_gets_its_layout_back() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::FocusWorkspace(2));
    open(&mut wm, &mut sys, 3, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::FocusMonitor(-1));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_LEFT));

    // The primary goes dark: everything waits on the left monitor.
    sys.mons = left_monitor_alone();
    wm.handle_event(&mut sys, Event::DisplayChanged);
    assert_eq!(wm.monitors.len(), 1);
    assert!(wm.windows.values().all(|w| w.monitor == 0));
    assert!(
        sys.reseated >= 1,
        "hidden windows are put out of sight for the new layout"
    );
    assert!(!sys.cloaked(2), "the window in use stays visible");
    assert!(sys.cloaked(3));

    // It comes back: same monitors, layers and tiles as before.
    sys.mons = Fake::two_monitors().mons;
    wm.handle_event(&mut sys, Event::DisplayChanged);
    assert_eq!(wm.monitors.len(), 2);
    assert_eq!((wm.windows[&1].monitor, wm.windows[&1].layer), (0, 0));
    assert_eq!((wm.windows[&3].monitor, wm.windows[&3].layer), (0, 2));
    assert_eq!((wm.windows[&2].monitor, wm.windows[&2].layer), (1, 0));
    assert_eq!(wm.monitors[0].active, 2);
    assert_eq!(sys.frame(3), AREA);
    assert_eq!(sys.frame(1), AREA);
    assert_eq!(sys.frame(2), LEFT_AREA);
    assert!(!sys.cloaked(3) && !sys.cloaked(2) && sys.cloaked(1));
}

#[test]
fn a_window_placed_by_hand_while_its_monitor_was_away_stays_put() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::FocusMonitor(-1));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_LEFT));
    sys.mons.truncate(1);
    wm.handle_event(&mut sys, Event::DisplayChanged);
    wm.handle_command(&mut sys, Command::MoveToWorkspace(4));
    sys.mons = Fake::two_monitors().mons;
    wm.handle_event(&mut sys, Event::DisplayChanged);
    assert_eq!((wm.windows[&2].monitor, wm.windows[&2].layer), (0, 4));
    assert_eq!(sys.frame(2), AREA);
}

#[test]
fn retile_starts_from_the_monitors_as_they_are() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    // The resolution changed and rtwm was never told.
    sys.mons[0].rect = Rect::new(0, 0, 1600, 900);
    sys.mons[0].work = Rect::new(0, 0, 1600, 852);
    let before = sys.reseated;
    wm.handle_command(&mut sys, Command::Retile);
    assert_eq!(sys.frame(1), Rect::new(8, 8, 1584, 836));
    assert!(sys.reseated > before);
}

#[test]
fn a_float_left_outside_every_monitor_comes_back() {
    let (mut wm, mut sys) = setup();
    wm.handle_command(&mut sys, Command::FocusMonitor(-1));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_LEFT));
    open(
        &mut wm,
        &mut sys,
        5,
        dialog(2, Rect::new(-1000, 300, 420, 180)),
    );
    assert!(wm.windows[&5].floating);
    sys.mons.truncate(1);
    wm.handle_event(&mut sys, Event::DisplayChanged);
    let f = sys.frame(5);
    assert_eq!((f.w, f.h), (420, 180), "moved, not resized");
    assert!(
        f.x >= 0 && f.right() <= 2048 && f.y >= 0 && f.bottom() <= 1104,
        "on the remaining monitor: {f:?}"
    );
}

#[test]
fn tiles_windows_moves_after_a_display_change_are_put_back_not_floated() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_event(&mut sys, Event::DisplayChanged);
    for _ in 0..3 {
        sys.wins.get_mut(&1).unwrap().frame = Rect::new(50, 50, 800, 600);
        wm.handle_event(&mut sys, Event::LocationChanged(1));
        sys.now += 100;
        wm.handle_event(&mut sys, Event::Tick);
        assert_eq!(sys.frame(1), AREA);
    }
    assert!(!wm.windows[&1].floating);
    // A move nobody reported is caught by the check a moment later.
    sys.wins.get_mut(&1).unwrap().frame = Rect::new(50, 50, 800, 600);
    sys.now += 1500;
    wm.handle_event(&mut sys, Event::Tick);
    assert_eq!(sys.frame(1), AREA);
    assert_eq!(wm.next_deadline(), None);
}

#[test]
fn bar_layer_states() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::MoveToWorkspace(3));
    wm.handle_command(&mut sys, Command::FocusWorkspace(6));
    let s = wm.layer_states(0);
    assert_eq!(s[3], LayerState::Occupied);
    assert_eq!(s[6], LayerState::Active);
    assert_eq!(s[0], LayerState::Empty);
    assert!(wm
        .layer_states(1)
        .iter()
        .skip(1)
        .all(|x| *x == LayerState::Empty));
}

#[test]
fn rules_can_ignore_float_and_route() {
    let mut sys = Fake::two_monitors();
    let cfg = Config::parse(
        r#"
        [[rules]]
        exe = "ignored.exe"
        action = "ignore"

        [[rules]]
        exe = "floaty.exe"
        action = "float"

        [[rules]]
        exe = "music.exe"
        layer = 9
        "#,
    )
    .unwrap();
    let mut wm = Wm::new(cfg, &mut sys);
    open(
        &mut wm,
        &mut sys,
        1,
        main_window(r"C:\a\ignored.exe", ON_PRIMARY),
    );
    assert!(!wm.windows.contains_key(&1));
    open(
        &mut wm,
        &mut sys,
        2,
        main_window(r"C:\a\floaty.exe", ON_PRIMARY),
    );
    assert!(wm.windows[&2].floating);
    open(
        &mut wm,
        &mut sys,
        3,
        main_window(r"C:\a\music.exe", ON_PRIMARY),
    );
    assert_eq!(wm.windows[&3].layer, 8);
    assert_eq!(wm.monitors[0].active, 8);
}

#[test]
fn only_exe_filter_limits_what_is_managed() {
    let (mut wm, mut sys) = setup();
    wm.only_exe = Some("notepad.exe".into());
    open(&mut wm, &mut sys, 1, main_window(EDGE, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(NOTEPAD, ON_PRIMARY));
    assert!(!wm.windows.contains_key(&1));
    assert_eq!(sys.frame(1), ON_PRIMARY);
    assert_eq!(sys.frame(2), AREA);
}

#[test]
fn window_the_system_will_not_move_floats_instead_of_holding_a_tile() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    // An elevated app such as Task Manager: rtwm is not allowed to move it.
    let at = Rect::new(300, 0, 1150, 860);
    sys.add(2, main_window(r"C:\Windows\System32\Taskmgr.exe", at));
    sys.wins.get_mut(&2).unwrap().immovable = true;
    sys.fg = 2;
    wm.handle_event(&mut sys, Event::Shown(2));
    sys.now += 400;
    wm.handle_event(&mut sys, Event::Tick);
    assert!(wm.windows[&2].floating);
    assert_eq!(sys.frame(2), at);
    assert_eq!(
        sys.frame(1),
        AREA,
        "the movable window keeps the whole area"
    );
}

#[test]
fn two_profiles_of_one_browser_route_to_their_own_layers() {
    use crate::pinned::Pin;
    let (mut wm, mut sys) = setup();
    let mut pins = vec![Pin::default(); 7];
    pins[1] = Pin {
        app_id: "MSEdge.UserData.Profile1".into(),
        exe: None,
        pinned: true,
    };
    pins[6] = Pin {
        app_id: "MSEdge".into(),
        exe: Some(EDGE.into()),
        pinned: true,
    };
    wm.router.set_pins(&pins);

    let mut work = main_window(EDGE, ON_PRIMARY);
    work.app_id = "MSEdge.UserData.Profile1".into();
    open(&mut wm, &mut sys, 1, work);
    assert_eq!(wm.windows[&1].layer, 1);

    // The default profile counts as a different app, so its first window is
    // routed too, to its own position.
    let mut personal = main_window(EDGE, ON_PRIMARY);
    personal.app_id = "MSEdge".into();
    open(&mut wm, &mut sys, 2, personal);
    assert_eq!(wm.windows[&2].layer, 6);
    assert_eq!(wm.monitors[0].active, 6);
}

#[test]
fn startup_sends_open_pinned_apps_to_their_layers() {
    use crate::pinned::Pin;
    let mut sys = Fake::two_monitors();
    sys.add(1, main_window(NOTEPAD, ON_PRIMARY)); // not pinned
    sys.add(2, main_window(EDGE, ON_LEFT)); // pinned third, open on the other monitor
    sys.add(3, main_window(EDGE, ON_PRIMARY)); // a second window of the same app
    sys.fg = 1;
    let mut wm = Wm::new(Config::default(), &mut sys);
    wm.router.set_pins(&[
        Pin::default(),
        Pin::default(),
        Pin {
            app_id: String::new(),
            exe: Some(EDGE.into()),
            pinned: true,
        },
    ]);
    wm.adopt_all(&mut sys);
    for id in [2, 3] {
        assert_eq!(
            (wm.windows[&id].monitor, wm.windows[&id].layer),
            (0, 2),
            "window {id}"
        );
        assert!(
            sys.cloaked(id),
            "layer 3 is not showing, so its windows are hidden"
        );
    }
    assert_eq!(wm.windows[&1].layer, 0);
    assert_eq!(wm.monitors[0].active, 0, "the view stays where the user is");
    assert_eq!(sys.frame(1), AREA);
    // Switching to layer 3 shows both Edge windows side by side.
    wm.handle_command(&mut sys, Command::FocusWorkspace(2));
    assert_eq!(sys.frame(2).w + 8 + sys.frame(3).w, AREA.w);
}

#[test]
fn startup_follows_the_focused_window_to_its_layer() {
    use crate::pinned::Pin;
    let mut sys = Fake::two_monitors();
    sys.add(1, main_window(NOTEPAD, ON_PRIMARY));
    sys.add(2, main_window(EDGE, ON_PRIMARY));
    sys.fg = 2; // the user is looking at Edge when rtwm starts
    let mut wm = Wm::new(Config::default(), &mut sys);
    wm.router.set_pins(&[
        Pin::default(),
        Pin {
            app_id: String::new(),
            exe: Some(EDGE.into()),
            pinned: true,
        },
    ]);
    wm.adopt_all(&mut sys);
    assert_eq!(wm.windows[&2].layer, 1);
    assert_eq!(
        wm.monitors[0].active, 1,
        "the focused window is never hidden at startup"
    );
    assert!(!sys.cloaked(2));
    assert!(sys.cloaked(1));
}

#[test]
fn startup_routing_can_be_turned_off() {
    let mut sys = Fake::two_monitors();
    sys.add(1, main_window(EDGE, ON_PRIMARY));
    let cfg = Config::parse("[pinned]\nroute_existing = false").unwrap();
    let mut wm = Wm::new(cfg, &mut sys);
    wm.router.set_pin_order(&[None, Some(EDGE.into())]);
    wm.adopt_all(&mut sys);
    assert_eq!(wm.windows[&1].layer, 0);
}

#[test]
fn window_restored_from_minimized_on_a_hidden_layer_brings_that_layer_up() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    sys.wins.get_mut(&2).unwrap().minimized = true;
    wm.handle_event(&mut sys, Event::MinimizeStart(2));
    wm.handle_command(&mut sys, Command::FocusWorkspace(3));
    sys.now += 5000;
    // The user clicks its taskbar button: it un-minimizes and takes focus.
    sys.wins.get_mut(&2).unwrap().minimized = false;
    sys.fg = 2;
    wm.handle_event(&mut sys, Event::MinimizeEnd(2));
    assert!(sys.cloaked(2), "hidden for real until its layer is shown");
    wm.handle_event(&mut sys, Event::Foreground(2));
    assert_eq!(wm.monitors[0].active, 0);
    assert!(!sys.cloaked(1) && !sys.cloaked(2));
    assert_eq!(sys.frame(1).w + 8 + sys.frame(2).w, AREA.w);
}

#[test]
fn bar_space_is_reserved_only_when_asked() {
    let mut sys = Fake::two_monitors();
    let cfg = Config::parse("[bar]\nreserve_space = true").unwrap();
    let mut wm = Wm::new(cfg, &mut sys);
    assert_eq!(
        wm.tiling_area(0),
        Rect::new(8, 38, 2032, 1058),
        "tiles stop below the bar"
    );
    assert_eq!(
        wm.tiling_area(1),
        Rect::new(-1912, 38, 1904, 986),
        "every monitor has a bar"
    );
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    assert_eq!(sys.frame(1).y, 38);

    let (wm, _) = setup();
    assert_eq!(
        wm.tiling_area(0).y,
        8,
        "by default tiles use the full height"
    );
}

#[test]
fn toggle_floats_the_window_centred_above_the_others_and_back() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    let tiled = (sys.frame(1), sys.frame(2));

    wm.handle_command(&mut sys, Command::ToggleFloating);
    // 60% of the width and 80% of the height of the 2048x1104 work area, centred.
    assert_eq!(sys.frame(2), Rect::new(409, 110, 1229, 883));
    assert!(sys.wins[&2].topmost, "kept above the tiled windows");
    assert!(wm.windows[&2].floating && wm.windows[&2].raised);
    assert_eq!(
        sys.frame(1),
        AREA,
        "the remaining window takes the whole layer"
    );

    wm.handle_command(&mut sys, Command::ToggleFloating);
    assert!(!sys.wins[&2].topmost);
    assert!(!wm.windows[&2].floating && !wm.windows[&2].raised);
    assert_eq!(
        (sys.frame(1), sys.frame(2)),
        tiled,
        "back to the same split"
    );
}

#[test]
fn centred_float_follows_the_configured_fraction_and_its_own_monitor() {
    let mut sys = Fake::two_monitors();
    let cfg = Config::parse("[floating]\ncenter_width = 0.5\ncenter_height = 0.5").unwrap();
    let mut wm = Wm::new(cfg, &mut sys);
    wm.handle_command(&mut sys, Command::FocusMonitor(-1));
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_LEFT));
    wm.handle_command(&mut sys, Command::ToggleFloating);
    // Half of the left monitor's 1920x1032 work area, centred on it.
    assert_eq!(sys.frame(1), Rect::new(-1440, 258, 960, 516));
}

#[test]
fn centred_float_hides_with_its_layer_and_is_released_on_exit() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::ToggleFloating);
    wm.handle_command(&mut sys, Command::FocusWorkspace(4));
    assert!(sys.cloaked(1));
    wm.handle_command(&mut sys, Command::FocusWorkspace(0));
    assert!(!sys.cloaked(1));
    assert!(sys.wins[&1].topmost);
    wm.restore_all(&mut sys);
    assert!(
        !sys.wins[&1].topmost,
        "exit never leaves a window stuck on top"
    );
    assert_eq!(sys.frame(1), ON_PRIMARY);
}

#[test]
fn natural_floats_are_not_raised_or_moved_by_rtwm() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(
        &mut wm,
        &mut sys,
        2,
        dialog(1, Rect::new(800, 450, 420, 180)),
    );
    assert!(!wm.windows[&2].raised);
    assert!(!sys.wins[&2].topmost);
    assert_eq!(sys.frame(2), Rect::new(800, 450, 420, 180));
}

#[test]
fn cycle_visits_tiled_windows_then_floats_and_wraps() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    open(&mut wm, &mut sys, 3, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::ToggleFloating); // 3 floats, centred
    assert_eq!(sys.fg, 3);
    // Order on the layer: tiled 1, 2, then the float 3.
    wm.handle_command(&mut sys, Command::Cycle(1));
    assert_eq!(sys.fg, 1, "wraps from the float to the first tile");
    wm.handle_command(&mut sys, Command::Cycle(1));
    assert_eq!(sys.fg, 2);
    wm.handle_command(&mut sys, Command::Cycle(1));
    assert_eq!(sys.fg, 3, "the float is reachable from the keyboard");
    wm.handle_command(&mut sys, Command::Cycle(-1));
    assert_eq!(sys.fg, 2);
    assert_eq!(wm.focused, Some(2));
}

#[test]
fn cycle_on_an_empty_layer_does_nothing() {
    let (mut wm, mut sys) = setup();
    wm.handle_command(&mut sys, Command::Cycle(1));
    assert_eq!(wm.focused, None);
}

// ------------------------------------------------------------- full screen

const PRIMARY: Rect = Rect::new(0, 0, 2048, 1152);

#[test]
fn fullscreen_fills_the_monitor_and_returns_to_the_same_tile() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    let tiled = (sys.frame(1), sys.frame(2));

    wm.handle_command(&mut sys, Command::ToggleFullscreen);
    assert_eq!(
        sys.frame(2),
        PRIMARY,
        "the whole monitor, taskbar area included"
    );
    assert_eq!(sys.frame(1), tiled.0, "the other window keeps its tile");
    assert!(wm.windows[&2].fullscreen);

    // Nothing rtwm does in the meantime pulls it back into its tile.
    wm.handle_event(&mut sys, Event::LocationChanged(2));
    wm.handle_command(&mut sys, Command::Balance);
    sys.now += 2000;
    wm.handle_event(&mut sys, Event::Tick);
    assert_eq!(sys.frame(2), PRIMARY);
    assert!(!wm.windows[&2].floating);

    wm.handle_command(&mut sys, Command::ToggleFullscreen);
    assert_eq!((sys.frame(1), sys.frame(2)), tiled);
    assert!(!wm.windows[&2].fullscreen);
}

#[test]
fn fullscreen_float_returns_to_where_it_was() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::ToggleFloating);
    let floated = sys.frame(1);
    wm.handle_command(&mut sys, Command::ToggleFullscreen);
    assert_eq!(sys.frame(1), PRIMARY);
    wm.handle_command(&mut sys, Command::ToggleFullscreen);
    assert_eq!(sys.frame(1), floated);
    assert!(wm.windows[&1].floating);
}

#[test]
fn fullscreen_uses_the_windows_own_monitor() {
    let (mut wm, mut sys) = setup();
    wm.handle_command(&mut sys, Command::FocusMonitor(-1));
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_LEFT));
    wm.handle_command(&mut sys, Command::ToggleFullscreen);
    assert_eq!(sys.frame(1), Rect::new(-1920, 0, 1920, 1080));
}

#[test]
fn moving_or_floating_a_fullscreen_window_ends_fullscreen() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::ToggleFullscreen);
    wm.handle_command(&mut sys, Command::MoveToWorkspace(3));
    assert!(!wm.windows[&1].fullscreen);
    assert_eq!(sys.frame(1), AREA, "tiled normally on the new layer");

    wm.handle_command(&mut sys, Command::ToggleFullscreen);
    wm.handle_command(&mut sys, Command::ToggleFloating);
    assert!(!wm.windows[&1].fullscreen);
    assert_eq!(
        sys.frame(1),
        Rect::new(409, 110, 1229, 883),
        "a normal centred float"
    );
}

// ------------------------------------------------------------------- stash

use crate::keys::SCRATCH;

#[test]
fn stashing_hides_the_window_and_stays_on_the_layer() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::MoveToScratch);

    assert!(wm.windows[&2].stash.is_some());
    assert!(sys.cloaked(2), "out of sight");
    assert_eq!(wm.monitors[0].active, 0, "the view does not change");
    assert_eq!(sys.frame(1), AREA, "the remaining window takes the space");
    assert_eq!(sys.fg, 1, "focus moves to a window that is still here");
}

#[test]
fn recall_draws_the_stashed_window_on_top_without_touching_the_others() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    open(&mut wm, &mut sys, 3, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::MoveToScratch); // stash 3
    let below = (sys.frame(1), sys.frame(2));

    wm.handle_command(&mut sys, Command::ToggleScratch);
    assert!(!sys.cloaked(3));
    assert_eq!(sys.frame(3), CENTRED, "centred like an alt+t float");
    assert!(sys.wins[&3].topmost, "drawn above the other windows");
    assert_eq!(sys.fg, 3, "and focused");
    assert_eq!(
        wm.monitors[0].active, 0,
        "the layer underneath is still the same"
    );
    assert!(!sys.cloaked(1) && !sys.cloaked(2), "nothing else is hidden");
    assert_eq!((sys.frame(1), sys.frame(2)), below, "nothing else moves");

    wm.handle_command(&mut sys, Command::ToggleScratch);
    assert!(sys.cloaked(3), "put away again");
    assert_eq!((sys.frame(1), sys.frame(2)), below);
    assert_ne!(sys.fg, 3, "focus is back on the layer");
    assert!(wm.focused.is_some());
}

#[test]
fn recall_with_nothing_stashed_does_nothing() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::ToggleScratch);
    assert!(!wm.monitors[0].stash_shown);
    assert_eq!(sys.frame(1), AREA);
    assert_eq!(sys.fg, 1);
}

#[test]
fn stash_overlay_stays_while_the_layer_underneath_changes() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::MoveToScratch);
    wm.handle_command(&mut sys, Command::ToggleScratch);
    wm.handle_command(&mut sys, Command::FocusWorkspace(4));
    assert_eq!(wm.monitors[0].active, 4);
    assert!(sys.cloaked(1), "layer 1 is hidden");
    assert!(!sys.cloaked(2), "the stashed window is still on top");
    wm.handle_command(&mut sys, Command::ToggleScratch);
    assert!(sys.cloaked(2));
}

#[test]
fn several_stashed_windows_are_stepped_so_all_are_reachable() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::MoveToScratch);
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::MoveToScratch);
    wm.handle_command(&mut sys, Command::ToggleScratch);
    assert_eq!(sys.frame(1), CENTRED);
    assert_eq!(
        sys.frame(2),
        Rect {
            x: CENTRED.x + 32,
            y: CENTRED.y + 32,
            ..CENTRED
        }
    );
    assert_eq!(sys.fg, 2, "the most recently stashed is in front");
    // alt+n reaches the other one.
    wm.handle_command(&mut sys, Command::Cycle(1));
    assert_eq!(sys.fg, 1);
}

#[test]
fn stash_is_recalled_on_whichever_monitor_you_are_on() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::MoveToScratch);
    wm.handle_command(&mut sys, Command::FocusMonitor(-1));
    wm.handle_command(&mut sys, Command::ToggleScratch);
    assert_eq!(wm.windows[&1].monitor, 1);
    assert_eq!(
        sys.frame(1),
        Rect::new(-1536, 103, 1152, 826),
        "centred on the left monitor"
    );
    assert!(!sys.cloaked(1));
    assert!(wm.monitors[1].stash_shown && !wm.monitors[0].stash_shown);
}

#[test]
fn stash_key_on_a_stashed_window_brings_it_back_into_the_tiling() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    let tiled = (sys.frame(1), sys.frame(2));
    wm.handle_command(&mut sys, Command::MoveToScratch);
    wm.handle_command(&mut sys, Command::ToggleScratch);
    assert_eq!(wm.focused, Some(2));

    wm.handle_command(&mut sys, Command::MoveToScratch);
    let w = &wm.windows[&2];
    assert!(w.stash.is_none() && !w.floating && !w.raised);
    assert_eq!(w.layer, 0);
    assert!(!sys.wins[&2].topmost);
    assert_eq!(
        (sys.frame(1), sys.frame(2)),
        tiled,
        "tiled again, as before"
    );
    assert!(
        !wm.monitors[0].stash_shown,
        "the stash is empty, so nothing is shown"
    );
    assert_eq!(wm.layer_states(0)[SCRATCH], LayerState::Empty);
}

#[test]
fn float_key_on_a_stashed_window_tiles_it_here() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::ToggleFloating); // a float before stashing
    wm.handle_command(&mut sys, Command::MoveToScratch);
    wm.handle_command(&mut sys, Command::FocusWorkspace(3));
    wm.handle_command(&mut sys, Command::ToggleScratch);
    wm.handle_command(&mut sys, Command::ToggleFloating);
    let w = &wm.windows[&1];
    assert!(w.stash.is_none() && !w.floating);
    assert_eq!(w.layer, 3, "on the layer that is showing");
    assert_eq!(sys.frame(1), AREA);
}

#[test]
fn a_window_that_floated_before_stashing_comes_back_floating() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::ToggleFloating);
    wm.handle_command(&mut sys, Command::MoveToScratch);
    wm.handle_command(&mut sys, Command::ToggleScratch);
    wm.handle_command(&mut sys, Command::MoveToScratch);
    let w = &wm.windows[&1];
    assert!(w.stash.is_none() && w.floating && w.raised);
    assert!(!sys.cloaked(1));
}

#[test]
fn layer_number_key_moves_a_stashed_window_out_to_that_layer() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::MoveToScratch);
    wm.handle_command(&mut sys, Command::ToggleScratch);
    wm.handle_command(&mut sys, Command::MoveToWorkspace(2));
    assert_eq!(wm.windows[&1].layer, 2);
    assert_eq!(
        wm.monitors[0].active, 2,
        "and the view follows, as for any window"
    );
    assert_eq!(sys.frame(1), AREA);
    assert!(wm.windows[&1].stash.is_none());
}

#[test]
fn activating_a_stashed_window_shows_the_stash_without_changing_layer() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::MoveToScratch);
    wm.handle_command(&mut sys, Command::FocusWorkspace(5));
    sys.now += 5000;
    activate(&mut wm, &mut sys, 2); // taskbar click or Alt-Tab
    assert_eq!(wm.monitors[0].active, 5, "the layer does not change");
    assert!(wm.monitors[0].stash_shown);
    assert!(!sys.cloaked(2));
    assert_eq!(sys.frame(2), CENTRED);
    assert_eq!(wm.focused, Some(2));
}

#[test]
fn closing_the_last_stashed_window_clears_the_overlay() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::MoveToScratch);
    wm.handle_command(&mut sys, Command::ToggleScratch);
    close(&mut wm, &mut sys, 2, 1);
    assert!(!wm.monitors[0].stash_shown);
    assert_eq!(wm.layer_states(0)[SCRATCH], LayerState::Empty);
    assert_eq!(sys.frame(1), AREA);
}

#[test]
fn bar_shows_the_stash_as_occupied_then_active_alongside_the_layer() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    assert_eq!(wm.layer_states(0).len(), crate::keys::TOTAL_LAYERS);
    assert_eq!(wm.layer_states(0)[SCRATCH], LayerState::Empty);
    wm.handle_command(&mut sys, Command::MoveToScratch);
    assert_eq!(wm.layer_states(0)[SCRATCH], LayerState::Occupied);
    assert_eq!(
        wm.layer_states(1)[SCRATCH],
        LayerState::Occupied,
        "the stash is shared by both monitors"
    );
    wm.handle_command(&mut sys, Command::ToggleScratch);
    let s = wm.layer_states(0);
    assert_eq!(s[SCRATCH], LayerState::Active);
    assert_eq!(
        s[0],
        LayerState::Active,
        "the layer underneath is still marked"
    );
}

#[test]
fn stashed_dialogs_travel_with_their_window() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(
        &mut wm,
        &mut sys,
        2,
        dialog(1, Rect::new(800, 450, 420, 180)),
    );
    activate(&mut wm, &mut sys, 1);
    wm.handle_command(&mut sys, Command::MoveToScratch);
    assert!(sys.cloaked(1) && sys.cloaked(2));
    wm.handle_command(&mut sys, Command::ToggleScratch);
    assert!(!sys.cloaked(1) && !sys.cloaked(2));
    assert_eq!(
        sys.frame(2),
        Rect::new(800, 450, 420, 180),
        "the dialog keeps its own size and place"
    );
}

#[test]
fn stash_survives_exit_cleanly() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::MoveToScratch);
    wm.handle_command(&mut sys, Command::ToggleScratch);
    wm.restore_all(&mut sys);
    assert!(!sys.cloaked(1));
    assert!(!sys.wins[&1].topmost);
    assert_eq!(sys.frame(1), ON_PRIMARY);
}

// --------------------------------------------------------------- terminal

const TERMINAL: &str =
    r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal\WindowsTerminal.exe";
// 60% x 80% of the primary work area, centred.
const CENTRED: Rect = Rect::new(409, 110, 1229, 883);

#[test]
fn terminal_key_launches_the_terminal_and_its_window_opens_floating() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::OpenTerminal);
    assert_eq!(sys.launched, vec!["wt.exe -w new".to_string()]);

    open(
        &mut wm,
        &mut sys,
        2,
        main_window(TERMINAL, Rect::new(200, 200, 1100, 700)),
    );
    assert!(
        wm.windows[&2].floating && wm.windows[&2].raised,
        "not tiled"
    );
    assert_eq!(sys.frame(2), CENTRED);
    assert!(sys.wins[&2].topmost, "above the tiled windows");
    assert_eq!(sys.frame(1), AREA, "the existing layout is untouched");

    // alt+t puts it into the tiling.
    wm.handle_command(&mut sys, Command::ToggleFloating);
    assert!(!wm.windows[&2].floating);
    assert!(!sys.wins[&2].topmost);
    assert_eq!(sys.frame(1).w + 8 + sys.frame(2).w, AREA.w);
}

#[test]
fn terminal_from_the_key_opens_here_not_on_its_pinned_layer() {
    use crate::pinned::Pin;
    let (mut wm, mut sys) = setup();
    // The terminal is pinned third; normally its first window goes to layer 3.
    wm.router.set_pins(&[
        Pin::default(),
        Pin::default(),
        Pin {
            app_id: String::new(),
            exe: Some(TERMINAL.into()),
            pinned: true,
        },
    ]);
    wm.handle_command(&mut sys, Command::FocusWorkspace(6));
    wm.handle_command(&mut sys, Command::OpenTerminal);
    open(&mut wm, &mut sys, 1, main_window(TERMINAL, ON_PRIMARY));
    assert_eq!(wm.windows[&1].layer, 6);
    assert_eq!(wm.monitors[0].active, 6);
    assert!(wm.windows[&1].raised);
}

#[test]
fn terminal_float_lands_on_the_focused_monitor() {
    let (mut wm, mut sys) = setup();
    wm.handle_command(&mut sys, Command::FocusMonitor(-1));
    wm.handle_command(&mut sys, Command::OpenTerminal);
    // Windows opens it on the primary; rtwm brings it to where the user is.
    open(&mut wm, &mut sys, 1, main_window(TERMINAL, ON_PRIMARY));
    assert_eq!(wm.windows[&1].monitor, 1);
    assert_eq!(sys.frame(1), Rect::new(-1536, 103, 1152, 826));
}

#[test]
fn only_the_terminal_window_takes_the_float_and_only_once() {
    let (mut wm, mut sys) = setup();
    wm.handle_command(&mut sys, Command::OpenTerminal);
    // Some other app opens first: it is tiled as usual.
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    assert!(!wm.windows[&1].floating);
    open(&mut wm, &mut sys, 2, main_window(TERMINAL, ON_PRIMARY));
    assert!(wm.windows[&2].raised);
    // A later terminal opened some other way is an ordinary tiled window.
    open(&mut wm, &mut sys, 3, main_window(TERMINAL, ON_PRIMARY));
    assert!(!wm.windows[&3].floating);
}

#[test]
fn terminal_float_request_expires() {
    let (mut wm, mut sys) = setup();
    wm.handle_command(&mut sys, Command::OpenTerminal);
    sys.now += 20_000;
    open(&mut wm, &mut sys, 1, main_window(TERMINAL, ON_PRIMARY));
    assert!(!wm.windows[&1].floating);
}

#[test]
fn terminal_can_be_configured_to_tile_or_to_another_program() {
    let mut sys = Fake::two_monitors();
    let cfg = Config::parse(
        "[terminal]\ncommand = \"alacritty.exe\"\nwindow_exe = \"alacritty.exe\"\nfloat = false",
    )
    .unwrap();
    let mut wm = Wm::new(cfg, &mut sys);
    wm.handle_command(&mut sys, Command::OpenTerminal);
    assert_eq!(sys.launched, vec!["alacritty.exe".to_string()]);
    open(
        &mut wm,
        &mut sys,
        1,
        main_window(r"C:\tools\alacritty.exe", ON_PRIMARY),
    );
    assert!(!wm.windows[&1].floating);
    assert_eq!(sys.frame(1), AREA);
}

#[test]
fn terminal_from_the_key_gets_focus_even_if_windows_did_not_give_it() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::OpenTerminal);
    // The terminal window appears but the old window keeps the foreground,
    // as happens when a background program starts another one.
    sys.add(2, main_window(TERMINAL, ON_PRIMARY));
    wm.handle_event(&mut sys, Event::Shown(2));
    sys.now += 400;
    wm.handle_event(&mut sys, Event::Tick);
    assert_eq!(sys.fg, 2, "rtwm focuses it");
    assert_eq!(wm.focused, Some(2));
    // So alt+t acts on the terminal, not on the window that was focused before.
    wm.handle_command(&mut sys, Command::ToggleFloating);
    assert!(!wm.windows[&2].floating);
    assert!(!wm.windows[&1].floating);
}

#[test]
fn a_click_moves_the_focused_tiles_nearest_edge() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    // Window 2 has focus; its right edge is the screen's, so its left moves.
    wm.handle_command(&mut sys, Command::ResizeEdgeTo(1300));
    let (a, b) = (sys.frame(1), sys.frame(2));
    assert_eq!((b.x, b.right()), (1300, AREA.right()));
    assert_eq!(a.right() + 8, 1300, "window 1 took the space");
    // The other way round: window 1 ends where the pointer is.
    activate(&mut wm, &mut sys, 1);
    wm.handle_command(&mut sys, Command::ResizeEdgeTo(600));
    let (a, b) = (sys.frame(1), sys.frame(2));
    assert_eq!((a.x, a.right()), (AREA.x, 600));
    assert_eq!((b.x, b.right()), (608, AREA.right()));
    assert!(!wm.windows[&1].floating && !wm.windows[&2].floating);
}

#[test]
fn a_click_narrows_a_lone_tile_and_centres_it() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    assert_eq!(sys.frame(1), AREA);
    let centred = |w: i32| Rect::new(AREA.x + (AREA.w - w) / 2, AREA.y, w, AREA.h);
    // 400 px inside the right edge: that much narrower, in the middle.
    wm.handle_command(&mut sys, Command::ResizeEdgeTo(AREA.right() - 400));
    assert_eq!(sys.frame(1), centred(AREA.w - 400));
    assert!(!wm.windows[&1].floating);
    // Outside the window: it widens until its edge is under the pointer.
    wm.handle_command(&mut sys, Command::ResizeEdgeTo(AREA.right() - 100));
    assert_eq!(sys.frame(1), centred(AREA.w - 200));
    // At the screen edge it fills the area again.
    wm.handle_command(&mut sys, Command::ResizeEdgeTo(AREA.right()));
    assert_eq!(sys.frame(1), AREA);
    // A second window ends the centring, and it does not come back.
    wm.handle_command(&mut sys, Command::ResizeEdgeTo(AREA.x + 300));
    assert_eq!(sys.frame(1), centred(AREA.w - 300));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    assert_eq!(sys.frame(1).x, AREA.x);
    assert_eq!(sys.frame(2).right(), AREA.right());
    close(&mut wm, &mut sys, 2, 1);
    assert_eq!(sys.frame(1), AREA);
}

#[test]
fn a_click_resizes_a_floating_window_on_its_own() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    wm.handle_command(&mut sys, Command::ToggleFloating);
    assert!(wm.windows[&2].floating);
    let (tile, f) = (sys.frame(1), sys.frame(2));
    // 200 px inside the right edge: the window becomes that much narrower.
    wm.handle_command(&mut sys, Command::ResizeEdgeTo(f.right() - 200));
    assert_eq!(sys.frame(2), Rect { w: f.w - 200, ..f });
    // Near the left edge, that edge moves and the right one stays.
    wm.handle_command(&mut sys, Command::ResizeEdgeTo(f.x + 100));
    let g = sys.frame(2);
    assert_eq!((g.x, g.right()), (f.x + 100, f.right() - 200));
    assert_eq!((g.y, g.h), (f.y, f.h));
    // Outside the window, the nearer edge follows the pointer outwards.
    wm.handle_command(&mut sys, Command::ResizeEdgeTo(f.right()));
    assert_eq!(sys.frame(2).right(), f.right());
    // A window is never made too narrow to grab.
    sys.wins.get_mut(&2).unwrap().frame = Rect { w: 200, ..f };
    wm.handle_command(&mut sys, Command::ResizeEdgeTo(f.x + 90));
    assert_eq!(sys.frame(2), Rect::new(f.x + 80, f.y, 120, f.h));
    assert_eq!(sys.frame(1), tile, "the tiles are not involved");
}

#[test]
fn the_click_only_acts_on_the_window_in_front() {
    let (mut wm, mut sys) = setup();
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    let before = (sys.frame(1), sys.frame(2));
    // Something rtwm does not manage is in front (its own settings window).
    sys.fg = 99;
    wm.handle_command(&mut sys, Command::ResizeEdgeTo(1300));
    assert_eq!((sys.frame(1), sys.frame(2)), before);
    // A full-screen window keeps the whole monitor.
    sys.fg = 2;
    wm.handle_command(&mut sys, Command::ToggleFullscreen);
    let full = sys.frame(2);
    wm.handle_command(&mut sys, Command::ResizeEdgeTo(1300));
    assert_eq!((sys.frame(1), sys.frame(2)), (before.0, full));
}

#[test]
fn square_corners_follow_the_setting() {
    let square = || Config::parse("[general]\nsquare_corners = true").unwrap();
    let mut sys = Fake::two_monitors();
    let mut wm = Wm::new(square(), &mut sys);
    open(&mut wm, &mut sys, 1, main_window(NOTEPAD, ON_PRIMARY));
    open(&mut wm, &mut sys, 2, main_window(EDGE, ON_PRIMARY));
    assert!(sys.wins[&1].square && sys.wins[&2].square);
    // Switched off on reload, and on again.
    wm.set_config(&mut sys, Config::default());
    assert!(!sys.wins[&1].square && !sys.wins[&2].square);
    open(&mut wm, &mut sys, 3, main_window(NOTEPAD, ON_PRIMARY));
    assert!(!sys.wins[&3].square, "off means windows are left as they are");
    wm.set_config(&mut sys, square());
    assert!(sys.wins[&1].square && sys.wins[&2].square && sys.wins[&3].square);
    // Exiting hands every window back the way it was.
    wm.restore_all(&mut sys);
    assert!(sys.wins.values().all(|w| !w.square));
}

//! Window-manager state machine: monitors, layers, tiling, focus, routing.
//!
//! All operating-system access goes through the `Sys` trait, so this module is
//! pure logic and is unit-tested against a fake desktop (see `wm_tests.rs`).

use std::collections::HashMap;

use crate::classify::{classify, exe_name, Policy, WindowInfo};
use crate::config::{Config, RuleAction};
use crate::geometry::{Direction, Rect, Side};
use crate::keys::{Command, Screen, SCRATCH, TOTAL_LAYERS};
use crate::pinned::PinnedRouter;
use crate::tree::{Tree, WinId};

/// How long after a window closes an OS-chosen activation of a window on a
/// hidden layer is treated as a fallback (and undone) rather than a request.
const SUPPRESS_SWITCH_MS: u64 = 400;
/// Delay before re-applying a tile to an app that moved itself.
const REFIX_DELAY_MS: u64 = 100;
/// An app that moves itself again within this window after a fix is left alone.
const REFIX_WINDOW_MS: u64 = 1500;
/// Pixel tolerance when comparing where a window is with where it should be.
const TOLERANCE: i32 = 2;
/// How long after the terminal key a new terminal window is opened floating.
const TERMINAL_HINT_MS: u64 = 8000;
/// How long after a display change Windows may still be moving windows about
/// on its own; a tile that moves in this time is put back, never floated.
const DISPLAY_SETTLE_MS: u64 = 3000;
/// Delay before checking once more that everything is where it belongs.
const DISPLAY_RECHECK_MS: u64 = 1500;
/// The narrowest a floating window is made by the click that resizes it.
const MIN_RESIZE_WIDTH: i32 = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    /// Stable device name such as `\\.\DISPLAY3`.
    pub device: String,
    pub rect: Rect,
    pub work: Rect,
    pub primary: bool,
    pub dpi: u32,
}

/// Everything rtwm needs from the operating system.
pub trait Sys {
    fn now_ms(&self) -> u64;
    /// Properties of a window, or `None` if it no longer exists.
    fn info(&self, win: WinId) -> Option<WindowInfo>;
    /// The visible frame of a window (without invisible resize borders).
    fn frame_rect(&self, win: WinId) -> Option<Rect>;
    fn is_minimized(&self, win: WinId) -> bool;
    fn is_maximized(&self, win: WinId) -> bool;
    /// The foreground window, 0 if none.
    fn foreground(&self) -> WinId;
    /// Where the mouse pointer is, in screen coordinates.
    fn cursor_pos(&self) -> Option<(i32, i32)>;
    fn monitors(&self) -> Vec<MonitorInfo>;
    /// All top-level windows, topmost first.
    fn top_level_windows(&self) -> Vec<WinId>;
    /// Record the window's current placement so `restore` can put it back.
    fn remember(&mut self, win: WinId);
    /// Move the window so its visible frame is exactly `rect`. Returns false
    /// if the system refuses to let rtwm move this window at all (for
    /// example a window of an elevated process).
    fn set_rect(&mut self, win: WinId, rect: Rect) -> bool;
    /// Hide (`true`) or show a window without the app noticing.
    fn cloak(&mut self, win: WinId, on: bool);
    /// The monitor layout changed: make sure every hidden window is still
    /// out of sight.
    fn reseat_hidden(&mut self);
    fn focus(&mut self, win: WinId);
    /// Keep the window above all normal windows (`true`) or stop doing so.
    fn set_topmost(&mut self, win: WinId, on: bool);
    /// Give focus to the desktop so no hidden window keeps keyboard input.
    fn focus_desktop(&mut self);
    fn close(&mut self, win: WinId);
    /// Start a program (command line with arguments).
    fn launch(&mut self, command: &str);
    /// Put the window back where `remember` found it.
    fn restore(&mut self, win: WinId);
    /// Ask for the window to be drawn with square corners (`true`), or hand
    /// the choice back to the system.
    fn set_square_corners(&mut self, win: WinId, on: bool);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Shown(WinId),
    Hidden(WinId),
    Destroyed(WinId),
    Foreground(WinId),
    MinimizeStart(WinId),
    MinimizeEnd(WinId),
    MoveSizeStart(WinId),
    MoveSizeEnd(WinId),
    LocationChanged(WinId),
    /// The user pressed Win+digit; the payload is the layer index.
    WinDigit(usize),
    DisplayChanged,
    /// A timer fired; process anything that is due.
    Tick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Continue,
    Reload,
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerState {
    Empty,
    Occupied,
    Active,
}

#[derive(Debug, Clone, Default)]
pub struct Layer {
    pub tree: Tree,
    pub floating: Vec<WinId>,
    /// Last focused tiled window; new windows split it.
    pub last_focused: Option<WinId>,
    /// Direction forced for the next insert; `None` picks by aspect ratio.
    pub next_dir: Option<Direction>,
    /// Width of the layer's only tiled window, centred in the tiling area
    /// (set by the resize click). `None`: it fills the area. Dropped as soon
    /// as the layer holds any other number of tiled windows.
    pub solo_width: Option<i32>,
}

#[derive(Debug, Clone)]
pub struct Monitor {
    pub info: MonitorInfo,
    /// The numbered layers followed by the stash, which is not a view of its
    /// own: its windows are floats drawn over whichever layer is showing.
    pub layers: Vec<Layer>,
    /// The numbered layer on screen. Never the stash.
    pub active: usize,
    /// Whether the stashed windows are currently drawn on this monitor.
    pub stash_shown: bool,
}

impl Monitor {
    fn new(info: MonitorInfo) -> Self {
        Self {
            info,
            layers: vec![Layer::default(); TOTAL_LAYERS],
            active: 0,
            stash_shown: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Managed {
    pub win: WinId,
    #[allow(dead_code)] // kept for diagnostics
    pub class: String,
    pub exe: String,
    pub app_id: String,
    pub owner: WinId,
    pub monitor: usize,
    /// Device name of the monitor this window was on when that monitor went
    /// away; it goes back there when the monitor returns.
    pub home: Option<String>,
    pub layer: usize,
    pub floating: bool,
    /// Floated by the toggle key: centred and kept above the tiles.
    pub raised: bool,
    /// Filling its whole monitor at the user's request.
    pub fullscreen: bool,
    /// Where a floating window was before it went full screen.
    pub before_fullscreen: Option<Rect>,
    /// Set while the window is stashed: when it was stashed (for ordering)
    /// and whether it was tiled before, so it can go back the same way.
    pub stash: Option<(u64, bool)>,
    pub minimized: bool,
    pub cloaked: bool,
    /// The tile we last asked for.
    pub target: Option<Rect>,
    /// Where the window actually ended up after we asked (apps with a minimum
    /// size may refuse the exact tile; that is accepted, not fought).
    pub accepted: Option<Rect>,
    /// Maximized or fullscreen by the user or the app; left alone until undone.
    pub zoomed: bool,
    fixes: u8,
    last_fix: u64,
}

pub struct Wm {
    pub cfg: Config,
    policy: Policy,
    pub monitors: Vec<Monitor>,
    /// Monitors that went away (switched off, unplugged), by device name,
    /// kept so their layout can be restored when they come back.
    away: HashMap<String, Monitor>,
    /// Until this time Windows may still be rearranging after a display change.
    display_settle_until: u64,
    /// When to check once more that a display change left everything in place.
    display_recheck: Option<u64>,
    pub windows: HashMap<WinId, Managed>,
    pub focused_monitor: usize,
    pub focused: Option<WinId>,
    /// New windows waiting out the settle delay: window -> time it is due.
    pending: HashMap<WinId, u64>,
    /// Windows to re-tile after they moved themselves: window -> due time.
    refix: HashMap<WinId, u64>,
    pub router: PinnedRouter,
    suppress_switch_until: u64,
    /// Set by the terminal key: the terminal window that appears before this
    /// time opens as a centred float.
    float_terminal_until: Option<u64>,
    /// Counts stash operations so stashed windows keep their order.
    stash_seq: u64,
    dragging: Option<WinId>,
    /// Debug aid: only manage windows of this exe name.
    pub only_exe: Option<String>,
    /// Set whenever something the bar displays may have changed.
    pub changed: bool,
}

fn near(a: Rect, b: Rect) -> bool {
    (a.x - b.x).abs() <= TOLERANCE
        && (a.y - b.y).abs() <= TOLERANCE
        && (a.w - b.w).abs() <= TOLERANCE
        && (a.h - b.h).abs() <= TOLERANCE
}

impl Wm {
    pub fn new(cfg: Config, sys: &mut dyn Sys) -> Self {
        let mut router = PinnedRouter::new(
            cfg.pinned.enabled,
            cfg.pinned.hint_timeout_ms,
            cfg.route_mode()
                .unwrap_or(crate::pinned::RouteMode::FirstWindow),
        );
        router.set_overrides(cfg.pinned_overrides());
        let mut monitors: Vec<Monitor> = sys.monitors().into_iter().map(Monitor::new).collect();
        if monitors.is_empty() {
            // Headless or mid-reconfiguration: keep a placeholder so indexes stay valid.
            monitors.push(Monitor::new(MonitorInfo {
                device: "none".into(),
                rect: Rect::new(0, 0, 1920, 1080),
                work: Rect::new(0, 0, 1920, 1080),
                primary: true,
                dpi: 96,
            }));
        }
        let focused_monitor = monitors.iter().position(|m| m.info.primary).unwrap_or(0);
        Self {
            policy: cfg.policy(),
            cfg,
            monitors,
            away: HashMap::new(),
            display_settle_until: 0,
            display_recheck: None,
            windows: HashMap::new(),
            focused_monitor,
            focused: None,
            pending: HashMap::new(),
            refix: HashMap::new(),
            router,
            suppress_switch_until: 0,
            float_terminal_until: None,
            stash_seq: 0,
            dragging: None,
            only_exe: None,
            changed: true,
        }
    }

    // ----------------------------------------------------------------- queries

    pub fn primary(&self) -> usize {
        self.monitors
            .iter()
            .position(|m| m.info.primary)
            .unwrap_or(0)
    }

    /// Monitor containing the point, else the nearest one.
    pub fn monitor_at(&self, (x, y): (i32, i32)) -> usize {
        if let Some(i) = self
            .monitors
            .iter()
            .position(|m| m.info.rect.contains(x, y))
        {
            return i;
        }
        self.monitors
            .iter()
            .enumerate()
            .min_by_key(|(_, m)| {
                let (cx, cy) = m.info.rect.center();
                let (dx, dy) = ((cx - x) as i64, (cy - y) as i64);
                dx * dx + dy * dy
            })
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    /// The area tiles may occupy on a monitor.
    pub fn tiling_area(&self, mon: usize) -> Rect {
        let m = &self.monitors[mon];
        let mut area = m.info.work.shrink(self.cfg.general.outer_gap.max(0));
        if self.cfg.bar.enabled && self.cfg.bar.reserve_space {
            // The bar scales with the monitor, so the room left for it must too.
            let top = self.cfg.general.top_gap.max(0) * m.info.dpi.max(96) as i32 / 96;
            area = area.shrink_ltrb(0, top, 0, 0);
        }
        area
    }

    pub fn layer_states(&self, mon: usize) -> [LayerState; TOTAL_LAYERS] {
        let mut out = [LayerState::Empty; TOTAL_LAYERS];
        // The stash is shared: it is occupied whichever monitor holds it.
        for w in self
            .windows
            .values()
            .filter(|w| w.monitor == mon || w.layer == SCRATCH)
        {
            out[w.layer] = LayerState::Occupied;
        }
        if let Some(m) = self.monitors.get(mon) {
            out[m.active] = LayerState::Active;
            if m.stash_shown {
                out[SCRATCH] = LayerState::Active;
            }
        }
        out
    }

    /// Earliest time `Event::Tick` needs to run, if anything is waiting.
    pub fn next_deadline(&self) -> Option<u64> {
        self.pending
            .values()
            .chain(self.refix.values())
            .chain(self.display_recheck.iter())
            .copied()
            .min()
    }

    /// Whether windows of `layer` are on screen on monitor `mon`: the layer
    /// is the one showing, or it is the stash and the stash is drawn there.
    fn layer_showing(&self, mon: usize, layer: usize) -> bool {
        let m = &self.monitors[mon];
        m.active == layer || (layer == SCRATCH && m.stash_shown)
    }

    pub fn is_tiled(&self, win: WinId) -> bool {
        self.windows
            .get(&win)
            .is_some_and(|w| !w.floating && !w.minimized)
    }

    // ------------------------------------------------------------------ layout

    fn invalidate(&mut self) {
        for w in self.windows.values_mut() {
            w.target = None;
        }
    }

    /// Move every tiled window on a visible layer to its tile, touching only
    /// windows whose tile changed.
    pub fn apply(&mut self, sys: &mut dyn Sys) {
        let mut immovable: Vec<WinId> = Vec::new();
        for mi in 0..self.monitors.len() {
            let active = self.monitors[mi].active;
            self.apply_layer(sys, mi, active, &mut immovable);
        }
        if !immovable.is_empty() {
            // Windows the system will not let us move cannot hold a tile:
            // float them and lay out the rest again.
            for win in immovable {
                self.float_window(win);
            }
            self.apply(sys);
        }
    }

    /// Move the tiled windows of one layer to their tiles. Windows the system
    /// refuses to move are added to `immovable`.
    fn apply_layer(
        &mut self,
        sys: &mut dyn Sys,
        mon: usize,
        layer: usize,
        immovable: &mut Vec<WinId>,
    ) {
        let gap = self.cfg.general.inner_gap.max(0);
        let area = self.tiling_area(mon);
        let showing = self.monitors[mon].active == layer;
        let l = &mut self.monitors[mon].layers[layer];
        let mut layout = l.tree.layout(area, gap);
        match (layout.as_mut_slice(), l.solo_width) {
            ([(_, rect)], Some(w)) => {
                let w = w.min(area.w);
                *rect = Rect::new(area.x + (area.w - w) / 2, area.y, w, area.h);
            }
            ([_], None) => {}
            _ => l.solo_width = None,
        }
        for (win, rect) in layout {
            let Some(w) = self.windows.get_mut(&win) else {
                continue;
            };
            if w.fullscreen || w.target == Some(rect) {
                continue; // a full-screen window keeps its tile reserved
            }
            if !showing && w.zoomed {
                continue; // un-maximizing can wait until the layer is shown
            }
            if !sys.set_rect(win, rect) {
                immovable.push(win);
                continue;
            }
            w.target = Some(rect);
            w.accepted = sys.frame_rect(win).or(Some(rect));
            w.zoomed = false;
        }
    }

    /// Give the windows of the layers that are not showing their tiles too.
    /// Normally that waits until a layer is shown; after a display change it
    /// is done at once so no hidden window still belongs to the old layout.
    fn apply_hidden(&mut self, sys: &mut dyn Sys) {
        let mut immovable: Vec<WinId> = Vec::new();
        for mi in 0..self.monitors.len() {
            for layer in 0..TOTAL_LAYERS {
                if layer != self.monitors[mi].active {
                    self.apply_layer(sys, mi, layer, &mut immovable);
                }
            }
        }
        for win in immovable {
            self.float_window(win);
        }
    }

    fn insert_tiled(&mut self, win: WinId, mon: usize, layer: usize, target: Option<WinId>) {
        let area = self.tiling_area(mon);
        let gap = self.cfg.general.inner_gap.max(0);
        let l = &mut self.monitors[mon].layers[layer];
        let target = target
            .or(l.last_focused)
            .filter(|t| l.tree.contains(*t))
            .or_else(|| l.tree.windows().last().copied());
        // A direction chosen with the key holds for one split. The first
        // window of a layer splits nothing, so it leaves the choice standing.
        let chosen = if target.is_some() {
            l.next_dir.take()
        } else {
            l.next_dir
        };
        let dir = chosen.unwrap_or_else(|| {
            // Split the longer side of the window being halved.
            let r = target
                .and_then(|t| l.tree.rect_of(t, area, gap))
                .unwrap_or(area);
            if r.w >= r.h {
                Direction::Horizontal
            } else {
                Direction::Vertical
            }
        });
        l.tree.insert(win, target, dir);
    }

    /// Take a window out of its layer's tree or floating list.
    fn detach(&mut self, win: WinId) {
        let Some(w) = self.windows.get(&win) else {
            return;
        };
        let l = &mut self.monitors[w.monitor].layers[w.layer];
        l.tree.remove(win);
        l.floating.retain(|f| *f != win);
        if l.last_focused == Some(win) {
            l.last_focused = l.tree.windows().last().copied();
        }
    }

    /// Put a window into the layer recorded on it.
    fn attach(&mut self, win: WinId, target: Option<WinId>) {
        let Some(w) = self.windows.get(&win) else {
            return;
        };
        let (mon, layer, floating, minimized) = (w.monitor, w.layer, w.floating, w.minimized);
        if floating {
            // Already listed when a float that was adopted minimized comes back.
            let list = &mut self.monitors[mon].layers[layer].floating;
            if !list.contains(&win) {
                list.push(win);
            }
        } else if !minimized {
            self.insert_tiled(win, mon, layer, target);
        }
    }

    fn set_cloak(&mut self, sys: &mut dyn Sys, win: WinId, on: bool) {
        if let Some(w) = self.windows.get_mut(&win) {
            if w.cloaked != on {
                w.cloaked = on;
                sys.cloak(win, on);
            }
        }
    }

    /// Make every window's visibility match its layer.
    fn sync_cloaks(&mut self, sys: &mut dyn Sys) {
        // Showing a window can put it on top of the ones shown before it, so
        // the order matters: tiles first, floats over them, and the stash
        // overlay over those. Within each, the window focused last comes last.
        let mut wanted: Vec<(u8, bool, WinId, bool)> = self
            .windows
            .values()
            .map(|w| {
                let band = if w.layer == SCRATCH {
                    2
                } else if w.floating {
                    1
                } else {
                    0
                };
                let last = self.monitors[w.monitor].layers[w.layer].last_focused == Some(w.win);
                (band, last, w.win, !self.layer_showing(w.monitor, w.layer))
            })
            .collect();
        wanted.sort();
        let wanted: Vec<(WinId, bool)> = wanted
            .into_iter()
            .map(|(_, _, win, hide)| (win, hide))
            .collect();
        // Show first, then hide, so the screen is never blank in between.
        for (win, hide) in wanted.iter().filter(|(_, h)| !h) {
            self.set_cloak(sys, *win, *hide);
        }
        for (win, hide) in wanted.iter().filter(|(_, h)| *h) {
            self.set_cloak(sys, *win, *hide);
        }
    }

    /// Show `layer` on monitor `mon`.
    fn show_layer(&mut self, sys: &mut dyn Sys, mon: usize, layer: usize) {
        // The stash is an overlay, never a view.
        if layer == SCRATCH || self.monitors[mon].active == layer {
            return;
        }
        self.monitors[mon].active = layer;
        self.apply(sys); // position while still hidden
        self.sync_cloaks(sys);
        self.changed = true;
    }

    /// Focus the most sensible window on a monitor's visible layer.
    fn refocus(&mut self, sys: &mut dyn Sys, mon: usize) {
        self.focused_monitor = mon;
        let l = &self.monitors[mon].layers[self.monitors[mon].active];
        let candidate = l
            .last_focused
            .filter(|w| l.tree.contains(*w))
            .or_else(|| l.tree.windows().first().copied())
            .or_else(|| l.floating.last().copied());
        match candidate {
            Some(win) => {
                self.focused = Some(win);
                sys.focus(win);
            }
            None => {
                self.focused = None;
                sys.focus_desktop();
            }
        }
        self.changed = true;
    }

    // ---------------------------------------------------------------- managing

    /// Adopt every existing window (startup and `retile`).
    pub fn adopt_all(&mut self, sys: &mut dyn Sys) {
        let fg = sys.foreground();
        for win in sys.top_level_windows() {
            self.try_manage(sys, win, true);
        }
        if let Some(w) = self.windows.get(&fg) {
            let (m, l, floating) = (w.monitor, w.layer, w.floating);
            self.focused = Some(fg);
            self.focused_monitor = m;
            if !floating {
                self.monitors[m].layers[l].last_focused = Some(fg);
            }
            // Never hide the window the user is looking at.
            self.show_layer(sys, m, l);
        }
        self.apply(sys);
    }

    fn try_manage(&mut self, sys: &mut dyn Sys, win: WinId, adopting: bool) -> bool {
        if self.windows.contains_key(&win) {
            return false;
        }
        let Some(info) = sys.info(win) else {
            return false;
        };
        if let Some(only) = &self.only_exe {
            if exe_name(&info.exe) != *only {
                return false;
            }
        }
        let verdict = classify(&info, &self.policy);
        if verdict.is_ignore() {
            return false;
        }
        let rule = self.cfg.match_rules(&info.class, &info.exe);
        let floating = match rule.action {
            Some(RuleAction::Ignore) => return false,
            Some(RuleAction::Float) => true,
            Some(RuleAction::Tile) => false,
            None => verdict.is_float(),
        };
        let now = sys.now_ms();
        // A terminal just started with the terminal key opens floating, here,
        // regardless of where its taskbar pin would send it.
        let centre = !floating && !adopting && self.take_terminal_hint(&info.exe, now);
        let floating = floating || centre;
        let minimized = sys.is_minimized(win);
        // A minimized window has no meaningful on-screen frame; use the
        // rectangle it will restore to.
        let frame = if minimized {
            info.rect
        } else {
            sys.frame_rect(win).unwrap_or(info.rect)
        };
        let here = self.monitor_at(frame.center());
        let primary = self.primary();

        // Where does it go?
        let (mut mon, mut layer, mut follow) = (here, self.monitors[here].active, false);
        if centre {
            mon = self.focused_monitor;
            layer = self.monitors[mon].active;
        } else if floating {
            // Dialogs live with their owner; other floats stay where they opened.
            if let Some(o) = self.windows.get(&info.owner) {
                mon = o.monitor;
                layer = o.layer;
            } else if let Some(l) = rule.layer {
                layer = l;
            }
        } else if !adopting {
            mon = self.focused_monitor;
            layer = self.monitors[mon].active;
            // "Same app" means same taskbar app id when the window has one
            // (two browser profiles are different apps), else same exe.
            let name = exe_name(&info.exe);
            let has_other = if !info.app_id.is_empty() {
                self.windows
                    .values()
                    .any(|w| !w.floating && w.app_id.eq_ignore_ascii_case(&info.app_id))
            } else {
                !name.is_empty()
                    && self
                        .windows
                        .values()
                        .any(|w| !w.floating && exe_name(&w.exe) == name)
            };
            if let Some(l) = rule.layer {
                mon = primary;
                layer = l;
                follow = true;
            } else if let Some((l, _)) =
                self.router
                    .route_app(&info.app_id, &info.exe, has_other, now)
            {
                mon = primary;
                layer = l;
                follow = self.cfg.pinned.follow;
            }
        } else if self.cfg.pinned.route_existing {
            // Startup: put windows of pinned apps on their layers so the
            // desktop starts out the way it would have been built up. Every
            // window of the app goes, and the view does not jump around.
            if let Some(l) = rule.layer {
                mon = primary;
                layer = l;
            } else if let Some((l, _)) = self.router.route_app(&info.app_id, &info.exe, false, now)
            {
                mon = primary;
                layer = l;
            }
        }

        sys.remember(win);
        if self.cfg.general.square_corners {
            sys.set_square_corners(win, true);
        }
        self.windows.insert(
            win,
            Managed {
                win,
                class: info.class.clone(),
                exe: info.exe.clone(),
                app_id: info.app_id.clone(),
                owner: info.owner,
                monitor: mon,
                home: None,
                layer,
                floating,
                raised: false,
                fullscreen: false,
                before_fullscreen: None,
                stash: None,
                minimized,
                cloaked: false,
                target: None,
                accepted: None,
                zoomed: false,
                fixes: 0,
                last_fix: 0,
            },
        );
        self.attach(win, None);
        if !floating && !minimized && !adopting {
            self.monitors[mon].layers[layer].last_focused = Some(win);
        }

        if !self.layer_showing(mon, layer) {
            // The window belongs to a layer that is not showing. Follow it when
            // asked to, or when it already has the user's focus; otherwise hide it.
            // While adopting at startup the view must not change under the
            // windows still to come; `adopt_all` follows the focused one after.
            if !adopting && (follow || sys.foreground() == win) {
                if layer == SCRATCH {
                    // A dialog of a stashed window: bring the stash up with it.
                    let here = self.focused_monitor;
                    self.show_stash(sys, here);
                } else {
                    self.show_layer(sys, mon, layer);
                    self.focused_monitor = mon;
                }
            } else {
                self.set_cloak(sys, win, true);
            }
        }
        if sys.foreground() == win {
            self.focused = Some(win);
            self.focused_monitor = mon;
        }
        if centre {
            // Windows does not hand focus to a window started from the
            // background, so give it to the terminal the user just asked for.
            // Focus comes first: Windows ignores a request to keep a window
            // on top while it has never been activated.
            self.focused = Some(win);
            self.focused_monitor = mon;
            sys.focus(win);
            self.raise_centered(sys, win, 0);
        }
        self.changed = true;
        true
    }

    /// Whether a new window is the terminal the user just asked for. Uses up
    /// the request when it is.
    fn take_terminal_hint(&mut self, exe: &str, now: u64) -> bool {
        let Some(until) = self.float_terminal_until else {
            return false;
        };
        if now > until {
            self.float_terminal_until = None;
            return false;
        }
        let wanted = self.cfg.terminal.window_exe.trim();
        if !wanted.is_empty() && exe_name(exe) != exe_name(wanted) {
            return false;
        }
        self.float_terminal_until = None;
        true
    }

    /// Place a floating window centred on its monitor at the configured size
    /// and keep it above the tiles.
    fn raise_centered(&mut self, sys: &mut dyn Sys, win: WinId, offset: i32) {
        let Some(m) = self.windows.get(&win) else {
            return;
        };
        let work = self.monitors[m.monitor].info.work;
        let fw = self.cfg.floating.center_width.clamp(0.2, 1.0);
        let fh = self.cfg.floating.center_height.clamp(0.2, 1.0);
        let (w, h) = (
            (work.w as f32 * fw).round() as i32,
            (work.h as f32 * fh).round() as i32,
        );
        let rect = Rect::new(
            work.x + (work.w - w) / 2 + offset,
            work.y + (work.h - h) / 2 + offset,
            w,
            h,
        );
        if sys.set_rect(win, rect) {
            sys.set_topmost(win, true);
            if let Some(m) = self.windows.get_mut(&win) {
                m.raised = true;
            }
        }
    }

    fn unmanage(&mut self, sys: &mut dyn Sys, win: WinId) {
        self.pending.remove(&win);
        self.refix.remove(&win);
        if self.dragging == Some(win) {
            self.dragging = None;
        }
        if !self.windows.contains_key(&win) {
            return;
        }
        self.detach(win);
        let w = self.windows.remove(&win).expect("checked above");
        if self.cfg.general.square_corners {
            // No longer rtwm's to style (a window that is gone ignores this).
            sys.set_square_corners(win, false);
        }
        let now = sys.now_ms();
        // Windows will now activate the next window in z-order, which may sit on
        // a hidden layer. Treat such an activation as a fallback for a moment.
        self.suppress_switch_until = now + SUPPRESS_SWITCH_MS;
        if self.focused == Some(win) {
            self.focused = None;
            let visible = self.layer_showing(w.monitor, w.layer);
            if visible && !w.floating {
                self.refocus(sys, w.monitor);
            }
        }
        if w.stash.is_some() && !self.windows.values().any(|x| x.stash.is_some()) {
            // The last stashed window is gone: nothing left to show.
            for m in &mut self.monitors {
                m.stash_shown = false;
            }
        }
        self.apply(sys);
        self.changed = true;
    }

    /// Take a window out of full screen: a float returns to where it was, a
    /// tiled window is re-placed by the next `apply`.
    fn exit_fullscreen(&mut self, sys: &mut dyn Sys, win: WinId) {
        let Some(w) = self.windows.get_mut(&win) else {
            return;
        };
        if !w.fullscreen {
            return;
        }
        w.fullscreen = false;
        w.target = None;
        let back = w.before_fullscreen.take();
        if w.floating {
            if let Some(rect) = back {
                sys.set_rect(win, rect);
            }
        }
    }

    /// Move a window (and the dialogs it owns) to a layer of monitor `to`,
    /// which may be its own. With `follow` the view switches to that layer;
    /// without, the view stays and focus moves to the next window here.
    fn move_window_to_layer(
        &mut self,
        sys: &mut dyn Sys,
        win: WinId,
        to: usize,
        layer: usize,
        follow: bool,
    ) {
        let (mon, from) = (self.windows[&win].monitor, self.windows[&win].layer);
        if mon == to && from == layer {
            return;
        }
        self.exit_fullscreen(sys, win);
        let mut moving = vec![win];
        moving.extend(
            self.windows
                .values()
                .filter(|w| w.owner == win && w.floating)
                .map(|w| w.win),
        );
        for m in &moving {
            self.detach(*m);
            if let Some(w) = self.windows.get_mut(m) {
                w.monitor = to;
                w.layer = layer;
                w.target = None;
                w.home = None; // placed by hand: it stays here
            }
            self.attach(*m, None);
        }
        if to != mon {
            // Tiles get their place from the layout. A float is carried over
            // to the same spot of the other monitor's work area.
            let (a, b) = (self.monitors[mon].info.work, self.monitors[to].info.work);
            for m in &moving {
                if !self.windows.get(m).is_some_and(|w| w.floating) {
                    continue;
                }
                let Some(f) = sys.frame_rect(*m) else {
                    continue;
                };
                let (w, h) = (f.w.min(b.w), f.h.min(b.h));
                let x = (b.x + f.x - a.x).clamp(b.x, b.right() - w);
                let y = (b.y + f.y - a.y).clamp(b.y, b.bottom() - h);
                sys.set_rect(*m, Rect::new(x, y, w, h));
            }
        }
        if !self.windows[&win].floating {
            self.monitors[to].layers[layer].last_focused = Some(win);
        }
        if follow {
            self.show_layer(sys, to, layer);
            self.apply(sys);
            self.sync_cloaks(sys);
            self.focused = Some(win);
            self.focused_monitor = to;
            sys.focus(win);
        } else {
            self.apply(sys);
            self.sync_cloaks(sys);
            if !self.layer_showing(to, layer) && self.focused.is_some_and(|f| moving.contains(&f)) {
                self.refocus(sys, mon);
            }
        }
        self.changed = true;
    }

    /// Stashed windows, oldest first.
    fn stashed(&self) -> Vec<WinId> {
        let mut v: Vec<(u64, WinId)> = self
            .windows
            .values()
            .filter_map(|w| w.stash.map(|(seq, _)| (seq, w.win)))
            .collect();
        v.sort();
        v.into_iter().map(|(_, w)| w).collect()
    }

    /// Draw the stashed windows over whatever is showing on monitor `mon`:
    /// centred floats kept on top, the newest in front and focused. The
    /// windows underneath are not touched. Returns false if nothing is stashed.
    fn show_stash(&mut self, sys: &mut dyn Sys, mon: usize) -> bool {
        let stashed = self.stashed();
        if stashed.is_empty() {
            return false;
        }
        // Bring everything on the stash (dialogs of stashed windows too) to
        // this monitor.
        let all: Vec<WinId> = self
            .windows
            .values()
            .filter(|w| w.layer == SCRATCH)
            .map(|w| w.win)
            .collect();
        for win in all {
            if self.windows[&win].monitor != mon {
                self.detach(win);
                if let Some(w) = self.windows.get_mut(&win) {
                    w.monitor = mon;
                }
                self.attach(win, None);
            }
        }
        for m in &mut self.monitors {
            m.stash_shown = false;
        }
        self.monitors[mon].stash_shown = true;
        // Several stashed windows are stepped down and right so each title
        // bar stays reachable.
        for (i, win) in stashed.iter().enumerate() {
            self.raise_centered(sys, *win, i as i32 * 32);
        }
        self.sync_cloaks(sys);
        if let Some(front) = stashed.last().copied() {
            self.focused = Some(front);
            self.focused_monitor = mon;
            sys.focus(front);
        }
        self.changed = true;
        true
    }

    /// Put the stashed windows away again and return focus to the layer.
    fn hide_stash(&mut self, sys: &mut dyn Sys, mon: usize) {
        self.monitors[mon].stash_shown = false;
        self.sync_cloaks(sys);
        self.refocus(sys, mon);
    }

    /// Send a window (and the dialogs it owns) to the stash. It leaves the
    /// tiling and goes out of sight; the view does not change.
    fn stash_window(&mut self, sys: &mut dyn Sys, win: WinId) {
        self.exit_fullscreen(sys, win);
        let was_tiled = !self.windows[&win].floating;
        if was_tiled {
            self.float_window(win);
        }
        let mon = self.windows[&win].monitor;
        let mut moving = vec![win];
        moving.extend(
            self.windows
                .values()
                .filter(|w| w.owner == win && w.floating)
                .map(|w| w.win),
        );
        for m in &moving {
            self.detach(*m);
            if let Some(w) = self.windows.get_mut(m) {
                w.layer = SCRATCH;
                w.target = None;
                w.home = None;
            }
            self.attach(*m, None);
        }
        self.stash_seq += 1;
        let seq = self.stash_seq;
        if let Some(w) = self.windows.get_mut(&win) {
            w.stash = Some((seq, was_tiled));
        }
        if self.monitors[mon].stash_shown {
            // The stash is on screen: the window joins it in front.
            let n = self.stashed().len() as i32;
            self.raise_centered(sys, win, (n - 1) * 32);
            self.apply(sys);
            self.sync_cloaks(sys);
        } else {
            self.apply(sys);
            self.sync_cloaks(sys);
            if self.focused.is_some_and(|f| moving.contains(&f)) {
                self.refocus(sys, mon);
            }
        }
        self.changed = true;
    }

    /// Take a window out of the stash and put it on a layer of the focused
    /// monitor (`layer` = None means the one showing): tiled if it was tiled
    /// before it was stashed, otherwise still floating.
    fn unstash_window(
        &mut self,
        sys: &mut dyn Sys,
        win: WinId,
        layer: Option<usize>,
        follow: bool,
    ) {
        let Some((_, restore_tiled)) = self.windows.get_mut(&win).and_then(|w| w.stash.take())
        else {
            return;
        };
        self.exit_fullscreen(sys, win);
        let mon = self.focused_monitor;
        let layer = layer.unwrap_or(self.monitors[mon].active);
        let mut moving = vec![win];
        moving.extend(
            self.windows
                .values()
                .filter(|w| w.owner == win && w.floating && w.layer == SCRATCH)
                .map(|w| w.win),
        );
        for m in &moving {
            self.detach(*m);
            if let Some(w) = self.windows.get_mut(m) {
                w.monitor = mon;
                w.layer = layer;
                w.target = None;
                w.home = None;
            }
        }
        if restore_tiled {
            let was_raised = self.windows.get_mut(&win).is_some_and(|w| {
                w.floating = false;
                std::mem::take(&mut w.raised)
            });
            if was_raised {
                sys.set_topmost(win, false);
            }
        }
        for m in &moving {
            self.attach(*m, None);
        }
        if restore_tiled {
            self.monitors[mon].layers[layer].last_focused = Some(win);
        }
        if !self.windows.values().any(|w| w.stash.is_some()) {
            for m in &mut self.monitors {
                m.stash_shown = false;
            }
        }
        if follow {
            self.show_layer(sys, mon, layer);
        }
        self.apply(sys);
        self.sync_cloaks(sys);
        if self.layer_showing(mon, layer) {
            self.focused = Some(win);
            self.focused_monitor = mon;
            sys.focus(win);
        } else {
            self.refocus(sys, mon);
        }
        self.changed = true;
    }

    /// Stop tiling a window but keep tracking it on its layer.
    fn float_window(&mut self, win: WinId) {
        self.detach(win);
        if let Some(w) = self.windows.get_mut(&win) {
            w.floating = true;
            w.target = None;
            w.accepted = None;
        }
        self.attach(win, None);
        self.changed = true;
    }

    // ------------------------------------------------------------------ events

    pub fn handle_event(&mut self, sys: &mut dyn Sys, ev: Event) {
        match ev {
            Event::Shown(win) => {
                if !self.windows.contains_key(&win) && !self.pending.contains_key(&win) {
                    // Leave the window alone for a moment so the app can place
                    // itself and finish setting its styles.
                    self.pending
                        .insert(win, sys.now_ms() + self.cfg.floating.settle_ms as u64);
                }
            }
            Event::Hidden(win) => {
                if self.windows.get(&win).is_some_and(|w| w.cloaked) {
                    // Hiding done by rtwm itself must not drop the window.
                    if sys.info(win).is_some_and(|i| i.visible) {
                        return;
                    }
                    // The app hid it while it sat on a hidden layer (a copy
                    // dialog that finished, say). Undo rtwm's own hiding
                    // first, so the window is at home if the app shows it
                    // again.
                    self.set_cloak(sys, win, false);
                }
                self.unmanage(sys, win);
            }
            Event::Destroyed(win) => self.unmanage(sys, win),
            Event::Foreground(win) => self.on_foreground(sys, win),
            Event::MinimizeStart(win) => {
                if self.is_tiled(win) {
                    self.detach(win);
                    if let Some(w) = self.windows.get_mut(&win) {
                        w.minimized = true;
                        w.target = None;
                    }
                    self.apply(sys);
                    self.changed = true;
                }
            }
            Event::MinimizeEnd(win) => {
                if self.windows.get(&win).is_some_and(|w| w.minimized) {
                    let hidden = self.windows.get_mut(&win).is_some_and(|w| {
                        w.minimized = false;
                        w.cloaked
                    });
                    if hidden {
                        // A minimized window cannot be hidden, so it was only
                        // marked. Now that it is back, hide it for real; if the
                        // user restored it, the activation shows its layer.
                        sys.cloak(win, true);
                    }
                    self.attach(win, None);
                    self.apply(sys);
                    self.changed = true;
                }
            }
            Event::MoveSizeStart(win) => self.dragging = Some(win),
            Event::MoveSizeEnd(win) => self.on_move_size_end(sys, win),
            Event::LocationChanged(win) => self.on_location_changed(sys, win),
            Event::WinDigit(layer) => self.router.note_win_digit(layer, sys.now_ms()),
            Event::DisplayChanged => self.on_display_changed(sys),
            Event::Tick => self.on_tick(sys),
        }
    }

    fn on_tick(&mut self, sys: &mut dyn Sys) {
        let now = sys.now_ms();
        let due: Vec<WinId> = self
            .pending
            .iter()
            .filter(|(_, t)| **t <= now)
            .map(|(w, _)| *w)
            .collect();
        let mut managed_any = false;
        for win in due {
            self.pending.remove(&win);
            managed_any |= self.try_manage(sys, win, false);
        }
        let fix: Vec<WinId> = self
            .refix
            .iter()
            .filter(|(_, t)| **t <= now)
            .map(|(w, _)| *w)
            .collect();
        for win in &fix {
            self.refix.remove(win);
            if let Some(w) = self.windows.get_mut(win) {
                w.target = None;
            }
        }
        if managed_any || !fix.is_empty() {
            self.apply(sys);
        }
        if self.display_recheck.is_some_and(|t| t <= now) {
            self.display_recheck = None;
            self.recheck_after_display_change(sys);
        }
    }

    /// A moment after a display change: Windows may have moved windows on its
    /// own since. Put back any tile that is no longer where it was left and
    /// make sure the hidden windows are still out of sight.
    fn recheck_after_display_change(&mut self, sys: &mut dyn Sys) {
        if self.dragging.is_none() {
            let moved: Vec<WinId> = self
                .windows
                .values()
                .filter(|w| !w.floating && !w.minimized && !w.cloaked && !w.zoomed && !w.fullscreen)
                .filter(|w| !sys.is_maximized(w.win))
                .filter(|w| match (w.accepted, sys.frame_rect(w.win)) {
                    (Some(a), Some(f)) => !near(a, f),
                    _ => false,
                })
                .map(|w| w.win)
                .collect();
            for win in moved {
                if let Some(w) = self.windows.get_mut(&win) {
                    w.target = None;
                }
            }
            self.apply(sys);
        }
        sys.reseat_hidden();
    }

    fn on_foreground(&mut self, sys: &mut dyn Sys, win: WinId) {
        // Events are queued; ignore ones that are already out of date.
        if sys.foreground() != win {
            return;
        }
        let Some(w) = self.windows.get(&win) else {
            self.focused = None;
            return;
        };
        let (mon, layer, floating) = (w.monitor, w.layer, w.floating);
        if !self.layer_showing(mon, layer) {
            if sys.now_ms() < self.suppress_switch_until {
                // Windows picked this window only because another one closed.
                // Stay on the current layer.
                let stay = self.focused_monitor;
                self.refocus(sys, stay);
                return;
            }
            // The user activated a hidden window (taskbar, Alt-Tab, Win+N).
            if layer == SCRATCH {
                // A stashed one: draw the stash over the current view.
                let here = self.focused_monitor;
                self.show_stash(sys, here);
                sys.focus(win);
            } else {
                // Otherwise bring its layer up.
                self.show_layer(sys, mon, layer);
            }
        }
        let mon = self.windows.get(&win).map_or(mon, |w| w.monitor);
        self.focused = Some(win);
        self.focused_monitor = mon;
        if !floating {
            self.monitors[mon].layers[layer].last_focused = Some(win);
        }
        self.router.clear_hint();
        self.changed = true;
    }

    fn on_location_changed(&mut self, sys: &mut dyn Sys, win: WinId) {
        if self.dragging == Some(win) {
            return;
        }
        let Some(w) = self.windows.get(&win) else {
            return;
        };
        if w.floating || w.minimized || w.cloaked || w.fullscreen || w.target.is_none() {
            return;
        }
        if self.monitors[w.monitor].active != w.layer || sys.is_minimized(win) {
            return;
        }
        let Some(frame) = sys.frame_rect(win) else {
            return;
        };
        let mon_rect = self.monitors[self.monitor_at(frame.center())].info.rect;
        let fullscreen = frame.w >= mon_rect.w && frame.h >= mon_rect.h;
        let now = sys.now_ms();
        let on_self_move_float = self.cfg.floating.on_self_move == "float";
        // Right after a display change it is Windows moving things, not the app.
        let settling = now < self.display_settle_until;
        let w = self.windows.get_mut(&win).expect("checked above");
        if sys.is_maximized(win) || fullscreen {
            // Maximize and fullscreen are the user's call; leave them be.
            w.zoomed = true;
            return;
        }
        if w.zoomed {
            // Back from maximize/fullscreen: return to the tile.
            w.zoomed = false;
            w.target = None;
            self.apply(sys);
            return;
        }
        if w.accepted.is_some_and(|a| near(a, frame)) {
            return;
        }
        // The app moved or resized itself.
        if !settling && w.fixes >= 1 && now.saturating_sub(w.last_fix) < REFIX_WINDOW_MS {
            // It did so again right after being put back: stop fighting.
            if on_self_move_float {
                self.float_window(win);
                self.apply(sys);
            } else {
                w.accepted = Some(frame);
            }
        } else {
            w.fixes = 1;
            w.last_fix = now;
            self.refix.insert(win, now + REFIX_DELAY_MS);
        }
    }

    /// The user finished dragging or resizing a window with the mouse.
    fn on_move_size_end(&mut self, sys: &mut dyn Sys, win: WinId) {
        self.dragging = None;
        let Some(w) = self.windows.get(&win) else {
            return;
        };
        if w.minimized {
            return;
        }
        let (mon, layer, floating) = (w.monitor, w.layer, w.floating);
        let Some(frame) = sys.frame_rect(win) else {
            return;
        };
        // The window lands on the monitor the pointer let go of it on. Its
        // centre can still be on the old one, and an app that rescales as it
        // crosses to a monitor of another scale changes size on the way.
        let drop = sys.cursor_pos().unwrap_or(frame.center());
        let tmon = self.monitor_at(drop);
        if floating {
            // A float stays where it was dropped; it only changes monitor.
            if tmon != mon && layer != SCRATCH {
                let tlayer = self.monitors[tmon].active;
                self.detach(win);
                if let Some(w) = self.windows.get_mut(&win) {
                    w.monitor = tmon;
                    w.layer = tlayer;
                    w.home = None;
                }
                self.attach(win, None);
                self.focused_monitor = tmon;
                self.changed = true;
            }
            return;
        }
        // Dragging a full-screen window takes it out of full screen.
        if let Some(w) = self.windows.get_mut(&win) {
            w.fullscreen = false;
        }
        let accepted = self.windows[&win].accepted.unwrap_or(frame);
        let (dw, dh) = (frame.w - accepted.w, frame.h - accepted.h);
        if tmon == mon && (dw.abs() > 4 || dh.abs() > 4) {
            // Resized by an edge: move the matching split instead of floating.
            let area = self.tiling_area(mon);
            let tree = &mut self.monitors[mon].layers[layer].tree;
            if dw.abs() > 4 && area.w > 0 {
                tree.resize(win, Direction::Horizontal, dw as f32 / area.w as f32);
            }
            if dh.abs() > 4 && area.h > 0 {
                tree.resize(win, Direction::Vertical, dh as f32 / area.h as f32);
            }
        } else {
            // Moved: drop it onto the tile under the pointer. Without a
            // pointer position that is the tile under the window's centre.
            let tlayer = self.monitors[tmon].active;
            let area = self.tiling_area(tmon);
            let gap = self.cfg.general.inner_gap.max(0);
            let under = self.monitors[tmon].layers[tlayer]
                .tree
                .layout(area, gap)
                .into_iter()
                .find(|(w, r)| *w != win && r.contains(drop.0, drop.1))
                .map(|(w, _)| w);
            if tmon == mon && tlayer == layer {
                if let Some(other) = under {
                    self.monitors[mon].layers[layer].tree.swap(win, other);
                }
            } else {
                self.detach(win);
                if let Some(w) = self.windows.get_mut(&win) {
                    w.monitor = tmon;
                    w.layer = tlayer;
                    w.home = None;
                }
                self.attach(win, under);
                self.monitors[tmon].layers[tlayer].last_focused = Some(win);
                self.focused_monitor = tmon;
            }
        }
        if let Some(w) = self.windows.get_mut(&win) {
            w.target = None; // it is not where its tile is, so always re-place it
        }
        self.apply(sys);
        self.changed = true;
    }

    fn on_display_changed(&mut self, sys: &mut dyn Sys) {
        let infos = sys.monitors();
        if infos.is_empty() {
            return;
        }
        let now = sys.now_ms();
        let mut old: Vec<Option<Monitor>> = std::mem::take(&mut self.monitors)
            .into_iter()
            .map(Some)
            .collect();
        let mut index_map: HashMap<usize, usize> = HashMap::new();
        let mut new: Vec<Monitor> = Vec::with_capacity(infos.len());
        // Indexes (in `new`) of monitors that were away and are back.
        let mut returned: Vec<usize> = Vec::new();
        for info in infos {
            let found = old
                .iter()
                .position(|m| m.as_ref().is_some_and(|m| m.info.device == info.device));
            match found {
                Some(i) => {
                    let mut m = old[i].take().expect("position found Some");
                    m.info = info;
                    index_map.insert(i, new.len());
                    new.push(m);
                }
                None => match self.away.remove(&info.device) {
                    Some(mut m) => {
                        m.info = info;
                        returned.push(new.len());
                        new.push(m);
                    }
                    None => new.push(Monitor::new(info)),
                },
            }
        }
        // Monitors that went away (a monitor switched off counts): keep their
        // layout for when they return, and note on each window where it
        // belongs. The stash is shared between monitors, so it has no home.
        let mut orphans: Vec<WinId> = Vec::new();
        for (i, m) in old.into_iter().enumerate() {
            let Some(m) = m else { continue };
            for l in &m.layers {
                orphans.extend(l.tree.windows());
                orphans.extend(l.floating.iter().copied());
            }
            for w in self
                .windows
                .values_mut()
                .filter(|w| w.monitor == i && w.layer != SCRATCH)
            {
                // A window already waiting for an earlier monitor keeps waiting for that one.
                w.home.get_or_insert_with(|| m.info.device.clone());
            }
            self.away.insert(m.info.device.clone(), m);
        }
        orphans.retain(|w| self.windows.contains_key(w));
        self.monitors = new;
        let primary = self.primary();
        // Meanwhile those windows live on the primary, same layer.
        for w in self.windows.values_mut() {
            w.monitor = index_map.get(&w.monitor).copied().unwrap_or(primary);
        }
        for win in &orphans {
            self.attach(*win, None);
        }
        for mi in returned {
            self.restore_monitor(mi);
        }
        self.focused_monitor = self
            .focused
            .and_then(|f| self.windows.get(&f))
            .map(|w| w.monitor)
            .unwrap_or(primary);
        self.invalidate();
        // Never hide the window the user is looking at.
        if let Some(w) = self
            .focused
            .filter(|f| orphans.contains(f))
            .and_then(|f| self.windows.get(&f))
        {
            let (m, l, minimized) = (w.monitor, w.layer, w.minimized);
            if !minimized {
                self.show_layer(sys, m, l);
            }
        }
        self.apply(sys);
        self.apply_hidden(sys);
        self.refit_untiled(sys);
        self.sync_cloaks(sys);
        sys.reseat_hidden();
        // Windows goes on rearranging for a moment after a monitor returns.
        self.display_settle_until = now + DISPLAY_SETTLE_MS;
        self.display_recheck = Some(now + DISPLAY_RECHECK_MS);
        self.changed = true;
    }

    /// A monitor that was away is back as `self.monitors[mi]`, with the layout
    /// it had when it left. Bring back the windows that were on it then and
    /// have not been placed elsewhere by hand since.
    fn restore_monitor(&mut self, mi: usize) {
        let device = self.monitors[mi].info.device.clone();
        let members: Vec<WinId> = self
            .windows
            .values()
            .filter(|w| w.home.as_deref() == Some(device.as_str()))
            .map(|w| w.win)
            .collect();
        // Out of the monitor they waited on.
        for win in &members {
            self.detach(*win);
            if let Some(w) = self.windows.get_mut(win) {
                w.monitor = mi;
                w.home = None;
                w.target = None;
            }
        }
        // The saved layout may name windows that closed, moved on, or were
        // floated or tiled in the meantime: keep only what still fits.
        let windows = &self.windows;
        let m = &mut self.monitors[mi];
        m.stash_shown = false;
        for (li, l) in m.layers.iter_mut().enumerate() {
            let fits = |win: &WinId, floating: bool| {
                li != SCRATCH
                    && members.contains(win)
                    && windows.get(win).is_some_and(|w| {
                        w.layer == li && w.floating == floating && (floating || !w.minimized)
                    })
            };
            for win in l.tree.windows() {
                if !fits(&win, false) {
                    l.tree.remove(win);
                }
            }
            l.floating.retain(|win| fits(win, true));
            if l.last_focused.is_some_and(|f| !l.tree.contains(f)) {
                l.last_focused = l.tree.windows().last().copied();
            }
        }
        for win in &members {
            let layer = self.windows[win].layer;
            let l = &self.monitors[mi].layers[layer];
            if !l.tree.contains(*win) && !l.floating.contains(win) {
                self.attach(*win, None);
            }
        }
    }

    /// After a display change: full-screen windows fill their monitor as it
    /// is now, and a floating window left outside every monitor comes back
    /// onto its own.
    fn refit_untiled(&mut self, sys: &mut dyn Sys) {
        let list: Vec<(WinId, usize, bool)> = self
            .windows
            .values()
            .filter(|w| !w.minimized && (w.fullscreen || w.floating))
            .map(|w| (w.win, w.monitor, w.fullscreen))
            .collect();
        for (win, mon, fullscreen) in list {
            if fullscreen {
                sys.set_rect(win, self.monitors[mon].info.rect);
                continue;
            }
            let Some(frame) = sys.frame_rect(win) else {
                continue;
            };
            let (cx, cy) = frame.center();
            if self.monitors.iter().any(|m| m.info.rect.contains(cx, cy)) {
                continue;
            }
            let work = self.monitors[mon].info.work;
            let (w, h) = (frame.w.min(work.w), frame.h.min(work.h));
            let x = frame.x.clamp(work.x, work.right() - w);
            let y = frame.y.clamp(work.y, work.bottom() - h);
            sys.set_rect(win, Rect::new(x, y, w, h));
        }
    }

    // ---------------------------------------------------------------- commands

    /// Monitor indexes ordered left to right, then top to bottom.
    fn monitor_order(&self) -> Vec<usize> {
        let mut idx: Vec<usize> = (0..self.monitors.len()).collect();
        idx.sort_by_key(|i| (self.monitors[*i].info.rect.x, self.monitors[*i].info.rect.y));
        idx
    }

    /// The window a "move the focused window" command acts on: the focused
    /// one, else the foreground window if rtwm manages it.
    fn window_to_move(&self, sys: &dyn Sys) -> Option<WinId> {
        let win = self
            .focused
            .filter(|w| self.windows.contains_key(w))
            .or_else(|| Some(sys.foreground()).filter(|w| self.windows.contains_key(w)));
        if win.is_none() {
            crate::log!(
                "no window to move: the foreground window {:#x} is not managed",
                sys.foreground()
            );
        }
        win
    }

    /// The monitor a screen role stands for with the monitors as they are.
    fn screen_monitor(&self, screen: Screen) -> usize {
        let primary = self
            .monitors
            .iter()
            .position(|m| m.info.primary)
            .unwrap_or(0);
        match screen {
            Screen::Primary => primary,
            Screen::Secondary => self
                .monitor_order()
                .into_iter()
                .find(|i| *i != primary)
                .unwrap_or(primary),
        }
    }

    fn monitor_step(&self, from: usize, step: i32) -> usize {
        let order = self.monitor_order();
        let pos = order.iter().position(|i| *i == from).unwrap_or(0) as i32;
        order[(pos + step).rem_euclid(order.len() as i32) as usize]
    }

    /// The monitor lying on `side` of monitor `from`, if any.
    fn monitor_on_side(&self, from: usize, side: Side) -> Option<usize> {
        let a = self.monitors[from].info.rect;
        self.monitors
            .iter()
            .enumerate()
            .filter(|(i, m)| {
                let b = m.info.rect;
                *i != from
                    && match side {
                        Side::Left => b.right() <= a.x && a.overlap_y(&b) > 0,
                        Side::Right => b.x >= a.right() && a.overlap_y(&b) > 0,
                        Side::Up => b.bottom() <= a.y && a.overlap_x(&b) > 0,
                        Side::Down => b.y >= a.bottom() && a.overlap_x(&b) > 0,
                    }
            })
            .min_by_key(|(_, m)| {
                let b = m.info.rect;
                match side {
                    Side::Left => a.x - b.right(),
                    Side::Right => b.x - a.right(),
                    Side::Up => a.y - b.bottom(),
                    Side::Down => b.y - a.bottom(),
                }
            })
            .map(|(i, _)| i)
    }

    /// Move a tiled window to another monitor's visible layer.
    fn send_to_monitor(&mut self, sys: &mut dyn Sys, win: WinId, target: usize) {
        if !self.is_tiled(win) || self.windows[&win].monitor == target {
            return;
        }
        self.exit_fullscreen(sys, win);
        self.detach(win);
        let layer = self.monitors[target].active;
        if let Some(w) = self.windows.get_mut(&win) {
            w.monitor = target;
            w.layer = layer;
            w.target = None;
            w.home = None;
        }
        self.attach(win, None);
        self.monitors[target].layers[layer].last_focused = Some(win);
        self.apply(sys);
        self.focused = Some(win);
        self.focused_monitor = target;
        sys.focus(win);
        self.changed = true;
    }

    pub fn handle_command(&mut self, sys: &mut dyn Sys, cmd: Command) -> Outcome {
        match cmd {
            Command::Reload => return Outcome::Reload,
            Command::Exit => return Outcome::Exit,
            Command::FocusWorkspace(layer) => {
                self.router.clear_hint();
                let mon = self.focused_monitor;
                self.show_layer(sys, mon, layer);
                self.refocus(sys, mon);
            }
            Command::MoveToWorkspace(layer) => {
                self.router.clear_hint();
                if let Some(win) = self.window_to_move(sys) {
                    if self.windows[&win].stash.is_some() {
                        // Out of the stash, onto that layer.
                        self.unstash_window(sys, win, Some(layer), true);
                    } else if self.windows[&win].layer != SCRATCH {
                        let mon = self.windows[&win].monitor;
                        self.move_window_to_layer(sys, win, mon, layer, true);
                    }
                }
            }
            Command::FocusLayerOn(screen, layer) => {
                self.router.clear_hint();
                let mon = self.screen_monitor(screen);
                self.show_layer(sys, mon, layer);
                self.refocus(sys, mon);
            }
            Command::MoveToLayerOn(screen, layer) => {
                self.router.clear_hint();
                let mon = self.screen_monitor(screen);
                if let Some(win) = self.window_to_move(sys) {
                    if self.windows[&win].stash.is_some() {
                        // Out of the stash, onto that layer of that screen.
                        self.focused_monitor = mon;
                        self.unstash_window(sys, win, Some(layer), true);
                    } else if self.windows[&win].layer != SCRATCH {
                        self.move_window_to_layer(sys, win, mon, layer, true);
                    }
                }
            }
            Command::FocusLayerAt(mon, layer) => {
                self.router.clear_hint();
                if mon < self.monitors.len() && layer < SCRATCH {
                    self.show_layer(sys, mon, layer);
                    self.refocus(sys, mon);
                }
            }
            Command::ToggleScratch | Command::ToggleScratchAt(_) => {
                self.router.clear_hint();
                let mon = match cmd {
                    Command::ToggleScratchAt(mon) if mon < self.monitors.len() => mon,
                    _ => self.focused_monitor,
                };
                if self.monitors[mon].stash_shown {
                    self.hide_stash(sys, mon);
                } else {
                    self.show_stash(sys, mon);
                }
            }
            Command::MoveToScratch => {
                self.router.clear_hint();
                if let Some(win) = self.focused.filter(|w| self.windows.contains_key(w)) {
                    if self.windows[&win].stash.is_some() {
                        // The same key brings a stashed window back to the
                        // layer that is showing.
                        self.unstash_window(sys, win, None, false);
                    } else if self.windows[&win].layer != SCRATCH {
                        self.stash_window(sys, win);
                    }
                }
            }
            Command::ToggleFullscreen => {
                let Some(win) = self.focused.filter(|w| self.windows.contains_key(w)) else {
                    return Outcome::Continue;
                };
                if self.windows[&win].fullscreen {
                    self.exit_fullscreen(sys, win);
                    self.apply(sys);
                } else if !self.windows[&win].minimized {
                    let (mon, floating) = (self.windows[&win].monitor, self.windows[&win].floating);
                    // The whole monitor, not just the work area.
                    let rect = self.monitors[mon].info.rect;
                    let before = if floating { sys.frame_rect(win) } else { None };
                    if sys.set_rect(win, rect) {
                        if let Some(w) = self.windows.get_mut(&win) {
                            w.fullscreen = true;
                            w.before_fullscreen = before;
                            w.zoomed = false;
                        }
                    }
                }
                self.changed = true;
            }
            Command::ToggleDirection => {
                let mon = self.focused_monitor;
                let active = self.monitors[mon].active;
                let flipped = self
                    .focused
                    .filter(|w| self.is_tiled(*w))
                    .is_some_and(|w| self.monitors[mon].layers[active].tree.flip_parent(w));
                if flipped {
                    self.apply(sys);
                } else {
                    // Nothing to flip yet: choose how the next window will split.
                    let l = &mut self.monitors[mon].layers[active];
                    l.next_dir = Some(match l.next_dir {
                        Some(d) => d.flipped(),
                        None => Direction::Vertical,
                    });
                }
            }
            Command::Focus(side) => {
                let mon = self.focused_monitor;
                let active = self.monitors[mon].active;
                let area = self.tiling_area(mon);
                let gap = self.cfg.general.inner_gap.max(0);
                let neighbor = self.focused.filter(|w| self.is_tiled(*w)).and_then(|w| {
                    self.monitors[mon].layers[active]
                        .tree
                        .neighbor(w, side, area, gap)
                });
                if let Some(n) = neighbor {
                    self.focused = Some(n);
                    self.monitors[mon].layers[active].last_focused = Some(n);
                    sys.focus(n);
                } else if let Some(other) = self.monitor_on_side(mon, side) {
                    self.refocus(sys, other);
                }
            }
            Command::Cycle(step) => {
                let mon = self.focused_monitor;
                let l = &self.monitors[mon].layers[self.monitors[mon].active];
                let mut order = l.tree.windows();
                order.extend(l.floating.iter().copied());
                if self.monitors[mon].stash_shown {
                    order.extend(self.monitors[mon].layers[SCRATCH].floating.iter().copied());
                }
                if !order.is_empty() {
                    let next = match self
                        .focused
                        .and_then(|f| order.iter().position(|w| *w == f))
                    {
                        Some(i) => order[(i as i32 + step).rem_euclid(order.len() as i32) as usize],
                        None => order[0],
                    };
                    self.focused = Some(next);
                    if self.is_tiled(next) {
                        let active = self.monitors[mon].active;
                        self.monitors[mon].layers[active].last_focused = Some(next);
                    }
                    sys.focus(next);
                    self.changed = true;
                }
            }
            Command::Move(side) => {
                let mon = self.focused_monitor;
                let active = self.monitors[mon].active;
                let area = self.tiling_area(mon);
                let gap = self.cfg.general.inner_gap.max(0);
                let Some(win) = self.focused.filter(|w| self.is_tiled(*w)) else {
                    return Outcome::Continue;
                };
                if let Some(n) = self.monitors[mon].layers[active]
                    .tree
                    .neighbor(win, side, area, gap)
                {
                    self.monitors[mon].layers[active].tree.swap(win, n);
                    self.apply(sys);
                } else if let Some(other) = self.monitor_on_side(mon, side) {
                    self.send_to_monitor(sys, win, other);
                }
            }
            Command::ToggleFloating => {
                let Some(win) = self.focused.filter(|w| self.windows.contains_key(w)) else {
                    return Outcome::Continue;
                };
                if let Some((seq, _)) = self.windows[&win].stash {
                    // A stashed window: into the tiling of the layer showing.
                    if let Some(w) = self.windows.get_mut(&win) {
                        w.stash = Some((seq, true));
                    }
                    self.unstash_window(sys, win, None, false);
                    return Outcome::Continue;
                }
                self.exit_fullscreen(sys, win);
                if self.windows[&win].floating {
                    // Back into the tiling.
                    self.detach(win);
                    let was_raised = self.windows.get_mut(&win).is_some_and(|w| {
                        w.floating = false;
                        w.target = None;
                        std::mem::take(&mut w.raised)
                    });
                    if was_raised {
                        sys.set_topmost(win, false);
                    }
                    self.attach(win, None);
                    let (m, l) = (self.windows[&win].monitor, self.windows[&win].layer);
                    self.monitors[m].layers[l].last_focused = Some(win);
                } else {
                    // Out of the tiling: centred on its monitor, above the tiles.
                    self.float_window(win);
                    self.raise_centered(sys, win, 0);
                }
                self.apply(sys);
                self.changed = true;
            }
            Command::OpenTerminal => {
                let command = self.cfg.terminal.command.clone();
                sys.launch(&command);
                if self.cfg.terminal.float {
                    self.float_terminal_until = Some(sys.now_ms() + TERMINAL_HINT_MS);
                }
            }
            Command::Close => {
                if let Some(win) = self.focused.filter(|w| self.windows.contains_key(w)) {
                    sys.close(win);
                }
            }
            Command::FocusMonitor(step) => {
                let target = self.monitor_step(self.focused_monitor, step);
                self.refocus(sys, target);
            }
            Command::MoveToMonitor(step) => {
                if let Some(win) = self.focused.filter(|w| self.is_tiled(*w)) {
                    let target = self.monitor_step(self.windows[&win].monitor, step);
                    self.send_to_monitor(sys, win, target);
                }
            }
            Command::Retile => {
                // Start from what is really there: the monitors as they are
                // now, every layer laid out, hidden windows out of sight.
                self.invalidate();
                self.on_display_changed(sys);
                self.adopt_all(sys);
                self.sync_cloaks(sys);
            }
            Command::Balance => {
                let mon = self.focused_monitor;
                let active = self.monitors[mon].active;
                self.monitors[mon].layers[active].tree.balance();
                self.apply(sys);
            }
            Command::Resize(dir, delta) => {
                if let Some(win) = self.focused.filter(|w| self.is_tiled(*w)) {
                    let (m, l) = (self.windows[&win].monitor, self.windows[&win].layer);
                    self.monitors[m].layers[l].tree.resize(win, dir, delta);
                    self.apply(sys);
                }
            }
            Command::ResizeEdgeTo(x) => self.resize_edge_to(sys, x),
        }
        Outcome::Continue
    }

    /// Move the focused window's nearest left or right edge to the screen
    /// position `x`. A tiled window trades the space with its neighbour; a
    /// floating one is resized on its own.
    fn resize_edge_to(&mut self, sys: &mut dyn Sys, x: i32) {
        let Some(win) = self.focused else {
            return;
        };
        let Some(w) = self.windows.get(&win) else {
            return;
        };
        let (mon, layer, floating) = (w.monitor, w.layer, w.floating);
        // Only the window the user is looking at: `focused` is not updated
        // while one of rtwm's own windows (or the desktop) is in front.
        if sys.foreground() != win
            || w.fullscreen
            || w.minimized
            || w.zoomed
            || sys.is_maximized(win)
            || !self.layer_showing(mon, layer)
        {
            return;
        }
        if floating {
            let Some(f) = sys.frame_rect(win) else {
                return;
            };
            let (left, right) = if (x - f.x).abs() < (x - f.right()).abs() {
                (x.min(f.right() - MIN_RESIZE_WIDTH), f.right())
            } else {
                (f.x, x.max(f.x + MIN_RESIZE_WIDTH))
            };
            sys.set_rect(win, Rect::new(left, f.y, right - left, f.h));
        } else {
            let area = self.tiling_area(mon);
            let gap = self.cfg.general.inner_gap.max(0);
            let target = w.target;
            let l = &mut self.monitors[mon].layers[layer];
            if l.tree.set_edge_x(win, area, gap, x) {
                self.apply(sys);
            } else if l.tree.layout(area, gap).len() == 1 {
                // The only tile has no neighbour to trade with: it takes the
                // new width and stays centred. A click inside it moves the
                // nearer edge to the pointer before centring; a click outside
                // widens it until its edge is under the pointer.
                let cur = target.unwrap_or(area);
                let width = if x >= cur.x && x <= cur.right() {
                    (x - cur.x).max(cur.right() - x)
                } else {
                    2 * (x - (area.x + area.w / 2)).abs()
                };
                l.solo_width = (width < area.w).then_some(width.max(MIN_RESIZE_WIDTH));
                self.apply(sys);
            }
        }
    }

    // ------------------------------------------------------- config / shutdown

    /// Swap in a new configuration (reload).
    pub fn set_config(&mut self, sys: &mut dyn Sys, cfg: Config) {
        self.policy = cfg.policy();
        self.router.enabled = cfg.pinned.enabled;
        self.router.hint_timeout_ms = cfg.pinned.hint_timeout_ms;
        if let Ok(mode) = cfg.route_mode() {
            self.router.mode = mode;
        }
        self.router.set_overrides(cfg.pinned_overrides());
        let square = cfg.general.square_corners;
        if square != self.cfg.general.square_corners {
            for win in self.windows.keys() {
                sys.set_square_corners(*win, square);
            }
        }
        self.cfg = cfg;
        self.invalidate();
        self.apply(sys);
        self.changed = true;
    }

    /// Show every window again and put tiled ones back where they were found.
    pub fn restore_all(&mut self, sys: &mut dyn Sys) {
        let wins: Vec<WinId> = self.windows.keys().copied().collect();
        for win in wins {
            self.set_cloak(sys, win, false);
            if self
                .windows
                .get_mut(&win)
                .is_some_and(|w| std::mem::take(&mut w.raised))
            {
                sys.set_topmost(win, false);
            }
            if self.cfg.general.square_corners {
                sys.set_square_corners(win, false);
            }
            sys.restore(win);
        }
    }
}

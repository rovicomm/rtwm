//! Pinned-app routing: the app pinned at taskbar position N opens on layer N of
//! the primary monitor.
//!
//! Two sources feed the decision:
//!  1. A launch hint recorded when the user presses Win+N. The next new main
//!     window that appears before the hint expires is sent to layer N.
//!  2. A map from app to layer built from the taskbar pin order (best
//!     effort), plus user overrides from the config and apps learned from
//!     hints. Apps are identified by their taskbar app id when the window has
//!     one (so two Edge profiles pinned separately stay separate), otherwise
//!     by exe name.
//!
//! This module is pure logic; the taskbar enumeration lives in
//! `platform::taskbar`.

use std::collections::HashMap;

use crate::classify::exe_name;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteMode {
    /// Only the first window of an app is routed; later ones open where you are.
    FirstWindow,
    /// Every new window of a pinned app is routed.
    AllWindows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteSource {
    Hint,
    Override,
    PinOrder,
}

/// One app button on the taskbar, in position order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pin {
    /// Taskbar app id (AppUserModelID), may be empty.
    pub app_id: String,
    /// Exe the button launches, when it could be worked out.
    pub exe: Option<String>,
    /// Pinned by the user (as opposed to merely running right now).
    pub pinned: bool,
}

#[derive(Debug, Clone)]
pub struct PinnedRouter {
    pub enabled: bool,
    pub hint_timeout_ms: u64,
    pub mode: RouteMode,
    hint: Option<(usize, u64)>,
    /// exe name (lower-case) -> layer index, from config.
    overrides: HashMap<String, usize>,
    /// exe name -> layer index, from the taskbar pin order.
    pin_order: HashMap<String, usize>,
    /// app id (lower-case) -> layer index, from the taskbar pin order.
    pin_ids: HashMap<String, usize>,
    /// app id or exe name -> layer index, learned when a hint was consumed.
    learned: HashMap<String, usize>,
}

impl PinnedRouter {
    pub fn new(enabled: bool, hint_timeout_ms: u64, mode: RouteMode) -> Self {
        Self {
            enabled,
            hint_timeout_ms,
            mode,
            hint: None,
            overrides: HashMap::new(),
            pin_order: HashMap::new(),
            pin_ids: HashMap::new(),
            learned: HashMap::new(),
        }
    }

    pub fn set_overrides(&mut self, overrides: impl IntoIterator<Item = (String, usize)>) {
        self.overrides = overrides
            .into_iter()
            .map(|(k, v)| (exe_name(&k), v))
            .collect();
    }

    /// Replace the pin map from exe paths only: `exes[i]` is what position
    /// `i` launches, `None` where unknown (the position still counts).
    #[cfg(test)]
    pub fn set_pin_order(&mut self, exes: &[Option<String>]) {
        let pins: Vec<Pin> = exes
            .iter()
            .map(|e| Pin {
                app_id: String::new(),
                exe: e.clone(),
                pinned: true,
            })
            .collect();
        self.set_pins(&pins);
    }

    /// Replace the pin map. `pins` is every taskbar button in position order;
    /// only pinned ones are routed, but all of them count for numbering.
    /// Positions beyond the tenth are ignored.
    pub fn set_pins(&mut self, pins: &[Pin]) {
        self.pin_order.clear();
        self.pin_ids.clear();
        for (pos, pin) in pins.iter().enumerate().take(10) {
            if !pin.pinned {
                continue;
            }
            if !pin.app_id.is_empty() {
                self.pin_ids.entry(pin.app_id.to_lowercase()).or_insert(pos);
            }
            if let Some(exe) = &pin.exe {
                let name = exe_name(exe);
                if !name.is_empty() {
                    // First occurrence wins if an exe is pinned twice.
                    self.pin_order.entry(name).or_insert(pos);
                }
            }
        }
    }

    /// Number of apps the pin map can route.
    pub fn pin_count(&self) -> usize {
        self.pin_ids.len().max(self.pin_order.len())
    }

    /// The user pressed Win+digit. `layer` is the layer index (0..9).
    pub fn note_win_digit(&mut self, layer: usize, now_ms: u64) {
        if self.enabled {
            self.hint = Some((layer, now_ms));
        }
    }

    /// Drop any pending hint (timeout, or the user did something else).
    pub fn clear_hint(&mut self) {
        self.hint = None;
    }

    pub fn active_hint(&self, now_ms: u64) -> Option<usize> {
        match self.hint {
            Some((layer, at)) if now_ms.saturating_sub(at) <= self.hint_timeout_ms => Some(layer),
            _ => None,
        }
    }

    /// Decide the layer for a new main window, or `None` to use the focused
    /// layer. `has_other_window` says whether the same app already has a
    /// managed window. Consumes the hint when it is used.
    #[cfg(test)]
    pub fn route(
        &mut self,
        exe: &str,
        has_other_window: bool,
        now_ms: u64,
    ) -> Option<(usize, RouteSource)> {
        self.route_app("", exe, has_other_window, now_ms)
    }

    /// Like `route`, with the window's taskbar app id when it has one.
    pub fn route_app(
        &mut self,
        app_id: &str,
        exe: &str,
        has_other_window: bool,
        now_ms: u64,
    ) -> Option<(usize, RouteSource)> {
        if !self.enabled {
            return None;
        }
        let name = exe_name(exe);
        let id = app_id.to_lowercase();
        let key = if !id.is_empty() {
            id.clone()
        } else {
            name.clone()
        };
        if let Some(layer) = self.active_hint(now_ms) {
            self.hint = None;
            if !key.is_empty() {
                self.learned.insert(key, layer);
            }
            return Some((layer, RouteSource::Hint));
        }
        self.hint = None; // expired
        if key.is_empty() {
            return None;
        }
        if self.mode == RouteMode::FirstWindow && has_other_window {
            return None;
        }
        if let Some(&layer) = self.overrides.get(&name) {
            return Some((layer, RouteSource::Override));
        }
        if !id.is_empty() {
            if let Some(&layer) = self.pin_ids.get(&id) {
                return Some((layer, RouteSource::PinOrder));
            }
        }
        if let Some(&layer) = self.pin_order.get(&name) {
            return Some((layer, RouteSource::PinOrder));
        }
        if let Some(&layer) = self.learned.get(&key) {
            return Some((layer, RouteSource::PinOrder));
        }
        None
    }
}

/// The exe a taskbar app id points at, when the id is a path (desktop apps
/// without an explicit id are identified by their exe path).
pub fn exe_from_app_id(app_id: &str) -> Option<String> {
    let id = app_id.trim();
    if id.to_ascii_lowercase().ends_with(".exe") {
        Some(id.to_string())
    } else {
        None
    }
}

/// Taskbar button names end in " pinned" for pinned apps (English Windows).
pub fn button_is_pinned(name: &str) -> bool {
    name.trim_end().to_lowercase().ends_with("pinned")
}

/// Match a taskbar button's accessible name to a pinned shortcut.
///
/// Button names look like `Microsoft Edge`, `Microsoft Edge - 2 running
/// windows` or `File Explorer pinned`. `shortcuts` holds (base name of the
/// .lnk file, target exe). The longest shortcut name that prefixes the button
/// name wins.
pub fn match_button_to_shortcut<'a>(
    button_name: &str,
    shortcuts: &'a [(String, String)],
) -> Option<&'a str> {
    let button = button_name.trim().to_lowercase();
    shortcuts
        .iter()
        .filter(|(name, _)| {
            let n = name.trim().to_lowercase();
            !n.is_empty()
                && button.starts_with(&n)
                && button[n.len()..]
                    .chars()
                    .next()
                    .map_or(true, |c| !c.is_alphanumeric())
        })
        .max_by_key(|(name, _)| name.len())
        .map(|(_, exe)| exe.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn router() -> PinnedRouter {
        PinnedRouter::new(true, 5000, RouteMode::FirstWindow)
    }

    const EDGE: &str = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";
    const CODE: &str = r"C:\Users\x\AppData\Local\Programs\Microsoft VS Code\Code.exe";

    #[test]
    fn hint_routes_next_window_and_is_consumed() {
        let mut r = router();
        r.note_win_digit(0, 1000);
        assert_eq!(r.route(EDGE, false, 2000), Some((0, RouteSource::Hint)));
        // Consumed: an unrelated window right after is not routed.
        assert_eq!(r.route(r"C:\Windows\notepad.exe", false, 2100), None);
    }

    #[test]
    fn hint_expires() {
        let mut r = router();
        r.note_win_digit(3, 1000);
        assert_eq!(r.active_hint(6000), Some(3));
        assert_eq!(r.active_hint(6001), None);
        assert_eq!(r.route(r"C:\Windows\notepad.exe", false, 7000), None);
    }

    #[test]
    fn hint_applies_even_when_app_already_has_a_window() {
        let mut r = router();
        r.note_win_digit(2, 0);
        assert_eq!(r.route(EDGE, true, 10), Some((2, RouteSource::Hint)));
    }

    #[test]
    fn newer_hint_replaces_older_and_clear_works() {
        let mut r = router();
        r.note_win_digit(1, 0);
        r.note_win_digit(4, 100);
        assert_eq!(r.active_hint(200), Some(4));
        r.clear_hint();
        assert_eq!(r.active_hint(200), None);
    }

    #[test]
    fn hint_teaches_the_exe_for_later_launches() {
        let mut r = router();
        r.note_win_digit(6, 0);
        r.route(CODE, false, 10);
        // Later launched by mouse with no hint and no pin map: still layer 7.
        assert_eq!(
            r.route(CODE, false, 60_000),
            Some((6, RouteSource::PinOrder))
        );
    }

    #[test]
    fn pin_order_routes_first_window_only() {
        let mut r = router();
        r.set_pin_order(&[Some(EDGE.into()), None, Some(CODE.into())]);
        assert_eq!(r.route(EDGE, false, 0), Some((0, RouteSource::PinOrder)));
        assert_eq!(r.route(CODE, false, 0), Some((2, RouteSource::PinOrder)));
        // Second Edge window (Ctrl+N) stays on the current layer.
        assert_eq!(r.route(EDGE, true, 0), None);
    }

    #[test]
    fn all_windows_mode_routes_every_window() {
        let mut r = PinnedRouter::new(true, 5000, RouteMode::AllWindows);
        r.set_pin_order(&[Some(EDGE.into())]);
        assert_eq!(r.route(EDGE, true, 0), Some((0, RouteSource::PinOrder)));
    }

    #[test]
    fn precedence_hint_then_override_then_pin_order() {
        let mut r = router();
        r.set_pin_order(&[Some(EDGE.into())]);
        r.set_overrides([("MSEDGE.EXE".to_string(), 4)]);
        assert_eq!(r.route(EDGE, false, 0), Some((4, RouteSource::Override)));
        r.note_win_digit(8, 0);
        assert_eq!(r.route(EDGE, false, 1), Some((8, RouteSource::Hint)));
    }

    #[test]
    fn tenth_position_is_layer_index_nine_and_later_ignored() {
        let mut r = router();
        let mut pins: Vec<Option<String>> =
            (0..9).map(|i| Some(format!(r"C:\a\app{i}.exe"))).collect();
        pins.push(Some(r"C:\a\tenth.exe".into()));
        pins.push(Some(r"C:\a\eleventh.exe".into()));
        r.set_pin_order(&pins);
        assert_eq!(
            r.route(r"C:\a\tenth.exe", false, 0),
            Some((9, RouteSource::PinOrder))
        );
        assert_eq!(r.route(r"C:\a\eleventh.exe", false, 0), None);
    }

    #[test]
    fn disabled_router_does_nothing() {
        let mut r = PinnedRouter::new(false, 5000, RouteMode::FirstWindow);
        r.set_pin_order(&[Some(EDGE.into())]);
        r.note_win_digit(0, 0);
        assert_eq!(r.route(EDGE, false, 1), None);
    }

    #[test]
    fn unknown_exe_only_routes_by_hint() {
        let mut r = router();
        assert_eq!(r.route("", false, 0), None);
        r.note_win_digit(5, 0);
        assert_eq!(r.route("", false, 1), Some((5, RouteSource::Hint)));
    }

    #[test]
    fn app_ids_keep_two_pins_of_the_same_exe_apart() {
        // Edge work profile pinned second, default Edge pinned seventh.
        let mut r = router();
        let mut pins = vec![Pin::default(); 7];
        pins[0] = Pin {
            app_id: "F0DC299D809B9700".into(),
            exe: Some(r"C:\zen\zen.exe".into()),
            pinned: true,
        };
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
        r.set_pins(&pins);
        assert_eq!(
            r.route_app("MSEdge.UserData.Profile1", EDGE, false, 0),
            Some((1, RouteSource::PinOrder))
        );
        assert_eq!(
            r.route_app("msedge", EDGE, false, 0),
            Some((6, RouteSource::PinOrder))
        );
        // A window without an app id falls back to the exe name.
        assert_eq!(
            r.route_app("", r"C:\zen\zen.exe", false, 0),
            Some((0, RouteSource::PinOrder))
        );
        assert_eq!(r.pin_count(), 3);
    }

    #[test]
    fn running_but_unpinned_buttons_count_for_position_but_are_not_routed() {
        let mut r = router();
        r.set_pins(&[
            Pin {
                app_id: "Valve.Steam.Client".into(),
                exe: None,
                pinned: false,
            },
            Pin {
                app_id: "Code".into(),
                exe: Some(CODE.into()),
                pinned: true,
            },
        ]);
        assert_eq!(
            r.route_app("Valve.Steam.Client", r"C:\steam\steam.exe", false, 0),
            None
        );
        assert_eq!(
            r.route_app("Code", CODE, false, 0),
            Some((1, RouteSource::PinOrder))
        );
    }

    #[test]
    fn hint_learns_by_app_id_when_present() {
        let mut r = router();
        r.note_win_digit(4, 0);
        r.route_app("MSEdge.UserData.Profile1", EDGE, false, 1);
        assert_eq!(
            r.route_app("MSEdge.UserData.Profile1", EDGE, false, 99_000),
            Some((4, RouteSource::PinOrder))
        );
        // The other Edge profile was not taught anything.
        assert_eq!(r.route_app("MSEdge", EDGE, false, 99_000), None);
    }

    #[test]
    fn app_id_helpers() {
        assert_eq!(
            exe_from_app_id(r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\TickTick\TickTick.exe")
                .as_deref(),
            Some(r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\TickTick\TickTick.exe")
        );
        assert_eq!(exe_from_app_id("Microsoft.VisualStudioCode"), None);
        assert!(button_is_pinned("Zen - 1 running window pinned"));
        assert!(button_is_pinned("Microsoft Edge pinned"));
        assert!(!button_is_pinned("Steam - 2 running windows"));
    }

    #[test]
    fn button_name_matching() {
        let shortcuts = vec![
            ("Microsoft Edge".to_string(), EDGE.to_string()),
            ("Visual Studio Code".to_string(), CODE.to_string()),
            ("Visual Studio".to_string(), r"C:\vs\devenv.exe".to_string()),
        ];
        assert_eq!(
            match_button_to_shortcut("Microsoft Edge", &shortcuts),
            Some(EDGE)
        );
        assert_eq!(
            match_button_to_shortcut("Microsoft Edge - 2 running windows", &shortcuts),
            Some(EDGE)
        );
        assert_eq!(
            match_button_to_shortcut("Visual Studio Code - 1 running window", &shortcuts),
            Some(CODE)
        );
        assert_eq!(
            match_button_to_shortcut("Visual Studio pinned", &shortcuts),
            Some(r"C:\vs\devenv.exe")
        );
        assert_eq!(match_button_to_shortcut("Visual Studios", &shortcuts), None);
        assert_eq!(match_button_to_shortcut("Spotify", &shortcuts), None);
    }
}

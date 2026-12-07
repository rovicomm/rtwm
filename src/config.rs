//! Configuration file (`%APPDATA%\rtwm\config.toml`). Pure parsing logic.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::classify::{exe_name, Policy};
use crate::keys::{layer_index_for_digit, parse_command, parse_hotkey, Command, Hotkey};
use crate::pinned::RouteMode;

pub const DEFAULT_CONFIG: &str = include_str!("../config/default.toml");

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub general: General,
    pub floating: Floating,
    pub bar: Bar,
    pub highlight: Highlight,
    pub terminal: Terminal,
    pub pinned: Pinned,
    pub usage: Usage,
    pub mouse: Mouse,
    pub rules: Vec<Rule>,
    /// chord -> command. Merged over the built-in defaults; the value "none"
    /// removes a default binding.
    pub keybindings: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    /// Pixels between neighbouring tiled windows.
    pub inner_gap: i32,
    /// Pixels between tiled windows and the edge of the work area.
    pub outer_gap: i32,
    /// Extra space left free at the top of the bar's monitor.
    pub top_gap: i32,
    /// "behind" (default), "offscreen" or "hide".
    pub hide_method: String,
    /// Layer keys act on the primary monitor, and with Ctrl added on the
    /// secondary. Off: they act on the focused monitor.
    pub alt_picks_screen: bool,
    /// Ask Windows to draw managed windows without rounded corners.
    pub square_corners: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            inner_gap: 8,
            outer_gap: 8,
            top_gap: 30,
            hide_method: "behind".into(),
            alt_picks_screen: true,
            square_corners: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Floating {
    /// How long a new window is left alone before it is classified and tiled.
    pub settle_ms: u32,
    pub min_tile_width: i32,
    pub min_tile_height: i32,
    /// What to do when a tiled app keeps moving itself: "float" or "retile".
    pub on_self_move: String,
    /// Size of a window floated with the toggle key, as fractions of the
    /// monitor's width and height.
    #[serde(alias = "center_fraction")]
    pub center_width: f32,
    pub center_height: f32,
    pub extra_float_classes: Vec<String>,
    pub extra_float_exes: Vec<String>,
    pub extra_ignore_classes: Vec<String>,
}

impl Default for Floating {
    fn default() -> Self {
        Self {
            settle_ms: 400,
            min_tile_width: 500,
            min_tile_height: 350,
            on_self_move: "float".into(),
            center_width: 0.6,
            center_height: 0.8,
            extra_float_classes: Vec::new(),
            extra_float_exes: Vec::new(),
            extra_ignore_classes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bar {
    pub enabled: bool,
    /// Keep tiles below the bar. When false (default) tiles use the full
    /// height and the bar is drawn over them.
    pub reserve_space: bool,
    /// Height in pixels at 100% scaling.
    pub height: i32,
    /// Distance from the top of the work area.
    pub y_offset: i32,
    pub font: String,
    pub font_size: f32,
    /// chrono strftime format.
    pub time_format: String,
    pub background: String,
    pub foreground: String,
    pub active: String,
    pub occupied: String,
    pub empty: String,
    /// Draw the bar, the active layer's chip and the gauges with square
    /// corners instead of as pills.
    pub square: bool,
    /// Semi-bold text (the default) or regular weight.
    pub bold: bool,
    /// Mark layers that hold windows with a dot under the digit. Off: no
    /// dot, and the digit itself is drawn in the `occupied` colour.
    pub occupied_dot: bool,
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            enabled: true,
            reserve_space: false,
            height: 24,
            y_offset: 3,
            font: "Segoe UI".into(),
            font_size: 13.0,
            time_format: "%a %d %b  %H:%M".into(),
            background: "#0e1420d9".into(),
            foreground: "#dce6f5".into(),
            active: "#2ab4ff".into(),
            occupied: "#7fc4ee".into(),
            empty: "#566076".into(),
            square: false,
            bold: true,
            occupied_dot: true,
        }
    }
}

/// The terminal started by the `open_terminal` key.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Terminal {
    /// Program and arguments to run.
    pub command: String,
    /// Exe name of the window that appears (the launcher may differ from it).
    /// Empty matches whatever window opens next.
    pub window_exe: String,
    /// Open the new window as a centred float instead of tiling it.
    pub float: bool,
}

impl Default for Terminal {
    fn default() -> Self {
        Self {
            command: "wt.exe -w new".into(),
            window_exe: "WindowsTerminal.exe".into(),
            float: true,
        }
    }
}

/// The outline drawn around the focused window.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Highlight {
    pub enabled: bool,
    pub color: String,
    /// Line thickness in pixels at 100% scaling.
    pub width: i32,
    /// How far the soft glow reaches beyond the line, in pixels. 0 turns it off.
    pub glow: i32,
    /// Square corners. Also used whenever `general.square_corners` is on,
    /// so the outline matches the windows.
    pub square: bool,
}

impl Default for Highlight {
    fn default() -> Self {
        Self {
            enabled: true,
            color: "#2ab4ff".into(),
            width: 2,
            glow: 8,
            square: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Pinned {
    pub enabled: bool,
    pub hint_timeout_ms: u64,
    /// "first_window" or "all_windows".
    pub route: String,
    /// Switch the primary monitor to the layer the window was routed to.
    pub follow: bool,
    /// When rtwm starts, also send already-open windows of pinned apps to
    /// their layer.
    pub route_existing: bool,
    /// exe file name -> layer digit (1..9, 0).
    pub overrides: BTreeMap<String, u8>,
}

impl Default for Pinned {
    fn default() -> Self {
        Self {
            enabled: true,
            hint_timeout_ms: 5000,
            route: "first_window".into(),
            follow: true,
            route_existing: true,
            overrides: BTreeMap::new(),
        }
    }
}

/// The Claude usage meter shown in the bar after the clock.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Usage {
    /// Off by default: it reads Claude Code's sign-in token and asks
    /// Anthropic's servers for the account's usage.
    pub enabled: bool,
    /// How often to ask, in milliseconds. At least 30 seconds.
    pub poll_interval_ms: u32,
    /// A figure at or above this percentage is drawn in the warning colour.
    pub warn_percent: u8,
    /// Show the 5-hour figure.
    pub show_5h: bool,
    /// Show the 7-day figure.
    pub show_7d: bool,
    /// The parts of each figure: its name ("5h"), its percentage ("25%")
    /// and the level gauge after them.
    pub show_label: bool,
    pub show_percent: bool,
    pub show_gauge: bool,
}

pub const USAGE_MIN_POLL_MS: u32 = 30_000;

impl Default for Usage {
    fn default() -> Self {
        Self {
            enabled: false,
            poll_interval_ms: 120_000,
            warn_percent: 80,
            show_5h: true,
            show_7d: true,
            show_label: true,
            show_percent: true,
            show_gauge: true,
        }
    }
}

impl Usage {
    /// Whether the meter has anything to show: it is switched on, and so
    /// are at least one of its figures and one of their parts.
    pub fn active(&self) -> bool {
        self.enabled
            && (self.show_5h || self.show_7d)
            && (self.show_label || self.show_percent || self.show_gauge)
    }
}

/// Mouse actions.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mouse {
    /// alt+shift+left click moves the focused window's nearest left or right
    /// edge to the pointer. The click is then not passed on to apps.
    pub resize_click: bool,
}

impl Default for Mouse {
    fn default() -> Self {
        Self { resize_click: true }
    }
}

/// A window rule. `class` and `exe` are case-insensitive patterns where `*`
/// matches any run of characters; both must match when both are given. `exe`
/// is tested against the full path and against the file name.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Rule {
    pub class: Option<String>,
    pub exe: Option<String>,
    /// "ignore", "float" or "tile".
    pub action: Option<String>,
    /// Layer digit (1..9, 0) to open on.
    pub layer: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleAction {
    Ignore,
    Float,
    Tile,
}

/// The outcome of matching the rules against a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RuleMatch {
    pub action: Option<RuleAction>,
    pub layer: Option<usize>,
}

/// Case-insensitive glob where `*` matches any run of characters.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

impl Rule {
    pub fn matches(&self, class: &str, exe: &str) -> bool {
        if self.class.is_none() && self.exe.is_none() {
            return false;
        }
        if let Some(c) = &self.class {
            if !glob_match(c, class) {
                return false;
            }
        }
        if let Some(e) = &self.exe {
            if !(glob_match(e, exe) || glob_match(e, &exe_name(exe))) {
                return false;
            }
        }
        true
    }
}

pub fn parse_color(s: &str) -> Result<[f32; 4], String> {
    let hex = s.trim().trim_start_matches('#');
    if !(hex.len() == 6 || hex.len() == 8) || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("bad color '{s}', expected #rrggbb or #rrggbbaa"));
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap() as f32 / 255.0;
    let a = if hex.len() == 8 { byte(6) } else { 1.0 };
    Ok([byte(0), byte(2), byte(4), a])
}

fn default_keybindings() -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for d in 0..=9u8 {
        m.insert(format!("alt+{d}"), format!("focus_workspace {d}"));
        m.insert(format!("alt+shift+{d}"), format!("move_to_workspace {d}"));
    }
    let pairs: &[(&str, &str)] = &[
        ("alt+v", "toggle_direction"),
        ("alt+h", "focus left"),
        ("alt+j", "focus down"),
        ("alt+k", "focus up"),
        ("alt+l", "focus right"),
        ("alt+left", "focus left"),
        ("alt+down", "focus down"),
        ("alt+up", "focus up"),
        ("alt+right", "focus right"),
        ("alt+shift+h", "move left"),
        ("alt+shift+j", "move down"),
        ("alt+shift+k", "move up"),
        ("alt+shift+l", "move right"),
        ("alt+shift+left", "move left"),
        ("alt+shift+down", "move down"),
        ("alt+shift+up", "move up"),
        ("alt+shift+right", "move right"),
        ("alt+t", "toggle_floating"),
        ("alt+shift+enter", "open_terminal"),
        ("alt+f", "toggle_fullscreen"),
        ("alt+s", "toggle_scratch"),
        ("alt+shift+s", "move_to_scratch"),
        ("alt+w", "close"),
        ("alt+n", "focus next"),
        ("alt+p", "focus prev"),
        ("alt+shift+r", "reload"),
        ("alt+shift+e", "exit"),
        ("alt+comma", "focus_monitor prev"),
        ("alt+period", "focus_monitor next"),
        ("alt+shift+comma", "move_to_monitor prev"),
        ("alt+shift+period", "move_to_monitor next"),
        ("alt+shift+t", "retile"),
        ("alt+shift+b", "balance"),
        ("alt+ctrl+l", "resize wider"),
        ("alt+ctrl+h", "resize narrower"),
        ("alt+ctrl+j", "resize taller"),
        ("alt+ctrl+k", "resize shorter"),
    ];
    for (k, v) in pairs {
        m.insert((*k).into(), (*v).into());
    }
    m
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, String> {
        let cfg: Config = toml::from_str(text).map_err(|e| e.to_string())?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn load(path: &Path) -> Result<Config, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Check everything that serde cannot: key chords, commands, colors, enums.
    pub fn validate(&self) -> Result<(), String> {
        self.keymap()?;
        for c in [
            &self.bar.background,
            &self.bar.foreground,
            &self.bar.active,
            &self.bar.occupied,
            &self.bar.empty,
        ] {
            parse_color(c)?;
        }
        parse_color(&self.highlight.color)?;
        if self.terminal.command.trim().is_empty() {
            return Err("terminal.command must not be empty".into());
        }
        if !(1..=12).contains(&self.highlight.width) || !(0..=40).contains(&self.highlight.glow) {
            return Err("highlight.width must be 1..12 and highlight.glow 0..40".into());
        }
        for (name, v) in [
            ("center_width", self.floating.center_width),
            ("center_height", self.floating.center_height),
        ] {
            if !(0.2..=1.0).contains(&v) {
                return Err(format!(
                    "floating.{name} must be between 0.2 and 1.0, got {v}"
                ));
            }
        }
        if !matches!(
            self.general.hide_method.as_str(),
            "behind" | "offscreen" | "hide"
        ) {
            return Err(format!(
                "general.hide_method must be 'behind', 'offscreen' or 'hide', got '{}'",
                self.general.hide_method
            ));
        }
        if !matches!(self.floating.on_self_move.as_str(), "float" | "retile") {
            return Err(format!(
                "floating.on_self_move must be 'float' or 'retile', got '{}'",
                self.floating.on_self_move
            ));
        }
        for (name, v, max) in [
            ("general.inner_gap", self.general.inner_gap, 500),
            ("general.outer_gap", self.general.outer_gap, 500),
            ("general.top_gap", self.general.top_gap, 500),
            ("bar.y_offset", self.bar.y_offset, 500),
        ] {
            if !(0..=max).contains(&v) {
                return Err(format!("{name} must be between 0 and {max}, got {v}"));
            }
        }
        if !(8..=200).contains(&self.bar.height) {
            return Err(format!(
                "bar.height must be between 8 and 200, got {}",
                self.bar.height
            ));
        }
        if !(4.0..=100.0).contains(&self.bar.font_size) {
            return Err(format!(
                "bar.font_size must be between 4 and 100, got {}",
                self.bar.font_size
            ));
        }
        if self.usage.poll_interval_ms < USAGE_MIN_POLL_MS {
            return Err(format!(
                "usage.poll_interval_ms must be at least {USAGE_MIN_POLL_MS}, got {}",
                self.usage.poll_interval_ms
            ));
        }
        if self.usage.warn_percent > 100 {
            return Err(format!(
                "usage.warn_percent must be 0..100, got {}",
                self.usage.warn_percent
            ));
        }
        self.route_mode()?;
        for (exe, d) in &self.pinned.overrides {
            layer_index_for_digit(*d)
                .ok_or_else(|| format!("pinned.overrides: '{exe}' layer must be 1..9 or 0"))?;
        }
        for (i, r) in self.rules.iter().enumerate() {
            if r.class.is_none() && r.exe.is_none() {
                return Err(format!("rules[{i}] needs 'class' and/or 'exe'"));
            }
            if r.action.is_none() && r.layer.is_none() {
                return Err(format!("rules[{i}] needs 'action' and/or 'layer'"));
            }
            if let Some(a) = &r.action {
                parse_rule_action(a).ok_or_else(|| {
                    format!("rules[{i}].action must be ignore|float|tile, got '{a}'")
                })?;
            }
            if let Some(l) = r.layer {
                layer_index_for_digit(l)
                    .ok_or_else(|| format!("rules[{i}].layer must be 1..9 or 0"))?;
            }
        }
        Ok(())
    }

    /// Effective key bindings: built-in defaults with the user's on top.
    pub fn keymap(&self) -> Result<HashMap<Hotkey, Command>, String> {
        let mut merged = default_keybindings();
        // Normalise user chords so "Alt+1" overrides the default "alt+1".
        let mut out: HashMap<Hotkey, Command> = HashMap::new();
        for (k, v) in merged.iter() {
            out.insert(parse_hotkey(k)?, parse_command(v)?);
        }
        merged.clear();
        for (k, v) in &self.keybindings {
            let hk = parse_hotkey(k).map_err(|e| format!("keybindings: {e}"))?;
            if v.trim().eq_ignore_ascii_case("none") {
                out.remove(&hk);
            } else {
                out.insert(
                    hk,
                    parse_command(v).map_err(|e| format!("keybindings '{k}': {e}"))?,
                );
            }
        }
        Ok(out)
    }

    pub fn route_mode(&self) -> Result<RouteMode, String> {
        match self.pinned.route.as_str() {
            "first_window" => Ok(RouteMode::FirstWindow),
            "all_windows" => Ok(RouteMode::AllWindows),
            other => Err(format!(
                "pinned.route must be 'first_window' or 'all_windows', got '{other}'"
            )),
        }
    }

    pub fn policy(&self) -> Policy {
        Policy {
            min_tile_size: (self.floating.min_tile_width, self.floating.min_tile_height),
            extra_float_classes: self.floating.extra_float_classes.clone(),
            extra_float_exes: self.floating.extra_float_exes.clone(),
            extra_ignore_classes: self.floating.extra_ignore_classes.clone(),
        }
    }

    pub fn pinned_overrides(&self) -> Vec<(String, usize)> {
        self.pinned
            .overrides
            .iter()
            .filter_map(|(k, d)| layer_index_for_digit(*d).map(|l| (k.clone(), l)))
            .collect()
    }

    /// Apply the rules in order. For the action and for the layer, the first
    /// rule that sets it wins.
    pub fn match_rules(&self, class: &str, exe: &str) -> RuleMatch {
        let mut m = RuleMatch::default();
        for r in self.rules.iter().filter(|r| r.matches(class, exe)) {
            if m.action.is_none() {
                m.action = r.action.as_deref().and_then(parse_rule_action);
            }
            if m.layer.is_none() {
                m.layer = r.layer.and_then(layer_index_for_digit);
            }
        }
        m
    }
}

fn parse_rule_action(s: &str) -> Option<RuleAction> {
    match s.to_ascii_lowercase().as_str() {
        "ignore" => Some(RuleAction::Ignore),
        "float" => Some(RuleAction::Float),
        "tile" => Some(RuleAction::Tile),
        _ => None,
    }
}

/// `%APPDATA%\rtwm\config.toml`
pub fn default_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("rtwm").join("config.toml")
}

/// Where the configuration lived while the project was called winmgr.
pub fn legacy_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("winmgr").join("config.toml")
}

/// Carry a configuration over from the old location: copy `legacy` to `path`
/// if `path` does not exist yet. The old file is left in place.
pub fn migrate_legacy(legacy: &Path, path: &Path) -> std::io::Result<bool> {
    if path.exists() || !legacy.is_file() {
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::copy(legacy, path)?;
    Ok(true)
}

/// Write the commented default config if no file exists yet.
pub fn ensure_exists(path: &Path) -> std::io::Result<bool> {
    if path.exists() {
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, DEFAULT_CONFIG)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Side;
    use crate::keys::{MOD_ALT, MOD_SHIFT};

    #[test]
    fn legacy_config_is_copied_only_when_there_is_no_new_one() {
        let dir = std::env::temp_dir().join(format!("rtwm-test-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let legacy = dir.join("winmgr").join("config.toml");
        let new = dir.join("rtwm").join("config.toml");
        // Nothing to carry over.
        assert!(!migrate_legacy(&legacy, &new).unwrap());
        assert!(!new.exists());
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        std::fs::write(&legacy, "old").unwrap();
        assert!(migrate_legacy(&legacy, &new).unwrap());
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "old");
        assert!(legacy.exists(), "the old file stays");
        // An existing new file is never overwritten.
        std::fs::write(&new, "mine").unwrap();
        assert!(!migrate_legacy(&legacy, &new).unwrap());
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "mine");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_config_is_all_defaults_and_valid() {
        let c = Config::parse("").unwrap();
        assert_eq!(c.general.inner_gap, 8);
        assert_eq!(c.floating.settle_ms, 400);
        assert!(c.bar.enabled);
        assert!(c.pinned.enabled);
        let km = c.keymap().unwrap();
        assert_eq!(
            km[&Hotkey {
                mods: MOD_ALT,
                vk: 0x31
            }],
            Command::FocusWorkspace(0)
        );
        assert_eq!(
            km[&Hotkey {
                mods: MOD_ALT | MOD_SHIFT,
                vk: 0x30
            }],
            Command::MoveToWorkspace(9)
        );
        assert_eq!(
            km[&Hotkey {
                mods: MOD_ALT,
                vk: 0x48
            }],
            Command::Focus(Side::Left)
        );
        assert_eq!(km[&parse_hotkey("alt+w").unwrap()], Command::Close);
        assert_eq!(km[&parse_hotkey("alt+t").unwrap()], Command::ToggleFloating);
        assert_eq!(km[&parse_hotkey("alt+n").unwrap()], Command::Cycle(1));
        assert_eq!(km[&parse_hotkey("alt+p").unwrap()], Command::Cycle(-1));
        // The old chords are free again, and closing needs no shift.
        assert!(!km.contains_key(&parse_hotkey("alt+shift+q").unwrap()));
        assert!(!km.contains_key(&parse_hotkey("alt+shift+w").unwrap()));
        assert!(!km.contains_key(&parse_hotkey("alt+shift+space").unwrap()));
        assert!(!c.bar.reserve_space, "the bar overlays windows by default");
        assert_eq!(
            (c.floating.center_width, c.floating.center_height),
            (0.6, 0.8)
        );
        assert_eq!(
            km[&parse_hotkey("alt+f").unwrap()],
            Command::ToggleFullscreen
        );
        assert_eq!(
            km[&parse_hotkey("alt+shift+enter").unwrap()],
            Command::OpenTerminal
        );
        assert!(
            !km.contains_key(&parse_hotkey("alt+enter").unwrap()),
            "alt+enter is left to apps"
        );
        assert_eq!(c.terminal.command, "wt.exe -w new");
        assert!(c.terminal.float);
        assert_eq!(km[&parse_hotkey("alt+s").unwrap()], Command::ToggleScratch);
        assert_eq!(
            km[&parse_hotkey("alt+shift+s").unwrap()],
            Command::MoveToScratch
        );
        assert!(c.highlight.enabled);
        // The look options all start out as rtwm has always looked.
        assert!(!c.general.square_corners && !c.bar.square && !c.highlight.square);
        assert!(c.bar.bold && c.bar.occupied_dot);
        assert!(c.usage.show_5h && c.usage.show_7d);
        assert!(c.usage.show_label && c.usage.show_percent && c.usage.show_gauge);
        assert!(c.mouse.resize_click);
    }

    #[test]
    fn shipped_default_file_parses_and_matches_builtin_defaults() {
        let shipped = Config::parse(DEFAULT_CONFIG).expect("config/default.toml must be valid");
        let builtin = Config::default();
        assert_eq!(shipped.general.inner_gap, builtin.general.inner_gap);
        assert_eq!(shipped.general.top_gap, builtin.general.top_gap);
        assert_eq!(shipped.floating.settle_ms, builtin.floating.settle_ms);
        assert_eq!(shipped.bar.time_format, builtin.bar.time_format);
        assert_eq!(shipped.bar.reserve_space, builtin.bar.reserve_space);
        assert_eq!(shipped.bar.background, builtin.bar.background);
        assert_eq!(shipped.bar.active, builtin.bar.active);
        assert_eq!(shipped.highlight.color, builtin.highlight.color);
        assert_eq!(shipped.terminal.command, builtin.terminal.command);
        assert_eq!(shipped.terminal.window_exe, builtin.terminal.window_exe);
        assert_eq!(shipped.terminal.float, builtin.terminal.float);
        assert_eq!(shipped.highlight.width, builtin.highlight.width);
        assert_eq!(shipped.highlight.glow, builtin.highlight.glow);
        assert_eq!(shipped.floating.center_width, builtin.floating.center_width);
        assert_eq!(
            shipped.floating.center_height,
            builtin.floating.center_height
        );
        assert_eq!(
            shipped.pinned.hint_timeout_ms,
            builtin.pinned.hint_timeout_ms
        );
        assert_eq!(shipped.keymap().unwrap(), builtin.keymap().unwrap());
        assert_eq!(
            shipped.general.square_corners,
            builtin.general.square_corners
        );
        assert_eq!(shipped.bar.square, builtin.bar.square);
        assert_eq!(shipped.bar.bold, builtin.bar.bold);
        assert_eq!(shipped.bar.occupied_dot, builtin.bar.occupied_dot);
        assert_eq!(shipped.highlight.square, builtin.highlight.square);
        assert_eq!(shipped.usage.show_5h, builtin.usage.show_5h);
        assert_eq!(shipped.usage.show_7d, builtin.usage.show_7d);
        assert_eq!(shipped.usage.show_label, builtin.usage.show_label);
        assert_eq!(shipped.usage.show_percent, builtin.usage.show_percent);
        assert_eq!(shipped.usage.show_gauge, builtin.usage.show_gauge);
        assert_eq!(shipped.mouse.resize_click, builtin.mouse.resize_click);
    }

    #[test]
    fn user_bindings_override_and_unbind() {
        let c = Config::parse(
            r#"
            [keybindings]
            "Alt+1" = "close"
            "alt+v" = "none"
            "ctrl+alt+x" = "exit"
            "#,
        )
        .unwrap();
        let km = c.keymap().unwrap();
        assert_eq!(
            km[&Hotkey {
                mods: MOD_ALT,
                vk: 0x31
            }],
            Command::Close
        );
        assert!(!km.contains_key(&Hotkey {
            mods: MOD_ALT,
            vk: 0x56
        }));
        assert_eq!(km[&parse_hotkey("ctrl+alt+x").unwrap()], Command::Exit);
    }

    #[test]
    fn invalid_values_are_rejected() {
        assert!(Config::parse("[general]\nhide_method = \"vanish\"").is_err());
        assert_eq!(Config::default().general.hide_method, "behind");
        assert!(Config::default().general.alt_picks_screen);
        assert!(
            !Config::parse("[general]\nalt_picks_screen = false")
                .unwrap()
                .general
                .alt_picks_screen
        );
        for method in ["behind", "offscreen", "hide"] {
            assert!(
                Config::parse(&format!("[general]\nhide_method = \"{method}\"")).is_ok(),
                "{method}"
            );
        }
        assert!(Config::parse("[keybindings]\n\"alt+1\" = \"dance\"").is_err());
        assert!(Config::parse("[keybindings]\n\"alt+nokey\" = \"close\"").is_err());
        assert!(Config::parse("[bar]\nactive = \"blue\"").is_err());
        assert!(Config::parse("[pinned]\nroute = \"sometimes\"").is_err());
        assert!(Config::parse("[pinned.overrides]\n\"a.exe\" = 12").is_err());
        assert!(Config::parse("[[rules]]\naction = \"float\"").is_err());
        assert!(Config::parse("[[rules]]\nclass = \"X\"").is_err());
        assert!(Config::parse("[general]\nno_such_key = 1").is_err());
        assert!(Config::parse("[highlight]\ncolor = \"sky\"").is_err());
        assert!(Config::parse("[highlight]\nwidth = 0").is_err());
        assert!(Config::parse("[terminal]\ncommand = \"\"").is_err());
        assert!(Config::parse("[floating]\ncenter_fraction = 1.5").is_err());
        assert!(Config::parse("[floating]\ncenter_height = 0.1").is_err());
        // The old single setting still loads and means the width.
        let old = Config::parse("[floating]\ncenter_fraction = 0.5").unwrap();
        assert_eq!(
            (old.floating.center_width, old.floating.center_height),
            (0.5, 0.8)
        );
        assert!(Config::parse("[bar]\nreserve_space = true\n[highlight]\nglow = 0").is_ok());
        assert!(Config::parse("this is not toml").is_err());
    }

    #[test]
    fn usage_meter_is_opt_in_and_checked() {
        let c = Config::parse("").unwrap();
        assert!(!c.usage.enabled, "nobody's token is read unless they ask");
        assert!(
            !Config::parse(DEFAULT_CONFIG).unwrap().usage.enabled,
            "the shipped file must not switch it on either"
        );
        let c = Config::parse("[usage]\nenabled = true\npoll_interval_ms = 60000").unwrap();
        assert!(c.usage.enabled);
        assert_eq!(c.usage.poll_interval_ms, 60_000);
        assert!(Config::parse("[usage]\npoll_interval_ms = 5000").is_err());
        assert!(Config::parse("[usage]\nwarn_percent = 101").is_err());
        assert!(Config::parse("[usage]\nposition = \"right\"").is_err());
        // With both figures hidden there is nothing to ask for.
        let c = Config::parse("[usage]\nenabled = true\nshow_5h = false").unwrap();
        assert!(c.usage.active());
        let c =
            Config::parse("[usage]\nenabled = true\nshow_5h = false\nshow_7d = false").unwrap();
        assert!(!c.usage.active());
    }

    #[test]
    fn sizes_are_bounded() {
        assert!(Config::parse("[general]\ntop_gap = 100000000").is_err());
        assert!(Config::parse("[general]\nouter_gap = -1").is_err());
        assert!(Config::parse("[general]\ninner_gap = 0\nouter_gap = 0\ntop_gap = 0").is_ok());
        assert!(Config::parse("[bar]\nheight = 0").is_err());
        assert!(Config::parse("[bar]\nfont_size = 0.0").is_err());
    }

    #[test]
    fn rules_match_class_and_exe() {
        let c = Config::parse(
            r#"
            [[rules]]
            exe = "Taskmgr.exe"
            action = "float"

            [[rules]]
            exe = "*\\Spotify.exe"
            layer = 9

            [[rules]]
            class = "Chrome_WidgetWin_*"
            exe = "slack.exe"
            action = "tile"
            layer = 0
            "#,
        )
        .unwrap();
        let m = c.match_rules("TaskManagerWindow", r"C:\Windows\System32\taskmgr.exe");
        assert_eq!(
            m,
            RuleMatch {
                action: Some(RuleAction::Float),
                layer: None
            }
        );
        let m = c.match_rules(
            "Chrome_WidgetWin_1",
            r"C:\Users\x\AppData\Roaming\Spotify\Spotify.exe",
        );
        assert_eq!(
            m,
            RuleMatch {
                action: None,
                layer: Some(8)
            }
        );
        let m = c.match_rules("Chrome_WidgetWin_1", r"C:\apps\slack.exe");
        assert_eq!(
            m,
            RuleMatch {
                action: Some(RuleAction::Tile),
                layer: Some(9)
            }
        );
        let m = c.match_rules("OtherClass", r"C:\apps\slack.exe");
        assert_eq!(m, RuleMatch::default());
    }

    #[test]
    fn glob_matching() {
        assert!(glob_match("*", "anything"));
        assert!(glob_match("notepad.exe", "NOTEPAD.EXE"));
        assert!(glob_match("*\\code.exe", r"C:\x\Code.exe"));
        assert!(glob_match("Chrome_*_1", "Chrome_WidgetWin_1"));
        assert!(glob_match("a*b*c", "aXXbYYc"));
        assert!(!glob_match("a*b*c", "aXXbYY"));
        assert!(!glob_match("notepad", "notepad.exe"));
        assert!(glob_match("", ""));
        assert!(!glob_match("", "x"));
    }

    #[test]
    fn colors() {
        assert_eq!(
            parse_color("#ff000080").unwrap(),
            [1.0, 0.0, 0.0, 128.0 / 255.0]
        );
        assert_eq!(parse_color("00ff00").unwrap(), [0.0, 1.0, 0.0, 1.0]);
        assert!(parse_color("#12345").is_err());
        assert!(parse_color("#gggggg").is_err());
    }

    #[test]
    fn pinned_overrides_convert_digits_to_layer_indexes() {
        let c = Config::parse("[pinned.overrides]\n\"msedge.exe\" = 1\n\"code.exe\" = 0").unwrap();
        let mut o = c.pinned_overrides();
        o.sort();
        assert_eq!(
            o,
            vec![("code.exe".to_string(), 9), ("msedge.exe".to_string(), 0)]
        );
    }
}

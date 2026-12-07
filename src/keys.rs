//! Hotkey and command parsing. Pure logic, no Win32.

use crate::geometry::{Direction, Side};

pub const MOD_ALT: u8 = 1;
pub const MOD_SHIFT: u8 = 2;
pub const MOD_CTRL: u8 = 4;
pub const MOD_WIN: u8 = 8;

/// A key chord: modifier set plus one virtual-key code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub mods: u8,
    pub vk: u32,
}

/// Number of numbered layers per monitor. Keys 1..9 map to index 0..8, key 0
/// to index 9.
pub const LAYERS: usize = 10;
/// Index of the hidden stash layer, which sits after the numbered ones.
pub const SCRATCH: usize = LAYERS;
/// Numbered layers plus the stash layer.
pub const TOTAL_LAYERS: usize = LAYERS + 1;

/// Layer index (0..9) for a digit key (1..9, 0).
pub fn layer_index_for_digit(digit: u8) -> Option<usize> {
    match digit {
        1..=9 => Some(digit as usize - 1),
        0 => Some(9),
        _ => None,
    }
}

/// The digit shown for a layer index: 0..8 -> '1'..'9', 9 -> '0'.
pub fn layer_label(index: usize) -> char {
    if index == SCRATCH {
        return 'S';
    }
    char::from(b'0' + ((index as u8 + 1) % 10))
}

/// If `vk` is a top-row digit key, return the digit.
pub fn digit_for_vk(vk: u32) -> Option<u8> {
    if (0x30..=0x39).contains(&vk) {
        Some((vk - 0x30) as u8)
    } else {
        None
    }
}

/// A monitor named by its role rather than by where focus is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Primary,
    /// The first monitor that is not the primary, left to right; the primary
    /// itself when it is the only one.
    Secondary,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    /// Show a layer on the focused monitor.
    FocusWorkspace(usize),
    /// Move the focused window to a layer of its own monitor and follow it.
    MoveToWorkspace(usize),
    /// Show a layer on the given screen and focus there. This is what a layer
    /// key becomes when the chord names the screen (Ctrl added: the second).
    FocusLayerOn(Screen, usize),
    /// Move the focused window to a layer of the given screen and follow it.
    MoveToLayerOn(Screen, usize),
    /// Show a layer on the monitor with this index and focus there (a click
    /// on that monitor's bar).
    FocusLayerAt(usize, usize),
    /// `ToggleScratch` on the monitor with this index.
    ToggleScratchAt(usize),
    ToggleDirection,
    Focus(Side),
    /// Focus the next (+1) or previous (-1) window on the layer, floats included.
    Cycle(i32),
    Move(Side),
    ToggleFloating,
    /// Start the configured terminal; its window opens floating.
    OpenTerminal,
    /// Fill the whole monitor with the focused window, or put it back.
    ToggleFullscreen,
    /// Show the hidden stash layer, or return to the layer shown before it.
    ToggleScratch,
    /// Send the focused window to the stash layer without following it (or
    /// back out of it when the stash layer is showing).
    MoveToScratch,
    Close,
    Reload,
    Exit,
    /// +1 next monitor, -1 previous.
    FocusMonitor(i32),
    MoveToMonitor(i32),
    Retile,
    Balance,
    /// Grow (positive) or shrink the focused window along a direction.
    Resize(Direction, f32),
    /// Move the focused window's nearest left or right edge to this screen
    /// x (the alt+shift+click resize). It has no text form.
    ResizeEdgeTo(i32),
}

fn vk_for_name(name: &str) -> Option<u32> {
    let n = name.to_ascii_lowercase();
    if n.len() == 1 {
        let ch = n.as_bytes()[0];
        return match ch {
            b'a'..=b'z' => Some((ch - b'a') as u32 + 0x41),
            b'0'..=b'9' => Some((ch - b'0') as u32 + 0x30),
            b',' => Some(0xBC),
            b'.' => Some(0xBE),
            b'-' => Some(0xBD),
            b'=' => Some(0xBB),
            b';' => Some(0xBA),
            b'/' => Some(0xBF),
            b'`' => Some(0xC0),
            b'[' => Some(0xDB),
            b'\\' => Some(0xDC),
            b']' => Some(0xDD),
            b'\'' => Some(0xDE),
            _ => None,
        };
    }
    if let Some(num) = n.strip_prefix('f') {
        if let Ok(i) = num.parse::<u32>() {
            if (1..=24).contains(&i) {
                return Some(0x70 + i - 1);
            }
        }
    }
    Some(match n.as_str() {
        "space" => 0x20,
        "enter" | "return" => 0x0D,
        "tab" => 0x09,
        "esc" | "escape" => 0x1B,
        "backspace" => 0x08,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "pgup" => 0x21,
        "pagedown" | "pgdn" => 0x22,
        "insert" => 0x2D,
        "delete" | "del" => 0x2E,
        "comma" => 0xBC,
        "period" | "dot" => 0xBE,
        "minus" => 0xBD,
        "equals" | "plus" => 0xBB,
        "semicolon" => 0xBA,
        "slash" => 0xBF,
        "backtick" | "grave" => 0xC0,
        _ => return None,
    })
}

/// Parse a chord such as `alt+shift+1` or `alt+comma`.
pub fn parse_hotkey(s: &str) -> Result<Hotkey, String> {
    let mut mods = 0u8;
    let mut vk = None;
    for part in s.split('+').map(str::trim) {
        if part.is_empty() {
            return Err(format!("empty key in hotkey '{s}'"));
        }
        match part.to_ascii_lowercase().as_str() {
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            "ctrl" | "control" => mods |= MOD_CTRL,
            "win" | "super" | "meta" => mods |= MOD_WIN,
            other => {
                if vk.is_some() {
                    return Err(format!("more than one non-modifier key in hotkey '{s}'"));
                }
                vk = Some(
                    vk_for_name(other)
                        .ok_or_else(|| format!("unknown key '{other}' in hotkey '{s}'"))?,
                );
            }
        }
    }
    let vk = vk.ok_or_else(|| format!("hotkey '{s}' has no non-modifier key"))?;
    if mods == 0 {
        return Err(format!("hotkey '{s}' needs at least one modifier"));
    }
    Ok(Hotkey { mods, vk })
}

fn parse_side(s: &str) -> Option<Side> {
    Some(match s {
        "left" => Side::Left,
        "right" => Side::Right,
        "up" => Side::Up,
        "down" => Side::Down,
        _ => return None,
    })
}

fn parse_layer(s: Option<&str>, cmd: &str) -> Result<usize, String> {
    let s = s.ok_or_else(|| format!("'{cmd}' needs a layer number 1..9 or 0"))?;
    let d: u8 = s.parse().map_err(|_| format!("'{cmd}': bad layer '{s}'"))?;
    layer_index_for_digit(d).ok_or_else(|| format!("'{cmd}': layer must be 1..9 or 0, got '{s}'"))
}

/// Parse a command string such as `focus_workspace 3` or `move left`.
pub fn parse_command(s: &str) -> Result<Command, String> {
    let mut it = s.split_whitespace();
    let name = it.next().ok_or("empty command")?.to_ascii_lowercase();
    let arg = it.next().map(|a| a.to_ascii_lowercase());
    let arg = arg.as_deref();
    let cmd = match name.as_str() {
        "focus_workspace" | "focus_layer" => Command::FocusWorkspace(parse_layer(arg, &name)?),
        "move_to_workspace" | "move_to_layer" => Command::MoveToWorkspace(parse_layer(arg, &name)?),
        "toggle_direction" | "toggle_tiling_direction" => Command::ToggleDirection,
        "focus" => match arg {
            Some("next") => Command::Cycle(1),
            Some("prev") | Some("previous") => Command::Cycle(-1),
            _ => Command::Focus(
                arg.and_then(parse_side)
                    .ok_or("'focus' needs left|right|up|down|next|prev")?,
            ),
        },
        "move" => Command::Move(
            arg.and_then(parse_side)
                .ok_or("'move' needs left|right|up|down")?,
        ),
        "toggle_floating" => Command::ToggleFloating,
        "open_terminal" => Command::OpenTerminal,
        "toggle_fullscreen" => Command::ToggleFullscreen,
        "toggle_scratch" | "toggle_stash" => Command::ToggleScratch,
        "move_to_scratch" | "move_to_stash" => Command::MoveToScratch,
        "close" => Command::Close,
        "reload" | "reload_config" => Command::Reload,
        "exit" => Command::Exit,
        "focus_monitor" => Command::FocusMonitor(parse_step(arg, &name)?),
        "move_to_monitor" => Command::MoveToMonitor(parse_step(arg, &name)?),
        "retile" => Command::Retile,
        "balance" => Command::Balance,
        "resize" => match arg {
            Some("wider") => Command::Resize(Direction::Horizontal, 0.05),
            Some("narrower") => Command::Resize(Direction::Horizontal, -0.05),
            Some("taller") => Command::Resize(Direction::Vertical, 0.05),
            Some("shorter") => Command::Resize(Direction::Vertical, -0.05),
            _ => return Err("'resize' needs wider|narrower|taller|shorter".into()),
        },
        other => return Err(format!("unknown command '{other}'")),
    };
    Ok(cmd)
}

fn parse_step(arg: Option<&str>, cmd: &str) -> Result<i32, String> {
    match arg {
        Some("next") => Ok(1),
        Some("prev") | Some("previous") => Ok(-1),
        _ => Err(format!("'{cmd}' needs next|prev")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_hotkeys() {
        assert_eq!(
            parse_hotkey("alt+1").unwrap(),
            Hotkey {
                mods: MOD_ALT,
                vk: 0x31
            }
        );
        assert_eq!(
            parse_hotkey("Alt + Shift + 0").unwrap(),
            Hotkey {
                mods: MOD_ALT | MOD_SHIFT,
                vk: 0x30
            }
        );
        assert_eq!(
            parse_hotkey("alt+v").unwrap(),
            Hotkey {
                mods: MOD_ALT,
                vk: 0x56
            }
        );
        assert_eq!(parse_hotkey("alt+shift+space").unwrap().vk, 0x20);
        assert_eq!(parse_hotkey("alt+comma").unwrap().vk, 0xBC);
        assert_eq!(parse_hotkey("alt+.").unwrap().vk, 0xBE);
        assert_eq!(
            parse_hotkey("ctrl+win+f5").unwrap(),
            Hotkey {
                mods: MOD_CTRL | MOD_WIN,
                vk: 0x74
            }
        );
        assert_eq!(parse_hotkey("alt+left").unwrap().vk, 0x25);
    }

    #[test]
    fn rejects_bad_hotkeys() {
        assert!(parse_hotkey("a").is_err()); // no modifier
        assert!(parse_hotkey("alt").is_err()); // no key
        assert!(parse_hotkey("alt+a+b").is_err());
        assert!(parse_hotkey("alt+nosuchkey").is_err());
        assert!(parse_hotkey("alt++a").is_err());
    }

    #[test]
    fn layer_mapping() {
        assert_eq!(layer_index_for_digit(1), Some(0));
        assert_eq!(layer_index_for_digit(9), Some(8));
        assert_eq!(layer_index_for_digit(0), Some(9));
        assert_eq!(layer_index_for_digit(10), None);
        assert_eq!(layer_label(0), '1');
        assert_eq!(layer_label(8), '9');
        assert_eq!(layer_label(9), '0');
        assert_eq!(layer_label(SCRATCH), 'S');
        assert_eq!(TOTAL_LAYERS, 11);
        assert_eq!(digit_for_vk(0x30), Some(0));
        assert_eq!(digit_for_vk(0x39), Some(9));
        assert_eq!(digit_for_vk(0x41), None);
    }

    #[test]
    fn parses_commands() {
        assert_eq!(
            parse_command("focus_workspace 1").unwrap(),
            Command::FocusWorkspace(0)
        );
        assert_eq!(
            parse_command("move_to_workspace 0").unwrap(),
            Command::MoveToWorkspace(9)
        );
        assert_eq!(
            parse_command("focus left").unwrap(),
            Command::Focus(Side::Left)
        );
        assert_eq!(parse_command("focus next").unwrap(), Command::Cycle(1));
        assert_eq!(parse_command("focus prev").unwrap(), Command::Cycle(-1));
        assert_eq!(
            parse_command("move down").unwrap(),
            Command::Move(Side::Down)
        );
        assert_eq!(
            parse_command("toggle_direction").unwrap(),
            Command::ToggleDirection
        );
        assert_eq!(
            parse_command("toggle_fullscreen").unwrap(),
            Command::ToggleFullscreen
        );
        assert_eq!(
            parse_command("open_terminal").unwrap(),
            Command::OpenTerminal
        );
        assert_eq!(
            parse_hotkey("alt+enter").unwrap(),
            Hotkey {
                mods: MOD_ALT,
                vk: 0x0D
            }
        );
        assert_eq!(
            parse_command("toggle_scratch").unwrap(),
            Command::ToggleScratch
        );
        assert_eq!(
            parse_command("move_to_scratch").unwrap(),
            Command::MoveToScratch
        );
        assert_eq!(
            parse_command("focus_monitor next").unwrap(),
            Command::FocusMonitor(1)
        );
        assert_eq!(
            parse_command("move_to_monitor prev").unwrap(),
            Command::MoveToMonitor(-1)
        );
        assert_eq!(
            parse_command("resize wider").unwrap(),
            Command::Resize(Direction::Horizontal, 0.05)
        );
        assert!(parse_command("focus_workspace 11").is_err());
        assert!(parse_command("focus sideways").is_err());
        assert!(parse_command("dance").is_err());
        assert!(parse_command("").is_err());
    }
}

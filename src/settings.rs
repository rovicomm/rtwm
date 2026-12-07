//! The settings window's data: which options it shows and how a change is
//! written back into the configuration file. Pure logic; the window itself is
//! in `settings/window.rs`.
//!
//! The file is edited in place, so comments, key bindings, rules and anything
//! else the window does not show are kept exactly as they were.

use toml_edit::{DocumentMut, Item, Table, Value};

use crate::config::Config;

pub mod window;

/// The options the settings window shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Values {
    pub inner_gap: i64,
    pub outer_gap: i64,
    pub square_corners: bool,
    pub resize_click: bool,
    pub bar_enabled: bool,
    pub bar_square: bool,
    pub bar_bold: bool,
    pub occupied_dot: bool,
    pub bar_height: i64,
    pub bar_font: String,
    pub bar_font_size: f64,
    pub highlight_enabled: bool,
    pub highlight_square: bool,
    pub highlight_width: i64,
    pub highlight_glow: i64,
    pub usage_enabled: bool,
    pub show_5h: bool,
    pub show_7d: bool,
    pub show_label: bool,
    pub show_percent: bool,
    pub show_gauge: bool,
}

impl Values {
    pub fn from_config(c: &Config) -> Values {
        Values {
            inner_gap: c.general.inner_gap as i64,
            outer_gap: c.general.outer_gap as i64,
            square_corners: c.general.square_corners,
            resize_click: c.mouse.resize_click,
            bar_enabled: c.bar.enabled,
            bar_square: c.bar.square,
            bar_bold: c.bar.bold,
            occupied_dot: c.bar.occupied_dot,
            bar_height: c.bar.height as i64,
            bar_font: c.bar.font.clone(),
            // Through text, so 13.3 stays 13.3 and not 13.300000190734863.
            bar_font_size: c.bar.font_size.to_string().parse().unwrap_or(13.0),
            highlight_enabled: c.highlight.enabled,
            highlight_square: c.highlight.square,
            highlight_width: c.highlight.width as i64,
            highlight_glow: c.highlight.glow as i64,
            usage_enabled: c.usage.enabled,
            show_5h: c.usage.show_5h,
            show_7d: c.usage.show_7d,
            show_label: c.usage.show_label,
            show_percent: c.usage.show_percent,
            show_gauge: c.usage.show_gauge,
        }
    }

    /// Every option as (section, key, value), in the order of the file.
    fn entries(&self) -> Vec<(&'static str, &'static str, Value)> {
        vec![
            ("general", "inner_gap", self.inner_gap.into()),
            ("general", "outer_gap", self.outer_gap.into()),
            ("general", "square_corners", self.square_corners.into()),
            ("bar", "enabled", self.bar_enabled.into()),
            ("bar", "height", self.bar_height.into()),
            ("bar", "font", self.bar_font.as_str().into()),
            ("bar", "font_size", self.bar_font_size.into()),
            ("bar", "square", self.bar_square.into()),
            ("bar", "bold", self.bar_bold.into()),
            ("bar", "occupied_dot", self.occupied_dot.into()),
            ("highlight", "enabled", self.highlight_enabled.into()),
            ("highlight", "width", self.highlight_width.into()),
            ("highlight", "glow", self.highlight_glow.into()),
            ("highlight", "square", self.highlight_square.into()),
            ("usage", "enabled", self.usage_enabled.into()),
            ("usage", "show_5h", self.show_5h.into()),
            ("usage", "show_7d", self.show_7d.into()),
            ("usage", "show_label", self.show_label.into()),
            ("usage", "show_percent", self.show_percent.into()),
            ("usage", "show_gauge", self.show_gauge.into()),
            ("mouse", "resize_click", self.resize_click.into()),
        ]
    }
}

/// The configuration `text` with `wanted` written into it. Only options that
/// differ from what `text` already says are touched; the rest of the file,
/// comments included, is returned as it was. Fails, changing nothing, if
/// `text` is not a valid configuration or the result would not be one.
pub fn apply_to_toml(text: &str, wanted: &Values) -> Result<String, String> {
    let current = Values::from_config(&Config::parse(text)?);
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let mut changed = false;
    for ((section, key, value), (_, _, old)) in wanted.entries().into_iter().zip(current.entries())
    {
        if value.to_string() == old.to_string() {
            continue;
        }
        changed = true;
        let table = doc
            .entry(section)
            .or_insert(Item::Table(Table::new()))
            .as_table_mut()
            .ok_or_else(|| format!("[{section}] is not a table"))?;
        match table.get_mut(key).and_then(Item::as_value_mut) {
            Some(v) => {
                // Keep the spacing and the comment that follows the value.
                let decor = v.decor().clone();
                *v = value;
                *v.decor_mut() = decor;
            }
            None => {
                table.insert(key, Item::Value(value));
            }
        }
    }
    if !changed {
        return Ok(text.to_string());
    }
    let mut out = doc.to_string();
    // The editor writes plain line feeds; keep a file's Windows line endings.
    if text.contains("\r\n") {
        out = out.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    Config::parse(&out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_CONFIG;

    fn defaults() -> Values {
        Values::from_config(&Config::default())
    }

    #[test]
    fn nothing_changed_leaves_the_file_as_it_was() {
        let shipped = Values::from_config(&Config::parse(DEFAULT_CONFIG).unwrap());
        assert_eq!(apply_to_toml(DEFAULT_CONFIG, &shipped).unwrap(), DEFAULT_CONFIG);
        assert_eq!(apply_to_toml("", &defaults()).unwrap(), "");
    }

    #[test]
    fn a_change_keeps_comments_and_everything_else() {
        let text = "# mine\n[general]\ninner_gap = 8   # between tiles\n\n[bar]\nheight = 24\n\n[keybindings]\n\"alt+x\" = \"close\"\n\n[[rules]]\nexe = \"a.exe\"\naction = \"float\"\n";
        let mut v = Values::from_config(&Config::parse(text).unwrap());
        v.inner_gap = 12;
        v.bar_square = true;
        let out = apply_to_toml(text, &v).unwrap();
        assert_eq!(
            out,
            "# mine\n[general]\ninner_gap = 12   # between tiles\n\n[bar]\nheight = 24\nsquare = true\n\n[keybindings]\n\"alt+x\" = \"close\"\n\n[[rules]]\nexe = \"a.exe\"\naction = \"float\"\n"
        );
        // Reading the result gives back what was asked for.
        assert_eq!(Values::from_config(&Config::parse(&out).unwrap()), v);
    }

    #[test]
    fn every_option_can_be_changed_in_the_shipped_file() {
        let wanted = Values {
            inner_gap: 4,
            outer_gap: 6,
            square_corners: true,
            resize_click: false,
            bar_enabled: false,
            bar_square: true,
            bar_bold: false,
            occupied_dot: false,
            bar_height: 30,
            bar_font: "Consolas".into(),
            bar_font_size: 13.3,
            highlight_enabled: false,
            highlight_square: true,
            highlight_width: 3,
            highlight_glow: 0,
            usage_enabled: true,
            show_5h: false,
            show_7d: true,
            show_label: false,
            show_percent: true,
            show_gauge: false,
        };
        let out = apply_to_toml(DEFAULT_CONFIG, &wanted).unwrap();
        assert_eq!(Values::from_config(&Config::parse(&out).unwrap()), wanted);
        assert!(out.lines().any(|l| l == "font_size = 13.3"), "no float noise");
        // Same number of lines: values changed where they stood.
        assert_eq!(out.lines().count(), DEFAULT_CONFIG.lines().count());
        assert!(out.contains("inner_gap = 4          # pixels between tiled windows"));
    }

    #[test]
    fn windows_line_endings_are_kept() {
        let mut v = defaults();
        v.inner_gap = 3;
        let out = apply_to_toml("[general]\r\ninner_gap = 8 # gap\r\n\r\n[bar]\r\n", &v).unwrap();
        assert_eq!(out, "[general]\r\ninner_gap = 3 # gap\r\n\r\n[bar]\r\n");
    }

    #[test]
    fn a_missing_section_is_added() {
        let mut v = defaults();
        v.resize_click = false;
        let out = apply_to_toml("[general]\ninner_gap = 8\n", &v).unwrap();
        assert_eq!(out, "[general]\ninner_gap = 8\n\n[mouse]\nresize_click = false\n");
    }

    #[test]
    fn a_value_the_configuration_rejects_is_not_written() {
        let mut v = defaults();
        v.bar_height = 0;
        assert!(apply_to_toml("", &v).unwrap_err().contains("bar.height"));
        v = defaults();
        v.highlight_width = 99;
        assert!(apply_to_toml(DEFAULT_CONFIG, &v).is_err());
        // A file that is already broken is left for the user to fix by hand.
        assert!(apply_to_toml("[general]\nno_such_key = 1\n", &defaults()).is_err());
    }
}

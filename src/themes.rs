//! Built-in color themes and user-saved custom themes.
//!
//! A theme only carries the six global colour fields. Applying one overwrites
//! those fields in the live preset; keys, layout, window and animation options
//! stay untouched, and per-key overrides keep taking precedence as usual.
//! Custom themes are stored in `themes.toml` in the data directory so they can
//! be reused across presets.

use std::path::Path;

use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};

use crate::config::{self, Color, Config};
use crate::lang;

const THEMES_FILE: &str = "themes.toml";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemeColors {
    pub background: Color,
    pub key: Color,
    pub border: Color,
    pub bar: Color,
    pub font: Color,
    pub press_font: Color,
}

impl ThemeColors {
    pub fn from_config(config: &Config) -> Self {
        Self {
            background: config.background_color,
            key: config.key_color,
            border: config.border_color,
            bar: config.bar_color,
            font: config.font_color,
            press_font: config.press_font_color,
        }
    }

    pub fn apply_to(self, config: &mut Config) {
        config.background_color = self.background;
        config.key_color = self.key;
        config.border_color = self.border;
        config.bar_color = self.bar;
        config.font_color = self.font;
        config.press_font_color = self.press_font;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinTheme {
    Default,
    Light,
    Dark,
    Esports,
}

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color { r, g, b, a }
}

impl BuiltinTheme {
    pub const ALL: [Self; 4] = [Self::Default, Self::Light, Self::Dark, Self::Esports];

    pub fn code(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Esports => "esports",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL
            .into_iter()
            .position(|theme| theme == self)
            .unwrap_or(0)
    }

    pub fn colors(self) -> ThemeColors {
        match self {
            Self::Default => ThemeColors {
                background: rgba(0, 0, 0, 255),
                key: rgba(0, 0, 0, 0),
                border: rgba(255, 255, 255, 255),
                bar: rgba(255, 255, 255, 100),
                font: rgba(255, 255, 255, 255),
                press_font: rgba(255, 255, 255, 255),
            },
            Self::Light => ThemeColors {
                background: rgba(242, 244, 248, 255),
                key: rgba(255, 255, 255, 204),
                border: rgba(51, 65, 85, 255),
                bar: rgba(37, 99, 235, 230),
                font: rgba(15, 23, 42, 255),
                press_font: rgba(255, 255, 255, 255),
            },
            Self::Dark => ThemeColors {
                background: rgba(11, 18, 32, 242),
                key: rgba(30, 41, 59, 255),
                border: rgba(71, 85, 105, 255),
                bar: rgba(56, 189, 248, 204),
                font: rgba(226, 232, 240, 255),
                press_font: rgba(248, 250, 252, 255),
            },
            Self::Esports => ThemeColors {
                background: rgba(0, 0, 0, 255),
                key: rgba(0, 0, 0, 0),
                border: rgba(255, 230, 0, 255),
                bar: rgba(255, 46, 136, 255),
                font: rgba(255, 255, 255, 255),
                press_font: rgba(0, 0, 0, 255),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomTheme {
    pub name: String,
    pub colors: ThemeColors,
}

/// Names used by built-in themes (in both UI languages) cannot be reused for
/// custom themes, so a button in the list is never ambiguous.
pub fn is_reserved_name(name: &str) -> bool {
    let name = name.trim();
    BuiltinTheme::ALL
        .iter()
        .any(|theme| theme.code().eq_ignore_ascii_case(name))
        || lang::EN
            .theme_names
            .iter()
            .chain(lang::ZH.theme_names.iter())
            .any(|label| label.eq_ignore_ascii_case(name))
}

/// Parses `themes.toml`. Missing files and malformed entries are ignored, so a
/// hand-edited file never prevents the app from starting.
pub fn load_custom(dir: &Path) -> Vec<CustomTheme> {
    let path = dir.join(THEMES_FILE);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(document) = text.parse::<DocumentMut>() else {
        log::warn!("could not parse {}", path.display());
        return Vec::new();
    };
    let Some(entries) = document.get("themes").and_then(Item::as_array_of_tables) else {
        return Vec::new();
    };
    let mut themes: Vec<CustomTheme> = Vec::new();
    for entry in entries.iter() {
        let Some(name) = entry
            .get("name")
            .and_then(Item::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let color = |key: &str| {
            entry
                .get(key)
                .and_then(Item::as_str)
                .and_then(config::parse_color)
        };
        let (Some(background), Some(key), Some(border), Some(bar), Some(font), Some(press_font)) = (
            color("background_color"),
            color("key_color"),
            color("border_color"),
            color("bar_color"),
            color("font_color"),
            color("press_font_color"),
        ) else {
            continue;
        };
        let colors = ThemeColors {
            background,
            key,
            border,
            bar,
            font,
            press_font,
        };
        if let Some(existing) = themes
            .iter_mut()
            .find(|theme| theme.name.eq_ignore_ascii_case(name))
        {
            existing.name = name.to_string();
            existing.colors = colors;
        } else {
            themes.push(CustomTheme {
                name: name.to_string(),
                colors,
            });
        }
    }
    themes
}

pub fn save_custom(dir: &Path, themes: &[CustomTheme]) -> Result<(), String> {
    let mut document = DocumentMut::new();
    let mut entries = ArrayOfTables::new();
    for theme in themes {
        let mut table = Table::new();
        table.insert("name", value(theme.name.as_str()));
        table.insert(
            "background_color",
            value(config::hex(theme.colors.background)),
        );
        table.insert("key_color", value(config::hex(theme.colors.key)));
        table.insert("border_color", value(config::hex(theme.colors.border)));
        table.insert("bar_color", value(config::hex(theme.colors.bar)));
        table.insert("font_color", value(config::hex(theme.colors.font)));
        table.insert(
            "press_font_color",
            value(config::hex(theme.colors.press_font)),
        );
        entries.push(table);
    }
    document.insert("themes", Item::ArrayOfTables(entries));
    let path = dir.join(THEMES_FILE);
    std::fs::write(&path, document.to_string())
        .map_err(|error| format!("Could not write {}: {error}", path.display()))
}

/// Saves the current colors under `name`, replacing an existing custom theme
/// with the same name (case-insensitive). Calls `save_custom` afterwards.
pub fn upsert_custom(
    dir: &Path,
    themes: &mut Vec<CustomTheme>,
    name: &str,
    colors: ThemeColors,
) -> Result<(), String> {
    let name = name.trim();
    if let Some(existing) = themes
        .iter_mut()
        .find(|theme| theme.name.eq_ignore_ascii_case(name))
    {
        existing.name = name.to_string();
        existing.colors = colors;
    } else {
        themes.push(CustomTheme {
            name: name.to_string(),
            colors,
        });
    }
    save_custom(dir, themes)
}

pub fn remove_custom(dir: &Path, themes: &mut Vec<CustomTheme>, name: &str) -> Result<(), String> {
    themes.retain(|theme| theme.name != name);
    save_custom(dir, themes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("keyoverlay-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn builtin_themes_only_replace_colors() {
        let dir = scratch("builtin-themes");
        let file = "theme.toml";
        let mut config = config::load(&dir, config::DEFAULT_PRESET).unwrap();
        config.keys = vec!["S".into(), "D".into(), "K".into(), "L".into()];
        config.display_keys = vec!["a".into(), "b".into(), "c".into(), "d".into()];
        config.window_width = 640;
        config.window_height = 480;
        config.key_size = 88;
        config.margin = 12;
        config.bar_speed = 777.0;
        config.max_fps = 144;
        config.press_scale = 12;
        config.press_duration_ms = 140;
        config.fading = false;
        config.click_through = true;
        config.always_on_top = true;
        config.language = crate::lang::Language::Zh;
        let before = config.clone();

        for theme in BuiltinTheme::ALL {
            let colors = theme.colors();
            colors.apply_to(&mut config);
            assert_eq!(ThemeColors::from_config(&config), colors);

            // Everything except the six colour fields stays as it was.
            assert_eq!(config.keys, before.keys);
            assert_eq!(config.display_keys, before.display_keys);
            assert_eq!(config.window_width, before.window_width);
            assert_eq!(config.window_height, before.window_height);
            assert_eq!(config.key_size, before.key_size);
            assert_eq!(config.margin, before.margin);
            assert_eq!(config.bar_speed, before.bar_speed);
            assert_eq!(config.max_fps, before.max_fps);
            assert_eq!(config.press_scale, before.press_scale);
            assert_eq!(config.press_duration_ms, before.press_duration_ms);
            assert_eq!(config.fading, before.fading);
            assert_eq!(config.click_through, before.click_through);
            assert_eq!(config.always_on_top, before.always_on_top);
            assert_eq!(config.language, before.language);
        }

        // The save/load round trip keeps the applied theme and comments.
        BuiltinTheme::Esports.colors().apply_to(&mut config);
        config::ensure_presets(&dir).unwrap();
        config::save(&dir, file, &config).unwrap();
        let reloaded = config::load(&dir, file).unwrap();
        assert_eq!(
            ThemeColors::from_config(&reloaded),
            BuiltinTheme::Esports.colors()
        );
        let written = std::fs::read_to_string(dir.join("presets").join(file)).unwrap();
        assert!(written.contains("# distance from the window edge"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_themes_round_trip_and_replace_by_name() {
        let dir = scratch("custom-themes");
        assert!(load_custom(&dir).is_empty());

        let mut themes = Vec::new();
        upsert_custom(&dir, &mut themes, "Ocean", BuiltinTheme::Dark.colors()).unwrap();
        upsert_custom(&dir, &mut themes, "Sunset", BuiltinTheme::Esports.colors()).unwrap();
        let loaded = load_custom(&dir);
        assert_eq!(loaded, themes);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].name, "Ocean");

        // Same name in another case updates the existing entry.
        upsert_custom(&dir, &mut themes, "ocean", BuiltinTheme::Light.colors()).unwrap();
        assert_eq!(themes.len(), 2);
        let loaded = load_custom(&dir);
        assert_eq!(loaded[0].name, "ocean");
        assert_eq!(loaded[0].colors, BuiltinTheme::Light.colors());

        remove_custom(&dir, &mut themes, "Sunset").unwrap();
        let loaded = load_custom(&dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "ocean");

        // Deleting the last theme leaves an empty file that still loads.
        remove_custom(&dir, &mut themes, "ocean").unwrap();
        assert!(load_custom(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_custom_theme_entries_are_skipped() {
        let dir = scratch("bad-themes");
        let text = r##"
[[themes]]
name = "Incomplete"
background_color = "#000000FF"

[[themes]]
name = "Broken"
background_color = "not-a-color"
key_color = "#00000000"
border_color = "#FFFFFFFF"
bar_color = "#FFFFFFFF"
font_color = "#FFFFFFFF"
press_font_color = "#FFFFFFFF"

[[themes]]
name = "Good"
background_color = "#010203FF"
key_color = "#11121314"
border_color = "#21222324"
bar_color = "#31323334"
font_color = "#41424344"
press_font_color = "#51525354"
"##;
        std::fs::write(dir.join(THEMES_FILE), text).unwrap();
        let loaded = load_custom(&dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "Good");
        assert_eq!(
            loaded[0].colors,
            ThemeColors {
                background: Color {
                    r: 1,
                    g: 2,
                    b: 3,
                    a: 255
                },
                key: Color {
                    r: 0x11,
                    g: 0x12,
                    b: 0x13,
                    a: 0x14
                },
                border: Color {
                    r: 0x21,
                    g: 0x22,
                    b: 0x23,
                    a: 0x24
                },
                bar: Color {
                    r: 0x31,
                    g: 0x32,
                    b: 0x33,
                    a: 0x34
                },
                font: Color {
                    r: 0x41,
                    g: 0x42,
                    b: 0x43,
                    a: 0x44
                },
                press_font: Color {
                    r: 0x51,
                    g: 0x52,
                    b: 0x53,
                    a: 0x54
                },
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn builtin_theme_names_are_reserved() {
        assert!(is_reserved_name("default"));
        assert!(is_reserved_name(" Light "));
        assert!(is_reserved_name("Dark"));
        assert!(is_reserved_name("esports"));
        assert!(is_reserved_name("亮色"));
        assert!(is_reserved_name("电竞高对比"));
        assert!(!is_reserved_name("Ocean"));
        assert!(!is_reserved_name(""));
    }
}

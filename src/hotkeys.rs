//! Global shortcut bindings (`hotkeys.toml` in the data directory).

use std::path::Path;

use nsh_core::desktop::Shortcut;
use toml_edit::{DocumentMut, Item, value};

const FILE: &str = "hotkeys.toml";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Settings,
    Quit,
    ToggleOverlay,
    ToggleClickThrough,
    NextPreset,
    ResetCounters,
}

impl Action {
    pub const ALL: [Self; 6] = [
        Self::Settings,
        Self::Quit,
        Self::ToggleOverlay,
        Self::ToggleClickThrough,
        Self::NextPreset,
        Self::ResetCounters,
    ];

    pub fn index(self) -> usize {
        match self {
            Self::Settings => 0,
            Self::Quit => 1,
            Self::ToggleOverlay => 2,
            Self::ToggleClickThrough => 3,
            Self::NextPreset => 4,
            Self::ResetCounters => 5,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Settings => "settings",
            Self::Quit => "quit",
            Self::ToggleOverlay => "toggle_overlay",
            Self::ToggleClickThrough => "toggle_click_through",
            Self::NextPreset => "next_preset",
            Self::ResetCounters => "reset_counters",
        }
    }

    pub fn default_shortcut(self) -> &'static str {
        match self {
            Self::Settings => "ctrl+alt+k",
            Self::Quit => "ctrl+alt+q",
            Self::ToggleOverlay => "ctrl+alt+h",
            Self::ToggleClickThrough => "ctrl+alt+shift+t",
            Self::NextPreset => "ctrl+alt+n",
            Self::ResetCounters => "ctrl+alt+r",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hotkeys {
    entries: [String; 6],
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self::defaults()
    }
}

impl Hotkeys {
    pub fn defaults() -> Self {
        let mut entries: [String; 6] = Default::default();
        for action in Action::ALL {
            entries[action.index()] = action.default_shortcut().to_string();
        }
        Self { entries }
    }

    pub fn empty() -> Self {
        Self {
            entries: Default::default(),
        }
    }

    pub fn get(&self, action: Action) -> &str {
        &self.entries[action.index()]
    }

    pub fn set(&mut self, action: Action, shortcut: impl Into<String>) {
        self.entries[action.index()] = shortcut.into();
    }

    pub fn load(dir: &Path) -> Self {
        let path = dir.join(FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let defaults = Self::defaults();
                if let Err(error) = defaults.save(dir) {
                    log::warn!("{error}");
                }
                return defaults;
            }
            Err(error) => {
                log::warn!("could not read {}: {error}", path.display());
                return Self::defaults();
            }
        };
        let document = match text.parse::<DocumentMut>() {
            Ok(document) => document,
            Err(error) => {
                log::warn!("could not parse {}: {error}", path.display());
                return Self::defaults();
            }
        };
        let mut hotkeys = Self::defaults();
        for action in Action::ALL {
            let Some(shortcut) = document
                .get(action.key())
                .and_then(Item::as_str)
                .map(str::trim)
            else {
                continue;
            };
            if shortcut.is_empty() {
                hotkeys.set(action, "");
            } else if validate(shortcut).is_ok() {
                hotkeys.set(action, shortcut.to_ascii_lowercase());
            } else {
                log::warn!(
                    "ignoring invalid hotkey {} = {shortcut:?}",
                    action.key()
                );
            }
        }
        hotkeys
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        let mut document = DocumentMut::new();
        for action in Action::ALL {
            document[action.key()] = value(self.get(action));
        }
        std::fs::create_dir_all(dir)
            .map_err(|error| format!("Could not create {}: {error}", dir.display()))?;
        std::fs::write(dir.join(FILE), document.to_string())
            .map_err(|error| format!("Could not write {FILE}: {error}"))
    }

    /// The other action already using `shortcut`, comparing parsed shortcuts so
    /// case and modifier order do not matter.
    pub fn conflict(&self, action: Action, shortcut: &str) -> Option<Action> {
        let parsed = parse(shortcut)?;
        Action::ALL.into_iter().find(|&other| {
            other != action
                && !self.get(other).is_empty()
                && parse(self.get(other)) == Some(parsed)
        })
    }
}

pub fn parse(shortcut: &str) -> Option<Shortcut> {
    Shortcut::parse(shortcut, false).ok()
}

pub fn validate(shortcut: &str) -> Result<Shortcut, String> {
    Shortcut::parse(shortcut, false).map_err(|error| error.to_string())
}

pub fn label(shortcut: &str) -> String {
    match Shortcut::parse(shortcut, false) {
        Ok(shortcut) => shortcut.label(),
        Err(_) => shortcut.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "keyoverlay-hotkeys-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn defaults_are_valid_and_distinct() {
        let hotkeys = Hotkeys::defaults();
        for action in Action::ALL {
            assert!(validate(hotkeys.get(action)).is_ok());
            assert_eq!(hotkeys.conflict(action, hotkeys.get(action)), None);
        }
    }

    #[test]
    fn load_save_and_fallback() {
        let dir = scratch();
        let mut hotkeys = Hotkeys::defaults();
        hotkeys.set(Action::Settings, "ctrl+shift+s");
        hotkeys.save(&dir).unwrap();
        assert_eq!(Hotkeys::load(&dir).get(Action::Settings), "ctrl+shift+s");
        std::fs::write(
            dir.join(FILE),
            "settings = \"ctrl+shift+s\"\nquit = \"not a shortcut\"\n",
        )
        .unwrap();
        let loaded = Hotkeys::load(&dir);
        assert_eq!(loaded.get(Action::Settings), "ctrl+shift+s");
        assert_eq!(loaded.get(Action::Quit), Action::Quit.default_shortcut());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn conflict_uses_parsed_shortcuts() {
        let hotkeys = Hotkeys::defaults();
        assert_eq!(
            hotkeys.conflict(Action::ToggleOverlay, "Alt+Ctrl+K"),
            Some(Action::Settings)
        );
    }
}

//! Small persistent state that is not part of a preset: where the overlay was
//! last positioned and which preset was selected.

use std::collections::BTreeMap;
use std::path::Path;

use toml_edit::{Array, DocumentMut, Item, Table, value};

use crate::config::{self, Color};

const STATE_FILE: &str = "state.toml";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Positions {
    pub overlay: Option<(f32, f32)>,
    pub stats: Option<(f32, f32)>,
    pub text: Option<(f32, f32)>,
}

impl Positions {
    fn read(table: &Table) -> Self {
        let pair = |x: &str, y: &str| {
            let x = table.get(x)?.as_float()? as f32;
            let y = table.get(y)?.as_float()? as f32;
            (x.is_finite() && y.is_finite()).then_some((x, y))
        };
        Self {
            overlay: pair("overlay_x", "overlay_y"),
            stats: pair("stats_x", "stats_y"),
            text: pair("text_x", "text_y"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppState {
    pub positions: BTreeMap<String, Positions>,
    pub last_preset: Option<String>,
    /// Persistent per-key counters, keyed by preset file name.
    pub counters: BTreeMap<String, Vec<u32>>,
    /// Persistent total presses, keyed by preset file name.
    pub totals: BTreeMap<String, u64>,
    /// Most recently used colors, newest first (at most 12).
    pub recent_colors: Vec<Color>,
}

pub fn load(dir: &Path) -> AppState {
    let Ok(text) = std::fs::read_to_string(dir.join(STATE_FILE)) else {
        return AppState::default();
    };
    let Ok(document) = text.parse::<DocumentMut>() else {
        log::warn!("ignoring unreadable state file {}", STATE_FILE);
        return AppState::default();
    };
    let mut positions = BTreeMap::new();
    if let Some(table) = document.get("positions").and_then(Item::as_table) {
        for (name, item) in table.iter() {
            if let Some(entry) = item.as_table() {
                positions.insert(name.to_owned(), Positions::read(entry));
            }
        }
    }
    // Before 0.5.1 every preset used the same three desktop coordinates.
    let legacy = Positions::read(document.as_table());
    if legacy != Positions::default() {
        for name in config::list_presets(dir).unwrap_or_default() {
            positions.entry(name).or_insert(legacy);
        }
    }
    let last_preset = document
        .get("last_preset")
        .and_then(Item::as_str)
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    let mut counters = BTreeMap::new();
    if let Some(table) = document.get("counters").and_then(Item::as_table) {
        for (name, item) in table.iter() {
            let Some(array) = item.as_array() else {
                continue;
            };
            let values: Vec<u32> = array
                .iter()
                .filter_map(|value| value.as_integer())
                .map(|value| value.max(0) as u32)
                .collect();
            counters.insert(name.to_string(), values);
        }
    }
    let mut totals = BTreeMap::new();
    if let Some(table) = document.get("totals").and_then(Item::as_table) {
        for (name, item) in table.iter() {
            if let Some(value) = item.as_integer() {
                totals.insert(name.to_string(), value.max(0) as u64);
            }
        }
    }
    let recent_colors = document
        .get("recent_colors")
        .and_then(Item::as_array)
        .map(|array| {
            array
                .iter()
                .filter_map(|value| value.as_str())
                .filter_map(config::parse_color)
                .take(12)
                .collect()
        })
        .unwrap_or_default();
    AppState {
        positions,
        last_preset,
        counters,
        totals,
        recent_colors,
    }
}

pub fn save(dir: &Path, state: &AppState) -> Result<(), String> {
    let mut document = DocumentMut::new();
    if !state.positions.is_empty() {
        let mut positions = Table::new();
        positions.set_implicit(true);
        for (name, saved) in &state.positions {
            let mut entry = Table::new();
            for (x_key, y_key, position) in [
                ("overlay_x", "overlay_y", saved.overlay),
                ("stats_x", "stats_y", saved.stats),
                ("text_x", "text_y", saved.text),
            ] {
                if let Some((x, y)) = position {
                    entry.insert(x_key, value(x as f64));
                    entry.insert(y_key, value(y as f64));
                }
            }
            positions.insert(name, Item::Table(entry));
        }
        document["positions"] = Item::Table(positions);
    }
    if let Some(name) = &state.last_preset {
        document["last_preset"] = value(name.as_str());
    }
    if !state.counters.is_empty() {
        let mut table = Table::new();
        for (name, counts) in &state.counters {
            let mut array = Array::new();
            for count in counts {
                array.push(*count as i64);
            }
            table.insert(name, value(array));
        }
        document["counters"] = Item::Table(table);
    }
    if !state.totals.is_empty() {
        let mut table = Table::new();
        for (name, total) in &state.totals {
            table.insert(name, value(*total as i64));
        }
        document["totals"] = Item::Table(table);
    }
    if !state.recent_colors.is_empty() {
        let mut array = Array::new();
        for color in state.recent_colors.iter().take(12) {
            array.push(config::hex(*color));
        }
        document["recent_colors"] = value(array);
    }
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("Could not create {}: {error}", dir.display()))?;
    std::fs::write(dir.join(STATE_FILE), document.to_string())
        .map_err(|error| format!("Could not write {STATE_FILE}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_layout_is_migrated_once_and_presets_then_move_independently() {
        let dir = std::env::temp_dir().join(format!("ko-layout-{}", std::process::id()));
        config::ensure_presets(&dir).unwrap();
        config::duplicate_preset(&dir, config::DEFAULT_PRESET, "raid.toml").unwrap();
        std::fs::write(dir.join(STATE_FILE),
            "overlay_x = -200.0\noverlay_y = 45.0\nstats_x = 55.0\nstats_y = 64.0\ntext_x = 120.0\ntext_y = 70.0").unwrap();
        let mut state = load(&dir);
        let original = state.positions[config::DEFAULT_PRESET];
        assert_eq!(original.overlay, Some((-200.0, 45.0)));
        assert_eq!(original.stats, Some((55.0, 64.0)));
        assert_eq!(original.text, Some((120.0, 70.0)));
        assert_eq!(state.positions["raid.toml"], original);
        state.positions.get_mut("raid.toml").unwrap().text = Some((400.0, 500.0));
        save(&dir, &state).unwrap();
        let mut state = load(&dir);
        assert_eq!(state.positions[config::DEFAULT_PRESET], original);
        assert_eq!(state.positions["raid.toml"].text, Some((400.0, 500.0)));
        state.positions.remove("raid.toml");
        save(&dir, &state).unwrap();
        assert!(!load(&dir).positions.contains_key("raid.toml"));
        let exported = dir.join("export.toml");
        config::export_preset(&dir, "raid.toml", &exported).unwrap();
        assert!(!std::fs::read_to_string(exported).unwrap().contains("overlay_x"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn state_round_trips() {
        let dir = std::env::temp_dir().join(format!(
            "keyoverlay-state-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut state = AppState {
            positions: BTreeMap::from([("osu.toml".to_owned(), Positions {
                overlay: Some((12.5, -3.0)),
                stats: Some((-320.0, 50.0)),
                text: Some((80.0, 99.5)),
            })]),
            last_preset: Some("osu.toml".to_string()),
            ..Default::default()
        };
        state.counters.insert("osu.toml".to_string(), vec![3, 7]);
        state.totals.insert("osu.toml".to_string(), 10);
        state.recent_colors = vec![
            Color {
                r: 88,
                g: 166,
                b: 255,
                a: 255,
            },
            Color {
                r: 0,
                g: 0,
                b: 0,
                a: 128,
            },
        ];
        save(&dir, &state).unwrap();
        assert_eq!(load(&dir), state);
        let _ = std::fs::remove_dir_all(dir);
    }
}

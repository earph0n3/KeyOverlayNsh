//! KeyOverlay on Native Shell (NSH), Windows backend.
//!
//! The overlay and the settings window are declared as NSH windows; the
//! overlay is drawn on an NSH canvas each display frame while a background
//! task polls the keyboard/mouse through `GetAsyncKeyState`.

mod appdir;
mod config;
mod control;
mod filedialog;
mod hotkeys;
mod input;
mod keys;
mod lang;
mod layout;
mod overlay;
mod preview;
mod process;
mod settings;
mod state;
mod statefile;
mod themes;

use std::future::poll_fn;
use std::path::{Path, PathBuf};
use std::task::Poll;
use std::time::{Duration, Instant, UNIX_EPOCH};

use nsh_core::desktop::{
    WindowAttributes, WindowKind, WindowLevel, WindowMode, WindowPlacement,
    WindowPointerEvents, WindowPosition,
};
use nsh_core::element::desktop::{
    MenuItem, OpenChange, current_window, quit, register_global_shortcut, set_tray, tray,
    unregister_global_shortcut, window as app_window,
};
use nsh_core::prelude::*;

use crate::config::Config;
use crate::hotkeys::{Action as HotkeyAction, Hotkeys};
use crate::layout::Square;
use crate::overlay::{Background, style_color};
use crate::state::KeySlot;

/// Base size bump of the settings window: at 100% DPI the original numbers
/// came out smaller than a normal Windows dialog, so everything is drawn 1.1x
/// and then multiplied by the user's own zoom (NSH scales points by the
/// display's DPI itself).
pub const UI_BASE_SCALE: f32 = 1.1;
pub const SETTINGS_SIZE: (f32, f32) = (980.0, 780.0);
const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Capabilities the app declares (`nsh.json` carries the same object for
/// `nsh run` / `nsh package`; `cargo run` applies this one).
pub const CAPABILITIES_JSON: &str = r#"{
  "application": true,
  "windows": {
    "kinds": ["normal", "overlay"],
    "levels": ["normal", "floating", "aboveDock"],
    "max": 12,
    "overlay": true
  }
}"#;

/// The crate's UI set and shipped assets (the embedded Consolas face).
#[native_module("keyoverlay/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
    registry.assets(assets!());
}

pub enum StartupError {
    Config(String),
    InvalidKey(String),
}

impl StartupError {
    pub fn message(&self) -> &str {
        match self {
            Self::Config(message) | Self::InvalidKey(message) => message,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    Layout,
    Keys,
    Appearance,
    Background,
    Animation,
    Statistics,
    Window,
    Hotkeys,
    Presets,
    Interface,
}

impl SettingsPage {
    const EDIT: [Self; 5] = [Self::Layout, Self::Keys, Self::Appearance, Self::Background, Self::Animation];
    const DISPLAY: [Self; 2] = [Self::Window, Self::Statistics];
    const MANAGE: [Self; 3] = [Self::Presets, Self::Hotkeys, Self::Interface];
}

#[derive(Clone, Debug)]
pub struct ImageEntry {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Small PNG data URI for the settings list, decoded once per scan.
    pub thumbnail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingAction {
    Switch(String),
    Close,
    Revert,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetNameAction {
    Rename,
    Copy,
}

pub struct Model {
    pub dir: PathBuf,
    pub preset_name: String,
    pub preset_dirty: bool,
    pub config: Config,

    pub squares: Vec<Square>,
    layout_drag: Option<layout::Drag>,
    pub labels: Vec<String>,
    pub inputs: Vec<keys::Input>,
    pub slots: Vec<KeySlot>,
    pub pressed: Vec<bool>,
    pub background: Option<Background>,
    pub background_name: String,
    pub preview_test: preview::PreviewTest,
    pub period: Duration,
    pub last_tick: Instant,
    pub input: input::InputState,
    pub presses: Vec<u32>,
    pub total_presses: u64,
    pub kps: u32,
    pub press_times: Vec<Instant>,
    pub counters_dirty: bool,
    pub last_counter_save: Instant,
    pub state: statefile::AppState,
    pub hotkeys: Hotkeys,
    pub registered_hotkeys: Hotkeys,
    pub hotkey_capture: Option<HotkeyAction>,
    pub hotkey_capture_armed: bool,
    pub overlay_visible: bool,
    pub overlay_shown: bool,
    pub process_matched: bool,
    pub control: control::Controller,

    // Settings UI transient state.
    pub color_tab: usize,
    pub capture: Option<usize>,
    pub capture_armed: bool,
    pub candidates: Vec<(&'static str, u32)>,
    pub images: Vec<ImageEntry>,
    pub images_signature: Option<String>,
    pub presets: Vec<String>,
    pub custom_themes: Vec<themes::CustomTheme>,
    pub preset_menu_open: bool,
    pub new_preset_open: bool,
    pub new_preset_template: Option<config::PresetTemplate>,
    pub expanded_key: Option<usize>,
    pub pending_action: Option<PendingAction>,
    pub preset_name_action: Option<PresetNameAction>,
    pub background_mode_menu_open: bool,
    pub status: Option<(String, Instant)>,
    pub recent_colors: Vec<config::Color>,
}

impl Model {
    pub fn load(dir: PathBuf, preset_name: String) -> Result<Self, StartupError> {
        config::ensure_presets(&dir).map_err(StartupError::Config)?;
        let config = config::load(&dir, &preset_name).map_err(StartupError::Config)?;
        let presets = config::list_presets(&dir).unwrap_or_default();
        let custom_themes = themes::load_custom(&dir);
        let mut state = statefile::load(&dir);
        state.last_preset = Some(preset_name.clone());
        let recent_colors = state.recent_colors.clone();
        let hotkeys = Hotkeys::load(&dir);
        let mut model = Self {
            dir,
            preset_name,
            preset_dirty: false,
            config,
            squares: Vec::new(),
            layout_drag: None,
            labels: Vec::new(),
            inputs: Vec::new(),
             slots: Vec::new(),
             pressed: Vec::new(),
            background: None,
            background_name: String::new(),
            preview_test: preview::PreviewTest::new(),
             period: Duration::ZERO,
            last_tick: Instant::now(),
            input: input::InputState::new(),
            presses: Vec::new(),
            total_presses: 0,
            kps: 0,
            press_times: Vec::new(),
            counters_dirty: false,
            last_counter_save: Instant::now(),
            state,
            hotkeys,
            registered_hotkeys: Hotkeys::empty(),
            hotkey_capture: None,
            hotkey_capture_armed: true,
            overlay_visible: true,
            overlay_shown: true,
            process_matched: true,
            control: control::Controller::new(),
            color_tab: 0,
            capture: None,
            capture_armed: true,
            candidates: keys::capture_candidates(),
            images: Vec::new(),
            images_signature: None,
            presets,
            custom_themes,
            preset_menu_open: false,
            new_preset_open: false,
            new_preset_template: None,
            expanded_key: None,
            pending_action: None,
            preset_name_action: None,
            background_mode_menu_open: false,
            status: None,
            recent_colors,
        };
        model.rescan_images();
        model.rebuild().map_err(StartupError::InvalidKey)?;
        model.restore_counters_from_state();
        Ok(model)
    }

    /// Raw mouse input is only needed for mouse-bound keys or while the
    /// settings window captures a binding; otherwise its movement flood
    /// costs CPU while a game is running.
    fn sync_raw_input(&self) {
        input::set_mouse_needed(
            self.inputs.iter().any(|input| matches!(input, keys::Input::Mouse(_)))
                || self.capture.is_some()
                || self.hotkey_capture.is_some(),
        );
    }

    /// Restores per-key counters and total presses from saved state when the
    /// preset keeps cumulative counters; otherwise resets them for this run.
    fn positions(&self) -> statefile::Positions {
        self.state.positions.get(&self.preset_name).copied().unwrap_or_default()
    }

    pub fn restore_counters_from_state(&mut self) {
        let persistent = self.config.counter_persistent;
        let saved_counts = self.state.counters.get(&self.preset_name).cloned();
        let saved_total = self.state.totals.get(&self.preset_name).copied();
        for (index, slot) in self.slots.iter_mut().enumerate() {
            slot.counter = if persistent {
                saved_counts
                    .as_ref()
                    .and_then(|counts| counts.get(index))
                    .copied()
                    .unwrap_or(0)
            } else {
                0
            };
            slot.hold = 0;
            slot.pending = 0;
            slot.pressed = false;
            slot.bars.clear();
            slot.anim = 0.0;
        }
        self.total_presses = if persistent {
            saved_total.unwrap_or_else(|| self.slots.iter().map(|slot| slot.counter as u64).sum())
        } else {
            0
        };
        self.kps = 0;
        self.press_times.clear();
        self.counters_dirty = false;
        self.last_counter_save = Instant::now();
    }

    fn auto_show_active(&self) -> bool {
        process::auto_show_active(self.config.auto_show_process, &self.config.target_process)
    }

    fn desired_overlay_visible(&self) -> bool {
        process::desired_overlay_visible(
            self.overlay_visible,
            self.auto_show_active(),
            self.process_matched,
        )
    }

    /// Queries the current foreground process and stores the match result.
    fn refresh_process_match(&mut self) {
        if self.auto_show_active() {
            self.process_matched = process::foreground_process_matches(&self.config.target_process);
        } else {
            self.process_matched = true;
        }
    }

    /// Stores the current counters for this preset when cumulative counting
    /// is enabled.
    pub fn store_counters_in_state(&mut self) {
        if self.config.counter_persistent {
            let name = self.preset_name.clone();
            let counts: Vec<u32> = self.slots.iter().map(|slot| slot.counter).collect();
            self.state.counters.insert(name.clone(), counts);
            self.state.totals.insert(name, self.total_presses);
        }
    }

    /// Rebuilds everything derived from the configuration.
    pub fn rebuild(&mut self) -> Result<(), String> {
        let ratio_y = self.config.window_height as f32 / 960.0;
        let mut inputs = Vec::with_capacity(self.config.keys.len());
        let mut labels = Vec::with_capacity(self.config.keys.len());
        for (index, name) in self.config.keys.iter().enumerate() {
            let parsed = keys::parse(name)?;
            let display = self
                .config
                .display_keys
                .get(index)
                .map(String::as_str)
                .unwrap_or_default();
            labels.push(if display.is_empty() {
                parsed.label
            } else {
                display.to_string()
            });
            inputs.push(parsed.input);
        }
        let mut squares = layout::create_squares(
            self.config.keys.len() as u32,
            self.config.outline_thickness,
            self.config.key_size,
            self.config.margin,
            self.config.window_width,
            ratio_y,
        );

        for (square, position) in squares.iter_mut().zip(&self.config.key_positions) {
            if let Some((x, y)) = position {
                square.place(&self.config, *x as f32, *y as f32, 1);
            }
        }
        self.layout_drag = None;

        let background = if self.config.background_image.is_empty() {
            None
        } else if self.background_name == self.config.background_image {
            self.background.clone()
        } else {
            let path = self
                .dir
                .join("Resources")
                .join(&self.config.background_image);
            match std::fs::read(&path) {
                Ok(bytes) => match image::image_dimensions(&path) {
                    Ok((width, height)) if width > 0 && height > 0 => Some(Background {
                        uri: overlay::image_data_uri(&path, &bytes),
                        width: width as f32,
                        height: height as f32,
                    }),
                    Ok(_) => {
                        log::warn!("background image has an invalid size: {}", path.display());
                        None
                    }
                    Err(error) => {
                        log::warn!("could not read background {}: {error}", path.display());
                        None
                    }
                },
                Err(error) => {
                    log::warn!("could not load background {}: {error}", path.display());
                    None
                }
            }
        };

        let count = inputs.len();
        self.inputs = inputs;
        self.sync_raw_input();
        self.labels = labels;
        self.squares = squares;
        self.slots.resize_with(count, KeySlot::new);
        self.slots.truncate(count);
        self.pressed.resize(count, false);
        self.pressed.truncate(count);
        self.presses.resize(count, 0);
        self.presses.truncate(count);
        if self.preview_test.active {
            self.preview_test.resize(count);
        }
        self.background = background;
        self.background_name = self.config.background_image.clone();
        self.period = if self.config.max_fps == 0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f32(1.0 / self.config.max_fps as f32)
        };
        Ok(())
    }

    /// Rescans `Resources/` for background images. Thumbnails are generated
    /// only when the directory contents change (name, size or mtime), since
    /// the settings window asks for a scan on every build.
    pub fn rescan_images(&mut self) {
        let resources = self.dir.join("Resources");
        let mut files: Vec<(String, u64, u128)> = std::fs::read_dir(&resources)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .filter_map(|entry| {
                        let name = entry.file_name().to_string_lossy().to_string();
                        let lower = name.to_ascii_lowercase();
                        if ![".png", ".jpg", ".jpeg"]
                            .iter()
                            .any(|extension| lower.ends_with(extension))
                        {
                            return None;
                        }
                        let metadata = entry.metadata().ok()?;
                        let modified = metadata
                            .modified()
                            .ok()
                            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                            .map(|duration| duration.as_nanos())
                            .unwrap_or(0);
                        Some((name, metadata.len(), modified))
                    })
                    .collect()
            })
            .unwrap_or_default();
        files.sort_by(|left, right| left.0.cmp(&right.0));
        let signature = files
            .iter()
            .map(|(name, len, modified)| format!("{name}|{len}|{modified}"))
            .collect::<Vec<_>>()
            .join("\n");
        if self.images_signature.as_deref() == Some(signature.as_str()) {
            return;
        }
        self.images = files
            .into_iter()
            .map(|(name, _, _)| image_entry(&resources, name))
            .collect();
        self.images_signature = Some(signature);
    }

    pub fn refresh_presets(&mut self) {
        if let Ok(presets) = config::list_presets(&self.dir) {
            self.presets = presets;
        }
    }
}

const THUMBNAIL_SIZE: (u32, u32) = (160, 100);

fn image_entry(resources: &Path, name: String) -> ImageEntry {
    let path = resources.join(&name);
    let (width, height) = image::image_dimensions(&path).unwrap_or((0, 0));
    let thumbnail = thumbnail_uri(&path);
    ImageEntry {
        name,
        width,
        height,
        thumbnail,
    }
}

fn thumbnail_uri(path: &Path) -> Option<String> {
    let image = image::open(path).ok()?;
    let thumbnail = image.thumbnail(THUMBNAIL_SIZE.0, THUMBNAIL_SIZE.1);
    let mut cursor = std::io::Cursor::new(Vec::new());
    thumbnail
        .write_to(&mut cursor, image::ImageFormat::Png)
        .ok()?;
    Some(format!(
        "data:image/png;base64,{}",
        overlay::base64_encode(cursor.get_ref())
    ))
}

#[derive(Clone, Copy)]
 pub struct Ctx {
    pub store: Stored<Model>,
    pub revision: Signal<u64>,
    pub frame: Signal<u64>,
    pub settings_open: Signal<bool>,
    pub page: Signal<SettingsPage>,
    pub overlay_window: Stored<Option<nsh_core::element::desktop::WindowRef>>,
    pub settings_window: Stored<Option<nsh_core::element::desktop::WindowRef>>,
    placement_revision: Signal<u64>,
}

impl Ctx {
    pub fn bump(&self) {
        self.revision.update(|value| *value = value.wrapping_add(1));
    }

    /// Reads the revision inside a binding/computation, subscribing it.
    pub fn touch(&self) {
        let _ = self.revision.get();
    }

    /// Applies the effective overlay visibility to the real window, taking
    /// the manual master switch and the auto-show process match into account.
    pub fn apply_overlay_visibility(&self) {
        let (desired, changed) = self.edit(|model| {
            let desired = model.desired_overlay_visible();
            let changed = model.overlay_shown != desired;
            model.overlay_shown = desired;
            (desired, changed)
        });
        if changed {
            self.bump();
        }
        if changed && desired {
            input::discard_presses();
        }
        if changed
            && let Some(window) = self.overlay_window.with(|slot| slot.clone())
        {
            if desired {
                window.show();
            } else {
                window.hide();
            }
        }
    }

    /// Runs `f` with the model, subscribing to configuration changes.
    pub fn model<R>(&self, f: impl FnOnce(&Model) -> R) -> R {
        self.touch();
        self.store.with(|model| f(model))
    }

    /// Runs `f` with the model without subscribing.
    pub fn model_now<R>(&self, f: impl FnOnce(&Model) -> R) -> R {
        self.store.with(|model| f(model))
    }

    /// Applies the configured local HTTP control server state.
    pub fn sync_control_server(&self) -> Result<(), String> {
        self.edit(|model| {
            model
                .control
                .sync(model.config.control_enabled, model.config.control_port)
        })
    }

    /// Mutates the model without notifying yet.
    pub fn edit<R>(&self, f: impl FnOnce(&mut Model) -> R) -> R {
        self.store.with(f)
    }

    pub fn set_status(&self, message: impl Into<String>) {
        self.edit(|model| {
            model.status = Some((message.into(), Instant::now()));
        });
        self.bump();
    }

    /// Persists the non-preset app state (position, counters, recent colors).
    pub fn save_state(&self) {
        let saved = self.model_now(|model| (model.dir.clone(), model.state.clone()));
        if let Err(error) = statefile::save(&saved.0, &saved.1) {
            log::warn!("{error}");
        }
    }

    pub fn text(&self) -> &'static lang::Text {
        lang::text(self.model_now(|model| model.config.language))
    }

    /// Rebuilds derived overlay data after a configuration change and marks
    /// the preset dirty. Reports an invalid key in the status row.
    pub fn config_changed(&self) {
        let result = self.edit(|model| {
            model.preset_dirty = true;
            let result = model.rebuild();
            if result.is_ok() {
                model.refresh_process_match();
            }
            result
        });
        if result.is_ok() {
            self.apply_overlay_visibility();
            if let Err(error) = self.sync_control_server() {
                self.set_status(error);
                return;
            }
        }
        let message = match result {
            Ok(()) => self.text().status_applied.to_string(),
            Err(error) => error,
        };
        self.set_status(message);
    }

    /// Rebuilds derived data without marking the preset dirty (startup,
    /// hotkey capture, preset load).
    pub fn apply_config(&self) {
        let result = self.edit(|model| {
            let result = model.rebuild();
            if result.is_ok() {
                model.refresh_process_match();
            }
            result
        });
        if let Err(error) = result {
            self.set_status(error);
        } else {
            self.apply_overlay_visibility();
            if let Err(error) = self.sync_control_server() {
                self.set_status(error);
                return;
            }
            self.bump();
        }
    }

    pub fn open_settings(&self) {
        if !self.settings_open.get_untracked() {
            self.settings_open.set(true);
        } else if let Some(window) = self.settings_window.with(|slot| slot.clone()) {
            window.show();
            window.focus();
        }
    }

    /// Hides the settings window immediately, without asking about unsaved
    /// changes (used after saving or after the user chose to discard).
    pub fn close_settings_now(&self) {
        self.edit(|model| model.preview_test.stop());
        self.settings_open.set(false);
    }

    /// Closes settings, asking first when the current preset has unsaved
    /// changes. Used by the Close button, the window's close button and the
    /// settings hotkey.
    pub fn request_close_settings(&self) {
        let dirty = self.model_now(|model| model.preset_dirty);
        if dirty {
            self.edit(|model| {
                model.pending_action = Some(PendingAction::Close);
                model.preset_menu_open = false;
            });
            self.bump();
        } else {
            self.close_settings_now();
        }
    }

    pub fn set_overlay_visible(&self, visible: bool) {
        self.edit(|model| {
            model.overlay_visible = visible;
            model.refresh_process_match();
        });
        self.apply_overlay_visibility();
        self.bump();
    }

    pub fn toggle_overlay_visible(&self) {
        let visible = !self.model_now(|model| model.overlay_visible);
        self.set_overlay_visible(visible);
    }

    pub fn toggle_click_through(&self) {
        self.edit(|model| model.config.click_through = !model.config.click_through);
        self.config_changed();
    }

    pub fn toggle_always_on_top(&self) {
        self.edit(|model| model.config.always_on_top = !model.config.always_on_top);
        self.config_changed();
    }

    pub fn reset_counters(&self) {
        let saved = self.edit(|model| {
            for slot in &mut model.slots {
                slot.counter = 0;
            }
            model.total_presses = 0;
            model.kps = 0;
            model.press_times.clear();
            model.counters_dirty = false;
            model.last_counter_save = Instant::now();
            let name = model.preset_name.clone();
            model.state.counters.remove(&name);
            model.state.totals.remove(&name);
            (model.dir.clone(), model.state.clone())
        });
        if let Err(error) = statefile::save(&saved.0, &saved.1) {
            log::warn!("{error}");
        }
        self.bump();
    }

    pub fn remember_preset(&self, name: &str) {
        let saved = self.edit(|model| {
            model.state.last_preset = Some(name.to_string());
            (model.dir.clone(), model.state.clone())
        });
        if let Err(error) = statefile::save(&saved.0, &saved.1) {
            log::warn!("{error}");
        }
    }

    pub fn save_current_preset(&self) -> Result<(), String> {
        let (dir, name, config) = self.model_now(|model| {
            (model.dir.clone(), model.preset_name.clone(), model.config.clone())
        });
        config::save(&dir, &name, &config)?;
        self.edit(|model| {
            model.preset_dirty = false;
            model.state.last_preset = Some(name.clone());
        });
        let saved = self.model_now(|model| (model.dir.clone(), model.state.clone()));
        if let Err(error) = statefile::save(&saved.0, &saved.1) {
            log::warn!("{error}");
        }
        Ok(())
    }

    pub fn load_preset_action(&self, name: &str) -> Result<(), String> {
        let dir = self.model_now(|model| model.dir.clone());
        let config = config::load(&dir, name)?;
        self.edit(|model| {
            model.store_counters_in_state();
            model.preset_name = name.to_string();
            model.config = config;
            model.preset_dirty = false;
            model.capture = None;
            model.expanded_key = None;
            model.pending_action = None;
            model.preset_name_action = None;
            model.preset_menu_open = false;
            model.background_name.clear();
            model.preview_test.stop();
            model.rescan_images();
            model.refresh_presets();
            model.color_tab = model.color_tab.min(5);
            model.state.last_preset = Some(name.to_string());
        });
        let saved = self.model_now(|model| (model.dir.clone(), model.state.clone()));
        if let Err(error) = statefile::save(&saved.0, &saved.1) {
            log::warn!("{error}");
        }
        self.placement_revision.update(|v| *v = v.wrapping_add(1));
        self.apply_config();
        self.edit(|model| model.restore_counters_from_state());
        self.bump();
        Ok(())
    }

    /// Switches presets, saving pending edits first. Returns the error for
    /// callers that need it (the external control API).
    pub fn switch_preset_checked(&self, name: &str) -> Result<(), String> {
        let current = self.model_now(|model| model.preset_name.clone());
        if name == current {
            return Ok(());
        }
        let dirty = self.model_now(|model| model.preset_dirty);
        if dirty {
            self.save_current_preset()?;
        }
        self.load_preset_action(name)
    }

    /// Switches presets from the tray/hotkey path, saving pending edits first.
    pub fn switch_preset_saving(&self, name: &str) {
        let current = self.model_now(|model| model.preset_name.clone());
        if name == current {
            return;
        }
        match self.switch_preset_checked(name) {
            Ok(()) => {
                self.set_status(format!("{}: {}", self.text().status_loaded, name));
            }
            Err(error) => self.set_status(error),
        }
    }

    pub fn next_preset(&self) {
        let (presets, current) = self.model_now(|model| {
            (model.presets.clone(), model.preset_name.clone())
        });
        if presets.len() < 2 {
            return;
        }
        let index = presets.iter().position(|name| name == &current).unwrap_or(0);
        let next = presets[(index + 1) % presets.len()].clone();
        self.switch_preset_saving(&next);
    }

    pub fn suspend_hotkeys(&self) {
        let old = self.edit(|model| {
            let old = model.registered_hotkeys.clone();
            model.registered_hotkeys = Hotkeys::empty();
            old
        });
        for action in HotkeyAction::ALL {
            let shortcut = old.get(action);
            if !shortcut.is_empty() {
                unregister_global_shortcut(shortcut);
            }
        }
    }

    pub fn apply_hotkeys(&self) {
        let (old, new) = self.edit(|model| {
            let old = model.registered_hotkeys.clone();
            model.registered_hotkeys = model.hotkeys.clone();
            (old, model.hotkeys.clone())
        });
        for action in HotkeyAction::ALL {
            let old_shortcut = old.get(action);
            let new_shortcut = new.get(action);
            if old_shortcut != new_shortcut && !old_shortcut.is_empty() {
                unregister_global_shortcut(old_shortcut);
            }
        }
        for action in HotkeyAction::ALL {
            let shortcut = new.get(action);
            if shortcut.is_empty() || old.get(action) == shortcut {
                continue;
            }
            let shortcut = shortcut.to_string();
            let context = *self;
            let answer = register_global_shortcut(&shortcut, move || {
                handle_hotkey(action, context);
            });
            let report = *self;
            let label = hotkeys::label(&shortcut);
            spawn(async move {
                if !answer.await {
                    let message = report
                        .text()
                        .hotkey_register_failed
                        .replacen("{}", &label, 1);
                    report.set_status(message);
                }
            });
        }
    }

    pub fn apply_new_hotkeys(&self, hotkeys: Hotkeys) -> Result<(), String> {
        let dir = self.model_now(|model| model.dir.clone());
        hotkeys.save(&dir)?;
        self.edit(|model| model.hotkeys = hotkeys);
        self.apply_hotkeys();
        self.bump();
        Ok(())
    }

    pub fn reset_hotkeys(&self) {
        match self.apply_new_hotkeys(Hotkeys::defaults()) {
            Ok(()) => self.set_status(self.text().status_hotkeys_saved.to_string()),
            Err(error) => self.set_status(error),
        }
    }

    pub fn quit_app(&self) {
        let saved = self.edit(|model| {
            model.store_counters_in_state();
            (model.dir.clone(), model.state.clone())
        });
        if let Err(error) = statefile::save(&saved.0, &saved.1) {
            log::warn!("{error}");
        }
        quit();
    }
}

fn handle_hotkey(action: HotkeyAction, ctx: Ctx) {
    log::debug!("hotkey action: {action:?}");
    match action {
        HotkeyAction::Settings => {
            if ctx.settings_open.get_untracked() {
                ctx.request_close_settings();
            } else {
                ctx.open_settings();
            }
        }
        HotkeyAction::Quit => ctx.quit_app(),
        HotkeyAction::ToggleOverlay => ctx.toggle_overlay_visible(),
        HotkeyAction::ToggleClickThrough => ctx.toggle_click_through(),
        HotkeyAction::NextPreset => ctx.next_preset(),
        HotkeyAction::ResetCounters => ctx.reset_counters(),
    }
}

pub fn hotkey_action_label(text: &'static lang::Text, action: HotkeyAction) -> &'static str {
    match action {
        HotkeyAction::Settings => text.hotkey_settings,
        HotkeyAction::Quit => text.hotkey_quit,
        HotkeyAction::ToggleOverlay => text.hotkey_toggle_overlay,
        HotkeyAction::ToggleClickThrough => text.hotkey_toggle_click_through,
        HotkeyAction::NextPreset => text.hotkey_next_preset,
        HotkeyAction::ResetCounters => text.hotkey_reset_counters,
    }
}

fn hotkey_token(name: &str) -> Option<String> {
    match name {
        "Space" => Some("space".into()),
        "Enter" => Some("enter".into()),
        "Tab" => Some("tab".into()),
        "Backspace" => Some("backspace".into()),
        "Delete" => Some("delete".into()),
        "Insert" => Some("insert".into()),
        "Home" => Some("home".into()),
        "End" => Some("end".into()),
        "PageUp" => Some("pageup".into()),
        "PageDown" => Some("pagedown".into()),
        "Left" => Some("left".into()),
        "Right" => Some("right".into()),
        "Up" => Some("up".into()),
        "Down" => Some("down".into()),
        "Escape" => Some("escape".into()),
        "LBracket" => Some("[".into()),
        "RBracket" => Some("]".into()),
        "Semicolon" => Some(";".into()),
        "Comma" => Some(",".into()),
        "Period" => Some(".".into()),
        "Quote" => Some("'".into()),
        "Slash" => Some("/".into()),
        "Backslash" => Some("\\".into()),
        "Tilde" => Some("`".into()),
        "Equal" => Some("=".into()),
        "Hyphen" => Some("-".into()),
        name if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() => {
            Some(name.to_ascii_lowercase())
        }
        name if name.starts_with("Num") && name.len() == 4 => {
            let digit = name.as_bytes()[3].is_ascii_digit().then(|| name[3..].to_string())?;
            Some(digit)
        }
        name if name.starts_with("Numpad") && name.len() == 7 => {
            let digit = name.as_bytes()[6].is_ascii_digit().then(|| name[6..].to_string())?;
            Some(digit)
        }
        name if name.starts_with('F')
            && name[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)) =>
        {
            Some(name.to_ascii_lowercase())
        }
        _ => None,
    }
}

fn hotkey_combo(ctrl: bool, alt: bool, shift: bool, meta: bool, key: &str) -> String {
    let mut parts = Vec::new();
    if ctrl {
        parts.push("ctrl");
    }
    if alt {
        parts.push("alt");
    }
    if shift {
        parts.push("shift");
    }
    if meta {
        parts.push("win");
    }
    parts.push(key);
    parts.join("+")
}

fn startup_preset_name(dir: &Path) -> String {
    if let Some(name) = std::env::args().nth(1) {
        return if name == "config.toml" {
            config::DEFAULT_PRESET.to_string()
        } else {
            name
        };
    }
    let state = statefile::load(dir);
    if let Some(name) = state.last_preset
        && config::list_presets(dir)
            .map(|presets| presets.iter().any(|preset| preset == &name))
            .unwrap_or(false)
    {
        return name;
    }
    config::DEFAULT_PRESET.to_string()
}

fn build_ctx() -> Result<Ctx, (StartupError, PathBuf)> {
    let dir = appdir::data_dir();
    if let Err(message) = appdir::prepare(&dir) {
        let _ = std::fs::create_dir_all(&dir);
        return Err((StartupError::Config(message), dir));
    }
    let preset_name = startup_preset_name(&dir);
    match Model::load(dir.clone(), preset_name) {
        Ok(model) => {
            if let Err(error) = statefile::save(&dir, &model.state) {
                log::warn!("{error}");
            }
            Ok(Ctx {
            store: stored(model),
            revision: signal(0_u64),
            frame: signal(0_u64),
            settings_open: signal(false),
            page: signal(SettingsPage::Layout),
            overlay_window: stored(None),
            settings_window: stored(None),
            placement_revision: signal(0_u64),
        })
        }
        Err(error) => Err((error, dir)),
    }
}

/// One tick: poll key capture and the watched inputs, advance the bars, expire
/// the status message, and request a canvas update.
fn tick(ctx: Ctx, dt: f32) {
    let mut revision_dirty = false;
    let mut frame_dirty = false;
    let mut new_hotkeys: Option<Hotkeys> = None;
    let mut hotkey_status: Option<String> = None;
    let mut hotkey_ended = false;
    let mut state_to_save: Option<(PathBuf, statefile::AppState)> = None;
    ctx.edit(|model| {
        // Key binding capture ("press a key...").
        let was_animating = model.preview_test.active
            || model.kps > 0
            || model.slots.iter().any(|slot| {
                slot.pressed || slot.anim > 0.0 || !slot.bars.is_empty()
            });
        if let Some(index) = model.capture {
            if !model.capture_armed {
                if !model
                    .candidates
                    .iter()
                    .any(|(_, vkey)| input::vk_down(*vkey))
                {
                    model.capture_armed = true;
                    revision_dirty = true;
                }
            } else if let Some((name, _)) = model
                .candidates
                .iter()
                .find(|(_, vkey)| input::vk_down(*vkey))
            {
                if index < model.config.keys.len() {
                    model.config.keys[index] = (*name).to_string();
                }
                model.capture = None;
                model.preset_dirty = true;
                if let Err(error) = model.rebuild() {
                    model.status = Some((error, Instant::now()));
                }
                revision_dirty = true;
            }
        }

        // Global hotkey capture ("press shortcut...").
        if let Some(action) = model.hotkey_capture {
            let language = model.config.language;
            let text = lang::text(language);
            let ctrl = input::vk_down(0x11) || input::vk_down(0xA2) || input::vk_down(0xA3);
            let alt = input::vk_down(0x12) || input::vk_down(0xA4) || input::vk_down(0xA5);
            let shift = input::vk_down(0x10) || input::vk_down(0xA0) || input::vk_down(0xA1);
            let meta = input::vk_down(0x5B) || input::vk_down(0x5C);
            let any_modifier = ctrl || alt || shift || meta;
            if !model.hotkey_capture_armed {
                let any_key = any_modifier
                    || model
                        .candidates
                        .iter()
                        .any(|(_, vkey)| input::vk_down(*vkey));
                if !any_key {
                    model.hotkey_capture_armed = true;
                    revision_dirty = true;
                }
            } else {
                let found = model.candidates.iter().copied().find(|(name, vkey)| {
                    hotkey_token(name).is_some() && input::vk_down(*vkey)
                });
                if let Some((name, _)) = found {
                    let token = hotkey_token(name).unwrap_or_default();
                    if token == "escape" && !any_modifier {
                        model.hotkey_capture = None;
                        hotkey_ended = true;
                        revision_dirty = true;
                    } else if !(ctrl || alt || meta) {
                        hotkey_status = Some(text.hotkey_modifier_required.to_string());
                        model.hotkey_capture = None;
                        hotkey_ended = true;
                        revision_dirty = true;
                    } else {
                        let combo = hotkey_combo(ctrl, alt, shift, meta, &token);
                        match hotkeys::validate(&combo) {
                            Err(error) => {
                                hotkey_status = Some(
                                    text.hotkey_invalid.replacen("{}", &error, 1),
                                );
                                model.hotkey_capture = None;
                                hotkey_ended = true;
                                revision_dirty = true;
                            }
                            Ok(_) => {
                                if let Some(other) = model.hotkeys.conflict(action, &combo) {
                                    let other_label = hotkey_action_label(text, other);
                                    hotkey_status = Some(
                                        text.hotkey_conflict.replacen("{}", other_label, 1),
                                    );
                                    model.hotkey_capture = None;
                                    hotkey_ended = true;
                                    revision_dirty = true;
                                } else {
                                    let mut updated = model.hotkeys.clone();
                                    updated.set(action, combo);
                                    model.hotkeys = updated.clone();
                                    model.hotkey_capture = None;
                                    new_hotkeys = Some(updated);
                                    revision_dirty = true;
                                }
                            }
                        }
                    }
                }
            }
        }

        model.sync_raw_input();
        let raw = input::raw_active();
        for index in 0..model.inputs.len() {
            let input = model.inputs[index];
            let down = model.input.is_down(input);
            let presses = if raw {
                model.input.take_presses(input)
            } else {
                let was = model.pressed.get(index).copied().unwrap_or(false);
                if down && !was { 1 } else { 0 }
            };
            if index < model.pressed.len() {
                model.pressed[index] = down;
            }
            if index < model.presses.len() {
                model.presses[index] = presses;
            }
        }
        let frame_presses: u32 = model.presses.iter().sum();
        let now = Instant::now();
        if frame_presses > 0 {
            model.total_presses = model.total_presses.saturating_add(frame_presses as u64);
            for _ in 0..frame_presses.min(512) {
                model.press_times.push(now);
            }
            model.counters_dirty = true;
        }
        let previous_kps = model.kps;
        let cutoff = now.checked_sub(Duration::from_secs(1)).unwrap_or(now);
        model.press_times.retain(|time| *time >= cutoff);
        model.kps = model.press_times.len() as u32;
        let kps_changed = model.kps != previous_kps;
        state::poll(&mut model.slots, &model.pressed, &model.presses);
        state::update_press_animation(
            &mut model.slots,
            dt,
            model.config.press_scale,
            model.config.press_duration_ms,
        );
        state::move_bars(
            &mut model.slots,
            &model.squares,
            model.config.outline_thickness,
            dt,
            model.config.bar_speed,
        );
        model
            .preview_test
            .advance(&model.config, &model.squares, dt);
        frame_dirty = was_animating
            || kps_changed
            || frame_presses > 0
            || model.preview_test.active
            || model.slots.iter().any(|slot| {
                slot.pressed || slot.anim > 0.0 || !slot.bars.is_empty()
            });
        if model.config.counter_persistent
            && model.counters_dirty
            && model.last_counter_save.elapsed() >= Duration::from_secs(2)
        {
            model.store_counters_in_state();
            model.counters_dirty = false;
            model.last_counter_save = now;
            state_to_save = Some((model.dir.clone(), model.state.clone()));
        }

        if let Some((_, at)) = &model.status
            && at.elapsed().as_secs() >= 5
        {
            model.status = None;
            revision_dirty = true;
        }

    });
    if let Some((dir, state)) = state_to_save
        && let Err(error) = statefile::save(&dir, &state)
    {
        log::warn!("{error}");
    }
    if let Some(hotkeys) = new_hotkeys {
        match ctx.apply_new_hotkeys(hotkeys) {
            Ok(()) => ctx.set_status(ctx.text().status_hotkeys_saved.to_string()),
            Err(error) => ctx.set_status(error),
        }
    } else {
        if hotkey_ended {
            ctx.apply_hotkeys();
        }
        if let Some(message) = hotkey_status {
            ctx.set_status(message);
        } else if revision_dirty {
            ctx.bump();
        }
    }
    if frame_dirty {
        ctx.frame.update(|value| *value = value.wrapping_add(1));
    }
}

/// Caps the tick rate to `max_fps` while following the display's frames.
///
/// A frame-driven limiter must tolerate jitter without skipping an extra
/// display frame: `next_due` advances by whole periods and is anchored to
/// the compositor's frame timestamps, not to `Instant::now()` after handling.
#[derive(Default)]
struct FramePacer {
    period: Duration,
    next_due: Option<Instant>,
}

impl FramePacer {
    fn sync_period(&mut self, period: Duration) {
        if period != self.period {
            self.period = period;
            self.next_due = None;
        }
    }

    fn tolerance(&self) -> Duration {
        (self.period / 4).min(Duration::from_millis(1))
    }

    fn should_tick(&mut self, at: Instant, period: Duration) -> bool {
        self.sync_period(period);
        if period.is_zero() {
            return true;
        }
        let tolerance = self.tolerance();
        match self.next_due {
            None => {
                self.next_due = Some(at + period);
                true
            }
            Some(due) if at + tolerance < due => false,
            Some(due) => {
                let next = due + period;
                self.next_due = Some(if next <= at { at + period } else { next });
                true
            }
        }
    }
}

#[cfg(test)]
mod frame_pacer_tests {
    use super::FramePacer;
    use std::time::{Duration, Instant};

    fn run(frame_us: u64, seconds: u64) -> (usize, Duration) {
        let start = Instant::now();
        let step = Duration::from_micros(frame_us);
        let period = Duration::from_secs_f64(1.0 / 60.0);
        let mut pacer = FramePacer::default();
        let mut ticks = 0;
        let mut last_tick = None;
        let mut max_gap = Duration::ZERO;
        let frames = seconds * 1_000_000 / frame_us;
        for index in 0..=frames {
            let at = start + step * index as u32;
            if pacer.should_tick(at, period) {
                ticks += 1;
                if let Some(previous) = last_tick {
                    max_gap = max_gap.max(at.saturating_duration_since(previous));
                }
                last_tick = Some(at);
            }
        }
        (ticks, max_gap)
    }

    #[test]
    fn half_rate_on_120hz_ticks_once_per_two_frames() {
        let (ticks, max_gap) = run(8_333, 2);
        assert!((118..=122).contains(&ticks), "ticks={ticks}");
        assert!(max_gap <= Duration::from_millis(20), "gap={max_gap:?}");
    }

    #[test]
    fn slower_or_irregular_compositor_does_not_halve_the_rate() {
        for frame_us in [14_286, 13_333, 11_111, 10_000] {
            let (ticks, max_gap) = run(frame_us, 2);
            assert!(
                (115..=125).contains(&ticks),
                "frame={frame_us}us ticks={ticks} gap={max_gap:?}"
            );
            assert!(max_gap <= Duration::from_millis(35), "frame={frame_us}us gap={max_gap:?}");
        }
    }

    #[test]
    fn uncapped_ticks_each_frame_and_stalled_frames_do_not_burst() {
        let start = Instant::now();
        let period = Duration::from_secs_f64(1.0 / 60.0);
        let mut pacer = FramePacer::default();
        assert!(pacer.should_tick(start, Duration::ZERO));
        assert!(pacer.should_tick(start + Duration::from_millis(1), Duration::ZERO));

        let mut burst = FramePacer::default();
        assert!(burst.should_tick(start, period));
        assert!(burst.should_tick(start + Duration::from_secs(1), period));
        assert!(!burst.should_tick(start + Duration::from_secs(1) + Duration::from_millis(8), period));
    }
}

fn run_tick(ctx: Ctx, at: Instant, last: &mut Option<Instant>) {
    let dt = last.map_or(0.0, |last| {
        at.saturating_duration_since(last).as_secs_f32()
    });
    if last.is_some_and(|last| {
        at.saturating_duration_since(last) > Duration::from_millis(250)
    }) {
        input::discard_presses();
    }
    *last = Some(at);
    tick(ctx, dt);
}

fn start_tick_loop(ctx: Ctx) {
    spawn(async move {
        let mut pacer = FramePacer::default();
        let mut last: Option<Instant> = None;
        loop {
            let period = ctx.model_now(|model| model.period);
            if period.is_zero() {
                let at = next_frame().await;
                pacer.should_tick(at, period);
                run_tick(ctx, at, &mut last);
                continue;
            }
            let now = Instant::now();
            pacer.sync_period(period);
            let Some(due) = pacer.next_due else {
                if pacer.should_tick(now, period) {
                    run_tick(ctx, now, &mut last);
                }
                continue;
            };
            let tolerance = pacer.tolerance();
            if now >= due + tolerance {
                if pacer.should_tick(now, period) {
                    run_tick(ctx, now, &mut last);
                }
                continue;
            }
            // DWM's frame ticker can slow down or stall while a fullscreen
            // game owns the GPU. Race it with the tick deadline so animation
            // keeps its configured cadence even when DwmFlush is late.
            let mut frame = Box::pin(next_frame());
            let mut timeout = Box::pin(timer_until(due + tolerance));
            let at = poll_fn(move |cx| {
                if let Poll::Ready(at) = frame.as_mut().poll(cx) {
                    return Poll::Ready(at);
                }
                if timeout.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Instant::now());
                }
                Poll::Pending
            })
            .await;
            if pacer.should_tick(at, period) {
                run_tick(ctx, at, &mut last);
            }
        }
    });
}

/// Polls the foreground process on a timer so auto-show still reacts when
/// every app window (overlay and settings) is hidden and display frames are
/// no longer requested.
fn start_process_watch(ctx: Ctx) {
    set_interval(PROCESS_POLL_INTERVAL, move || {
        let active = ctx.model_now(|model| model.auto_show_active());
        if active {
            ctx.edit(|model| model.refresh_process_match());
            ctx.apply_overlay_visibility();
        } else if ctx.model_now(|model| !model.process_matched) {
            ctx.edit(|model| model.process_matched = true);
            ctx.apply_overlay_visibility();
        }
    });
}

fn control_state_json(ctx: Ctx) -> String {
    ctx.model_now(|model| {
        control::StateSnapshot {
            overlay_visible: model.overlay_visible,
            overlay_shown: model.overlay_shown,
            preset: &model.preset_name,
            preset_dirty: model.preset_dirty,
            click_through: model.config.click_through,
            always_on_top: model.config.always_on_top,
            auto_show_process: model.config.auto_show_process,
            target_process: &model.config.target_process,
            process_matched: model.process_matched,
            total_presses: model.total_presses,
            kps: model.kps,
        }
        .to_json()
    })
}

fn handle_control(ctx: Ctx, command: control::Command) -> Result<String, String> {
    match command {
        control::Command::State => {}
        control::Command::Show => ctx.set_overlay_visible(true),
        control::Command::Hide => ctx.set_overlay_visible(false),
        control::Command::Toggle => {
            let visible = !ctx.model_now(|model| model.overlay_visible);
            ctx.set_overlay_visible(visible);
        }
        control::Command::ToggleClickThrough => ctx.toggle_click_through(),
        control::Command::ToggleAlwaysOnTop => ctx.toggle_always_on_top(),
        control::Command::ResetCounters => ctx.reset_counters(),
        control::Command::NextPreset => ctx.next_preset(),
        control::Command::SwitchPreset(name) => {
            let exists = ctx.model_now(|model| model.presets.iter().any(|preset| preset == &name));
            if !exists {
                return Err(format!("preset not found: {name}"));
            }
            ctx.switch_preset_checked(&name)?;
            ctx.set_status(format!("{}: {}", ctx.text().status_loaded, name));
        }
    }
    Ok(control_state_json(ctx))
}

fn start_control_loop(ctx: Ctx) {
    set_interval(Duration::from_millis(50), move || {
        let mut requests = Vec::new();
        ctx.model_now(|model| {
            while let Some(request) = model.control.try_recv() {
                requests.push(request);
            }
        });
        for request in requests {
            let result = handle_control(ctx, request.command);
            let _ = request.reply.send(result);
        }
    });
}

fn setup_tray(ctx: Ctx) {
    let cache = stored(String::new());
    effect(move || {
        ctx.touch();
        let (language, overlay_visible, click_through, always_on_top, presets, current) =
            ctx.model_now(|model| {
                (
                    model.config.language,
                    model.overlay_visible,
                    model.config.click_through,
                    model.config.always_on_top,
                    model.presets.clone(),
                    model.preset_name.clone(),
                )
            });
        let signature = format!(
            "{}|{}|{}|{}|{}|{}",
            language.code(),
            overlay_visible,
            click_through,
            always_on_top,
            current,
            presets.join(",")
        );
        let changed = cache.with(|last| {
            if *last == signature {
                false
            } else {
                *last = signature;
                true
            }
        });
        if !changed {
            return;
        }
        let text = lang::text(language);
        let mut items = vec![
            MenuItem::new(text.tray_settings).on_select(move || ctx.open_settings()),
            MenuItem::new(text.tray_overlay)
                .checked(overlay_visible)
                .on_select(move || ctx.toggle_overlay_visible()),
            MenuItem::new(text.tray_click_through)
                .checked(click_through)
                .on_select(move || ctx.toggle_click_through()),
            MenuItem::new(text.tray_always_on_top)
                .checked(always_on_top)
                .on_select(move || ctx.toggle_always_on_top()),
            MenuItem::new(text.tray_reset_counters).on_select(move || ctx.reset_counters()),
            MenuItem::separator(),
        ];
        let preset_items: Vec<MenuItem> = presets
            .into_iter()
            .map(|name| {
                let selected = name == current;
                let target = name.clone();
                MenuItem::new(name)
                    .checked(selected)
                    .on_select(move || ctx.switch_preset_saving(&target))
            })
            .collect();
        if !preset_items.is_empty() {
            items.push(MenuItem::submenu(text.tray_presets, preset_items));
        }
        items.push(MenuItem::separator());
        items.push(MenuItem::new(text.quit).on_select(move || ctx.quit_app()));
        set_tray(
            tray()
                .icon("icon.png")
                .tooltip("KeyOverlay")
                .menu(items)
                .on_click(move |_| ctx.open_settings()),
        );
    });
}

fn overlay_content(ctx: Ctx) -> impl IntoElement {
    let window = current_window();
    ctx.overlay_window
        .with(|slot| *slot = Some(window.clone()));
    bind_placement(ctx, None);
    let desired = ctx.model_now(|model| model.desired_overlay_visible());
    ctx.edit(|model| model.overlay_shown = desired);
    if !desired {
        window.hide();
    }

    let press = ctx;
    view()
        .flex_1()
        .window_drag(true)
        .on_press(move || {
            press.settings_open.set(true);
        })
        .child(
            canvas(move || {
                let _ = ctx.frame.get();
                let _ = ctx.revision.get();
                let ratio = pixel_ratio().max(0.01);
                ctx.model_now(|model| {
                    overlay::paint_scene(
                        Painter::new(),
                        overlay::Scene {
                            config: &model.config,
                            squares: &model.squares,
                            labels: &model.labels,
                            slots: &model.slots,
                            background: model.background.as_ref(),
                            total_presses: model.total_presses,
                            kps: model.kps,
                            scale: 1.0 / ratio,
                            offset: (0.0, 0.0),
                        },
                    )
                })
            })
            .flex_1(),
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AuxLayer {
    Stats,
    Text,
}

impl AuxLayer {
    fn config(self, cfg: &Config) -> config::Layer {
        match self {
            Self::Stats => cfg.stats_layer,
            Self::Text => cfg.text_layer,
        }
    }

    fn visible(self, cfg: &Config) -> bool {
        match self {
            Self::Stats => cfg.stats_layer.enabled && (cfg.show_kps || cfg.show_total),
            Self::Text => cfg.text_layer.enabled && !cfg.layer_text.trim().is_empty(),
        }
    }
}

/// NSH placements are in screen points. Restore even for equal-sized presets;
/// set_placement also fits unreachable origins onto the current displays.
fn bind_placement(ctx: Ctx, layer: Option<AuxLayer>) {
    let window = current_window();
    let previous = std::cell::Cell::new(None);
    effect(move || {
        let revision = ctx.placement_revision.get();
        let ratio = pixel_ratio().max(0.01);
        let (width, height) = ctx.model(|m| match layer {
            None => (m.config.window_width, m.config.window_height),
            Some(layer) => {
                let d = layer.config(&m.config);
                (d.width, d.height)
            }
        });
        let key = (revision, width, height, ratio);
        if previous.replace(Some(key)) == Some(key) {
            return;
        }
        let (x, y) = ctx.model_now(|m| {
            let positions = m.positions();
            let (x, y) = positions.overlay.unwrap_or_default();
            let right = x + m.config.window_width as f32 / ratio + 12.0;
            match layer {
                None => (x, y),
                Some(AuxLayer::Stats) => positions.stats.unwrap_or((right, y)),
                Some(AuxLayer::Text) => positions.text.unwrap_or((
                    right, y + m.config.stats_layer.height as f32 / ratio + 8.0,
                )),
            }
        });
        window.set_placement(WindowPlacement::new(
            WindowMode::Normal,
            Bounds::new(point(px(x), px(y)), size(px(width as f32 / ratio), px(height as f32 / ratio))),
        ));
    });
    current_window().on_bounds_change(move |bounds| {
        let xy = (bounds.origin.x.0, bounds.origin.y.0);
        if !xy.0.is_finite() || !xy.1.is_finite() {
            return;
        }
        ctx.edit(|m| {
            let mut positions = m.positions();
            let slot = match layer {
                None => &mut positions.overlay,
                Some(AuxLayer::Stats) => &mut positions.stats,
                Some(AuxLayer::Text) => &mut positions.text,
            };
            if slot.replace(xy) != Some(xy) {
                m.state.positions.insert(m.preset_name.clone(), positions);
                if let Err(error) = statefile::save(&m.dir, &m.state) {
                    log::warn!("{error}");
                }
            }
        });
    });
}

fn layer_content(ctx: Ctx, layer: AuxLayer) -> impl IntoElement {
    bind_placement(ctx, Some(layer));
    view().flex_1().window_drag(true)
        .on_press(move || ctx.open_settings())
        .child(canvas(move || {
            if layer == AuxLayer::Stats {
                let _ = ctx.frame.get();
            }
            let ratio = pixel_ratio().max(0.01);
            ctx.model(|m| overlay::paint_layer(m, layer, ratio))
        }).flex_1())
}

fn overlay_attributes(ctx: Ctx, transparent: bool) -> impl Fn() -> WindowAttributes + 'static {
    move || {
        let _ = ctx.revision.get();
        let _ = pixel_ratio();
        ctx.model_now(|model| {
            let cfg = &model.config;
            let mut attributes = WindowAttributes::default();
            // Opaque presets use a real opaque swap chain: no DirectComposition
            // alpha pass over a fullscreen game. Transparent presets use NSH's
            // premultiplied composition window.
            attributes.transparent = Some(transparent);
            attributes.pointer_events = Some(if cfg.click_through {
                WindowPointerEvents::None
            } else {
                WindowPointerEvents::Auto
            });
            attributes.level = Some(if cfg.always_on_top {
                WindowLevel::AboveDock
            } else {
                WindowLevel::Normal
            });
            attributes.movable = Some(true);
            attributes.resizable = Some(false);
            attributes.focusable = Some(!cfg.click_through);
            attributes.activate = Some(false);
            attributes.taskbar = Some(false);
            attributes.shadow = Some(false);
            attributes
        })
    }
}

#[component]
pub fn App() -> impl IntoElement {
    let ctx = match build_ctx() {
        Ok(ctx) => ctx,
        Err((error, dir)) => {
            let file = match &error {
                StartupError::InvalidKey(_) => "keyErrorMessage.txt",
                StartupError::Config(_) => "errorMessage.txt",
            };
            let message = error.message().to_string();
            let _ = std::fs::write(dir.join(file), &message);
            log::error!("{message}");
            return app_window()
                .id("overlay")
                .kind(WindowKind::Normal)
                .title("KeyOverlay")
                .default_size(size(px(520.0), px(180.0)))
                .content(move || {
                    let message = message.clone();
                    view().p_4().gap_2().child(text("KeyOverlay could not start")).child(
                        text(move || message.clone())
                            .text_size(px(13.0))
                            .text_color(style_color(0xe9ecf2ff)),
                    )
                })
                .into_element();
        }
    };

    effect(move || {
        let _ = nsh_core::element::desktop::displays();
        ctx.placement_revision.update(|v| *v = v.wrapping_add(1));
    });
    start_tick_loop(ctx);
    start_process_watch(ctx);
    start_control_loop(ctx);
    if let Err(error) = ctx.sync_control_server() {
        ctx.set_status(error);
    }
    ctx.apply_hotkeys();
    setup_tray(ctx);
    spawn(async move {
        loop {
            let _ = next_second_instance().await;
            ctx.open_settings();
        }
    });

    let initial_ratio = pixel_ratio().max(0.01);
    let initial_scale = UI_BASE_SCALE
        * ctx.model_now(|model| model.config.ui_scale).clamp(0.5, 4.0);
    let initial_size = ctx.model_now(|model| {
        (
            model.config.window_width as f32,
            model.config.window_height as f32,
        )
    });

    let overlay_window = |id: &'static str, transparent: bool| {
        app_window()
            .id(id)
            .kind(WindowKind::Overlay)
            .title("KeyOverlay")
            .default_size(size(
                px(initial_size.0 / initial_ratio),
                px(initial_size.1 / initial_ratio),
            ))
            .attributes(overlay_attributes(ctx, transparent))
            // `transparent` is fixed when a window opens: switching an opaque
            // preset to a see-through one opens the matching window instead.
            .open(move || ctx.model(|m| m.config.transparent_background == transparent))
            .content(move || overlay_content(ctx))
    };

    let auxiliary = |layer: AuxLayer, transparent: bool| {
        let (id, title) = match layer {
            AuxLayer::Stats => ("stats", "KeyOverlay Stats"),
            AuxLayer::Text => ("caption", "KeyOverlay Text"),
        };
        let window_id = if transparent {
            id
        } else {
            match layer {
                AuxLayer::Stats => "stats-opaque",
                AuxLayer::Text => "caption-opaque",
            }
        };
        let dimensions = ctx.model_now(|m| layer.config(&m.config));
        app_window()
            .id(window_id)
            .kind(WindowKind::Overlay)
            .title(title)
            .default_size(size(
                px(dimensions.width as f32 / initial_ratio),
                px(dimensions.height as f32 / initial_ratio),
            ))
            .attributes(overlay_attributes(ctx, transparent))
            .open(move || ctx.model(|m| {
                m.overlay_shown
                    && layer.visible(&m.config)
                    && m.config.transparent_background == transparent
            }))
            .content(move || layer_content(ctx, layer))
    };

    let settings_window = app_window()
        .id("settings")
        .kind(WindowKind::Normal)
        .title(move || {
            let _ = ctx.revision.get();
            ctx.model_now(|model| lang::text(model.config.language).title.to_string())
        })
        .default_size(size(
            px(SETTINGS_SIZE.0 * initial_scale),
            px(SETTINGS_SIZE.1 * initial_scale),
        ))
        .default_position(WindowPosition::Center)
        .attributes(move || {
            let _ = ctx.revision.get();
            ctx.model_now(|model| {
                let mut attributes = WindowAttributes::default();
                attributes.resizable = Some(true);
                let blocked = model.preset_dirty
                    || model.capture.is_some()
                    || model.hotkey_capture.is_some()
                    || model.pending_action.is_some()
                    || model.preset_name_action.is_some()
                    || model.new_preset_open
                    || model.preset_menu_open;
                attributes.close_on_escape = Some(!blocked);
                attributes.close_on_press = Some(false);
                attributes
            })
        })
        .open(move || ctx.settings_open.get())
        .on_close_press(move |_| ctx.request_close_settings())
        .on_open_change(move |change: &OpenChange| {
            ctx.settings_open.set(change.open);
            if !change.open {
                let suspended = ctx.edit(|model| {
                    let suspended = model.hotkey_capture.is_some();
                    model.capture = None;
                    model.hotkey_capture = None;
                    model.hotkey_capture_armed = true;
                    model.pending_action = None;
                    model.preset_name_action = None;
                    model.new_preset_open = false;
                    model.new_preset_template = None;
                    model.expanded_key = None;
                    model.preset_menu_open = false;
                    model.background_mode_menu_open = false;
                    model.preview_test.stop();
                    suspended
                });
                if suspended {
                    ctx.apply_hotkeys();
                }
            }
        })
        .content(move || {
            ctx.settings_window
                .with(|slot| *slot = Some(current_window()));
            settings::settings_content(ctx)
        });

    view()
        .child(overlay_window("overlay", true))
        .child(overlay_window("overlay-opaque", false))
        .child(auxiliary(AuxLayer::Stats, true))
        .child(auxiliary(AuxLayer::Stats, false))
        .child(auxiliary(AuxLayer::Text, true))
        .child(auxiliary(AuxLayer::Text, false))
        .child(settings_window)
        .into_element()
}

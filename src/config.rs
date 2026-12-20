//! Preset TOML parsing and writing.
//!
//! Presets live in the `presets/` directory. The file is TOML: real comments,
//! real booleans and one array per list of keys, so it reads the way it is
//! meant to be edited by hand. Saving edits the parsed document in place,
//! which keeps every comment and any key this build does not know about.

use std::path::{Path, PathBuf};

use toml_edit::{Array, DocumentMut, Item, Table, value};

use crate::lang::Language;
use crate::layout;

/// The commented template that ships inside the executable, so a lone
/// `keyoverlay.exe` can create its own preset on first run.
const TEMPLATE: &str = include_str!("../presets/default.toml");
pub const DEFAULT_PRESET: &str = "default.toml";
const PRESETS_DIR: &str = "presets";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackgroundMode {
    #[default]
    Original,
    Stretch,
    Fill,
    Fit,
    Tile,
}

/// Optional per-key overrides. `None` fields inherit the global style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeyStyle {
    pub key_color: Option<Color>,
    pub border_color: Option<Color>,
    pub bar_color: Option<Color>,
    pub font_color: Option<Color>,
    pub counter: Option<bool>,
}

impl KeyStyle {
    pub fn is_empty(&self) -> bool {
        self.key_color.is_none()
            && self.border_color.is_none()
            && self.bar_color.is_none()
            && self.font_color.is_none()
            && self.counter.is_none()
    }
}

/// Built-in single-row layout templates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetTemplate {
    TwoK,
    FourK,
    SixK,
    SevenK,
}

impl PresetTemplate {
    pub const ALL: [Self; 4] = [Self::TwoK, Self::FourK, Self::SixK, Self::SevenK];

    pub fn label(self) -> &'static str {
        match self {
            Self::TwoK => "2K · Z X",
            Self::FourK => "4K · D F J K",
            Self::SixK => "6K · S D F J K L",
            Self::SevenK => "7K · S D F Space J K L",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatPosition {
    #[default]
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl StatPosition {
    pub const ALL: [Self; 6] = [
        Self::TopLeft,
        Self::TopCenter,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomCenter,
        Self::BottomRight,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::TopLeft => "topLeft",
            Self::TopCenter => "topCenter",
            Self::TopRight => "topRight",
            Self::BottomLeft => "bottomLeft",
            Self::BottomCenter => "bottomCenter",
            Self::BottomRight => "bottomRight",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|position| position.code() == value)
    }

    pub fn index(self) -> usize {
        Self::ALL
            .into_iter()
            .position(|position| position == self)
            .unwrap_or(0)
    }
}

impl BackgroundMode {
    pub const ALL: [Self; 5] = [
        Self::Original,
        Self::Stretch,
        Self::Fill,
        Self::Fit,
        Self::Tile,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Stretch => "stretch",
            Self::Fill => "fill",
            Self::Fit => "fit",
            Self::Tile => "tile",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "original" => Some(Self::Original),
            "stretch" => Some(Self::Stretch),
            "fill" => Some(Self::Fill),
            "fit" => Some(Self::Fit),
            "tile" => Some(Self::Tile),
            _ => None,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Original => 0,
            Self::Stretch => 1,
            Self::Fill => 2,
            Self::Fit => 3,
            Self::Tile => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layer {
    pub enabled: bool,
    pub width: u32,
    pub height: u32,
}

impl Default for Layer {
    fn default() -> Self {
        Self { enabled: false, width: 360, height: 64 }
    }
}

impl Layer {
    fn load(doc: &DocumentMut, name: &str) -> Self {
        let dimension = |suffix: &str, default: u32, min, max| {
            doc.get(&format!("{name}_{suffix}"))
                .and_then(Item::as_integer)
                .unwrap_or(default as i64)
                .clamp(min, max) as u32
        };
        let defaults = Self::default();
        Self {
            enabled: flag(doc, name),
            width: dimension("width", defaults.width, 80, 1920),
            height: dimension("height", defaults.height, 32, 540),
        }
    }

    fn save(self, doc: &mut DocumentMut, name: &str) {
        set(doc, name, value(self.enabled));
        set(doc, &format!("{name}_width"), value(self.width as i64));
        set(doc, &format!("{name}_height"), value(self.height as i64));
    }
}

#[derive(Clone)]
pub struct Config {
    pub window_width: u32,
    pub window_height: u32,
    /// Keys to watch, in the order they are drawn.
    pub keys: Vec<String>,
    /// Parallel to `keys`; `""` means "keep the key name".
    pub display_keys: Vec<String>,
    /// Parallel to `keys`; optional per-key style overrides.
    pub key_styles: Vec<KeyStyle>,
    /// Outer top-left corner in overlay pixels. None follows the automatic row.
    pub key_positions: Vec<Option<(u32, u32)>>,
    pub grid_step: u32,
    pub key_size: i32,
    pub bar_speed: f32,
    pub margin: i32,
    pub outline_thickness: i32,
    pub fading: bool,
    pub key_counter: bool,
    pub show_total: bool,
    pub show_kps: bool,
    pub stats_layer: Layer,
    pub text_layer: Layer,
    pub layer_text: String,
    pub stats_position: StatPosition,
    pub counter_persistent: bool,
    pub press_scale: i32,
    pub press_duration_ms: u32,
    pub background_image: String,
    pub background_mode: BackgroundMode,
    pub background_color: Color,
    pub key_color: Color,
    pub border_color: Color,
    pub bar_color: Color,
    pub font_color: Color,
    pub press_font_color: Color,
    pub max_fps: u32,
    /// UI language of the settings window.
    pub language: Language,
    /// Multiplier on top of the display's DPI for the settings window.
    pub ui_scale: f32,
    /// Layered window with per-pixel alpha, so the background can be transparent.
    pub transparent_background: bool,
    /// Let the mouse pass through the overlay to whatever is behind it.
    pub click_through: bool,
    pub always_on_top: bool,
    /// Show the overlay only while the configured process is foreground.
    pub auto_show_process: bool,
    pub target_process: String,
    /// Local HTTP control API bound to 127.0.0.1.
    pub control_enabled: bool,
    pub control_port: u16,
}

impl Config {
    /// Adds a key with an unused letter as its binding, widening the overlay so
    /// the keys already there keep their spacing.
    pub fn add_key(&mut self) {
        let candidate = ('A'..='Z')
            .map(|letter| letter.to_string())
            .find(|letter| !self.keys.iter().any(|key| key == letter))
            .unwrap_or_else(|| "A".to_string());
        let step = self.key_step();
        self.keys.push(candidate);
        self.display_keys.push(String::new());
        self.key_styles.push(KeyStyle::default());
        self.key_positions.push(None);
        self.window_width = self.window_width.saturating_add(step);
    }

    /// Moves a key one position towards the start (`delta = -1`) or the end
    /// (`delta = 1`), keeping the display labels aligned with their keys.
    /// Returns whether the key actually moved.
    pub fn move_key(&mut self, index: usize, delta: isize) -> bool {
        let target = index as isize + delta;
        if target < 0 || target >= self.keys.len() as isize {
            return false;
        }
        let target = target as usize;
        if self.display_keys.len() < self.keys.len() {
            self.display_keys.resize(self.keys.len(), String::new());
        }
        if self.key_styles.len() < self.keys.len() {
            self.key_styles.resize_with(self.keys.len(), KeyStyle::default);
        }
        self.keys.swap(index, target);
        self.display_keys.swap(index, target);
        self.key_styles.swap(index, target);
        self.key_positions.swap(index, target);
        true
    }

    /// Removes a key, keeping the file consistent and giving back the room it
    /// took up.
    pub fn remove_key(&mut self, index: usize) {
        if index < self.keys.len() {
            let step = self.key_step();
            self.keys.remove(index);
            self.display_keys.remove(index);
            self.key_positions.remove(index);
            if index < self.key_styles.len() {
                self.key_styles.remove(index);
            }
            self.key_styles.resize_with(self.keys.len(), KeyStyle::default);
            if self.key_positions.iter().all(Option::is_none) {
                self.window_width = self.window_width.saturating_sub(step).max(self.minimum_width());
            }
        }
    }

    /// Room one key takes at the current spacing.
    fn key_step(&self) -> u32 {
        layout::key_step(
            self.keys.len() as u32,
            self.key_size,
            self.outline_thickness,
            self.margin,
            self.window_width,
        )
    }

    /// Width at which the keys sit edge to edge, with no spacing left to give
    /// back.
    fn minimum_width(&self) -> u32 {
        let width = (self.key_size + self.outline_thickness * 2).max(1) as u32;
        (self.margin.max(0) as u32 * 2).saturating_add(width * self.keys.len() as u32)
    }

    /// Applies a built-in single-row layout template to this configuration.
    /// Colours, background, language and window options stay as they are.
    pub fn apply_template(&mut self, template: PresetTemplate) {
        let (keys, labels, width, margin): (&[&str], &[&str], u32, i32) = match template {
            PresetTemplate::TwoK => (&["Z", "X"], &["", ""], 240, 25),
            PresetTemplate::FourK => (&["D", "F", "J", "K"], &["", "", "", ""], 440, 20),
            PresetTemplate::SixK => (
                &["S", "D", "F", "J", "K", "L"],
                &["", "", "", "", "", ""],
                600,
                20,
            ),
            PresetTemplate::SevenK => (
                &["S", "D", "F", "Space", "J", "K", "L"],
                &["", "", "", "SPC", "", "", ""],
                720,
                20,
            ),
        };
        self.keys = keys.iter().map(|key| (*key).to_string()).collect();
        self.display_keys = labels.iter().map(|label| (*label).to_string()).collect();
        self.key_styles = vec![KeyStyle::default(); self.keys.len()];
        self.key_positions = vec![None; self.keys.len()];
        self.key_size = 70;
        self.margin = margin;
        self.outline_thickness = 5;
        self.window_width = width;
        self.window_height = 700;
    }
}

pub fn ensure_presets(dir: &Path) -> Result<(), String> {
    let presets = dir.join(PRESETS_DIR);
    std::fs::create_dir_all(&presets)
        .map_err(|error| format!("Could not create {}: {error}", presets.display()))?;

    let default = presets.join(DEFAULT_PRESET);
    if !default.is_file() {
        let legacy = [dir.join("config.toml"), PathBuf::from("config.toml")]
            .into_iter()
            .find(|path| path.is_file());
        if let Some(legacy) = legacy {
            std::fs::copy(&legacy, &default).map_err(|error| {
                format!(
                    "Could not migrate {} to {}: {error}",
                    legacy.display(),
                    default.display()
                )
            })?;
        } else {
            std::fs::write(&default, TEMPLATE)
                .map_err(|error| format!("Could not write {}: {error}", default.display()))?;
        }
    }
    Ok(())
}

pub fn ensure_resources(dir: &Path) -> Result<(), String> {
    let resources = dir.join("Resources");
    std::fs::create_dir_all(&resources)
        .map_err(|error| format!("Could not create {}: {error}", resources.display()))
}
pub fn load(dir: &Path, file_name: &str) -> Result<Config, String> {
    ensure_presets(dir)?;
    ensure_resources(dir)?;
    let path = resolve(dir, file_name)?;
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        // First run, or the file was deleted: leave the template behind so
        // there is something to edit, and carry on with it.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::write(&path, TEMPLATE)
                .map_err(|e| format!("Could not write {}: {e}", path.display()))?;
            TEMPLATE.to_string()
        }
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };

    // A file saved by a Windows editor may carry a BOM.
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let document = text
        .parse::<DocumentMut>()
        .map_err(|error| format!("{}: {error}", path.display()))?;

    let missing = |name: &str| format!("{}: there is no {name} key", path.display());
    let wrong = |name: &str, what: &str| format!("{}: {name} must be {what}", path.display());

    let mut keys = Vec::new();
    for (index, entry) in list(&document, "keys", &path)?.iter().enumerate() {
        let name = entry
            .as_str()
            .ok_or_else(|| wrong(&format!("keys[{index}]"), "a string"))?;
        keys.push(name.to_string());
    }
    let mut display_keys = Vec::new();
    if let Ok(entries) = list(&document, "display_keys", &path) {
        for entry in entries {
            display_keys.push(entry.as_str().unwrap_or_default().to_string());
        }
    }
    display_keys.resize(keys.len(), String::new());
    let key_styles = parse_key_styles(&document, keys.len());
    let mut key_positions = vec![None; keys.len()];
    if let Some(positions) = document.get("key_positions").and_then(Item::as_table) {
        for (index, entry) in positions.iter() {
            if let Ok(index) = index.parse::<usize>()
                && let Some(slot) = key_positions.get_mut(index)
                && let Some(pair) = entry.as_array()
                && pair.len() == 2
            {
                let coordinate = |i| pair.get(i)?.as_integer()?.try_into().ok();
                *slot = coordinate(0).zip(coordinate(1));
            }
        }
    }

    let config = Config {
        window_width: uint(&document, "window_width", &path)?,
        window_height: uint(&document, "window_height", &path)?,
        keys,
        display_keys,
        key_styles,
        key_positions,
        grid_step: document.get("grid_step").and_then(Item::as_integer).unwrap_or(10).clamp(1, 50) as u32,
        key_size: int(&document, "key_size", &path)?,
        bar_speed: float(&document, "bar_speed", &path)?,
        margin: int(&document, "margin", &path)?,
        outline_thickness: int(&document, "outline_thickness", &path)?,
        fading: boolean(&document, "fading", &path)?,
        key_counter: boolean(&document, "key_counter", &path)?,
        show_total: flag(&document, "show_total"),
        show_kps: flag(&document, "show_kps"),
        stats_layer: Layer::load(&document, "stats_layer"),
        text_layer: Layer::load(&document, "text_layer"),
        layer_text: document.get("layer_text").and_then(Item::as_str).unwrap_or("KeyOverlay").to_owned(),
        stats_position: document
            .get("stats_position")
            .and_then(Item::as_str)
            .and_then(StatPosition::parse)
            .unwrap_or_default(),
        counter_persistent: flag(&document, "counter_persistent"),
        press_scale: document
            .get("press_scale")
            .and_then(Item::as_integer)
            .unwrap_or(0)
            .clamp(0, 30) as i32,
        press_duration_ms: document
            .get("press_duration_ms")
            .and_then(Item::as_integer)
            .unwrap_or(0)
            .clamp(0, 500) as u32,
        background_image: document
            .get("background_image")
            .and_then(Item::as_str)
            .unwrap_or_default()
            .to_string(),
        background_mode: document
            .get("background_mode")
            .and_then(Item::as_str)
            .and_then(BackgroundMode::parse)
            .unwrap_or_default(),
        background_color: color(&document, "background_color", &path)?,
        key_color: color(&document, "key_color", &path)?,
        border_color: color(&document, "border_color", &path)?,
        bar_color: color(&document, "bar_color", &path)?,
        font_color: color(&document, "font_color", &path)?,
        press_font_color: color(&document, "press_font_color", &path)?,
        max_fps: uint(&document, "max_fps", &path)?,
        // Absent or empty means "follow the Windows UI language".
        language: document
            .get("language")
            .and_then(Item::as_str)
            .and_then(Language::parse)
            .unwrap_or_else(Language::system),
        ui_scale: document
            .get("ui_scale")
            .and_then(Item::as_float)
            .map(|value| value as f32)
            .unwrap_or(1.0)
            .clamp(0.5, 4.0),
        transparent_background: flag(&document, "transparent_background"),
        click_through: flag(&document, "click_through"),
        always_on_top: flag(&document, "always_on_top"),
        auto_show_process: flag(&document, "auto_show_process"),
        target_process: document
            .get("target_process")
            .and_then(Item::as_str)
            .unwrap_or_default()
            .to_string(),
        control_enabled: flag(&document, "control_enabled"),
        control_port: document
            .get("control_port")
            .and_then(Item::as_integer)
            .unwrap_or(17890)
            .clamp(1024, 65535) as u16,
    };

    if config.keys.is_empty() {
        return Err(missing("keys"));
    }
    Ok(config)
}

pub fn save(dir: &Path, file_name: &str, config: &Config) -> Result<(), String> {
    ensure_presets(dir)?;
    let path = resolve(dir, file_name)?;
    // Saving into the template keeps every comment when the file is gone.
    let existing = std::fs::read_to_string(&path).unwrap_or_else(|_| TEMPLATE.to_string());
    let mut document = existing
        .parse::<DocumentMut>()
        .map_err(|error| format!("{}: {error}", path.display()))?;

    set(&mut document, "keys", strings(&config.keys));
    set(&mut document, "display_keys", strings(&config.display_keys));
    save_key_styles(&mut document, &config.key_styles);
    set(&mut document, "grid_step", value(config.grid_step as i64));
    let mut positions = Table::new();
    for (index, position) in config.key_positions.iter().enumerate() {
        if let Some((x, y)) = position {
            let mut pair = Array::new();
            pair.push(*x as i64);
            pair.push(*y as i64);
            positions.insert(&index.to_string(), value(pair));
        }
    }
    if positions.is_empty() {
        document.remove("key_positions");
    } else {
        set(&mut document, "key_positions", Item::Table(positions));
    }
    set(
        &mut document,
        "window_width",
        value(config.window_width as i64),
    );
    set(
        &mut document,
        "window_height",
        value(config.window_height as i64),
    );
    set(&mut document, "key_size", value(config.key_size as i64));
    set(&mut document, "bar_speed", value(config.bar_speed as f64));
    set(&mut document, "margin", value(config.margin as i64));
    set(
        &mut document,
        "outline_thickness",
        value(config.outline_thickness as i64),
    );
    set(&mut document, "fading", value(config.fading));
    set(&mut document, "key_counter", value(config.key_counter));
    set(&mut document, "show_total", value(config.show_total));
    set(&mut document, "show_kps", value(config.show_kps));
    config.stats_layer.save(&mut document, "stats_layer");
    config.text_layer.save(&mut document, "text_layer");
    set(&mut document, "layer_text", value(config.layer_text.as_str()));
    set(
        &mut document,
        "stats_position",
        value(config.stats_position.code()),
    );
    set(
        &mut document,
        "counter_persistent",
        value(config.counter_persistent),
    );
    set(&mut document, "press_scale", value(config.press_scale as i64));
    set(
        &mut document,
        "press_duration_ms",
        value(config.press_duration_ms as i64),
    );
    set(
        &mut document,
        "background_image",
        value(config.background_image.as_str()),
    );
    set(
        &mut document,
        "background_mode",
        value(config.background_mode.code()),
    );
    set(
        &mut document,
        "background_color",
        value(hex(config.background_color)),
    );
    set(&mut document, "key_color", value(hex(config.key_color)));
    set(
        &mut document,
        "border_color",
        value(hex(config.border_color)),
    );
    set(&mut document, "bar_color", value(hex(config.bar_color)));
    set(&mut document, "font_color", value(hex(config.font_color)));
    set(
        &mut document,
        "press_font_color",
        value(hex(config.press_font_color)),
    );
    set(&mut document, "max_fps", value(config.max_fps as i64));
    set(&mut document, "language", value(config.language.code()));
    set(&mut document, "ui_scale", value(config.ui_scale as f64));
    set(
        &mut document,
        "transparent_background",
        value(config.transparent_background),
    );
    set(&mut document, "click_through", value(config.click_through));
    set(&mut document, "always_on_top", value(config.always_on_top));
    set(
        &mut document,
        "auto_show_process",
        value(config.auto_show_process),
    );
    set(
        &mut document,
        "target_process",
        value(config.target_process.as_str()),
    );
    set(&mut document, "control_enabled", value(config.control_enabled));
    set(
        &mut document,
        "control_port",
        value(config.control_port as i64),
    );

    std::fs::write(&path, document.to_string())
        .map_err(|e| format!("Could not write {}: {e}", path.display()))
}
pub fn create(dir: &Path, name: &str, config: &Config) -> Result<String, String> {
    let file_name = normalize_preset_name(name)?;
    ensure_presets(dir)?;
    let path = resolve(dir, &file_name)?;
    if path.exists() {
        return Err(format!("Preset already exists: {}", path.display()));
    }
    save(dir, &file_name, config)?;
    Ok(file_name)
}

/// Copies a preset file into `presets/`, picking a free name if needed and
/// validating that it loads as a KeyOverlay preset.
pub fn import_preset(dir: &Path, source: &Path) -> Result<String, String> {
    ensure_presets(dir)?;
    let stem = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .ok_or_else(|| format!("Invalid preset file name: {}", source.display()))?;
    let normalized = normalize_preset_name(stem)?;
    let base = Path::new(&normalized)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(stem)
        .to_string();
    let mut file_name = normalized;
    let mut index = 2;
    while resolve(dir, &file_name)?.exists() {
        file_name = format!("{base}-{index}.toml");
        index += 1;
    }
    let target = resolve(dir, &file_name)?;
    std::fs::copy(source, &target)
        .map_err(|error| format!("Could not import {}: {error}", source.display()))?;
    if let Err(error) = load(dir, &file_name) {
        let _ = std::fs::remove_file(&target);
        return Err(error);
    }
    Ok(file_name)
}

pub fn export_preset(dir: &Path, file_name: &str, destination: &Path) -> Result<(), String> {
    let source = resolve(dir, file_name)?;
    std::fs::copy(&source, destination).map_err(|error| {
        format!(
            "Could not export {} to {}: {error}",
            source.display(),
            destination.display()
        )
    })?;
    Ok(())
}

/// Copies a background image into `Resources/`, giving it a free file name.
pub fn import_image(dir: &Path, source: &Path) -> Result<String, String> {
    ensure_resources(dir)?;
    let file_name = source
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| format!("Invalid image file name: {}", source.display()))?;
    let path = Path::new(file_name);
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !matches!(extension.as_str(), "png" | "jpg" | "jpeg") {
        return Err("Background images must be PNG or JPEG".to_string());
    }
    image::image_dimensions(source)
        .map_err(|error| format!("Could not read {}: {error}", source.display()))?;
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("image")
        .to_string();
    let resources = dir.join("Resources");
    let mut name = file_name.to_string();
    let mut index = 2;
    while resources.join(&name).exists() {
        name = format!("{stem}-{index}.{extension}");
        index += 1;
    }
    std::fs::copy(source, resources.join(&name))
        .map_err(|error| format!("Could not import {}: {error}", source.display()))?;
    Ok(name)
}

/// Deletes an image from `Resources/`. `in_use` is the preset's current
/// `background_image`; deleting that file is refused so the active background
/// cannot disappear under a running preset.
pub fn delete_image(dir: &Path, file_name: &str, in_use: &str) -> Result<(), String> {
    let candidate = Path::new(file_name);
    let is_file_name = candidate.file_name().and_then(|name| name.to_str()) == Some(file_name);
    let allowed_extension = candidate
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(extension.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg")
        });
    if file_name.is_empty() || !is_file_name || !allowed_extension {
        return Err(format!("Invalid image file name: {file_name}"));
    }
    if file_name == in_use {
        return Err("Background image is in use".to_string());
    }
    let target = dir.join("Resources").join(file_name);
    if !target.is_file() {
        return Err(format!("Image not found: {file_name}"));
    }
    std::fs::remove_file(&target)
        .map_err(|error| format!("Could not delete {}: {error}", target.display()))
}

pub fn delete(dir: &Path, file_name: &str) -> Result<(), String> {
    let file_name = normalize_preset_name(file_name)?;
    if file_name == DEFAULT_PRESET {
        return Err("The default preset cannot be deleted".to_string());
    }
    ensure_presets(dir)?;
    let path = resolve(dir, &file_name)?;
    std::fs::remove_file(&path)
        .map_err(|error| format!("Could not delete {}: {error}", path.display()))
}

/// Renames a preset file, keeping its contents. The default preset stays
/// `default.toml` so first-run creation never recreates a blank preset.
pub fn rename_preset(dir: &Path, old_name: &str, new_name: &str) -> Result<String, String> {
    let old_name = normalize_preset_name(old_name)?;
    let new_name = normalize_preset_name(new_name)?;
    if old_name == DEFAULT_PRESET {
        return Err("The default preset cannot be renamed".to_string());
    }
    if old_name == new_name {
        return Err("Preset name is unchanged".to_string());
    }
    ensure_presets(dir)?;
    let old_path = resolve(dir, &old_name)?;
    if !old_path.is_file() {
        return Err(format!("Preset not found: {old_name}"));
    }
    let new_path = resolve(dir, &new_name)?;
    if new_path.exists() {
        return Err(format!("Preset already exists: {new_name}"));
    }
    std::fs::rename(&old_path, &new_path).map_err(|error| {
        format!(
            "Could not rename {} to {}: {error}",
            old_path.display(),
            new_path.display()
        )
    })?;
    if let Err(error) = load(dir, &new_name) {
        let _ = std::fs::rename(&new_path, &old_path);
        return Err(error);
    }
    Ok(new_name)
}

/// Copies a preset file under a new name, preserving comments and layout.
pub fn duplicate_preset(dir: &Path, source: &str, new_name: &str) -> Result<String, String> {
    let source = normalize_preset_name(source)?;
    let new_name = normalize_preset_name(new_name)?;
    ensure_presets(dir)?;
    let source_path = resolve(dir, &source)?;
    if !source_path.is_file() {
        return Err(format!("Preset not found: {source}"));
    }
    let new_path = resolve(dir, &new_name)?;
    if new_path.exists() {
        return Err(format!("Preset already exists: {new_name}"));
    }
    std::fs::copy(&source_path, &new_path).map_err(|error| {
        format!(
            "Could not copy {} to {}: {error}",
            source_path.display(),
            new_path.display()
        )
    })?;
    if let Err(error) = load(dir, &new_name) {
        let _ = std::fs::remove_file(&new_path);
        return Err(error);
    }
    Ok(new_name)
}

/// Last modification time of a preset file, for the preset list.
pub fn preset_modified(dir: &Path, file_name: &str) -> Option<std::time::SystemTime> {
    let path = resolve(dir, file_name).ok()?;
    std::fs::metadata(path).ok()?.modified().ok()
}

fn parse_key_styles(document: &DocumentMut, keys_len: usize) -> Vec<KeyStyle> {
    let mut styles = vec![KeyStyle::default(); keys_len];
    let Some(table) = document.get("key_styles").and_then(Item::as_table) else {
        return styles;
    };
    for (name, entry) in table.iter() {
        let Ok(index) = name.parse::<usize>() else {
            continue;
        };
        if index >= keys_len {
            continue;
        }
        let Some(entry) = entry.as_table_like() else {
            continue;
        };
        let color = |name: &str| {
            entry
                .get(name)
                .and_then(Item::as_str)
                .and_then(parse_color)
        };
        styles[index] = KeyStyle {
            key_color: color("key_color"),
            border_color: color("border_color"),
            bar_color: color("bar_color"),
            font_color: color("font_color"),
            counter: entry.get("counter").and_then(Item::as_bool),
        };
    }
    styles
}

fn save_key_styles(document: &mut DocumentMut, styles: &[KeyStyle]) {
    if !styles.iter().any(|style| !style.is_empty()) {
        document.remove("key_styles");
        return;
    }
    let mut table = Table::new();
    for (index, style) in styles.iter().enumerate() {
        if style.is_empty() {
            continue;
        }
        let mut entry = Table::new();
        if let Some(color) = style.key_color {
            entry.insert("key_color", value(hex(color)));
        }
        if let Some(color) = style.border_color {
            entry.insert("border_color", value(hex(color)));
        }
        if let Some(color) = style.bar_color {
            entry.insert("bar_color", value(hex(color)));
        }
        if let Some(color) = style.font_color {
            entry.insert("font_color", value(hex(color)));
        }
        if let Some(counter) = style.counter {
            entry.insert("counter", value(counter));
        }
        table.insert(&index.to_string(), Item::Table(entry));
    }
    set(document, "key_styles", Item::Table(table));
}

/// Replaces a value while keeping the comments around it: the key's own decor
/// (the lines above) and the value's (a trailing comment on the same line).
fn set(document: &mut DocumentMut, name: &str, new: Item) {
    match document.get_mut(name) {
        Some(existing) => {
            let decor = existing.as_value().map(|value| value.decor().clone());
            let mut new = new;
            if let (Some(decor), Some(value)) = (decor, new.as_value_mut()) {
                *value.decor_mut() = decor;
            }
            *existing = new;
        }
        None => document[name] = new,
    }
}

fn strings(values: &[String]) -> Item {
    let mut array = Array::new();
    for value in values {
        array.push(value.as_str());
    }
    value(array)
}

pub fn list_presets(dir: &Path) -> Result<Vec<String>, String> {
    ensure_presets(dir)?;
    let presets = dir.join(PRESETS_DIR);
    let mut names = std::fs::read_dir(&presets)
        .map_err(|error| format!("Could not read {}: {error}", presets.display()))?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let file_type = entry.file_type().ok()?;
            if !file_type.is_file() {
                return None;
            }
            let path = entry.path();
            let extension = path.extension()?.to_str()?;
            if !extension.eq_ignore_ascii_case("toml") {
                return None;
            }
            Some(path.file_name()?.to_string_lossy().into_owned())
        })
        .collect::<Vec<_>>();
    names.sort_by(|left, right| {
        (left != DEFAULT_PRESET)
            .cmp(&(right != DEFAULT_PRESET))
            .then_with(|| left.cmp(right))
    });
    Ok(names)
}

fn valid_preset_file_name(file_name: &str) -> bool {
    let candidate = Path::new(file_name);
    let is_file_name = candidate.file_name().and_then(|name| name.to_str()) == Some(file_name);
    let is_toml = candidate
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("toml"));
    let has_stem = candidate
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| !stem.is_empty());
    let has_invalid_character = file_name.chars().any(|character| {
        character.is_control()
            || matches!(
                character,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            )
    });
    let has_windows_trailing_space = file_name.ends_with(' ') || file_name.ends_with('.');
    is_file_name && is_toml && has_stem && !has_invalid_character && !has_windows_trailing_space
}

pub fn normalize_preset_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Preset name cannot be empty".to_string());
    }
    let file_name = if name.to_ascii_lowercase().ends_with(".toml") {
        name.to_string()
    } else {
        format!("{name}.toml")
    };
    if !valid_preset_file_name(&file_name) {
        return Err("Preset name must be a valid .toml file name".to_string());
    }
    Ok(file_name)
}

/// Presets are file names, never paths, and always use the `.toml` extension.
fn resolve(dir: &Path, file_name: &str) -> Result<PathBuf, String> {
    if !valid_preset_file_name(file_name) {
        return Err(format!(
            "Preset name must be a .toml file name: {file_name}"
        ));
    }
    Ok(dir.join(PRESETS_DIR).join(file_name))
}

fn uint(document: &DocumentMut, name: &str, path: &Path) -> Result<u32, String> {
    let value = integer(document, name, path)?;
    u32::try_from(value).map_err(|_| {
        format!(
            "{}: {name} = {value} is not a positive number",
            path.display()
        )
    })
}

fn int(document: &DocumentMut, name: &str, path: &Path) -> Result<i32, String> {
    let value = integer(document, name, path)?;
    i32::try_from(value).map_err(|_| {
        format!(
            "{}: {name} = {value} does not fit in a number",
            path.display()
        )
    })
}

fn integer(document: &DocumentMut, name: &str, path: &Path) -> Result<i64, String> {
    document
        .get(name)
        .and_then(Item::as_integer)
        .ok_or_else(|| format!("{}: {name} must be a whole number", path.display()))
}

fn float(document: &DocumentMut, name: &str, path: &Path) -> Result<f32, String> {
    document
        .get(name)
        .and_then(Item::as_float)
        .map(|value| value as f32)
        .ok_or_else(|| format!("{}: {name} must be a number", path.display()))
}

fn boolean(document: &DocumentMut, name: &str, path: &Path) -> Result<bool, String> {
    document
        .get(name)
        .and_then(Item::as_bool)
        .ok_or_else(|| format!("{}: {name} must be true or false", path.display()))
}

fn flag(document: &DocumentMut, name: &str) -> bool {
    document.get(name).and_then(Item::as_bool).unwrap_or(false)
}

fn color(document: &DocumentMut, name: &str, path: &Path) -> Result<Color, String> {
    let text = document.get(name).and_then(Item::as_str).ok_or_else(|| {
        format!(
            "{}: {name} must be a colour like \"#RRGGBBAA\"",
            path.display()
        )
    })?;
    parse_color(text).ok_or_else(|| {
        format!(
            "{}: {name} = \"{text}\" is not a colour like \"#RRGGBBAA\"",
            path.display()
        )
    })
}

fn list<'a>(document: &'a DocumentMut, name: &str, path: &Path) -> Result<&'a Array, String> {
    document
        .get(name)
        .and_then(Item::as_array)
        .ok_or_else(|| format!("{}: there is no {name} list", path.display()))
}

/// `#RRGGBB` (opaque) or `#RRGGBBAA`.
pub(crate) fn parse_color(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#')?;
    let number = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        6 => Some(Color {
            r: (number >> 16) as u8,
            g: (number >> 8) as u8,
            b: number as u8,
            a: 255,
        }),
        8 => Some(Color {
            r: (number >> 24) as u8,
            g: (number >> 16) as u8,
            b: (number >> 8) as u8,
            a: number as u8,
        }),
        _ => None,
    }
}

pub(crate) fn hex(color: Color) -> String {
    format!(
        "#{:02X}{:02X}{:02X}{:02X}",
        color.r, color.g, color.b, color.a
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A label that needs the CJK fallback font: the tests use it so a display
    /// name keeps surviving the file as UTF-8, which is what display names are
    /// for in the first place.
    const CJK_LABEL: &str = "跳";

    fn sample() -> Config {
        Config {
            window_width: 240,
            window_height: 700,
            keys: vec!["Z".into(), "X".into()],
            display_keys: vec![String::new(), CJK_LABEL.into()],
            key_styles: vec![KeyStyle::default(), KeyStyle::default()],
            key_positions: vec![None; 2],
            grid_step: 10,
            key_size: 70,
            bar_speed: 600.0,
            margin: 25,
            outline_thickness: 5,
            fading: true,
            key_counter: false,
            show_total: false,
            show_kps: false,
            stats_layer: Layer::default(),
            text_layer: Layer::default(),
            layer_text: "KeyOverlay".into(),
            stats_position: StatPosition::TopLeft,
            counter_persistent: false,
            press_scale: 0,
            press_duration_ms: 0,
            background_image: String::new(),
            background_mode: BackgroundMode::Original,
            background_color: Color {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            key_color: Color {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            },
            border_color: Color {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            },
            bar_color: Color {
                r: 255,
                g: 255,
                b: 255,
                a: 100,
            },
            font_color: Color {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            },
            press_font_color: Color {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            },
            max_fps: 60,
            language: Language::Zh,
            ui_scale: 1.0,
            transparent_background: false,
            click_through: false,
            always_on_top: false,
            auto_show_process: false,
            target_process: String::new(),
            control_enabled: false,
            control_port: 17890,
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("keyoverlay-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_missing_preset_is_created_from_the_shipped_template() {
        let dir = scratch("first-run");
        // A name that cannot exist in the working directory, so the lookup
        // lands on the preset path next to the executable.
        let file = format!("first-run-{}.toml", std::process::id());

        let config = load(&dir, &file).unwrap();
        assert!(
            dir.join("Resources").is_dir(),
            "first run must create the Resources directory"
        );
        assert!(
            dir.join("presets").is_dir(),
            "first run must create the presets directory"
        );
        assert!(
            dir.join("presets").join(DEFAULT_PRESET).is_file(),
            "first run must create default.toml"
        );

        let written = std::fs::read_to_string(dir.join("presets").join(&file)).unwrap();
        assert!(
            written.lines().any(|line| line.starts_with('#')),
            "the file created on first run has nothing to explain it: {written}"
        );
        assert_eq!(config.keys, vec!["Z".to_string(), "X".to_string()]);
        // and the next start reads back what this one used
        let reloaded = load(&dir, &file).unwrap();
        assert_eq!(reloaded.window_width, config.window_width);
        assert_eq!(reloaded.key_size, config.key_size);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_config_is_migrated_to_default_preset() {
        let dir = scratch("legacy-migration");
        let legacy = TEMPLATE.replace("window_width = 240", "window_width = 333");
        std::fs::write(dir.join("config.toml"), &legacy).unwrap();

        let config = load(&dir, DEFAULT_PRESET).unwrap();

        assert_eq!(config.window_width, 333);
        assert_eq!(
            std::fs::read_to_string(dir.join("presets").join(DEFAULT_PRESET)).unwrap(),
            legacy
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn preset_names_cannot_escape_the_presets_directory() {
        let dir = scratch("preset-name");

        assert!(load(&dir, "../outside.toml").is_err());
        assert!(load(&dir, "not-a-preset.txt").is_err());
        assert!(!dir.join("outside.toml").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preset_listing_only_returns_toml_files_with_default_first() {
        let dir = scratch("list-presets");
        ensure_presets(&dir).unwrap();
        std::fs::write(dir.join("presets").join("mania.toml"), TEMPLATE).unwrap();
        std::fs::write(dir.join("presets").join("notes.txt"), "ignore").unwrap();
        std::fs::create_dir(dir.join("presets").join("nested.toml")).unwrap();

        assert_eq!(
            list_presets(&dir).unwrap(),
            vec!["default.toml".to_string(), "mania.toml".to_string()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn presets_can_be_renamed_and_duplicated() {
        let dir = scratch("rename-copy");
        let config = sample();
        let created = create(&dir, "raid", &config).unwrap();
        let duplicated = duplicate_preset(&dir, &created, "raid-night").unwrap();
        assert_eq!(duplicated, "raid-night.toml");
        assert_eq!(
            std::fs::read_to_string(dir.join("presets").join(&duplicated)).unwrap(),
            std::fs::read_to_string(dir.join("presets").join(&created)).unwrap()
        );
        assert!(duplicate_preset(&dir, &created, "raid-night").is_err());

        let renamed = rename_preset(&dir, &duplicated, "raid-final").unwrap();
        assert_eq!(renamed, "raid-final.toml");
        assert!(!dir.join("presets").join(&duplicated).exists());
        assert!(load(&dir, &renamed).is_ok());
        assert!(rename_preset(&dir, &renamed, &created).is_err());
        assert!(rename_preset(&dir, DEFAULT_PRESET, "renamed").is_err());
        assert!(preset_modified(&dir, &renamed).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn presets_can_be_created_with_a_normalized_name_and_deleted() {
        let dir = scratch("create-delete");
        let config = sample();

        let created = create(&dir, "raid", &config).unwrap();
        assert_eq!(created, "raid.toml");
        assert_eq!(load(&dir, &created).unwrap().keys, config.keys);
        assert!(create(&dir, "raid.toml", &config).is_err());
        assert!(delete(&dir, &created).is_ok());
        assert!(!dir.join("presets").join(&created).exists());
        assert!(delete(&dir, DEFAULT_PRESET).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preset_name_normalization_rejects_paths_and_empty_names() {
        assert_eq!(normalize_preset_name("  raid  ").unwrap(), "raid.toml");
        assert_eq!(normalize_preset_name("raid.TOML").unwrap(), "raid.TOML");
        assert!(normalize_preset_name("").is_err());
        assert!(normalize_preset_name("../raid").is_err());
        assert!(normalize_preset_name("raid?.toml").is_err());
    }

    #[test]
    fn background_mode_defaults_for_old_files_and_round_trips() {
        let dir = scratch("background-mode");
        let file = "background.toml";
        ensure_presets(&dir).unwrap();
        let old_template = TEMPLATE.replace(
            "background_mode = \"original\" # original, stretch, fill, fit, or tile\n",
            "",
        );
        std::fs::write(dir.join("presets").join(file), old_template).unwrap();

        let old_config = load(&dir, file).unwrap();
        assert_eq!(old_config.background_mode, BackgroundMode::Original);

        let mut config = sample();
        config.background_mode = BackgroundMode::Fill;
        save(&dir, file, &config).unwrap();
        let reloaded = load(&dir, file).unwrap();
        assert_eq!(reloaded.background_mode, BackgroundMode::Fill);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_keeps_comments_and_unknown_keys() {
        let dir = scratch("save-comments");
        let file = "comments.toml";
        ensure_presets(&dir).unwrap();
        let mut document = TEMPLATE.to_string();
        document.push_str("\n# a newer build wrote this\nfuture_option = 42\n");
        std::fs::write(dir.join("presets").join(file), &document).unwrap();

        save(&dir, file, &sample()).unwrap();

        let written = std::fs::read_to_string(dir.join("presets").join(file)).unwrap();
        assert!(
            written.contains("# distance from the window edge"),
            "the template's comments must survive: {written}"
        );
        assert!(
            written.contains("future_option = 42"),
            "unknown keys must survive: {written}"
        );
        assert!(
            written.contains("key_size = 70"),
            "managed values must be written: {written}"
        );
        assert!(
            written.contains("keys = [\"Z\", \"X\"]"),
            "the key list must be written: {written}"
        );
        // and the result still loads, which is what the app does next time
        let reloaded = load(&dir, file).unwrap();
        assert_eq!(reloaded.keys, vec!["Z".to_string(), "X".to_string()]);
        assert_eq!(reloaded.display_keys[1], CJK_LABEL);
        assert_eq!(reloaded.bar_color.a, 100);
        assert_eq!(reloaded.language, Language::Zh);

        // a second save is a no-op, so the file stays stable
        save(&dir, file, &reloaded).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("presets").join(file)).unwrap(),
            written
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_key_with_a_custom_label_loads() {
        let dir = scratch("labels");
        let file = "labels.toml";
        ensure_presets(&dir).unwrap();
        let text = TEMPLATE
            .replace("keys = [\"Z\", \"X\"]", &format!("keys = [\"Z,{CJK_LABEL}\", \"MouseLeft\"]"))
            .replace("display_keys = [\"\", \"\"]", "display_keys = [\"\", \"click\"]");
        std::fs::write(dir.join("presets").join(file), text).unwrap();

        let config = load(&dir, file).unwrap();
        assert_eq!(config.keys.len(), 2);
        assert_eq!(config.keys[0], format!("Z,{CJK_LABEL}"));
        assert_eq!(config.display_keys[1], "click");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_colour_must_be_hex() {
        let dir = scratch("colour");
        let file = "colour.toml";
        ensure_presets(&dir).unwrap();
        let text = TEMPLATE.replace(
            "background_color = \"#000000FF\"",
            "background_color = \"black\"",
        );
        std::fs::write(dir.join("presets").join(file), text).unwrap();

        let Err(error) = load(&dir, file) else {
            panic!("a colour that is not hex should be rejected");
        };
        assert!(
            error.contains("background_color"),
            "the error should name the key: {error}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn add_key_makes_room_instead_of_squeezing() {
        let mut config = sample();
        let before = spacing(&config);
        config.add_key();
        assert_eq!(config.keys.len(), 3);
        let after = spacing(&config);
        assert!(
            (after - before).abs() < 1.5,
            "keys moved from {before} apart to {after}: the overlay did not grow"
        );
    }

    #[test]
    fn remove_key_gives_the_room_back() {
        let mut config = sample();
        config.add_key();
        let width_before = config.window_width;
        let spacing_before = spacing(&config);
        config.remove_key(2);
        assert_eq!(config.keys.len(), 2);
        assert!(
            config.window_width < width_before,
            "window stayed {} wide after a key was removed",
            config.window_width
        );
        assert!(
            (spacing(&config) - spacing_before).abs() < 1.5,
            "the keys left behind moved"
        );
    }

    #[test]
    fn layers_are_optional_bounded_and_independent() {
        let dir = scratch("layers");
        let file = "layers.toml";
        let mut cfg = sample();
        cfg.stats_layer = Layer { enabled: true, width: 480, height: 72 };
        cfg.text_layer = Layer { enabled: true, width: 230, height: 42 };
        cfg.layer_text = "跳 \"ZX\"".into();
        save(&dir, file, &cfg).unwrap();
        let loaded = load(&dir, file).unwrap();
        assert_eq!(loaded.stats_layer, cfg.stats_layer);
        assert_eq!(loaded.text_layer, cfg.text_layer);
        assert_eq!(loaded.layer_text, cfg.layer_text);
        let doc = "text_layer_width = -1\ntext_layer_height = 99999".parse::<DocumentMut>().unwrap();
        assert_eq!(Layer::load(&doc, "stats_layer"), Layer::default());
        assert_eq!(Layer::load(&doc, "text_layer"), Layer { enabled: false, width: 80, height: 540 });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stats_and_animation_fields_round_trip_with_defaults() {
        let dir = scratch("stats-anim");
        let file = "stats.toml";
        let mut config = sample();
        config.show_total = true;
        config.show_kps = true;
        config.stats_position = StatPosition::BottomRight;
        config.counter_persistent = true;
        config.press_scale = 12;
        config.press_duration_ms = 150;
        save(&dir, file, &config).unwrap();
        let loaded = load(&dir, file).unwrap();
        assert!(loaded.show_total && loaded.show_kps && loaded.counter_persistent);
        assert_eq!(loaded.stats_position, StatPosition::BottomRight);
        assert_eq!(loaded.press_scale, 12);
        assert_eq!(loaded.press_duration_ms, 150);

        let old = TEMPLATE
            .lines()
            .filter(|line| {
                ![
                    "show_total",
                    "show_kps",
                    "stats_position",
                    "counter_persistent",
                    "press_scale",
                    "press_duration_ms",
                ]
                .iter()
                .any(|key| line.starts_with(key))
            })
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(dir.join("presets").join(file), old).unwrap();
        let defaults = load(&dir, file).unwrap();
        assert!(!defaults.show_total && !defaults.show_kps && !defaults.counter_persistent);
        assert_eq!(defaults.stats_position, StatPosition::TopLeft);
        assert_eq!(defaults.press_scale, 0);
        assert_eq!(defaults.press_duration_ms, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn process_auto_show_fields_round_trip_with_defaults() {
        let dir = scratch("process-auto-show");
        let file = "process.toml";
        let mut config = sample();
        config.auto_show_process = true;
        config.target_process = "osu!.exe".into();
        save(&dir, file, &config).unwrap();
        let loaded = load(&dir, file).unwrap();
        assert!(loaded.auto_show_process);
        assert_eq!(loaded.target_process, "osu!.exe");

        let old = TEMPLATE
            .lines()
            .filter(|line| {
                !["auto_show_process", "target_process"]
                    .iter()
                    .any(|key| line.starts_with(key))
            })
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(dir.join("presets").join(file), old).unwrap();
        let defaults = load(&dir, file).unwrap();
        assert!(!defaults.auto_show_process);
        assert!(defaults.target_process.is_empty());
        assert!(!defaults.control_enabled);
        assert_eq!(defaults.control_port, 17890);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn control_api_fields_round_trip() {
        let dir = scratch("control-api");
        let file = "control.toml";
        let mut config = sample();
        config.control_enabled = true;
        config.control_port = 18890;
        save(&dir, file, &config).unwrap();
        let loaded = load(&dir, file).unwrap();
        assert!(loaded.control_enabled);
        assert_eq!(loaded.control_port, 18890);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn drag_uses_letterboxed_pixels_and_clamps_the_entire_outline() {
        let mut cfg = sample();
        cfg.window_width = 240;
        cfg.window_height = 700;
        let mut s = layout::Square { x: 0.0, y: 0.0, size: 70.0, outline: 5.0 };
        s.place(&cfg, 20.0, 510.0, 1);
        let transform = layout::preview_transform(&cfg, 300.0, 350.0, 1.5);
        assert!(layout::Drag::begin(&[s], transform, 20.0, 280.0).is_none());
        let drag = layout::Drag::begin(&[s], transform, 110.0, 280.0).unwrap();
        let moved = drag.moved(&cfg, 16.0, -41.0);
        assert_eq!((moved.x, moved.top()), (55.0, 435.0));
        let edge = drag.moved(&cfg, 500.0, -500.0);
        assert_eq!((edge.x, edge.top()), (165.0, 5.0));
    }

    #[test]
    fn dragged_keys_follow_edits_and_reset_to_automatic_layout() {
        let dir = scratch("drag");
        let mut cfg = sample();
        cfg.key_positions[1] = Some((130, 220));
        cfg.grid_step = 5;
        save(&dir, "drag.toml", &cfg).unwrap();
        let mut cfg = load(&dir, "drag.toml").unwrap();
        assert_eq!(cfg.grid_step, 5);
        assert_eq!(cfg.key_positions, [None, Some((130, 220))]);
        cfg.move_key(1, -1);
        cfg.add_key();
        cfg.remove_key(1);
        assert_eq!(cfg.key_positions, [Some((130, 220)), None]);
        cfg.apply_template(PresetTemplate::FourK);
        save(&dir, "drag.toml", &cfg).unwrap();
        assert_eq!(load(&dir, "drag.toml").unwrap().key_positions, [None; 4]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn per_key_styles_round_trip_and_follow_key_edits() {
        let dir = scratch("key-styles");
        let file = "styled.toml";
        let mut config = sample();
        config.key_styles[0].key_color = Some(Color {
            r: 1,
            g: 2,
            b: 3,
            a: 255,
        });
        config.key_styles[1].bar_color = Some(Color {
            r: 4,
            g: 5,
            b: 6,
            a: 128,
        });
        config.key_styles[1].counter = Some(false);
        save(&dir, file, &config).unwrap();

        let loaded = load(&dir, file).unwrap();
        assert_eq!(loaded.key_styles, config.key_styles);

        let mut editable = loaded;
        assert!(editable.move_key(0, 1));
        assert_eq!(editable.key_styles[0].bar_color, config.key_styles[1].bar_color);
        assert_eq!(editable.key_styles[0].counter, Some(false));
        assert_eq!(editable.key_styles[1].key_color, config.key_styles[0].key_color);

        editable.remove_key(0);
        assert_eq!(editable.key_styles.len(), 1);
        assert_eq!(editable.key_styles[0].key_color, config.key_styles[0].key_color);

        editable.key_styles[0] = KeyStyle::default();
        save(&dir, file, &editable).unwrap();
        let text = std::fs::read_to_string(dir.join("presets").join(file)).unwrap();
        assert!(!text.contains("key_styles"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn layout_templates_set_expected_keys_and_geometry() {
        let mut config = sample();
        config.apply_template(PresetTemplate::SevenK);
        assert_eq!(
            config.keys,
            ["S", "D", "F", "Space", "J", "K", "L"].map(String::from)
        );
        assert_eq!(config.display_keys[3], "SPC");
        assert_eq!(config.window_width, 720);
        assert_eq!(config.key_styles.len(), 7);
        assert!(config.key_styles.iter().all(KeyStyle::is_empty));
        config.apply_template(PresetTemplate::FourK);
        assert_eq!(config.keys, ["D", "F", "J", "K"].map(String::from));
        assert_eq!(config.window_width, 440);
    }

    #[test]
    fn moving_a_key_keeps_labels_aligned_and_stops_at_the_edges() {
        let dir = scratch("move");
        let mut config = load(&dir, DEFAULT_PRESET).unwrap();
        config.add_key();
        config.keys = vec!["Z".into(), "X".into(), "C".into()];
        config.display_keys = vec!["left".into(), "".into(), "right".into()];
        assert!(config.move_key(2, -1));
        assert_eq!(config.keys, ["Z", "C", "X"]);
        assert_eq!(config.display_keys, ["left", "right", ""]);
        assert!(!config.move_key(0, -1));
        assert!(!config.move_key(2, 1));
        assert_eq!(config.keys, ["Z", "C", "X"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_export_and_invalid_import() {
        let dir = scratch("import");
        ensure_presets(&dir).unwrap();
        let source = dir.join("shared.toml");
        std::fs::write(&source, TEMPLATE).unwrap();
        let first = import_preset(&dir, &source).unwrap();
        assert_eq!(first, "shared.toml");
        let second = import_preset(&dir, &source).unwrap();
        assert_eq!(second, "shared-2.toml");
        let exported = dir.join("exported.toml");
        export_preset(&dir, &first, &exported).unwrap();
        assert_eq!(
            std::fs::read_to_string(&exported).unwrap(),
            std::fs::read_to_string(&source).unwrap()
        );
        let broken = dir.join("broken.toml");
        std::fs::write(&broken, "keys = [\"Z\"]\n").unwrap();
        assert!(import_preset(&dir, &broken).is_err());
        assert!(!dir.join("presets").join("broken.toml").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn image_delete_refuses_the_active_image_and_invalid_names() {
        let dir = scratch("delete-image");
        ensure_resources(&dir).unwrap();
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icon.png");
        let active = import_image(&dir, &source).unwrap();
        let unused = import_image(&dir, &source).unwrap();
        assert_ne!(active, unused);

        let error = delete_image(&dir, &active, &active).unwrap_err();
        assert!(
            error.contains("in use"),
            "active image deletion should be refused: {error}"
        );
        assert!(dir.join("Resources").join(&active).is_file());

        delete_image(&dir, &unused, &active).unwrap();
        assert!(!dir.join("Resources").join(&unused).exists());

        assert!(delete_image(&dir, "../presets/default.toml", &active).is_err());
        assert!(delete_image(&dir, "notes.txt", &active).is_err());
        assert!(delete_image(&dir, &active, "").is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn image_import_gets_a_free_name() {
        let dir = scratch("image");
        ensure_resources(&dir).unwrap();
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icon.png");
        let first = import_image(&dir, &source).unwrap();
        let second = import_image(&dir, &source).unwrap();
        assert_eq!(first, "icon.png");
        assert_eq!(second, "icon-2.png");
        assert!(dir.join("Resources").join(&first).is_file());
        assert!(dir.join("Resources").join(&second).is_file());
        let text = dir.join("not-image.txt");
        std::fs::write(&text, "hello").unwrap();
        assert!(import_image(&dir, &text).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn transparent_bar_fade_does_not_use_expensive_composites() {
        use nsh_core::canvas::{CanvasOp, Composite};
        use nsh_core::prelude::Painter;
        let mut cfg = sample();
        cfg.transparent_background = true;
        cfg.background_color.a = 0;
        cfg.fading = true;
        let squares = crate::layout::create_squares(2, cfg.outline_thickness, cfg.key_size, cfg.margin, cfg.window_width, 1.0);
        let mut slots = vec![crate::state::KeySlot::new(), crate::state::KeySlot::new()];
        slots[0].bars.push(crate::state::Bar { x: 25.0, y: 120.0, w: 80.0, h: 10.0 });
        let drawing = crate::overlay::paint_scene(
            Painter::new(),
            crate::overlay::Scene {
                config: &cfg,
                squares: &squares,
                labels: &["Z".into(), "X".into()],
                slots: &slots,
                background: None,
                total_presses: 0,
                kps: 0,
                scale: 1.0,
                offset: (0.0, 0.0),
            },
        ).finish();
        assert!(
            !drawing.ops.iter().any(|op| matches!(op, CanvasOp::Composite(Composite::DestinationOut))),
            "transparent-bar fade must not force offscreen composites"
        );
    }

    /// Distance between the first two squares, i.e. what the user sees as the
    /// gap between keys.
    fn spacing(config: &Config) -> f32 {
        let squares = crate::layout::create_squares(
            config.keys.len() as u32,
            config.outline_thickness,
            config.key_size,
            config.margin,
            config.window_width,
            1.0,
        );
        squares[1].x - squares[0].x
    }
}

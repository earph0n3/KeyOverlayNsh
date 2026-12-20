//! Preset window built from NSH primitives.
//!
//! Edits apply to the live configuration immediately; the preview is the same
//! canvas scene as the overlay, and `Save preset` writes the selected TOML
//! file back (keeping comments and unknown keys, through `config::save`).

use nsh_base::{ColorPickerEvent, SliderValue, color_area, color_picker, color_slider, input, slider};
use nsh_core::prelude::*;

use crate::config::{
    self, BackgroundMode, Color as ConfigColor, Config, KeyStyle, PresetTemplate, StatPosition,
};
use crate::filedialog;
use crate::hotkeys::{self, Action as HotkeyAction};
use crate::keys;
use crate::lang;
use crate::overlay::{self, style_color};
use crate::themes::{self, BuiltinTheme, ThemeColors};
use crate::{
    Ctx, ImageEntry, Model, PendingAction, PresetNameAction, SettingsPage, UI_BASE_SCALE,
    hotkey_action_label,
};

const BG: u32 = 0x10131bff;
const SIDEBAR: u32 = 0x151923ff;
const PANEL: u32 = 0x1c212eff;
const ROW: u32 = 0x2b3344ff;
const CONTROL: u32 = 0x344058ff;
const CONTROL_HOT: u32 = 0x414e69ff;
const ACCENT: u32 = 0x83baffff;
const SELECTED: u32 = 0x304e82ff;
const BUTTON: u32 = 0x303a50ff;
const BUTTON_HOT: u32 = 0x404f6cff;
const TEXT: u32 = 0xf0f4fcff;
const TEXT_DIM: u32 = 0xa5b2cbff;
const WARN: u32 = 0xffb454ff;
const ERROR: u32 = 0xff6b6bff;

fn scale_of(ctx: Ctx) -> f32 {
    ctx.touch();
    ctx.model_now(|model| UI_BASE_SCALE * model.config.ui_scale.clamp(0.5, 4.0))
}

fn txt<C>(ctx: Ctx, content: C, color: u32, size: f32) -> Text
where
    C: IntoReactive<SharedString> + 'static,
{
    text(content)
        .font_family("Segoe UI")
        .text_color(style_color(color))
        .text_size(move || px(size * scale_of(ctx)))
}

/// Text from the language table, following language changes live.
fn t_lang<F>(ctx: Ctx, f: F, color: u32, size: f32) -> Text
where
    F: Fn(&'static lang::Text) -> &'static str + Copy + 'static,
{
    txt(
        ctx,
        move || {
            ctx.touch();
            let language = ctx.model_now(|model| model.config.language);
            f(lang::text(language)).to_string()
        },
        color,
        size,
    )
}

/// A reactive string from the language table (for buttons and placeholders).
fn t_str<F>(ctx: Ctx, f: F) -> impl Fn() -> String + Copy + 'static
where
    F: Fn(&'static lang::Text) -> &'static str + Copy + 'static,
{
    move || {
        ctx.touch();
        let language = ctx.model_now(|model| model.config.language);
        f(lang::text(language)).to_string()
    }
}

fn button_el<L>(ctx: Ctx, label: L, width: Option<f32>, on_press: impl Fn() + 'static) -> AnyElement
where
    L: IntoReactive<SharedString> + 'static,
{
    let mut v = view()
        .flex_row()
        .items_center()
        .justify_center()
        .px(move || px(7.0 * scale_of(ctx)))
        .h(move || px(30.0 * scale_of(ctx)))
        .rounded(move || px(7.0 * scale_of(ctx)))
        .border(px(1.0))
        .border_color(style_color(CONTROL_HOT))
        .bg(style_color(BUTTON))
        .hover(|s| s.bg(style_color(BUTTON_HOT)).border_color(style_color(ACCENT)))
        .active(|s| s.bg(style_color(SELECTED)))
        .on_press(on_press)
        .child(txt(ctx, label, TEXT, 13.0));
    if let Some(width) = width {
        v = v.w(move || px(width * scale_of(ctx)));
    }
    v.into_element()
}

fn list_button_el<L>(
    ctx: Ctx,
    label: L,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> AnyElement
where
    L: IntoReactive<SharedString> + 'static,
{
    view()
        .flex_row()
        .items_center()
        .w_full()
        .h(move || px(24.0 * scale_of(ctx)))
        .px(move || px(8.0 * scale_of(ctx)))
        .rounded(move || px(2.0 * scale_of(ctx)))
        .bg(move || {
            if selected() {
                style_color(SELECTED)
            } else {
                style_color(ROW)
            }
        })
        .hover(|s| s.bg(style_color(CONTROL_HOT)))
        .on_press(on_press)
        .child(txt(ctx, label, TEXT, 12.0).truncate())
        .into_element()
}

fn hsla(hex: u32) -> Hsla {
    Hsla::from(overlay::hex_rgba(hex))
}

fn input_el(
    ctx: Ctx,
    buf: Signal<String>,
    placeholder: impl IntoReactive<String> + 'static,
) -> Input {
    input()
        .value(move || buf.get())
        .placeholder(placeholder)
        .placeholder_color(hsla(TEXT_DIM))
        .font_family("Segoe UI")
        .text_color(style_color(TEXT))
        .text_size(move || px(13.0 * scale_of(ctx)))
        .h(move || px(28.0 * scale_of(ctx)))
        .px(move || px(8.0 * scale_of(ctx)))
        .rounded(move || px(6.0 * scale_of(ctx)))
        .border(px(1.0))
        .border_color(style_color(CONTROL_HOT))
        .bg(style_color(SIDEBAR))
        .caret_color(hsla(ACCENT))
        .selection_color(hsla(0x58a6ff66))
        .on_change(move |text: &str| buf.set(text.to_string()))
}

fn snap(value: f32, min: f32, max: f32, step: f32) -> f32 {
    let snapped = if step > 0.0 {
        (value / step).round() * step
    } else {
        value
    };
    snapped.clamp(min, max)
}

/// A numeric text field with local edit buffer: commits on Enter or blur,
/// resets when the model changes elsewhere (preset reload, slider).
fn numeric_field(
    ctx: Ctx,
    pending: Option<Signal<Option<f32>>>,
    width: f32,
    get: fn(&Config) -> f32,
    set: fn(&mut Config, f32),
    format: fn(f32) -> String,
    min: f32,
    max: f32,
    step: f32,
) -> AnyElement {
    let initial = ctx.model_now(|model| format(get(&model.config)));
    let buf = signal(initial);
    effect(move || {
        ctx.touch();
        let value = pending.and_then(|p| p.get())
            .unwrap_or_else(|| ctx.model_now(|model| get(&model.config)));
        buf.set(format(value));
    });

    let commit = move |raw: &str| {
        let Ok(value) = raw.trim().parse::<f32>() else {
            ctx.bump();
            return;
        };
        let value = snap(value, min, max, step);
        let changed = ctx.edit(|model| {
            let old = get(&model.config);
            if (old - value).abs() > step.abs().max(0.0005) * 0.5 {
                set(&mut model.config, value);
                true
            } else {
                false
            }
        });
        if changed {
            ctx.config_changed();
        } else {
            ctx.bump();
        }
    };
    let commit_blur = commit;
    input_el(ctx, buf, "")
        .w(move || px(width * scale_of(ctx)))
        .on_submit(commit)
        .on_blur(move || {
            let raw = buf.get_untracked();
            commit_blur(&raw);
        })
        .into_element()
}

fn text_field<G, S>(
    ctx: Ctx,
    width: Option<f32>,
    get: G,
    set: S,
    placeholder: impl IntoReactive<String> + 'static,
) -> AnyElement
where
    G: Fn(&Model) -> String + Copy + 'static,
    S: Fn(&mut Model, String) + Copy + 'static,
{
    let initial = ctx.model_now(|model| get(model));
    let buf = signal(initial);
    effect(move || {
        ctx.touch();
        let value = ctx.model_now(|model| get(model));
        buf.set(value);
    });
    let commit = move |raw: &str| {
        let cleaned = raw.trim().to_string();
        let changed = ctx.edit(|model| {
            if get(model) != cleaned {
                set(model, cleaned);
                true
            } else {
                false
            }
        });
        if changed {
            ctx.config_changed();
        } else {
            ctx.bump();
        }
    };
    let commit_blur = commit;
    let mut field = input_el(ctx, buf, placeholder)
        .on_submit(commit)
        .on_blur(move || {
            let raw = buf.get_untracked();
            commit_blur(&raw);
        });
    if let Some(width) = width {
        field = field.w(move || px(width * scale_of(ctx)));
    } else {
        field = field.w_full();
    }
    field.into_element()
}

fn slider_row(
    ctx: Ctx,
    label: impl IntoReactive<SharedString> + 'static,
    get: fn(&Config) -> f32,
    set: fn(&mut Config, f32),
    format: fn(f32) -> String,
    min: f32,
    max: f32,
    step: f32,
) -> AnyElement {
    slider_control(ctx, label, get, set, format, min, max, step, None)
}

fn slider_control(
    ctx: Ctx,
    label: impl IntoReactive<SharedString> + 'static,
    get: fn(&Config) -> f32,
    set: fn(&mut Config, f32),
    format: fn(f32) -> String,
    min: f32,
    max: f32,
    step: f32,
    pending: Option<Signal<Option<f32>>>,
) -> AnyElement {
    let value = move || {
        ctx.touch();
        pending.and_then(|p| p.get())
            .unwrap_or_else(|| ctx.model_now(|model| get(&model.config))) as f64
    };
    let on_change = move |next: &SliderValue| {
        let value = snap(next.start() as f32, min, max, step);
        let changed = ctx.edit(|model| {
            let old = get(&model.config);
            if (old - value).abs() > step.abs().max(0.0001) * 0.25 {
                set(&mut model.config, value);
                true
            } else {
                false
            }
        });
        if changed {
            ctx.config_changed();
        }
    };
    view()
        .flex_row()
        .items_center()
        .w_full()
        .gap(move || px(8.0 * scale_of(ctx)))
        .child(
            txt(ctx, label, TEXT_DIM, 12.0)
                .w(move || px(128.0 * scale_of(ctx)))
                .flex_shrink(0.0)
                .truncate(),
        )
        .child(
            slider()
                .flex_1()
                .value(move || SliderValue::Single(value()))
                .min(min as f64)
                .max(max as f64)
                .step(step as f64)
                .track_style(move |s| s.w_full().h(px(24.0 * scale_of(ctx))).justify_center())
                .indicator_style(move |s| {
                    s.h(px(4.0 * scale_of(ctx))).rounded(px(8.0)).bg(style_color(CONTROL_HOT))
                })
                .range_style(|s| s.h_full().rounded(px(8.0)).bg(style_color(ACCENT)))
                .thumb_style(move |s| {
                    let scale = scale_of(ctx);
                    s.size(px(15.0 * scale))
                        .rounded(px(8.0 * scale))
                        .border(px(3.0 * scale))
                        .border_color(style_color(TEXT))
                        .bg(style_color(0x4386ebff))
                })
                .on_change(move |next: &SliderValue| {
                    if let Some(p) = pending {
                        p.set(Some(snap(next.start() as f32, min, max, step)));
                    } else {
                        on_change(next);
                    }
                })
                .on_change_end(move |next: &SliderValue| {
                    if let Some(p) = pending {
                        p.set(None);
                        on_change(next);
                    }
                }),
        )
        .child(numeric_field(
            ctx, pending, 62.0, get, set, format, min, max, step,
        ))
        .into_element()
}

fn toggle_row(
    ctx: Ctx,
    label: impl IntoReactive<SharedString> + 'static,
    get: fn(&Config) -> bool,
    set: fn(&mut Config),
) -> AnyElement {
    let checked = move || {
        ctx.touch();
        ctx.model_now(|model| get(&model.config))
    };
    view()
        .flex_row()
        .items_center()
        .w_full()
        .gap(move || px(8.0 * scale_of(ctx)))
        .h(move || px(32.0 * scale_of(ctx)))
        .px(move || px(4.0 * scale_of(ctx)))
        .rounded(move || px(6.0 * scale_of(ctx)))
        .hover(|s| s.bg(style_color(ROW)))
        .on_press(move || {
            ctx.edit(|model| set(&mut model.config));
            ctx.config_changed();
        })
        .child(txt(ctx, label, TEXT, 13.0).flex_1())
        .child(view()
            .w(move || px(36.0 * scale_of(ctx)))
            .h(move || px(20.0 * scale_of(ctx)))
            .rounded(move || px(10.0 * scale_of(ctx)))
            .bg(move || style_color(if checked() { ACCENT } else { CONTROL_HOT }))
            .child(view().absolute()
                .top(move || px(3.0 * scale_of(ctx)))
                .left(move || px(if checked() { 19.0 } else { 3.0 } * scale_of(ctx)))
                .size(move || px(14.0 * scale_of(ctx)))
                .rounded(move || px(7.0 * scale_of(ctx)))
                .bg(move || style_color(if checked() { BG } else { TEXT }))))
        .into_element()
}

fn section(
    ctx: Ctx,
    title: impl IntoReactive<SharedString> + 'static,
    body: impl IntoElement,
) -> AnyElement {
    view()
        .flex_row()
        .w_full()
        .bg(style_color(PANEL))
        .rounded(move || px(8.0 * scale_of(ctx)))
        .border(px(1.0))
        .border_color(style_color(ROW))
        .overflow_hidden()
        .child(
            view()
                .flex_1()
                .flex_col()
                .gap_y(move || px(10.0 * scale_of(ctx)))
                .p(move || px(14.0 * scale_of(ctx)))
                .child(txt(ctx, title, TEXT, 16.0))
                .child(view().w_full().h(px(1.0)).bg(style_color(CONTROL)))
                .child(body),
        )
        .into_element()
}

fn row(ctx: Ctx, children: impl IntoElement) -> AnyElement {
    view()
        .flex_row()
        .items_center()
        .w_full()
        .gap(move || px(8.0 * scale_of(ctx)))
        .child(children)
        .into_element()
}

fn color_of(config: &Config, tab: usize) -> ConfigColor {
    match tab {
        0 => config.background_color,
        1 => config.key_color,
        2 => config.border_color,
        3 => config.bar_color,
        4 => config.font_color,
        _ => config.press_font_color,
    }
}

fn set_color(config: &mut Config, tab: usize, color: ConfigColor) {
    match tab {
        0 => config.background_color = color,
        1 => config.key_color = color,
        2 => config.border_color = color,
        3 => config.bar_color = color,
        4 => config.font_color = color,
        _ => config.press_font_color = color,
    }
}

fn remember_recent_color(ctx: Ctx, color: ConfigColor) {
    let changed = ctx.edit(|model| {
        if model.recent_colors.first() == Some(&color) {
            return false;
        }
        model.recent_colors.retain(|existing| *existing != color);
        model.recent_colors.insert(0, color);
        model.recent_colors.truncate(12);
        model.state.recent_colors = model.recent_colors.clone();
        true
    });
    if changed {
        ctx.save_state();
        ctx.bump();
    }
}

fn remember_current_color(ctx: Ctx) {
    let color = ctx.model_now(|model| color_of(&model.config, model.color_tab));
    remember_recent_color(ctx, color);
}

fn apply_recent_color(ctx: Ctx, color: ConfigColor) {
    let changed = ctx.edit(|model| {
        let tab = model.color_tab;
        if color_of(&model.config, tab) != color {
            set_color(&mut model.config, tab, color);
            true
        } else {
            false
        }
    });
    remember_recent_color(ctx, color);
    if changed {
        ctx.config_changed();
    } else {
        ctx.bump();
    }
}

fn recent_colors_row(ctx: Ctx) -> AnyElement {
    dynamic(move || {
        ctx.touch();
        let colors = ctx.model_now(|model| model.recent_colors.clone());
        let mut row = view()
            .flex_row()
            .items_center()
            .w_full()
            .gap(move || px(6.0 * scale_of(ctx)))
            .child(
                t_lang(ctx, |t| t.recent_colors, TEXT_DIM, 12.0)
                    .w(move || px(50.0 * scale_of(ctx)))
                    .flex_shrink(0.0),
            );
        if colors.is_empty() {
            row = row.child(t_lang(ctx, |t| t.recent_colors_empty, TEXT_DIM, 12.0));
        } else {
            row = row.children(colors.into_iter().map(move |color| {
                let selected = move || {
                    ctx.touch();
                    ctx.model_now(|model| color_of(&model.config, model.color_tab) == color)
                };
                view()
                    .w(move || px(22.0 * scale_of(ctx)))
                    .h(move || px(18.0 * scale_of(ctx)))
                    .rounded(move || px(2.0 * scale_of(ctx)))
                    .border(px(1.0))
                    .border_color(move || {
                        if selected() {
                            style_color(ACCENT)
                        } else {
                            style_color(CONTROL_HOT)
                        }
                    })
                    .bg(AdaptiveColor::from(overlay::rgba_of(ConfigColor {
                        a: 255,
                        ..color
                    })))
                    .hover(|s| s.border_color(style_color(TEXT)))
                    .on_press(move || apply_recent_color(ctx, color))
                    .into_element()
            }));
        }
        row.into_element()
    })
}

// --- Configuration field accessors -----------------------------------------

fn set_key_size(c: &mut Config, value: f32) {
    c.key_size = value.round() as i32;
}
fn set_margin(c: &mut Config, value: f32) {
    c.margin = value.round() as i32;
}
fn set_outline(c: &mut Config, value: f32) {
    c.outline_thickness = value.round() as i32;
}
fn set_bar_speed(c: &mut Config, value: f32) {
    c.bar_speed = value;
}
fn set_window_width(c: &mut Config, value: f32) {
    c.window_width = value.round().max(1.0) as u32;
}
fn set_window_height(c: &mut Config, value: f32) {
    c.window_height = value.round().max(1.0) as u32;
}
fn set_max_fps(c: &mut Config, value: f32) {
    c.max_fps = value.round().max(0.0) as u32;
}
fn set_ui_scale(c: &mut Config, value: f32) {
    c.ui_scale = value;
}
fn set_color_channel(config: &mut Config, tab: usize, index: usize, value: f32) {
    let mut color = color_of(config, tab);
    let byte = value.round().clamp(0.0, 255.0) as u8;
    match index {
        0 => color.r = byte,
        1 => color.g = byte,
        2 => color.b = byte,
        _ => color.a = byte,
    }
    set_color(config, tab, color);
}

fn set_bool_key_counter(c: &mut Config) {
    c.key_counter = !c.key_counter;
}
fn set_bool_show_total(c: &mut Config) {
    c.show_total = !c.show_total;
}
fn set_bool_show_kps(c: &mut Config) {
    c.show_kps = !c.show_kps;
}
fn set_bool_counter_persistent(c: &mut Config) {
    c.counter_persistent = !c.counter_persistent;
}
fn set_press_scale(c: &mut Config, value: f32) {
    c.press_scale = value.round().clamp(0.0, 30.0) as i32;
}
fn set_press_duration(c: &mut Config, value: f32) {
    c.press_duration_ms = value.round().clamp(0.0, 500.0) as u32;
}
fn set_bool_fading(c: &mut Config) {
    c.fading = !c.fading;
}
fn set_bool_transparent(c: &mut Config) {
    c.transparent_background = !c.transparent_background;
    c.background_color.a = if c.transparent_background { 0 } else { 255 };
}
fn set_bool_click_through(c: &mut Config) {
    c.click_through = !c.click_through;
}
fn set_bool_always_on_top(c: &mut Config) {
    c.always_on_top = !c.always_on_top;
}

fn set_bool_auto_show_process(c: &mut Config) {
    c.auto_show_process = !c.auto_show_process;
}

fn set_bool_control_enabled(c: &mut Config) {
    c.control_enabled = !c.control_enabled;
}

fn set_control_port(c: &mut Config, value: f32) {
    c.control_port = value.round().clamp(1024.0, 65535.0) as u16;
}

// --- Actions ----------------------------------------------------------------

fn save_current_preset(ctx: Ctx) -> Result<(), String> {
    ctx.save_current_preset()
}

fn load_preset_action(ctx: Ctx, name: &str) -> Result<(), String> {
    ctx.load_preset_action(name)
}

fn import_preset_action(ctx: Ctx) {
    let (dir, language) = ctx.model_now(|model| (model.dir.clone(), model.config.language));
    let text = lang::text(language);
    let filters = [
        (text.filter_toml, "*.toml"),
        (text.filter_all, "*.*"),
    ];
    let Some(source) = filedialog::open_file(
        text.import_preset_title,
        &dir.join("presets"),
        &filters,
        "toml",
    ) else {
        return;
    };
    match config::import_preset(&dir, &source) {
        Ok(name) => {
            ctx.edit(|model| {
                model.refresh_presets();
                model.preset_menu_open = false;
            });
            let message = text.status_imported.replacen("{}", &name, 1);
            ctx.set_status(message);
        }
        Err(error) => ctx.set_status(error),
    }
}

fn export_current_preset(ctx: Ctx) {
    if let Err(error) = save_current_preset(ctx) {
        ctx.set_status(error);
        return;
    }
    let (dir, name, language) =
        ctx.model_now(|model| (model.dir.clone(), model.preset_name.clone(), model.config.language));
    let text = lang::text(language);
    let filters = [
        (text.filter_toml, "*.toml"),
        (text.filter_all, "*.*"),
    ];
    let Some(destination) = filedialog::save_file(
        text.export_preset_title,
        &dir.join("presets"),
        &name,
        &filters,
        "toml",
    ) else {
        return;
    };
    match config::export_preset(&dir, &name, &destination) {
        Ok(()) => ctx.set_status(format!("{}: {}", text.export_preset, destination.display())),
        Err(error) => ctx.set_status(error),
    }
}

fn import_image_action(ctx: Ctx) {
    let (dir, language) = ctx.model_now(|model| (model.dir.clone(), model.config.language));
    let text = lang::text(language);
    let filters = [
        (text.filter_images, "*.png;*.jpg;*.jpeg"),
        (text.filter_all, "*.*"),
    ];
    let Some(source) = filedialog::open_file(
        text.import_image_title,
        &dir.join("Resources"),
        &filters,
        "png",
    ) else {
        return;
    };
    match config::import_image(&dir, &source) {
        Ok(name) => {
            ctx.edit(|model| {
                model.rescan_images();
                model.config.background_image = name;
                model.background_name.clear();
            });
            ctx.config_changed();
        }
        Err(error) => ctx.set_status(error),
    }
}

fn switch_to_preset(ctx: Ctx, name: &str) {
    let current = ctx.model_now(|model| model.preset_name.clone());
    if name == current {
        ctx.edit(|model| model.preset_menu_open = false);
        ctx.bump();
        return;
    }
    let dirty = ctx.model_now(|model| model.preset_dirty);
    if dirty {
        ctx.edit(|model| {
            model.pending_action = Some(PendingAction::Switch(name.to_string()));
            model.preset_menu_open = false;
        });
        ctx.bump();
        return;
    }
    match load_preset_action(ctx, name) {
        Ok(()) => {
            let text = ctx.text();
            ctx.set_status(format!("{}: {}", text.status_loaded, name));
        }
        Err(message) => ctx.set_status(message),
    }
}

fn save_and_switch(ctx: Ctx, name: &str) {
    match save_current_preset(ctx) {
        Ok(()) => match load_preset_action(ctx, name) {
            Ok(()) => {
                let text = ctx.text();
                ctx.set_status(format!("{}: {}", text.status_loaded, name));
            }
            Err(message) => ctx.set_status(message),
        },
        Err(message) => {
            ctx.set_status(message);
        }
    }
}

fn discard_and_switch(ctx: Ctx, name: &str) {
    match load_preset_action(ctx, name) {
        Ok(()) => {
            let text = ctx.text();
            ctx.set_status(format!("{}: {}", text.status_loaded, name));
        }
        Err(message) => ctx.set_status(message),
    }
}

fn create_preset(ctx: Ctx, name: &str) {
    let (dir, mut config, template) = ctx.model_now(|model| {
        (
            model.dir.clone(),
            model.config.clone(),
            model.new_preset_template,
        )
    });
    if let Some(template) = template {
        config.apply_template(template);
    }
    match config::create(&dir, name, &config) {
        Ok(preset_name) => {
            ctx.edit(|model| {
                model.new_preset_open = false;
                model.new_preset_template = None;
                let positions = model.positions();
                model.state.positions.insert(preset_name.clone(), positions);
                model.refresh_presets();
            });
            match load_preset_action(ctx, &preset_name) {
                Ok(()) => {
                    let message = ctx
                        .text()
                        .status_created
                        .replacen("{}", &preset_name, 1);
                    ctx.set_status(message);
                }
                Err(message) => ctx.set_status(message),
            }
        }
        Err(message) => ctx.set_status(message),
    }
}

fn confirm_preset_name_action(ctx: Ctx, action: PresetNameAction, raw: &str) {
    let new_name = match config::normalize_preset_name(raw) {
        Ok(name) => name,
        Err(error) => {
            ctx.set_status(error);
            return;
        }
    };
    let (dir, current, language) = ctx.model_now(|model| {
        (
            model.dir.clone(),
            model.preset_name.clone(),
            model.config.language,
        )
    });
    if ctx.model_now(|model| model.preset_dirty)
        && let Err(error) = save_current_preset(ctx)
    {
        ctx.set_status(error);
        return;
    }
    let result = match action {
        PresetNameAction::Rename => config::rename_preset(&dir, &current, &new_name),
        PresetNameAction::Copy => config::duplicate_preset(&dir, &current, &new_name),
    };
    match result {
        Ok(new_name) => {
            ctx.edit(|model| {
                let positions = model.positions();
                model.state.positions.insert(new_name.clone(), positions);
                if action == PresetNameAction::Rename {
                    model.state.positions.remove(&current);
                }
                model.preset_name_action = None;
                model.refresh_presets();
            });
            match load_preset_action(ctx, &new_name) {
                Ok(()) => {
                    let text = lang::text(language);
                    let template = match action {
                        PresetNameAction::Rename => text.status_renamed,
                        PresetNameAction::Copy => text.status_copied,
                    };
                    ctx.set_status(template.replacen("{}", &new_name, 1));
                }
                Err(error) => ctx.set_status(error),
            }
        }
        Err(error) => ctx.set_status(error),
    }
}

fn delete_current(ctx: Ctx) {
    if ctx.model_now(|model| model.preset_dirty) {
        let message = ctx.text().status_unsaved_delete.to_string();
        ctx.set_status(message);
        return;
    }
    let (dir, name) = ctx.model_now(|model| (model.dir.clone(), model.preset_name.clone()));
    match config::delete(&dir, &name) {
        Ok(()) => {
            ctx.edit(|model| model.state.positions.remove(&name));
            match load_preset_action(ctx, config::DEFAULT_PRESET) {
                Ok(()) => {
                    let message = ctx.text().status_deleted.replacen("{}", &name, 1);
                    ctx.set_status(message);
                }
                Err(message) => {
                    ctx.save_state();
                    ctx.set_status(message);
                }
            }
        }
        Err(message) => ctx.set_status(message),
    }
}

fn save_preset(ctx: Ctx) {
    let message = match save_current_preset(ctx) {
        Ok(()) => ctx.text().status_saved.to_string(),
        Err(message) => message,
    };
    ctx.set_status(message);
}

fn reload_preset(ctx: Ctx) {
    let name = ctx.model_now(|model| model.preset_name.clone());
    match load_preset_action(ctx, &name) {
        Ok(()) => {
            let message = ctx.text().status_reloaded.to_string();
            ctx.set_status(message);
        }
        Err(message) => ctx.set_status(message),
    }
}

fn request_revert_preset(ctx: Ctx) {
    if ctx.model_now(|model| model.preset_dirty) {
        ctx.edit(|model| {
            model.pending_action = Some(PendingAction::Revert);
            model.preset_menu_open = false;
        });
        ctx.bump();
    } else {
        reload_preset(ctx);
    }
}

fn status_text(ctx: Ctx) -> String {
    ctx.touch();
    ctx.model_now(|model| match &model.status {
        Some((text, at)) if at.elapsed().as_secs() < 5 => text.clone(),
        _ => String::new(),
    })
}

// --- Dynamic pieces ---------------------------------------------------------

fn preset_modified_label(
    text: &'static lang::Text,
    modified: Option<std::time::SystemTime>,
) -> String {
    let Some(modified) = modified else {
        return String::new();
    };
    let seconds = std::time::SystemTime::now()
        .duration_since(modified)
        .unwrap_or_default()
        .as_secs();
    if seconds < 10 {
        return text.preset_just_now.to_string();
    }
    let age = if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else if seconds < 86400 {
        format!("{}h", seconds / 3600)
    } else {
        format!("{}d", seconds / 86400)
    };
    text.preset_modified.replacen("{}", &age, 1)
}

fn preset_menu(ctx: Ctx) -> AnyElement {
    dynamic(move || {
        ctx.touch();
        let (presets, current, dir, language) = ctx.model_now(|model| {
            (
                model.presets.clone(),
                model.preset_name.clone(),
                model.dir.clone(),
                model.config.language,
            )
        });
        let text = lang::text(language);
        view()
            .flex_col()
            .w_full()
            .gap(move || px(2.0 * scale_of(ctx)))
            .children(presets.into_iter().map(move |name| {
                let selected_name = name.clone();
                let selected = move || {
                    ctx.touch();
                    ctx.model_now(|model| model.preset_name == selected_name)
                };
                let action_name = name.clone();
                let active = name == current;
                let modified = preset_modified_label(text, config::preset_modified(&dir, &name));
                let mut row = view()
                    .flex_row()
                    .items_center()
                    .w_full()
                    .h(move || px(26.0 * scale_of(ctx)))
                    .px(move || px(8.0 * scale_of(ctx)))
                    .gap(move || px(6.0 * scale_of(ctx)))
                    .rounded(move || px(2.0 * scale_of(ctx)))
                    .bg(move || {
                        if selected() {
                            style_color(SELECTED)
                        } else {
                            style_color(ROW)
                        }
                    })
                    .hover(|s| s.bg(style_color(CONTROL_HOT)))
                    .on_press(move || switch_to_preset(ctx, &action_name))
                    .child(txt(ctx, name, TEXT, 12.0).flex_1().truncate());
                if active {
                    row = row.child(txt(ctx, text.preset_active, TEXT, 11.0));
                }
                if !modified.is_empty() {
                    row = row.child(txt(
                        ctx,
                        modified,
                        if active { TEXT } else { TEXT_DIM },
                        11.0,
                    ));
                }
                row.into_element()
            }))
            .into_element()
    })
}

fn modal_frame(
    ctx: Ctx,
    title: impl IntoReactive<SharedString> + 'static,
    content: impl IntoElement,
    buttons: impl IntoElement,
) -> AnyElement {
    view()
        .absolute()
        .inset(px(0.0))
        .flex_col()
        .items_center()
        .justify_center()
        .bg(style_color(0x050811b8))
        .child(
            view()
                .w(move || px(520.0 * scale_of(ctx)))
                .flex_col()
                .gap_y(move || px(16.0 * scale_of(ctx)))
                .p(move || px(20.0 * scale_of(ctx)))
                .rounded(move || px(14.0 * scale_of(ctx)))
                .bg(style_color(PANEL))
                .border(px(1.0))
                .border_color(style_color(CONTROL_HOT))
                .child(view().flex_row().items_center().gap(px(10.0))
                    .child(icon(ctx, page_icon(SettingsPage::Presets), 21.0, || ACCENT))
                    .child(txt(ctx, title, TEXT, 17.0)))
                .child(content)
                .child(view().w_full().h(px(1.0)).bg(style_color(CONTROL)))
                .child(buttons),
        )
        .into_element()
}

fn save_as_modal(ctx: Ctx) -> AnyElement {
    let name = signal(String::new());
    let template = ctx.model_now(|model| model.new_preset_template);
    let title = match template {
        Some(template) => format!("{} · {}", ctx.text().save_as_title, template.label()),
        None => ctx.text().save_as_title.to_string(),
    };
    let buttons = view()
        .flex_row()
        .w_full()
        .gap(move || px(8.0 * scale_of(ctx)))
        .child(button_el(
            ctx,
            t_str(ctx, |t| t.create_preset),
            Some(120.0),
            move || {
                let value = name.get_untracked();
                create_preset(ctx, &value);
            },
        ))
        .child(button_el(
            ctx,
            t_str(ctx, |t| t.cancel),
            Some(120.0),
            move || {
                ctx.edit(|model| {
                    model.new_preset_open = false;
                    model.new_preset_template = None;
                });
                ctx.bump();
            },
        ));
    modal_frame(
        ctx,
        title,
        input_el(ctx, name, t_str(ctx, |t| t.preset_name_hint)).w_full(),
        buttons,
    )
}

fn preset_name_modal(ctx: Ctx) -> AnyElement {
    let action = ctx
        .model_now(|model| model.preset_name_action)
        .unwrap_or(PresetNameAction::Copy);
    let initial = if action == PresetNameAction::Rename {
        ctx.model_now(|model| model.preset_name.clone())
    } else {
        String::new()
    };
    let name = signal(initial);
    let text = ctx.text();
    let title = match action {
        PresetNameAction::Rename => text.rename_preset_title,
        PresetNameAction::Copy => text.copy_preset_title,
    };
    let confirm = match action {
        PresetNameAction::Rename => button_el(
            ctx,
            t_str(ctx, |t| t.rename_preset),
            Some(120.0),
            move || {
                let value = name.get_untracked();
                confirm_preset_name_action(ctx, action, &value);
            },
        ),
        PresetNameAction::Copy => button_el(
            ctx,
            t_str(ctx, |t| t.copy_preset),
            Some(120.0),
            move || {
                let value = name.get_untracked();
                confirm_preset_name_action(ctx, action, &value);
            },
        ),
    };
    let buttons = view()
        .flex_row()
        .w_full()
        .gap(move || px(8.0 * scale_of(ctx)))
        .child(confirm)
        .child(button_el(
            ctx,
            t_str(ctx, |t| t.cancel),
            Some(120.0),
            move || {
                ctx.edit(|model| model.preset_name_action = None);
                ctx.bump();
            },
        ));
    modal_frame(
        ctx,
        title,
        input_el(ctx, name, t_str(ctx, |t| t.preset_name_hint)).w_full(),
        buttons,
    )
}

fn confirm_modal(ctx: Ctx) -> AnyElement {
    let action = ctx.model_now(|model| model.pending_action.clone());
    let language = ctx.model_now(|model| model.config.language);
    let text = lang::text(language);
    let current = ctx.model_now(|model| model.preset_name.clone());
    match action {
        Some(PendingAction::Switch(target)) => {
            let message = text.unsaved_message.replacen("{}", &target, 1);
            let buttons = view()
                .flex_row()
                .gap(move || px(8.0 * scale_of(ctx)))
                .child(button_el(
                    ctx,
                    text.save_and_switch,
                    Some(150.0),
                    move || {
                        let target = match ctx.model_now(|model| model.pending_action.clone()) {
                            Some(PendingAction::Switch(name)) => name,
                            _ => return,
                        };
                        ctx.edit(|model| model.pending_action = None);
                        save_and_switch(ctx, &target);
                    },
                ))
                .child(button_el(
                    ctx,
                    text.discard_and_switch,
                    Some(150.0),
                    move || {
                        let target = match ctx.model_now(|model| model.pending_action.clone()) {
                            Some(PendingAction::Switch(name)) => name,
                            _ => return,
                        };
                        ctx.edit(|model| model.pending_action = None);
                        discard_and_switch(ctx, &target);
                    },
                ))
                .child(button_el(
                    ctx,
                    text.cancel_switch,
                    Some(80.0),
                    move || {
                        ctx.edit(|model| model.pending_action = None);
                        ctx.bump();
                    },
                ));
            modal_frame(ctx, text.unsaved_title, txt(ctx, message, TEXT_DIM, 13.0), buttons)
        }
        Some(PendingAction::Close) => {
            let message = text.close_unsaved_message.replacen("{}", &current, 1);
            let buttons = view()
                .flex_row()
                .gap(move || px(8.0 * scale_of(ctx)))
                .child(button_el(
                    ctx,
                    text.save_and_close,
                    Some(150.0),
                    move || {
                        ctx.edit(|model| model.pending_action = None);
                        match save_current_preset(ctx) {
                            Ok(()) => ctx.close_settings_now(),
                            Err(error) => ctx.set_status(error),
                        }
                    },
                ))
                .child(button_el(
                    ctx,
                    text.discard_and_close,
                    Some(150.0),
                    move || {
                        ctx.edit(|model| model.pending_action = None);
                        ctx.close_settings_now();
                    },
                ))
                .child(button_el(
                    ctx,
                    text.cancel_switch,
                    Some(80.0),
                    move || {
                        ctx.edit(|model| model.pending_action = None);
                        ctx.bump();
                    },
                ));
            modal_frame(ctx, text.close_unsaved_title, txt(ctx, message, TEXT_DIM, 13.0), buttons)
        }
        Some(PendingAction::Revert) => {
            let message = text.revert_message.replacen("{}", &current, 1);
            let buttons = view()
                .flex_row()
                .gap(move || px(8.0 * scale_of(ctx)))
                .child(button_el(
                    ctx,
                    text.revert,
                    Some(120.0),
                    move || {
                        ctx.edit(|model| model.pending_action = None);
                        reload_preset(ctx);
                    },
                ))
                .child(button_el(
                    ctx,
                    text.cancel_switch,
                    Some(80.0),
                    move || {
                        ctx.edit(|model| model.pending_action = None);
                        ctx.bump();
                    },
                ));
            modal_frame(ctx, text.revert_title, txt(ctx, message, TEXT_DIM, 13.0), buttons)
        }
        None => view().into_element(),
    }
}

// --- Sections ---------------------------------------------------------------

fn interface_section(ctx: Ctx) -> AnyElement {
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(slider_control(
            ctx,
            t_str(ctx, |t| t.ui_scale),
            |c| c.ui_scale,
            set_ui_scale,
            |v| format!("{v:.2}"),
            0.5,
            4.0,
            0.01,
            Some(signal(None)),
        ))
        .child(row(
            ctx,
            view()
                .flex_row()
                .items_center()
                .gap(move || px(8.0 * scale_of(ctx)))
                .child(button_el(
                    ctx,
                    t_str(ctx, |t| t.reset),
                    Some(76.0),
                    move || {
                        ctx.edit(|model| model.config.ui_scale = 1.0);
                        ctx.config_changed();
                    },
                ))
                .child(t_lang(ctx, |t| t.ui_scale_hint, TEXT_DIM, 12.0).truncate()),
        ))
        .child(row(
            ctx,
            view()
                .flex_row()
                .items_center()
                .w_full()
                .gap(move || px(8.0 * scale_of(ctx)))
                .child(
                    t_lang(ctx, |t| t.language, TEXT_DIM, 12.0)
                        .w(move || px(128.0 * scale_of(ctx)))
                        .flex_shrink(0.0),
                )
                .child(button_el(
                    ctx,
                    move || {
                        ctx.touch();
                        ctx.model_now(|model| model.config.language.name().to_string())
                    },
                    Some(120.0),
                    move || {
                        ctx.edit(|model| model.config.language = model.config.language.next());
                        ctx.config_changed();
                    },
                )),
        ));
    section(ctx, t_str(ctx, |t| t.section_interface), body)
}

fn keys_section(ctx: Ctx) -> AnyElement {
    let keys = each(
        move || {
            ctx.touch();
            ctx.model_now(|model| (0..model.config.keys.len()).collect::<Vec<usize>>())
        },
        |index: &usize| *index,
        move |index: ReadSignal<usize>, _| key_row(ctx, index.get()),
    );
    let add_row = view()
        .flex_row()
        .items_center()
        .w_full()
        .gap(move || px(8.0 * scale_of(ctx)))
        .child(button_el(
            ctx,
            t_str(ctx, |t| t.add_key),
            Some(120.0),
            move || {
                ctx.edit(|model| model.config.add_key());
                ctx.config_changed();
            },
        ))
        .child(
            t_lang(ctx, |t| t.binding_hint, TEXT_DIM, 12.0).flex_1(),
        );
    section(
        ctx,
        t_str(ctx, |t| t.section_keys),
        view()
            .flex_col()
            .w_full()
            .gap_y(move || px(4.0 * scale_of(ctx)))
            .child(keys)
            .child(add_row),
    )
}

fn key_row(ctx: Ctx, index: usize) -> AnyElement {
    let caption = move || {
        ctx.touch();
        ctx.model_now(|model| {
            if model.capture == Some(index) {
                let text = lang::text(model.config.language);
                if model.capture_armed {
                    text.press_key.to_string()
                } else {
                    text.release_key.to_string()
                }
            } else {
                match model.config.keys.get(index) {
                    Some(name) => match keys::parse(name) {
                        Ok(parsed) => parsed.label,
                        Err(_) => format!("? {name}"),
                    },
                    None => String::new(),
                }
            }
        })
    };
    let capturing = {
        move || {
            ctx.touch();
            ctx.model_now(|model| model.capture == Some(index))
        }
    };
    let bind_button = view()
        .w(move || px(196.0 * scale_of(ctx)))
        .h(move || px(26.0 * scale_of(ctx)))
        .flex_row()
        .items_center()
        .justify_center()
        .flex_shrink(0.0)
        .rounded(move || px(3.0 * scale_of(ctx)))
        .bg(move || {
            if capturing() {
                style_color(SELECTED)
            } else {
                style_color(BUTTON)
            }
        })
        .hover(|s| s.bg(style_color(BUTTON_HOT)))
        .on_press(move || {
            ctx.edit(|model| {
                if model.capture == Some(index) {
                    model.capture = None;
                } else {
                    model.capture = Some(index);
                    model.capture_armed = false;
                }
            });
            ctx.bump();
        })
        .child(txt(ctx, caption, TEXT, 13.0).truncate());

    let display = text_field(
        ctx,
        None,
        move |model| {
            model
                .config
                .display_keys
                .get(index)
                .cloned()
                .unwrap_or_default()
        },
        move |model, value| {
            if model.config.display_keys.len() <= index {
                model.config.display_keys.resize(index + 1, String::new());
            }
            model.config.display_keys[index] = value;
        },
        move || {
            let language = ctx.model_now(|model| model.config.language);
            lang::text(language).key_name.to_string()
        },
    );
    let move_button = move |delta: isize, label: &'static str| {
        button_el(
            ctx,
            label,
            Some(26.0),
            move || {
                let moved = ctx.edit(|model| {
                    if model.capture == Some(index) {
                        model.capture = None;
                    }
                    let moved = model.config.move_key(index, delta);
                    if moved {
                        model.expanded_key = None;
                    }
                    moved
                });
                if moved {
                    ctx.config_changed();
                } else {
                    ctx.bump();
                }
            },
        )
    };
    let remove = button_el(
        ctx,
        "x",
        Some(28.0),
        move || {
            ctx.edit(|model| {
                model.config.remove_key(index);
                model.capture = None;
                model.expanded_key = None;
            });
            ctx.config_changed();
        },
    );
    let style_expanded = move || {
        ctx.touch();
        ctx.model_now(|model| model.expanded_key == Some(index))
    };
    let style_button = view()
        .flex_row()
        .items_center()
        .justify_center()
        .w(move || px(52.0 * scale_of(ctx)))
        .h(move || px(26.0 * scale_of(ctx)))
        .flex_shrink(0.0)
        .rounded(move || px(3.0 * scale_of(ctx)))
        .bg(move || {
            if style_expanded() {
                style_color(SELECTED)
            } else {
                style_color(BUTTON)
            }
        })
        .hover(|s| s.bg(style_color(BUTTON_HOT)))
        .on_press(move || {
            ctx.edit(|model| {
                model.expanded_key = if model.expanded_key == Some(index) {
                    None
                } else {
                    Some(index)
                };
                model.capture = None;
            });
            ctx.bump();
        })
        .child(t_lang(ctx, |t| t.key_style, TEXT, 12.0).truncate());
    let main_row = view()
        .flex_row()
        .items_center()
        .w_full()
        .gap(move || px(6.0 * scale_of(ctx)))
        .child(bind_button)
        .child(view().flex_1().child(display))
        .child(style_button)
        .child(move_button(-1, "↑"))
        .child(move_button(1, "↓"))
        .child(remove);
    view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(main_row)
        .child(when(
            move || {
                ctx.touch();
                ctx.model_now(|model| model.expanded_key == Some(index))
            },
            move || key_style_panel(ctx, index),
        ))
        .into_element()
}

fn key_style_panel(ctx: Ctx, index: usize) -> AnyElement {
    let color_fields = [
        (
            1usize,
            (|cfg: &Config, index: usize| cfg.key_styles.get(index).and_then(|s| s.key_color))
                as fn(&Config, usize) -> Option<ConfigColor>,
            (|cfg: &mut Config, index: usize, color: Option<ConfigColor>| {
                ensure_key_style(cfg, index).key_color = color;
            }) as fn(&mut Config, usize, Option<ConfigColor>),
            (|cfg: &Config| cfg.key_color) as fn(&Config) -> ConfigColor,
        ),
        (
            2usize,
            (|cfg: &Config, index: usize| cfg.key_styles.get(index).and_then(|s| s.border_color))
                as fn(&Config, usize) -> Option<ConfigColor>,
            (|cfg: &mut Config, index: usize, color: Option<ConfigColor>| {
                ensure_key_style(cfg, index).border_color = color;
            }) as fn(&mut Config, usize, Option<ConfigColor>),
            (|cfg: &Config| cfg.border_color) as fn(&Config) -> ConfigColor,
        ),
        (
            3usize,
            (|cfg: &Config, index: usize| cfg.key_styles.get(index).and_then(|s| s.bar_color))
                as fn(&Config, usize) -> Option<ConfigColor>,
            (|cfg: &mut Config, index: usize, color: Option<ConfigColor>| {
                ensure_key_style(cfg, index).bar_color = color;
            }) as fn(&mut Config, usize, Option<ConfigColor>),
            (|cfg: &Config| cfg.bar_color) as fn(&Config) -> ConfigColor,
        ),
        (
            4usize,
            (|cfg: &Config, index: usize| cfg.key_styles.get(index).and_then(|s| s.font_color))
                as fn(&Config, usize) -> Option<ConfigColor>,
            (|cfg: &mut Config, index: usize, color: Option<ConfigColor>| {
                ensure_key_style(cfg, index).font_color = color;
            }) as fn(&mut Config, usize, Option<ConfigColor>),
            (|cfg: &Config| cfg.font_color) as fn(&Config) -> ConfigColor,
        ),
    ];
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .p(move || px(8.0 * scale_of(ctx)))
        .rounded(move || px(3.0 * scale_of(ctx)))
        .bg(style_color(PANEL))
        .child(t_lang(ctx, |t| t.style_global, TEXT_DIM, 12.0))
        .children(color_fields.into_iter().map(|(color_name, get, set, fallback)| {
            key_style_color_field(ctx, index, color_name, get, set, fallback)
        }))
        .child(key_style_counter_row(ctx, index));
    body.into_element()
}

fn ensure_key_style(config: &mut Config, index: usize) -> &mut KeyStyle {
    if config.key_styles.len() <= index {
        config
            .key_styles
            .resize_with(index + 1, KeyStyle::default);
    }
    &mut config.key_styles[index]
}

fn key_style_color_field(
    ctx: Ctx,
    index: usize,
    color_name: usize,
    get: fn(&Config, usize) -> Option<ConfigColor>,
    set: fn(&mut Config, usize, Option<ConfigColor>),
    fallback: fn(&Config) -> ConfigColor,
) -> AnyElement {
    let initial = ctx.model_now(|model| {
        get(&model.config, index)
            .map(format_color_hex)
            .unwrap_or_default()
    });
    let buf = signal(initial);
    effect(move || {
        ctx.touch();
        let value = ctx.model_now(|model| {
            get(&model.config, index)
                .map(format_color_hex)
                .unwrap_or_default()
        });
        buf.set(value);
    });
    let commit = move |raw: &str| {
        let text = raw.trim();
        if text.is_empty() {
            let changed = ctx.edit(|model| {
                let old = get(&model.config, index);
                if old.is_some() {
                    set(&mut model.config, index, None);
                    true
                } else {
                    false
                }
            });
            if changed {
                ctx.config_changed();
            } else {
                ctx.bump();
            }
            return;
        }
        match parse_color_hex(text) {
            Some(color) => {
                let changed = ctx.edit(|model| {
                    if get(&model.config, index) != Some(color) {
                        set(&mut model.config, index, Some(color));
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    ctx.config_changed();
                } else {
                    ctx.bump();
                }
            }
            None => {
                let message = ctx.text().invalid_hex.to_string();
                ctx.set_status(message);
            }
        }
    };
    let commit_blur = commit;
    let clear = move || {
        let changed = ctx.edit(|model| {
            if get(&model.config, index).is_some() {
                set(&mut model.config, index, None);
                true
            } else {
                false
            }
        });
        if changed {
            ctx.config_changed();
        } else {
            ctx.bump();
        }
    };
    view()
        .flex_row()
        .items_center()
        .w_full()
        .gap(move || px(6.0 * scale_of(ctx)))
        .child(
            t_lang(
                ctx,
                move |text| text.color_names[color_name],
                TEXT_DIM,
                12.0,
            )
            .w(move || px(48.0 * scale_of(ctx)))
            .flex_shrink(0.0),
        )
        .child(
            view()
                .w(move || px(22.0 * scale_of(ctx)))
                .h(move || px(18.0 * scale_of(ctx)))
                .rounded(move || px(2.0 * scale_of(ctx)))
                .border(px(1.0))
                .border_color(style_color(CONTROL_HOT))
                .bg(move || {
                    ctx.touch();
                    let color = ctx.model_now(|model| {
                        get(&model.config, index).unwrap_or_else(|| fallback(&model.config))
                    });
                    AdaptiveColor::from(overlay::rgba_of(ConfigColor { a: 255, ..color }))
                }),
        )
        .child(
            input_el(ctx, buf, t_str(ctx, |t| t.inherit_hint))
                .w(move || px(132.0 * scale_of(ctx)))
                .on_submit(commit)
                .on_blur(move || {
                    let raw = buf.get_untracked();
                    commit_blur(&raw);
                }),
        )
        .child(button_el(ctx, "×", Some(26.0), clear))
        .into_element()
}

fn key_style_counter_row(ctx: Ctx, index: usize) -> AnyElement {
    let label = move || {
        ctx.touch();
        let language = ctx.model_now(|model| model.config.language);
        let text = lang::text(language);
        let current = ctx.model_now(|model| {
            model
                .config
                .key_styles
                .get(index)
                .and_then(|style| style.counter)
        });
        match current {
            Some(true) => text.show_option.to_string(),
            Some(false) => text.hide_option.to_string(),
            None => {
                let global = ctx.model_now(|model| model.config.key_counter);
                format!(
                    "{} ({})",
                    text.inherit,
                    if global {
                        text.show_option
                    } else {
                        text.hide_option
                    }
                )
            }
        }
    };
    view()
        .flex_row()
        .items_center()
        .w_full()
        .gap(move || px(6.0 * scale_of(ctx)))
        .child(
            t_lang(ctx, |t| t.key_counter, TEXT_DIM, 12.0)
                .w(move || px(160.0 * scale_of(ctx)))
                .flex_shrink(0.0),
        )
        .child(button_el(
            ctx,
            label,
            Some(130.0),
            move || {
                let changed = ctx.edit(|model| {
                    let current = model
                        .config
                        .key_styles
                        .get(index)
                        .and_then(|style| style.counter);
                    let next = match current {
                        None => Some(true),
                        Some(true) => Some(false),
                        Some(false) => None,
                    };
                    ensure_key_style(&mut model.config, index).counter = next;
                    true
                });
                if changed {
                    ctx.config_changed();
                }
            },
        ))
        .into_element()
}

fn layout_section(ctx: Ctx) -> AnyElement {
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(slider_row(
            ctx,
            t_str(ctx, |t| t.key_size),
            |c| c.key_size as f32,
            set_key_size,
            |v| format!("{}", v.round() as i32),
            20.0,
            200.0,
            1.0,
        ))
        .child(slider_row(
            ctx,
            t_str(ctx, |t| t.margin),
            |c| c.margin as f32,
            set_margin,
            |v| format!("{}", v.round() as i32),
            0.0,
            200.0,
            1.0,
        ))
        .child(slider_row(
            ctx,
            t_str(ctx, |t| t.outline),
            |c| c.outline_thickness as f32,
            set_outline,
            |v| format!("{}", v.round() as i32),
            0.0,
            20.0,
            1.0,
        ));
    let body = body
        .child(t_lang(ctx, |t| t.drag_hint, TEXT_DIM, 12.0))
        .child(slider_row(
            ctx, t_str(ctx, |t| t.grid_step), |c| c.grid_step as f32,
            |c, v| c.grid_step = v as u32, |v| format!("{v:.0}"), 1.0, 50.0, 1.0,
        ))
        .child(button_el(ctx, t_str(ctx, |t| t.reset_layout), None, move || {
            if ctx.model_now(|m| m.config.key_positions.iter().any(Option::is_some)) {
                ctx.edit(|m| m.config.key_positions.fill(None));
                ctx.config_changed();
            }
        }));
    section(ctx, t_str(ctx, |t| t.section_layout), body)
}

fn animation_section(ctx: Ctx) -> AnyElement {
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(toggle_row(
            ctx,
            t_str(ctx, |t| t.fading),
            |c| c.fading,
            set_bool_fading,
        ))
        .child(slider_row(
            ctx,
            t_str(ctx, |t| t.bar_speed),
            |c| c.bar_speed,
            set_bar_speed,
            |v| format!("{v:.0}"),
            50.0,
            2000.0,
            10.0,
        ))
        .child(slider_row(
            ctx,
            t_str(ctx, |t| t.press_scale),
            |c| c.press_scale as f32,
            set_press_scale,
            |v| format!("{}%", v.round() as i32),
            0.0,
            30.0,
            1.0,
        ))
        .child(slider_row(
            ctx,
            t_str(ctx, |t| t.press_duration),
            |c| c.press_duration_ms as f32,
            set_press_duration,
            |v| format!("{} ms", v.round() as i32),
            0.0,
            300.0,
            10.0,
        ))
        .child(row(
            ctx,
            view()
                .flex_row()
                .items_center()
                .gap(move || px(6.0 * scale_of(ctx)))
                .child(animation_preset_button(
                    ctx,
                    t_str(ctx, |t| t.animation_off),
                    0,
                    0,
                ))
                .child(animation_preset_button(
                    ctx,
                    t_str(ctx, |t| t.animation_subtle),
                    8,
                    120,
                ))
                .child(animation_preset_button(
                    ctx,
                    t_str(ctx, |t| t.animation_strong),
                    16,
                    220,
                )),
        ));
    section(ctx, t_str(ctx, |t| t.section_animation), body)
}

fn toggle_preview_test(ctx: Ctx) {
    ctx.edit(|model| {
        if model.preview_test.active {
            model.preview_test.stop();
        } else {
            model.preview_test.start(model.config.keys.len());
        }
    });
    ctx.bump();
}

fn animation_preset_button(
    ctx: Ctx,
    label: impl IntoReactive<SharedString> + 'static,
    scale: i32,
    duration: u32,
) -> AnyElement {
    button_el(
        ctx,
        label,
        Some(96.0),
        move || {
            ctx.edit(|model| {
                model.config.press_scale = scale;
                model.config.press_duration_ms = duration;
            });
            ctx.config_changed();
        },
    )
}

fn stats_positions(ctx: Ctx) -> AnyElement {
    let positions = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .children(StatPosition::ALL.chunks(3).map(|chunk| {
            view()
                .flex_row()
                .w_full()
                .gap(move || px(4.0 * scale_of(ctx)))
                .children(chunk.iter().map(|&position| {
                    let selected = move || {
                        ctx.touch();
                        ctx.model_now(|model| model.config.stats_position == position)
                    };
                    view()
                        .flex_1()
                        .h(move || px(24.0 * scale_of(ctx)))
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .rounded(move || px(2.0 * scale_of(ctx)))
                        .bg(move || {
                            if selected() {
                                style_color(SELECTED)
                            } else {
                                style_color(CONTROL)
                            }
                        })
                        .hover(|s| s.bg(style_color(CONTROL_HOT)))
                        .on_press(move || {
                            ctx.edit(|model| model.config.stats_position = position);
                            ctx.config_changed();
                        })
                        .child(txt(
                            ctx,
                            move || {
                                ctx.touch();
                                let language = ctx.model_now(|model| model.config.language);
                                lang::text(language).stats_positions[position.index()].to_string()
                            },
                            TEXT,
                            12.0,
                        ))
                        .into_element()
                }))
                .into_element()
        }));
    view()
        .flex_col()
        .gap_y(move || px(6.0 * scale_of(ctx)))
        .child(t_lang(ctx, |t| t.stats_inline, TEXT_DIM, 13.0))
        .child(positions)
        .into_element()
}

fn stats_section(ctx: Ctx) -> AnyElement {
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(toggle_row(
            ctx,
            t_str(ctx, |t| t.key_counter),
            |c| c.key_counter,
            set_bool_key_counter,
        ))
        .child(toggle_row(
            ctx,
            t_str(ctx, |t| t.show_total),
            |c| c.show_total,
            set_bool_show_total,
        ))
        .child(toggle_row(
            ctx,
            t_str(ctx, |t| t.show_kps),
            |c| c.show_kps,
            set_bool_show_kps,
        ))
        .child(toggle_row(
            ctx,
            t_str(ctx, |t| t.counter_persistent),
            |c| c.counter_persistent,
            set_bool_counter_persistent,
        ))
        .child(when(
            move || ctx.model(|m| !m.config.stats_layer.enabled && (m.config.show_kps || m.config.show_total)),
            move || stats_positions(ctx),
        ))
        .child(button_el(ctx, t_str(ctx, |t| t.reset_counters), None, move || ctx.reset_counters()));
    section(ctx, t_str(ctx, |t| t.section_stats), body)
}

fn apply_theme_colors(ctx: Ctx, colors: ThemeColors, name: &str) {
    ctx.edit(|model| colors.apply_to(&mut model.config));
    ctx.config_changed();
    let message = ctx.text().theme_applied.replacen("{}", name, 1);
    ctx.set_status(message);
}

fn apply_builtin_theme(ctx: Ctx, theme: BuiltinTheme) {
    let name = {
        let language = ctx.model_now(|model| model.config.language);
        lang::text(language).theme_names[theme.index()].to_string()
    };
    apply_theme_colors(ctx, theme.colors(), &name);
}

fn apply_custom_theme(ctx: Ctx, name: &str, colors: ThemeColors) {
    apply_theme_colors(ctx, colors, name);
}

fn delete_custom_theme(ctx: Ctx, name: &str) {
    let result = ctx.edit(|model| {
        let dir = model.dir.clone();
        themes::remove_custom(&dir, &mut model.custom_themes, name)
    });
    match result {
        Ok(()) => {
            let message = ctx.text().theme_deleted.replacen("{}", name, 1);
            ctx.set_status(message);
        }
        Err(error) => ctx.set_status(error),
    }
}

fn custom_theme_list(ctx: Ctx) -> AnyElement {
    dynamic(move || {
        ctx.touch();
        let custom = ctx.model_now(|model| model.custom_themes.clone());
        if custom.is_empty() {
            return view()
                .child(t_lang(ctx, |t| t.custom_themes_empty, TEXT_DIM, 12.0))
                .into_element();
        }
        view()
            .flex_col()
            .w_full()
            .gap_y(move || px(2.0 * scale_of(ctx)))
            .children(custom.into_iter().map(|theme| {
                let colors = theme.colors;
                let apply_name = theme.name.clone();
                let delete_name = theme.name.clone();
                let selected = move || {
                    ctx.touch();
                    ctx.model_now(|model| ThemeColors::from_config(&model.config) == colors)
                };
                view()
                    .flex_row()
                    .items_center()
                    .w_full()
                    .gap(move || px(4.0 * scale_of(ctx)))
                    .child(view().flex_1().child(list_button_el(
                        ctx,
                        theme.name.clone(),
                        selected,
                        move || apply_custom_theme(ctx, &apply_name, colors),
                    )))
                    .child(button_el(
                        ctx,
                        t_str(ctx, |t| t.delete_preset),
                        Some(76.0),
                        move || delete_custom_theme(ctx, &delete_name),
                    ))
                    .into_element()
            }))
            .into_element()
    })
}

fn save_theme_row(ctx: Ctx) -> AnyElement {
    let name = signal(String::new());
    let commit = move || {
        let trimmed = name.get_untracked().trim().to_string();
        let language = ctx.model_now(|model| model.config.language);
        let text = lang::text(language);
        if trimmed.is_empty() {
            ctx.set_status(text.theme_name_required);
            return;
        }
        if themes::is_reserved_name(&trimmed) {
            ctx.set_status(text.theme_reserved);
            return;
        }
        let result = ctx.edit(|model| {
            let dir = model.dir.clone();
            let colors = ThemeColors::from_config(&model.config);
            themes::upsert_custom(&dir, &mut model.custom_themes, &trimmed, colors)
        });
        match result {
            Ok(()) => {
                name.set(String::new());
                ctx.set_status(text.theme_saved.replacen("{}", &trimmed, 1));
            }
            Err(error) => ctx.set_status(error),
        }
    };
    view()
        .flex_row()
        .items_center()
        .w_full()
        .gap(move || px(8.0 * scale_of(ctx)))
        .child(
            view()
                .flex_1()
                .child(input_el(ctx, name, t_str(ctx, |t| t.theme_name_hint)).w_full()),
        )
        .child(button_el(
            ctx,
            t_str(ctx, |t| t.save_theme),
            Some(170.0),
            commit,
        ))
        .into_element()
}

fn theme_section(ctx: Ctx) -> AnyElement {
    let builtin_rows = BuiltinTheme::ALL
        .chunks(2)
        .map(|chunk| {
            view()
                .flex_row()
                .w_full()
                .gap(move || px(4.0 * scale_of(ctx)))
                .children(chunk.iter().map(|&theme| {
                    let label = move || {
                        ctx.touch();
                        let language = ctx.model_now(|model| model.config.language);
                        lang::text(language).theme_names[theme.index()].to_string()
                    };
                    let selected = move || {
                        ctx.touch();
                        ctx.model_now(|model| {
                            ThemeColors::from_config(&model.config) == theme.colors()
                        })
                    };
                    view()
                        .flex_1()
                        .child(list_button_el(ctx, label, selected, move || {
                            apply_builtin_theme(ctx, theme)
                        }))
                        .into_element()
                }))
                .into_element()
        })
        .collect::<Vec<_>>();
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(t_lang(ctx, |t| t.builtin_themes, TEXT_DIM, 12.0))
        .child(
            view()
                .flex_col()
                .w_full()
                .gap_y(move || px(2.0 * scale_of(ctx)))
                .children(builtin_rows),
        )
        .child(t_lang(ctx, |t| t.custom_themes, TEXT_DIM, 12.0))
        .child(custom_theme_list(ctx))
        .child(save_theme_row(ctx));
    section(ctx, t_str(ctx, |t| t.section_themes), body)
}

fn appearance_section(ctx: Ctx) -> AnyElement {
    let tab_row = view()
        .flex_row()
        .w_full()
        .gap(move || px(4.0 * scale_of(ctx)))
        .children((0..6usize).map(move |index| {
            let selected = move || {
                ctx.touch();
                ctx.model_now(|model| model.color_tab == index)
            };
            view()
                .flex_1()
                .h(move || px(24.0 * scale_of(ctx)))
                .flex_row()
                .items_center()
                .justify_center()
                .rounded(move || px(2.0 * scale_of(ctx)))
                .bg(move || {
                    if selected() {
                        style_color(SELECTED)
                    } else {
                        style_color(CONTROL)
                    }
                })
                .on_press(move || {
                    ctx.edit(|model| model.color_tab = index);
                    ctx.bump();
                })
                .child(txt(
                    ctx,
                    move || {
                        ctx.touch();
                        let language = ctx.model_now(|model| model.config.language);
                        lang::text(language).color_names[index].to_string()
                    },
                    TEXT,
                    12.0,
                ).truncate())
                .into_element()
        }));

    let info_row = view()
        .flex_row()
        .items_center()
        .w_full()
        .gap(move || px(8.0 * scale_of(ctx)))
        .child(
            txt(
                ctx,
                move || {
                    ctx.touch();
                    let color = ctx.model_now(|model| color_of(&model.config, model.color_tab));
                    format!(
                        "r,g,b,a = {}, {}, {}, {}",
                        color.r, color.g, color.b, color.a
                    )
                },
                TEXT_DIM,
                12.0,
            )
            .flex_1(),
        )
        .child(
            view()
                .w(move || px(84.0 * scale_of(ctx)))
                .h(move || px(18.0 * scale_of(ctx)))
                .rounded(move || px(2.0 * scale_of(ctx)))
                .border(px(1.0))
                .border_color(style_color(CONTROL_HOT))
                .bg(move || {
                    ctx.touch();
                    let color = ctx
                        .model_now(|model| color_of(&model.config, model.color_tab));
                    AdaptiveColor::from(overlay::rgba_of(ConfigColor { a: 255, ..color }))
                }),
        );

    let channels: Vec<AnyElement> = (0..4usize).map(|index| channel_row(ctx, index)).collect();
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(tab_row)
        .child(info_row)
        .child(picker_panel(ctx))
        .child(color_hex_row(ctx))
        .children(channels)
        .child(recent_colors_row(ctx));
    section(ctx, t_str(ctx, |t| t.section_appearance), body)
}

fn picker_panel(ctx: Ctx) -> AnyElement {
    let edited = signal(false);
    color_picker()
        .flex_col().w_full().gap_y(move || px(12.0 * scale_of(ctx)))
        .py(move || px(10.0 * scale_of(ctx)))
        .value(move || {
            let color = ctx.model(|m| color_of(&m.config, m.color_tab));
            Some(Hsla::from(overlay::rgba_of(ConfigColor { a: 255, ..color })))
        })
        .on_change(move |event: &ColorPickerEvent| {
            let ColorPickerEvent::Change(value, _) = event else { return };
            let rgb = Rgba::from(*value);
            let byte = |v: f32| (v * 255.0).round() as u8;
            // Hue changes on black or gray belong to the picker until RGB changes.
            let changed = ctx.edit(|m| {
                let old = color_of(&m.config, m.color_tab);
                let next = ConfigColor {
                    r: byte(rgb.r), g: byte(rgb.g), b: byte(rgb.b), a: old.a,
                };
                if next == old { return false; }
                set_color(&mut m.config, m.color_tab, next);
                true
            });
            if changed {
                edited.set(true);
                ctx.config_changed();
            }
        })
        .on_change_end(move |_: &ColorPickerEvent| {
            if edited.get_untracked() {
                edited.set(false);
                remember_current_color(ctx);
            }
        })
        .child(color_area().w_full().h(move || px(126.0 * scale_of(ctx)))
            .panel_style(|s| s.rounded(px(7.0)))
            .thumb_style(|s| s.size(px(16.0)).rounded(px(8.0)).border(px(2.0)).border_color(style_color(TEXT)))
            .fill_thumb(true))
        .child(color_slider().w_full()
            .track_style(|s| s.w_full().h(px(14.0)).rounded(px(7.0)))
            .thumb_style(|s| s.size(px(18.0)).rounded(px(9.0)).border(px(2.0)).border_color(style_color(TEXT)))
            .fill_thumb(true))
        .into_element()
}

fn format_color_hex(color: ConfigColor) -> String {
    format!("#{:02X}{:02X}{:02X}{:02X}", color.r, color.g, color.b, color.a)
}

fn parse_color_hex(raw: &str) -> Option<ConfigColor> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() != 6 && hex.len() != 8 {
        return None;
    }
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |range: std::ops::Range<usize>| u8::from_str_radix(&hex[range], 16).ok();
    Some(ConfigColor {
        r: byte(0..2)?,
        g: byte(2..4)?,
        b: byte(4..6)?,
        a: if hex.len() == 8 { byte(6..8)? } else { 255 },
    })
}

fn color_hex_row(ctx: Ctx) -> AnyElement {
    let initial = ctx.model_now(|model| format_color_hex(color_of(&model.config, model.color_tab)));
    let buf = signal(initial);
    let error = signal(String::new());
    effect(move || {
        ctx.touch();
        let hex = ctx.model_now(|model| format_color_hex(color_of(&model.config, model.color_tab)));
        buf.set(hex);
        error.set(String::new());
    });
    let commit = move |raw: &str| match parse_color_hex(raw) {
        Some(color) => {
            error.set(String::new());
            let changed = ctx.edit(|model| {
                let tab = model.color_tab;
                let old = color_of(&model.config, tab);
                if old != color {
                    set_color(&mut model.config, tab, color);
                    true
                } else {
                    false
                }
            });
            if changed {
                ctx.config_changed();
            } else {
                ctx.bump();
            }
            remember_recent_color(ctx, color);
        }
        None => {
            let message = ctx.text().invalid_hex.to_string();
            error.set(message);
        }
    };
    let commit_blur = commit;
    view()
        .flex_row()
        .items_center()
        .w_full()
        .gap(move || px(8.0 * scale_of(ctx)))
        .child(
            t_lang(ctx, |t| t.hex_color, TEXT_DIM, 12.0)
                .w(move || px(50.0 * scale_of(ctx)))
                .flex_shrink(0.0),
        )
        .child(
            input_el(ctx, buf, "#RRGGBBAA")
                .w(move || px(118.0 * scale_of(ctx)))
                .on_submit(commit)
                .on_blur(move || {
                    let raw = buf.get_untracked();
                    commit_blur(&raw);
                }),
        )
        .child(
            txt(ctx, move || error.get(), ERROR, 12.0)
                .flex_1()
                .truncate(),
        )
        .into_element()
}

fn channel_row(ctx: Ctx, index: usize) -> AnyElement {
    let label = move || {
        ctx.touch();
        let language = ctx.model_now(|model| model.config.language);
        lang::text(language).channels[index].to_string()
    };
    let value = move || {
        ctx.touch();
        let color = ctx.model_now(|model| color_of(&model.config, model.color_tab));
        match index {
            0 => color.r as f64,
            1 => color.g as f64,
            2 => color.b as f64,
            _ => color.a as f64,
        }
    };
    let on_change = move |next: &SliderValue| {
        let value = next.start() as f32;
        let changed = ctx.edit(|model| {
            let tab = model.color_tab;
            let color = color_of(&model.config, tab);
            let old = match index {
                0 => color.r,
                1 => color.g,
                2 => color.b,
                _ => color.a,
            } as f32;
            let new = snap(value, 0.0, 255.0, 1.0).round();
            if (old - new).abs() > 0.5 {
                set_color_channel(&mut model.config, tab, index, new);
                true
            } else {
                false
            }
        });
        if changed {
            ctx.config_changed();
        }
    };
    let number_apply = move |raw: &str| {
        let Ok(parsed) = raw.trim().parse::<f32>() else {
            ctx.bump();
            return;
        };
        let value = snap(parsed, 0.0, 255.0, 1.0).round();
        let changed = ctx.edit(|model| {
            let tab = model.color_tab;
            let color = color_of(&model.config, tab);
            let old = match index {
                0 => color.r,
                1 => color.g,
                2 => color.b,
                _ => color.a,
            } as f32;
            if (old - value).abs() > 0.5 {
                set_color_channel(&mut model.config, tab, index, value);
                true
            } else {
                false
            }
        });
        if changed {
            ctx.config_changed();
        } else {
            ctx.bump();
        }
    };
    let initial = ctx.model_now(|model| {
        let color = color_of(&model.config, model.color_tab);
        let v = match index {
            0 => color.r,
            1 => color.g,
            2 => color.b,
            _ => color.a,
        };
        v.to_string()
    });
    let buf = signal(initial);
    effect(move || {
        ctx.touch();
        let text = ctx.model_now(|model| {
            let color = color_of(&model.config, model.color_tab);
            let v = match index {
                0 => color.r,
                1 => color.g,
                2 => color.b,
                _ => color.a,
            };
            v.to_string()
        });
        buf.set(text);
    });
    let on_number_submit = move |raw: &str| number_apply(raw);
    let on_number_blur = move || {
        let raw = buf.get_untracked();
        number_apply(&raw);
    };
    view()
        .flex_row()
        .items_center()
        .w_full()
        .gap(move || px(8.0 * scale_of(ctx)))
        .child(
            txt(ctx, label, TEXT_DIM, 12.0)
                .w(move || px(50.0 * scale_of(ctx)))
                .flex_shrink(0.0),
        )
        .child(
            slider()
                .w(move || px(270.0 * scale_of(ctx)))
                .value(move || SliderValue::Single(value()))
                .min(0.0)
                .max(255.0)
                .step(1.0)
                .track_style(move |s| s.w_full().h(px(24.0 * scale_of(ctx))).justify_center())
                .indicator_style(move |s| {
                    s.h(px(4.0 * scale_of(ctx))).rounded(px(8.0)).bg(style_color(CONTROL_HOT))
                })
                .range_style(|s| s.h_full().rounded(px(8.0)).bg(style_color(ACCENT)))
                .thumb_style(move |s| {
                    let scale = scale_of(ctx);
                    s.size(px(15.0 * scale))
                        .rounded(px(8.0 * scale))
                        .border(px(3.0 * scale))
                        .border_color(style_color(TEXT))
                        .bg(style_color(0x4386ebff))
                })
                .on_change(on_change)
                .on_change_end(move |_next: &SliderValue| remember_current_color(ctx)),
        )
        .child(
            input_el(ctx, buf, "")
                .w(move || px(62.0 * scale_of(ctx)))
                .on_submit(on_number_submit)
                .on_blur(on_number_blur),
        )
        .into_element()
}

fn hotkey_row(ctx: Ctx, action: HotkeyAction) -> AnyElement {
    let label = move |text: &'static lang::Text| hotkey_action_label(text, action);
    let shortcut_label = move || {
        ctx.touch();
        if ctx.model_now(|model| model.hotkey_capture == Some(action)) {
            ctx.text().hotkey_press.to_string()
        } else {
            let shortcut = ctx.model_now(|model| model.hotkeys.get(action).to_string());
            hotkeys::label(&shortcut)
        }
    };
    view()
        .flex_row()
        .items_center()
        .w_full()
        .gap(move || px(8.0 * scale_of(ctx)))
        .child(
            t_lang(ctx, label, TEXT_DIM, 13.0)
                .w(move || px(168.0 * scale_of(ctx)))
                .flex_shrink(0.0)
                .truncate(),
        )
        .child(button_el(
            ctx,
            shortcut_label,
            Some(220.0),
            move || {
                ctx.suspend_hotkeys();
                ctx.edit(|model| {
                    model.hotkey_capture = Some(action);
                    model.hotkey_capture_armed = false;
                    model.capture = None;
                });
                ctx.bump();
            },
        ))
        .into_element()
}

fn hotkeys_section(ctx: Ctx) -> AnyElement {
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .children(HotkeyAction::ALL.into_iter().map(|action| hotkey_row(ctx, action)))
        .child(button_el(
            ctx,
            t_str(ctx, |t| t.reset_hotkeys),
            Some(150.0),
            move || ctx.reset_hotkeys(),
        ));
    section(ctx, t_str(ctx, |t| t.section_hotkeys), body)
}

fn canvas_section(ctx: Ctx) -> AnyElement {
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(slider_row(
            ctx,
            t_str(ctx, |t| t.window_width),
            |c| c.window_width as f32,
            set_window_width,
            |v| format!("{}", v.round() as i32),
            120.0,
            1920.0,
            1.0,
        ))
        .child(slider_row(
            ctx,
            t_str(ctx, |t| t.window_height),
            |c| c.window_height as f32,
            set_window_height,
            |v| format!("{}", v.round() as i32),
            120.0,
            1080.0,
            1.0,
        ));
    section(ctx, t_str(ctx, |t| t.canvas_size), body)
}

fn window_section(ctx: Ctx) -> AnyElement {
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(slider_row(
            ctx,
            t_str(ctx, |t| t.max_fps),
            |c| c.max_fps as f32,
            set_max_fps,
            |v| format!("{}", v.round() as i32),
            0.0,
            240.0,
            1.0,
        ))
        .child(toggle_row(
            ctx,
            t_str(ctx, |t| t.click_through),
            |c| c.click_through,
            set_bool_click_through,
        ))
        .child(toggle_row(
            ctx,
            t_str(ctx, |t| t.always_on_top),
            |c| c.always_on_top,
            set_bool_always_on_top,
        ));
    section(ctx, t_str(ctx, |t| t.section_window), body)
}

fn layers_section(ctx: Ctx) -> AnyElement {
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(toggle_row(
            ctx, t_str(ctx, |t| t.stats_layer), |c| c.stats_layer.enabled,
            |c| {
                c.stats_layer.enabled = !c.stats_layer.enabled;
                if c.stats_layer.enabled && !c.show_total && !c.show_kps {
                    c.show_kps = true;
                }
            },
        ))
        .child(slider_row(
            ctx,
            t_str(ctx, |t| t.window_width),
            |c| c.stats_layer.width as f32,
            |c, v| c.stats_layer.width = v.round() as u32,
            |v| format!("{v:.0}"),
            80.0, 1920.0, 1.0,
        ))
        .child(slider_row(
            ctx,
            t_str(ctx, |t| t.window_height),
            |c| c.stats_layer.height as f32,
            |c, v| c.stats_layer.height = v.round() as u32,
            |v| format!("{v:.0}"),
            32.0, 540.0, 1.0,
        ))
        .child(when(
            move || ctx.model(|m| m.config.stats_layer.enabled && !m.config.show_total && !m.config.show_kps),
            move || t_lang(ctx, |t| t.layer_hint, WARN, 12.0).into_element(),
        ));
    section(ctx, t_str(ctx, |t| t.section_layers), body)
}

fn caption_section(ctx: Ctx) -> AnyElement {
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(toggle_row(
            ctx, t_str(ctx, |t| t.text_layer), |c| c.text_layer.enabled,
            |c| c.text_layer.enabled = !c.text_layer.enabled,
        ))
        .child(text_field(
            ctx, None,
            |m| m.config.layer_text.clone(),
            |m, value| m.config.layer_text = value,
            t_str(ctx, |t| t.layer_text),
        ))
        .child(slider_row(
            ctx,
            t_str(ctx, |t| t.window_width),
            |c| c.text_layer.width as f32,
            |c, v| c.text_layer.width = v.round() as u32,
            |v| format!("{v:.0}"),
            80.0, 1920.0, 1.0,
        ))
        .child(slider_row(
            ctx,
            t_str(ctx, |t| t.window_height),
            |c| c.text_layer.height as f32,
            |c, v| c.text_layer.height = v.round() as u32,
            |v| format!("{v:.0}"),
            32.0, 540.0, 1.0,
        ));
    section(ctx, t_str(ctx, |t| t.caption_window), body)
}

fn process_section(ctx: Ctx) -> AnyElement {
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(toggle_row(
            ctx,
            t_str(ctx, |t| t.auto_show_process),
            |c| c.auto_show_process,
            set_bool_auto_show_process,
        ))
        .child(row(
            ctx,
            view()
                .flex_row()
                .items_center()
                .w_full()
                .gap(move || px(8.0 * scale_of(ctx)))
                .child(
                    t_lang(ctx, |t| t.target_process, TEXT_DIM, 13.0)
                        .w(move || px(168.0 * scale_of(ctx)))
                        .flex_shrink(0.0)
                        .truncate(),
                )
                .child(text_field(
                    ctx,
                    Some(260.0),
                    |model| model.config.target_process.clone(),
                    |model, value| model.config.target_process = value,
                    t_str(ctx, |t| t.target_process_hint),
                )),
        ))
        .child(t_lang(ctx, |t| t.target_process_hint, TEXT_DIM, 12.0));
    section(ctx, t_str(ctx, |t| t.section_process), body)
}

fn control_section(ctx: Ctx) -> AnyElement {
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(toggle_row(
            ctx,
            t_str(ctx, |t| t.control_enabled),
            |c| c.control_enabled,
            set_bool_control_enabled,
        ))
        .child(slider_row(
            ctx,
            t_str(ctx, |t| t.control_port),
            |c| c.control_port as f32,
            set_control_port,
            |v| format!("{}", v.round() as i32),
            1024.0,
            65535.0,
            1.0,
        ))
        .child(t_lang(ctx, |t| t.control_hint, TEXT_DIM, 12.0));
    section(ctx, t_str(ctx, |t| t.section_control), body)
}

fn presets_section(ctx: Ctx) -> AnyElement {
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(t_lang(ctx, |t| t.presets_hint, TEXT_DIM, 12.0))
        .child(
            view()
                .flex_col()
                .w_full()
                .gap(move || px(2.0 * scale_of(ctx)))
                .p(move || px(6.0 * scale_of(ctx)))
                .rounded(move || px(3.0 * scale_of(ctx)))
                .bg(style_color(ROW))
                .child(preset_menu(ctx)),
        )
        .child(row(
            ctx,
            view()
                .flex_row()
                .gap(move || px(8.0 * scale_of(ctx)))
                .child(button_el(
                    ctx,
                    t_str(ctx, |t| t.new_preset),
                    Some(120.0),
                    move || {
                        ctx.edit(|model| {
                            model.new_preset_open = true;
                            model.new_preset_template = None;
                            model.preset_menu_open = false;
                        });
                        ctx.bump();
                    },
                ))
                .child(button_el(
                    ctx,
                    t_str(ctx, |t| t.delete_preset),
                    Some(120.0),
                    move || delete_current(ctx),
                )),
        ))
        .child(row(
            ctx,
            view()
                .flex_row()
                .gap(move || px(8.0 * scale_of(ctx)))
                .child(button_el(
                    ctx,
                    t_str(ctx, |t| t.rename_preset),
                    Some(120.0),
                    move || {
                        ctx.edit(|model| {
                            model.preset_name_action = Some(PresetNameAction::Rename);
                            model.preset_menu_open = false;
                            model.new_preset_open = false;
                            model.pending_action = None;
                        });
                        ctx.bump();
                    },
                ))
                .child(button_el(
                    ctx,
                    t_str(ctx, |t| t.copy_preset),
                    Some(120.0),
                    move || {
                        ctx.edit(|model| {
                            model.preset_name_action = Some(PresetNameAction::Copy);
                            model.preset_menu_open = false;
                            model.new_preset_open = false;
                            model.pending_action = None;
                        });
                        ctx.bump();
                    },
                )),
        ))
        .child(row(
            ctx,
            view()
                .flex_row()
                .gap(move || px(8.0 * scale_of(ctx)))
                .child(button_el(
                    ctx,
                    t_str(ctx, |t| t.import_preset),
                    Some(120.0),
                    move || import_preset_action(ctx),
                ))
                .child(button_el(
                    ctx,
                    t_str(ctx, |t| t.export_preset),
                    Some(120.0),
                    move || export_current_preset(ctx),
                )),
        ));
    let templates = view().flex_col().w_full()
        .child(
            view()
                .flex_col()
                .w_full()
                .gap_y(move || px(4.0 * scale_of(ctx)))
                .children(PresetTemplate::ALL.chunks(2).map(|chunk| {
                    view()
                        .flex_row()
                        .w_full()
                        .gap(move || px(8.0 * scale_of(ctx)))
                        .children(chunk.iter().map(|&template| {
                            button_el(
                                ctx,
                                template.label(),
                                Some(238.0),
                                move || {
                                    ctx.edit(|model| {
                                        model.new_preset_template = Some(template);
                                        model.new_preset_open = true;
                                        model.preset_menu_open = false;
                                    });
                                    ctx.bump();
                                },
                            )
                        }))
                        .into_element()
                })),
        );
    view().flex_col().w_full().gap_y(move || px(8.0 * scale_of(ctx)))
        .child(section(ctx, t_str(ctx, |t| t.section_presets), body))
        .child(section(ctx, t_str(ctx, |t| t.layout_templates), templates))
        .into_element()
}

fn about_section(ctx: Ctx) -> AnyElement {
    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(txt(ctx, concat!("KeyOverlay ", env!("CARGO_PKG_VERSION")), TEXT, 13.0))
        .child(txt(ctx, "GPL-3.0-or-later", TEXT_DIM, 12.0))
        .child(t_lang(ctx, |t| t.about_original, TEXT_DIM, 12.0))
        .child(button_el(ctx, t_str(ctx, |t| t.quit), Some(120.0), move || ctx.quit_app()));
    section(ctx, t_str(ctx, |t| t.section_about), body)
}

fn apply_background_image(ctx: Ctx, name: &str) {
    ctx.edit(|model| {
        model.config.background_image = name.to_string();
    });
    ctx.config_changed();
}

fn delete_background_image(ctx: Ctx, name: &str) {
    let (dir, active) = ctx.model_now(|model| {
        (model.dir.clone(), model.config.background_image.clone())
    });
    if active == name {
        let message = ctx.text().background_delete_in_use;
        ctx.set_status(message);
        return;
    }
    match config::delete_image(&dir, name, &active) {
        Ok(()) => {
            ctx.edit(|model| model.rescan_images());
            let message = ctx.text().image_deleted.replacen("{}", name, 1);
            ctx.set_status(message);
        }
        Err(error) => ctx.set_status(error),
    }
}

fn image_manager_row(ctx: Ctx, entry: ImageEntry) -> AnyElement {
    let border_name = entry.name.clone();
    let bg_name = entry.name.clone();
    let apply_name = entry.name.clone();
    let delete_name = entry.name.clone();
    let selected_border = move || {
        ctx.touch();
        ctx.model_now(|model| model.config.background_image == border_name)
    };
    let selected_bg = move || {
        ctx.touch();
        ctx.model_now(|model| model.config.background_image == bg_name)
    };
    let thumbnail: AnyElement = match entry.thumbnail {
        Some(uri) => image(uri)
            .size_full()
            .object_fit(ResizeMode::Contain)
            .into_element(),
        None => txt(ctx, "?", TEXT_DIM, 12.0).into_element(),
    };
    let dimensions = if entry.width > 0 && entry.height > 0 {
        format!("{} × {}", entry.width, entry.height)
    } else {
        "?".to_string()
    };
    view()
        .flex_row()
        .items_center()
        .w_full()
        .gap(move || px(8.0 * scale_of(ctx)))
        .p(move || px(4.0 * scale_of(ctx)))
        .rounded(move || px(3.0 * scale_of(ctx)))
        .border(px(1.0))
        .border_color(move || {
            if selected_border() {
                style_color(ACCENT)
            } else {
                style_color(ROW)
            }
        })
        .bg(move || {
            if selected_bg() {
                style_color(CONTROL_HOT)
            } else {
                style_color(ROW)
            }
        })
        .child(
            view()
                .w(move || px(64.0 * scale_of(ctx)))
                .h(move || px(44.0 * scale_of(ctx)))
                .flex_shrink(0.0)
                .flex_row()
                .items_center()
                .justify_center()
                .rounded(move || px(2.0 * scale_of(ctx)))
                .overflow_hidden()
                .bg(style_color(BG))
                .child(thumbnail),
        )
        .child(
            view()
                .flex_col()
                .flex_1()
                .min_w(px(0.0))
                .gap_y(move || px(2.0 * scale_of(ctx)))
                .child(txt(ctx, entry.name, TEXT, 12.0).truncate())
                .child(txt(ctx, dimensions, TEXT_DIM, 11.0)),
        )
        .child(button_el(
            ctx,
            t_str(ctx, |t| t.background_apply),
            Some(64.0),
            move || apply_background_image(ctx, &apply_name),
        ))
        .child(button_el(
            ctx,
            t_str(ctx, |t| t.delete_preset),
            Some(64.0),
            move || delete_background_image(ctx, &delete_name),
        ))
        .into_element()
}

fn image_manager_list(ctx: Ctx) -> AnyElement {
    dynamic(move || {
        ctx.touch();
        let (images, missing_name) = ctx.model_now(|model| {
            let active = model.config.background_image.clone();
            let missing = !active.is_empty()
                && !model.images.iter().any(|entry| entry.name == active);
            (model.images.clone(), missing.then_some(active))
        });
        if images.is_empty() && missing_name.is_none() {
            return view()
                .child(t_lang(ctx, |t| t.images_empty, TEXT_DIM, 12.0))
                .into_element();
        }
        let mut rows = vec![list_button_el(
            ctx,
            t_str(ctx, |t| t.none),
            move || {
                ctx.touch();
                ctx.model_now(|model| model.config.background_image.is_empty())
            },
            move || apply_background_image(ctx, ""),
        )];
        if let Some(name) = missing_name {
            rows.push(
                txt(
                    ctx,
                    move || {
                        ctx.touch();
                        let language = ctx.model_now(|model| model.config.language);
                        format!("{name}{}", lang::text(language).missing_suffix)
                    },
                    WARN,
                    12.0,
                )
                .into_element(),
            );
        }
        rows.extend(images.into_iter().map(|entry| image_manager_row(ctx, entry)));
        view()
            .flex_col()
            .w_full()
            .gap_y(move || px(3.0 * scale_of(ctx)))
            .children(rows)
            .into_element()
    })
}

fn dropdown_trigger(
    ctx: Ctx,
    label: impl IntoReactive<SharedString> + 'static,
    open: fn(&Model) -> bool,
    toggle: impl Fn(&mut Model) + 'static,
) -> AnyElement {
    view().flex_row().items_center()
        .w(move || px(208.0 * scale_of(ctx)))
        .h(move || px(32.0 * scale_of(ctx)))
        .px(move || px(10.0 * scale_of(ctx)))
        .bg(style_color(BG)).rounded(move || px(7.0 * scale_of(ctx)))
        .border(px(1.0))
        .border_color(move || style_color(if ctx.model(open) { ACCENT } else { CONTROL_HOT }))
        .hover(|s| s.bg(style_color(CONTROL)))
        .on_press(move || {
            ctx.edit(&toggle);
            ctx.bump();
        })
        .child(txt(ctx, label, TEXT, 13.0).flex_1().truncate())
        .child(dynamic(move || {
            let arrow: Icon = if ctx.model(open) {
                &[&[(5, 15), (12, 8), (19, 15)]]
            } else {
                &[&[(5, 9), (12, 16), (19, 9)]]
            };
            icon(ctx, arrow, 15.0, || ACCENT)
        }))
        .into_element()
}

fn background_section(ctx: Ctx) -> AnyElement {
    let mode_label = move || {
        ctx.touch();
        ctx.model_now(|model| {
            let language = model.config.language;
            let text = lang::text(language);
            text.background_modes[model.config.background_mode.index()].to_string()
        })
    };
    let mode_menu = move || {
        dynamic(move || {
            ctx.touch();
            let language = ctx.model_now(|model| model.config.language);
            let text = lang::text(language);
            BackgroundMode::ALL
                .into_iter()
                .map(move |mode| {
                    let selected = move || {
                        ctx.touch();
                        ctx.model_now(|model| model.config.background_mode == mode)
                    };
                    list_button_el(
                        ctx,
                        text.background_modes[mode.index()],
                        selected,
                        move || {
                            ctx.edit(|model| {
                                model.config.background_mode = mode;
                                model.background_mode_menu_open = false;
                            });
                            ctx.config_changed();
                        },
                    )
                })
                .collect::<Vec<_>>()
        })
    };

    let body = view()
        .flex_col()
        .w_full()
        .gap_y(move || px(4.0 * scale_of(ctx)))
        .child(toggle_row(
            ctx,
            t_str(ctx, |t| t.transparent),
            |c| c.transparent_background,
            set_bool_transparent,
        ))
        .child(row(
            ctx,
            view()
                .flex_row()
                .items_center()
                .w_full()
                .gap(move || px(8.0 * scale_of(ctx)))
                .child(
                    t_lang(ctx, |t| t.background_image, TEXT_DIM, 13.0)
                        .w(move || px(136.0 * scale_of(ctx)))
                        .flex_shrink(0.0),
                )
                .child(button_el(
                    ctx,
                    t_str(ctx, |t| t.import_image),
                    Some(112.0),
                    move || import_image_action(ctx),
                )),
        ))
        .child(t_lang(ctx, |t| t.background_images, TEXT_DIM, 12.0))
        .child(image_manager_list(ctx))
        .child(row(
            ctx,
            view()
                .flex_row()
                .items_center()
                .w_full()
                .gap(move || px(8.0 * scale_of(ctx)))
                .child(
                    t_lang(ctx, |t| t.background_mode, TEXT_DIM, 13.0)
                        .w(move || px(136.0 * scale_of(ctx)))
                        .flex_shrink(0.0),
                )
                .child(dropdown_trigger(ctx, mode_label, |m| m.background_mode_menu_open,
                    |m| m.background_mode_menu_open = !m.background_mode_menu_open)),
        ))
        .child(when(
            move || {
                ctx.touch();
                ctx.model_now(|model| model.background_mode_menu_open)
            },
            move || {
                view()
                    .flex_col()
                    .w_full()
                    .gap(move || px(2.0 * scale_of(ctx)))
                    .child(mode_menu())
                    .into_element()
            },
        ));
    section(ctx, t_str(ctx, |t| t.section_background), body)
}

// --- Window content ---------------------------------------------------------

fn finish_drag(ctx: Ctx, cancelled: bool) {
    let changed = ctx.edit(|m| {
        let Some(drag) = m.layout_drag.take() else { return false };
        let square = &mut m.squares[drag.index];
        if cancelled {
            *square = drag.start;
            return false;
        }
        if square.x == drag.start.x && square.y == drag.start.y {
            return false;
        }
        m.config.key_positions[drag.index] = Some((
            (square.x - square.outline).round() as u32,
            (square.top() - square.outline).round() as u32,
        ));
        m.preset_dirty = true;
        true
    });
    if changed {
        ctx.set_status(ctx.text().status_applied);
    } else {
        ctx.bump();
    }
}

fn preview_area(ctx: Ctx) -> AnyElement {
    let size = signal((200.0_f32, 160.0_f32));
    view()
        .flex_1()
        .flex_col()
        .min_h(px(0.0))
        .w_full()
        .child(
            canvas(move || {
                let _ = ctx.frame.get();
                let _ = ctx.revision.get();
                let (width, height) = size.get();
                let ratio = pixel_ratio().max(0.01);
                let ui = scale_of(ctx);
                ctx.model_now(|model| {
                    let (slots, total_presses, kps) = if model.preview_test.active {
                        (
                            &model.preview_test.slots[..],
                            model.preview_test.total_presses,
                            model.preview_test.kps,
                        )
                    } else {
                        (&model.slots[..], model.total_presses, model.kps)
                    };
                    overlay::paint_preview(
                        Painter::new(),
                        width,
                        height,
                        ui,
                        ratio,
                        &model.config,
                        &model.squares,
                        &model.labels,
                        slots,
                        model.background.as_ref(),
                        total_presses,
                        kps,
                        model.layout_drag.map(|drag| drag.index),
                    )
                })
            })
            .flex_1()
            .w_full()
            .on_layout(move |frame: &Bounds<Points>| {
                let width = frame.size.width.0.max(1.0);
                let height = frame.size.height.0.max(1.0);
                size.set((width, height));
            })
            .claim_touches(TouchClaim::on_start().ask(move |request: &ClaimRequest| {
                if ctx.page.get_untracked() != SettingsPage::Layout { return; }
                let (w, h) = size.get_untracked();
                let at = request.event.location;
                let drag = ctx.model_now(|m| {
                    let transform = crate::layout::preview_transform(&m.config, w, h, pixel_ratio());
                    crate::layout::Drag::begin(&m.squares, transform, at.x.0, at.y.0)
                });
                if drag.is_some() {
                    ctx.edit(|m| m.layout_drag = drag);
                    request.claim();
                }
            }))
            .keep_touches(true)
            .on_responder_move(move |event: &ResponderEvent| {
                let delta = event.gesture.delta;
                ctx.edit(|m| {
                    if let Some(drag) = m.layout_drag {
                        m.squares[drag.index] = drag.moved(&m.config, delta.x.0, delta.y.0);
                    }
                });
                ctx.frame.update(|frame| *frame = frame.wrapping_add(1));
            })
            .on_responder_release(move |_: &ResponderEvent| finish_drag(ctx, false))
            .on_responder_terminate(move |_: &ResponderEvent| finish_drag(ctx, true)),
        )
        .into_element()
}

fn page_label(text: &'static lang::Text, page: SettingsPage) -> &'static str {
    match page {
        SettingsPage::Layout => text.page_layout,
        SettingsPage::Keys => text.page_keys,
        SettingsPage::Appearance => text.page_appearance,
        SettingsPage::Background => text.page_background,
        SettingsPage::Statistics => text.page_stats,
        SettingsPage::Animation => text.page_animation,
        SettingsPage::Window => text.page_window,
        SettingsPage::Hotkeys => text.page_hotkeys,
        SettingsPage::Presets => text.page_presets,
        SettingsPage::Interface => text.page_interface,
    }
}

// Stroked paths in a common 24-unit view box, independent of system fonts.
type Icon = &'static [&'static [(u8, u8)]];

fn page_icon(page: SettingsPage) -> Icon {
    match page {
        SettingsPage::Layout => &[&[(3, 3), (21, 3), (21, 21), (3, 21), (3, 3)], &[(3, 9), (21, 9)], &[(10, 9), (10, 21)]],
        SettingsPage::Keys => &[&[(2, 5), (22, 5), (22, 19), (2, 19), (2, 5)], &[(5, 9), (7, 9)], &[(9, 9), (11, 9)], &[(13, 9), (15, 9)], &[(17, 9), (19, 9)], &[(5, 12), (7, 12)], &[(9, 12), (11, 12)], &[(13, 12), (15, 12)], &[(17, 12), (19, 12)], &[(7, 15), (17, 15)]],
        SettingsPage::Appearance => &[&[(12, 2), (21, 11), (21, 16), (17, 21), (7, 21), (3, 16), (3, 11), (12, 2)], &[(7, 14), (9, 17), (13, 17)]],
        SettingsPage::Background => &[&[(3, 3), (21, 3), (21, 21), (3, 21), (3, 3)], &[(3, 17), (9, 11), (14, 16), (17, 13), (21, 17)], &[(15, 7), (17, 7), (17, 9), (15, 9), (15, 7)]],
        SettingsPage::Animation => &[&[(13, 2), (4, 14), (11, 14), (10, 22), (20, 9), (13, 9), (13, 2)]],
        SettingsPage::Window => &[&[(2, 4), (22, 4), (22, 17), (2, 17), (2, 4)], &[(12, 17), (12, 21)], &[(7, 21), (17, 21)]],
        SettingsPage::Statistics => &[&[(3, 3), (3, 21), (22, 21)], &[(8, 17), (8, 10)], &[(13, 17), (13, 4)], &[(18, 17), (18, 8)]],
        SettingsPage::Presets => &[&[(2, 5), (10, 5), (13, 8), (22, 8), (22, 20), (2, 20), (2, 5)], &[(2, 11), (22, 11)]],
        SettingsPage::Hotkeys => &[&[(8, 8), (5, 8), (3, 6), (3, 4), (5, 2), (7, 2), (9, 4), (9, 20), (7, 22), (5, 22), (3, 20), (3, 18), (5, 16), (19, 16), (21, 18), (21, 20), (19, 22), (17, 22), (15, 20), (15, 4), (17, 2), (19, 2), (21, 4), (21, 6), (19, 8), (8, 8)]],
        SettingsPage::Interface => &[&[(2, 7), (6, 7)], &[(11, 7), (22, 7)], &[(6, 4), (11, 4), (11, 10), (6, 10), (6, 4)], &[(2, 17), (13, 17)], &[(18, 17), (22, 17)], &[(13, 14), (18, 14), (18, 20), (13, 20), (13, 14)]],
    }
}

fn icon(ctx: Ctx, paths: Icon, size: f32, tint: impl Fn() -> u32 + 'static) -> AnyElement {
    let extent = move || px(size * scale_of(ctx));
    canvas(move || {
        let scale = size * scale_of(ctx) / 24.0;
        let mut p = Painter::new().scale(scale, scale)
            .stroke_color(overlay::hex_rgba(tint())).line_width(1.9).begin_path();
        for path in paths {
            if let Some((&(x, y), rest)) = path.split_first() {
                p = p.move_to(x as f32, y as f32);
                for &(x, y) in rest {
                    p = p.line_to(x as f32, y as f32);
                }
            }
        }
        p.stroke()
    }).w(extent).h(extent).flex_shrink(0.0).into_element()
}

fn nav_button(ctx: Ctx, page: SettingsPage) -> AnyElement {
    let selected = move || ctx.page.get() == page;
    view()
        .flex_row()
        .items_center()
        .w_full()
        .h(move || px(38.0 * scale_of(ctx)))
        .px(move || px(9.0 * scale_of(ctx)))
        .rounded(move || px(9.0 * scale_of(ctx)))
        .bg(move || {
            if selected() {
                style_color(0x253c60ff)
            } else {
                style_color(SIDEBAR)
            }
        })
        .hover(|s| s.bg(style_color(CONTROL_HOT)))
        .on_press(move || {
            ctx.page.set(page);
            let closed_menu = ctx.edit(|model| {
                let was_open = model.preset_menu_open || model.background_mode_menu_open;
                model.background_mode_menu_open = false;
                model.preset_menu_open = false;
                was_open
            });
            if closed_menu {
                ctx.bump();
            }
        })
        .child(icon(ctx, page_icon(page), 18.0, move || if selected() { ACCENT } else { TEXT_DIM }))
        .gap(move || px(8.0 * scale_of(ctx)))
        .child(txt(
            ctx,
            move || {
                ctx.touch();
                let language = ctx.model_now(|model| model.config.language);
                page_label(lang::text(language), page).to_string()
            },
            TEXT,
            14.0,
        ))
        .into_element()
}

fn nav_group(ctx: Ctx, label: impl IntoReactive<SharedString> + 'static, pages: &[SettingsPage]) -> AnyElement {
    view()
        .flex_col()
        .w_full()
        .gap_y(move || px(3.0 * scale_of(ctx)))
        .child(view().px(move || px(10.0 * scale_of(ctx)))
            .py(move || px(5.0 * scale_of(ctx)))
            .child(txt(ctx, label, TEXT_DIM, 11.0)))
        .children(pages.iter().copied().map(move |page| nav_button(ctx, page)))
        .into_element()
}

fn nav_column(ctx: Ctx) -> AnyElement {
    view()
        .w(move || px(148.0 * scale_of(ctx)))
        .h_full()
        .flex_shrink(0.0)
        .bg(style_color(SIDEBAR))
        .child(scroll().flex_1().h_full().child(
            view().flex_col().w_full()
                .gap_y(move || px(16.0 * scale_of(ctx)))
                .px(move || px(8.0 * scale_of(ctx)))
                .py(move || px(12.0 * scale_of(ctx)))
                .child(nav_group(ctx, t_str(ctx, |t| t.group_edit), &SettingsPage::EDIT))
                .child(nav_group(ctx, t_str(ctx, |t| t.group_display), &SettingsPage::DISPLAY))
                .child(nav_group(ctx, t_str(ctx, |t| t.group_manage), &SettingsPage::MANAGE)),
        ))
        .into_element()
}

fn preview_column(ctx: Ctx) -> AnyElement {
    view()
        .w(move || px(258.0 * scale_of(ctx)))
        .h_full()
        .flex_shrink(0.0)
        .flex_col()
        .gap_y(move || px(10.0 * scale_of(ctx)))
        .p(move || px(12.0 * scale_of(ctx)))
        .bg(style_color(SIDEBAR))
        .child(view().flex_row().items_center().w_full()
            .gap(move || px(6.0 * scale_of(ctx)))
            .child(icon(ctx, page_icon(SettingsPage::Window), 16.0, || ACCENT))
            .child(t_lang(ctx, |t| t.live_preview, TEXT, 14.0))
            .child(view().flex_1())
            .child(txt(ctx, move || ctx.model(|m| {
                format!("{} × {}", m.config.window_width, m.config.window_height)
            }), TEXT_DIM, 12.0)))
        .child(view().flex_col().w_full().flex_1().min_h(px(0.0))
            .rounded(move || px(6.0 * scale_of(ctx)))
            .overflow_hidden()
            .border(px(1.0))
            .border_color(style_color(CONTROL))
            .child(preview_area(ctx)))
        .child(view().flex_row().items_center().justify_center()
            .gap(move || px(7.0 * scale_of(ctx)))
            .h(move || px(34.0 * scale_of(ctx)))
            .rounded(move || px(8.0 * scale_of(ctx)))
            .bg(style_color(0x253c60ff))
            .hover(|s| s.bg(style_color(SELECTED)))
            .active(|s| s.bg(style_color(CONTROL)))
            .on_press(move || toggle_preview_test(ctx))
            .child(dynamic(move || {
                if ctx.model(|m| m.preview_test.active) {
                    icon(ctx, &[&[(5, 5), (19, 5), (19, 19), (5, 19), (5, 5)]], 16.0, || ACCENT)
                } else {
                    icon(ctx, &[&[(6, 3), (20, 12), (6, 21), (6, 3)]], 16.0, || ACCENT)
                }
            }))
            .child(txt(ctx, move || {
                let text = ctx.text();
                ctx.model(|m| if m.preview_test.active { text.preview_test_stop } else { text.preview_test }).to_owned()
            }, TEXT, 13.0)))
        .child(t_lang(ctx, |t| t.preview_test_hint, TEXT_DIM, 12.0))
        .child(txt(ctx, move || status_text(ctx), ACCENT, 12.0)
            .w_full().h(move || px(38.0 * scale_of(ctx))))
        .into_element()
}

fn page_content(ctx: Ctx) -> AnyElement {
    dynamic(move || {
        let page = ctx.page.get();
        let column = view()
            .flex_col()
            .w_full()
            .gap_y(move || px(8.0 * scale_of(ctx)))
            .p(move || px(12.0 * scale_of(ctx)));
        let column = match page {
            SettingsPage::Layout => column.child(layout_section(ctx)).child(canvas_section(ctx)),
            SettingsPage::Keys => column.child(keys_section(ctx)),
            SettingsPage::Appearance => column.child(theme_section(ctx)).child(appearance_section(ctx)),
            SettingsPage::Background => column.child(background_section(ctx)),
            SettingsPage::Animation => column.child(animation_section(ctx)),
            SettingsPage::Window => column.child(window_section(ctx)).child(process_section(ctx)),
            SettingsPage::Statistics => column
                .child(stats_section(ctx))
                .child(layers_section(ctx))
                .child(caption_section(ctx)),
            SettingsPage::Hotkeys => column.child(hotkeys_section(ctx)).child(control_section(ctx)),
            SettingsPage::Presets => column.child(presets_section(ctx)),
            SettingsPage::Interface => column.child(interface_section(ctx)).child(about_section(ctx)),
        };
        scroll().flex_1().h_full().child(column).into_element()
    })
}

fn preset_dropdown(ctx: Ctx) -> AnyElement {
    view()
        .absolute()
        .top(move || px(46.0 * scale_of(ctx)))
        .left(move || px(148.0 * scale_of(ctx)))
        .w(move || px(240.0 * scale_of(ctx)))
        .flex_col()
        .gap(move || px(2.0 * scale_of(ctx)))
        .p(move || px(5.0 * scale_of(ctx)))
        .rounded(move || px(9.0 * scale_of(ctx)))
        .bg(style_color(PANEL))
        .border(px(1.0))
        .border_color(style_color(CONTROL_HOT))
        .child(scroll().max_h(move || px(280.0 * scale_of(ctx))).child(preset_menu(ctx)))
        .into_element()
}

fn header(ctx: Ctx) -> AnyElement {
    let preset_label = move || {
        ctx.touch();
        ctx.model_now(|model| {
            let text = lang::text(model.config.language);
            if model.preset_name.is_empty() {
                text.none.to_string()
            } else {
                model.preset_name.clone()
            }
        })
    };
    view()
        .flex_row()
        .items_center()
        .w_full()
        .h(move || px(54.0 * scale_of(ctx)))
        .px(move || px(12.0 * scale_of(ctx)))
        .gap(move || px(6.0 * scale_of(ctx)))
        .bg(style_color(PANEL))
        .flex_shrink(0.0)
        .child(icon(ctx, page_icon(SettingsPage::Keys), 24.0, || ACCENT))
        .child(txt(ctx, "KeyOverlay", TEXT, 18.0).w(move || px(100.0 * scale_of(ctx))))
        .child(dropdown_trigger(ctx, preset_label, |m| m.preset_menu_open, |m| {
            m.preset_menu_open = !m.preset_menu_open;
            m.new_preset_open = false;
        }))
        .child(
            txt(
                ctx,
                move || {
                    ctx.touch();
                    if ctx.model_now(|model| model.preset_dirty) {
                        let language = ctx.model_now(|model| model.config.language);
                        lang::text(language).unsaved.to_string()
                    } else {
                        String::new()
                    }
                },
                WARN,
                12.0,
            )
            .w(move || px(78.0 * scale_of(ctx)))
            .flex_shrink(0.0)
            .truncate(),
        )
        .child(view().flex_row().items_center().justify_center()
            .w(move || px(74.0 * scale_of(ctx)))
            .h(move || px(30.0 * scale_of(ctx)))
            .gap(move || px(5.0 * scale_of(ctx)))
            .rounded(move || px(7.0 * scale_of(ctx))).bg(style_color(0x3266d4ff))
            .child(icon(ctx, &[&[(3, 3), (16, 3), (21, 8), (21, 21), (3, 21), (3, 3)], &[(8, 3), (8, 9), (15, 9), (15, 3)], &[(8, 21), (8, 14), (16, 14), (16, 21)]], 15.0, || TEXT))
            .hover(|s| s.bg(style_color(0x3079ccff)))
            .on_press(move || save_preset(ctx))
            .child(t_lang(ctx, |t| t.save, 0xffffffff, 13.0)))
        .child(button_el(
            ctx,
            t_str(ctx, |t| t.revert),
            Some(62.0),
            move || request_revert_preset(ctx),
        ))
        .child(button_el(
            ctx,
            t_str(ctx, |t| t.save_as),
            Some(78.0),
            move || {
                ctx.edit(|model| {
                    model.new_preset_open = true;
                    model.new_preset_template = None;
                    model.preset_menu_open = false;
                    model.pending_action = None;
                });
                ctx.bump();
            },
        ))
        .child(view().flex_1())
        .child(button_el(ctx, t_str(ctx, |t| t.close), Some(74.0), move || ctx.request_close_settings()))
        .into_element()
}

pub fn settings_content(ctx: Ctx) -> AnyElement {
    ctx.edit(|model| {
        model.rescan_images();
        model.refresh_presets();
    });
    view()
        .flex_1()
        .relative()
        .flex_col()
        .w_full()
        .bg(style_color(BG))
        .text_color(style_color(TEXT))
        .font_family("Segoe UI")
        .child(header(ctx))
        .child(
            view()
                .flex_1()
                .flex_row()
                .w_full()
                .overflow_hidden()
                .child(nav_column(ctx))
                .child(
                    view()
                        .flex_1()
                        .h_full()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .child(
                            page_content(ctx),
                        ),
                )
                .child(preview_column(ctx)),
        )
        .child(when(
            move || {
                ctx.touch();
                ctx.model_now(|model| model.preset_menu_open)
            },
            move || {
                view()
                    .absolute()
                    .inset(px(0.0))
                    .on_press(move || {
                        ctx.edit(|model| model.preset_menu_open = false);
                        ctx.bump();
                    })
                    .into_element()
            },
        ))
        .child(when(
            move || {
                ctx.touch();
                ctx.model_now(|model| model.preset_menu_open)
            },
            move || preset_dropdown(ctx),
        ))
        .child(when(
            move || {
                ctx.touch();
                ctx.model_now(|model| model.new_preset_open)
            },
            move || save_as_modal(ctx),
        ))
        .child(when(
            move || {
                ctx.touch();
                ctx.model_now(|model| model.preset_name_action.is_some())
            },
            move || preset_name_modal(ctx),
        ))
        .child(when(
            move || {
                ctx.touch();
                ctx.model_now(|model| model.pending_action.is_some())
            },
            move || confirm_modal(ctx),
        ))
        .on_key_down(move |event: &KeyEvent| {
            if event.key.as_ref() != "Escape" || event.repeat {
                return;
            }
            let modifiers = event.modifiers;
            if modifiers.ctrl || modifiers.alt || modifiers.shift || modifiers.cmd {
                return;
            }
            let (capture, hotkey_capture, pending, new_preset, name_action, menu_open) =
                ctx.model_now(|model| {
                    (
                        model.capture.is_some(),
                        model.hotkey_capture.is_some(),
                        model.pending_action.is_some(),
                        model.new_preset_open,
                        model.preset_name_action.is_some(),
                        model.preset_menu_open,
                    )
                });
            if capture || hotkey_capture {
                return;
            }
            if pending {
                ctx.edit(|model| model.pending_action = None);
                ctx.bump();
            } else if new_preset {
                ctx.edit(|model| model.new_preset_open = false);
                ctx.bump();
            } else if name_action {
                ctx.edit(|model| model.preset_name_action = None);
                ctx.bump();
            } else if menu_open {
                ctx.edit(|model| model.preset_menu_open = false);
                ctx.bump();
            } else if ctx.model_now(|m| m.background_mode_menu_open) {
                ctx.edit(|m| m.background_mode_menu_open = false);
                ctx.bump();
            } else {
                ctx.request_close_settings();
            }
        })
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_colors_parse_rgb_and_rgba() {
        assert_eq!(
            parse_color_hex("#112233FF"),
            Some(ConfigColor {
                r: 0x11,
                g: 0x22,
                b: 0x33,
                a: 0xff
            })
        );
        assert_eq!(
            parse_color_hex("112233"),
            Some(ConfigColor {
                r: 0x11,
                g: 0x22,
                b: 0x33,
                a: 0xff
            })
        );
        assert_eq!(format_color_hex(ConfigColor { r: 1, g: 2, b: 3, a: 4 }), "#01020304");
        assert_eq!(parse_color_hex("#12345"), None);
        assert_eq!(parse_color_hex("#GGGGGG"), None);
    }
}


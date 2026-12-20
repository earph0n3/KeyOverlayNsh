//! Overlay drawing on an NSH canvas.
//!
//! Bars and fading strips sit behind the keys so upper rows stay visible.
//! Coordinates stay in configuration pixels; a canvas
//! transform maps them to points (window DPI for the overlay, preview scale
//! for the settings preview).

use nsh_core::canvas::{CanvasGradient, CanvasTextAlign, CanvasTextBaseline, Composite};
use nsh_core::prelude::*;

use crate::config::{BackgroundMode, Color as ConfigColor, Config};
use crate::layout::Square;
use crate::state::KeySlot;

/// Bundled face, registered by `assets!()` before the first frame.
pub const CONSOLAS: FontAsset = asset!("consolab.ttf");

/// A background image resolved from `Resources/`.
#[derive(Clone)]
pub struct Background {
    /// Data URI passed to the canvas image loader (no filesystem capability
    /// needed).
    pub uri: String,
    /// Natural size in pixels.
    pub width: f32,
    pub height: f32,
}

/// Standard base64 with padding, for a `data:` URI.
pub fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn image_data_uri(path: &std::path::Path, bytes: &[u8]) -> String {
    let mime = match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        _ => "application/octet-stream",
    };
    format!("data:{mime};base64,{}", base64_encode(bytes))
}

pub fn rgba_of(color: ConfigColor) -> Rgba {
    Rgba {
        r: color.r as f32 / 255.0,
        g: color.g as f32 / 255.0,
        b: color.b as f32 / 255.0,
        a: color.a as f32 / 255.0,
    }
}

/// `0xRRGGBBAA` as an `Rgba`.
pub fn hex_rgba(hex: u32) -> Rgba {
    Rgba {
        r: ((hex >> 24) & 0xff) as f32 / 255.0,
        g: ((hex >> 16) & 0xff) as f32 / 255.0,
        b: ((hex >> 8) & 0xff) as f32 / 255.0,
        a: (hex & 0xff) as f32 / 255.0,
    }
}

/// `0xRRGGBBAA` as an adaptive (appearance-independent) colour for styles.
pub fn style_color(hex: u32) -> AdaptiveColor {
    AdaptiveColor::from(hex_rgba(hex))
}

pub struct Scene<'a> {
    pub config: &'a Config,
    pub squares: &'a [Square],
    pub labels: &'a [String],
    pub slots: &'a [KeySlot],
    pub background: Option<&'a Background>,
    pub total_presses: u64,
    pub kps: u32,
    /// Points per configuration pixel.
    pub scale: f32,
    /// Origin in points.
    pub offset: (f32, f32),
}

fn canvas_font(size: f32) -> String {
    format!("{:.3}px {}", size.max(1.0), CONSOLAS.family)
}

fn fill_rect(p: Painter, x: f32, y: f32, w: f32, h: f32, color: ConfigColor) -> Painter {
    if w <= 0.0 || h <= 0.0 || color.a == 0 {
        return p;
    }
    p.fill_color(rgba_of(color))
        .fill_rect(x, y, w, h)
}

fn centered_text(
    p: Painter,
    text: &str,
    x: f32,
    y: f32,
    size: f32,
    color: ConfigColor,
) -> Painter {
    if text.is_empty() || size <= 0.0 || color.a == 0 {
        return p;
    }
    p.fill_color(rgba_of(color))
        .font(&canvas_font(size))
        .text_align(CanvasTextAlign::Center)
        .text_baseline(CanvasTextBaseline::Middle)
        .fill_text(text, x, y)
}

fn rect_bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<Points> {
    bounds(point(px(x), px(y)), size(px(w), px(h)))
}

fn draw_background(mut p: Painter, bg: &Background, cfg: &Config) -> Painter {
    let dw = cfg.window_width as f32;
    let dh = cfg.window_height as f32;
    let iw = bg.width;
    let ih = bg.height;
    if dw <= 0.0 || dh <= 0.0 || iw <= 0.0 || ih <= 0.0 {
        return p;
    }
    let draw = |p: Painter, x: f32, y: f32, w: f32, h: f32| {
        p.draw_image(&bg.uri, rect_bounds(x, y, w, h))
    };
    match cfg.background_mode {
        BackgroundMode::Original => draw(p, 0.0, 0.0, iw, ih),
        BackgroundMode::Stretch => draw(p, 0.0, 0.0, dw, dh),
        BackgroundMode::Fill | BackgroundMode::Fit => {
            let scale = if cfg.background_mode == BackgroundMode::Fill {
                (dw / iw).max(dh / ih)
            } else {
                (dw / iw).min(dh / ih)
            };
            let w = iw * scale;
            let h = ih * scale;
            let x = (dw - w) / 2.0;
            let y = (dh - h) / 2.0;
            if cfg.background_mode == BackgroundMode::Fill {
                p = p.save();
                p = p
                    .begin_path()
                    .rect(rect_bounds(0.0, 0.0, dw, dh))
                    .clip();
                p = draw(p, x, y, w, h);
                p.restore()
            } else {
                draw(p, x, y, w, h)
            }
        }
        BackgroundMode::Tile => {
            let mut y = 0.0;
            while y < dh {
                let mut x = 0.0;
                while x < dw {
                    p = draw(p, x, y, iw, ih);
                    x += iw;
                }
                y += ih;
            }
            p
        }
    }
}

fn stats_label(cfg: &Config, kps: u32, total: u64) -> String {
    match (cfg.show_kps, cfg.show_total) {
        (true, true) => format!("KPS {kps}  TOTAL {total}"),
        (true, false) => format!("KPS {kps}"),
        (false, true) => format!("TOTAL {total}"),
        (false, false) => String::new(),
    }
}

pub fn paint_layer(model: &crate::Model, layer: crate::AuxLayer, ratio: f32) -> Painter {
    let cfg = &model.config;
    let dimensions = layer.config(cfg);
    let w = dimensions.width as f32;
    let h = dimensions.height as f32;
    let mut bg = cfg.background_color;
    if !cfg.transparent_background {
        bg.a = 255;
    }
    let p = Painter::new().scale(1.0 / ratio, 1.0 / ratio);
    let p = fill_rect(p, 0.0, 0.0, w, h, bg);
    let stats;
    let label = match layer {
        crate::AuxLayer::Stats => {
            stats = stats_label(cfg, model.kps, model.total_presses);
            stats.as_str()
        }
        crate::AuxLayer::Text => cfg.layer_text.as_str(),
    };
    let font = (h * 0.55).min((w - 8.0) / (label.chars().count().max(1) as f32 * 0.56));
    centered_text(p, label, w / 2.0, h / 2.0, font, cfg.font_color)
}

/// Paints the whole overlay scene onto `p`.
pub fn paint_scene(p: Painter, scene: Scene<'_>) -> Painter {
    let cfg = scene.config;
    let (scale, offset) = (scene.scale, scene.offset);
    let mut p = p
        .save()
        .translate(px(offset.0), px(offset.1))
        .scale(scale, scale);

    let w = cfg.window_width as f32;
    let h = cfg.window_height as f32;

    // Opaque windows force alpha 255, layered windows keep the configured
    // alpha (the NSH overlay window itself is always transparent so both
    // modes are drawn by the canvas).
    let mut background = cfg.background_color;
    if !cfg.transparent_background {
        background.a = 255;
    }
    p = fill_rect(p, 0.0, 0.0, w, h, background);

    if let Some(bg) = scene.background {
        p = draw_background(p, bg, cfg);
    }

    let char_size = crate::layout::char_size(cfg.key_size) as f32;

    // Fading strip, matching `Fading.GetBackgroundColorFadingTexture`.
    //
    // The original builds 255 stacked strips of decreasing alpha. A composite
    // other than SourceOver forces NSH to record the destination offscreen and
    // combine it again, and a DestinationOut strip per frame makes a
    // transparent overlay much heavier on the GPU. When there is no background
    // image to tint, fade each bar directly with a SourceOver gradient instead
    // (same alpha curve; no offscreen combine).
    let fade_height = if cfg.fading { 510.0 * h / 960.0 } else { 0.0 };
    let bar_fade = fade_height > 0.0
        && scene.background.is_none()
        && cfg.transparent_background
        && cfg.background_color.a == 0;

    // Keep the fade behind movable keys, including keys in the top row.
    for (index, slot) in scene.slots.iter().enumerate() {
        let color = cfg.key_styles.get(index).and_then(|s| s.bar_color).unwrap_or(cfg.bar_color);
        for bar in &slot.bars {
            if color.a == 0 || bar.w <= 0.0 || bar.h <= 0.0 {
                continue;
            }
            if bar_fade && bar.y + bar.h < fade_height {
                if bar.h <= 16.0 {
                    // Across a hit bar a few pixels tall one solid alpha step
                    // is indistinguishable from the gradient and needs no
                    // gradient brush per bar per frame.
                    let y = (bar.y + bar.h / 2.0).clamp(0.0, fade_height);
                    let mut faded = color;
                    faded.a = (color.a as f32 * y / fade_height).round() as u8;
                    p = fill_rect(p, bar.x, bar.y, bar.w, bar.h, faded);
                } else {
                    let rgb = |a| Rgba {
                        r: color.r as f32 / 255.0,
                        g: color.g as f32 / 255.0,
                        b: color.b as f32 / 255.0,
                        a,
                    };
                    let gradient = CanvasGradient::linear(
                        point(px(0.0), px(0.0)),
                        point(px(0.0), px(fade_height)),
                    )
                    .add_color_stop(percentage(0.0), rgb(0.0))
                    .add_color_stop(percentage(1.0), rgb(color.a as f32 / 255.0));
                    p = p
                        .fill_style(gradient)
                        .fill_rect(bar.x, bar.y, bar.w, bar.h);
                }
            } else {
                p = fill_rect(p, bar.x, bar.y, bar.w, bar.h, color);
            }
        }
    }

    if cfg.fading && !bar_fade {
        let height = fade_height;
        if w > 0.0 && height > 0.0 {
            let (composite, opacity) = if !cfg.transparent_background {
                (Composite::SourceOver, 1.0)
            } else {
                (
                    Composite::SourceOver,
                    cfg.background_color.a as f32 / 255.0,
                )
            };
            let base = cfg.background_color;
            let top = Rgba {
                r: base.r as f32 / 255.0,
                g: base.g as f32 / 255.0,
                b: base.b as f32 / 255.0,
                a: opacity,
            };
            let clear = Rgba { a: 0.0, ..top };
            let gradient = CanvasGradient::linear(
                point(px(0.0), px(0.0)),
                point(px(0.0), px(height)),
            )
            .add_color_stop(percentage(0.0), top)
            .add_color_stop(percentage(1.0), clear);
            p = p
                .composite(composite)
                .fill_style(gradient)
                .fill_rect(0.0, 0.0, w, height)
                .composite(Composite::SourceOver);
        }
    }

    // Squares and key labels.
    for (index, (slot, square)) in scene.slots.iter().zip(scene.squares).enumerate() {
        let style = cfg.key_styles.get(index);
        let key_color = style
            .and_then(|style| style.key_color)
            .unwrap_or(cfg.key_color);
        let border_color = style
            .and_then(|style| style.border_color)
            .unwrap_or(cfg.border_color);
        let bar_color = style
            .and_then(|style| style.bar_color)
            .unwrap_or(cfg.bar_color);
        let font_base = style
            .and_then(|style| style.font_color)
            .unwrap_or(cfg.font_color);
        let fill = if slot.pressed { bar_color } else { key_color };
        let grow = if cfg.press_scale > 0 {
            square.size * (cfg.press_scale as f32 / 100.0) * slot.anim.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let draw_x = square.x - grow / 2.0;
        let draw_y = square.top() - grow / 2.0;
        let draw_size = square.size + grow;
        if square.outline > 0.0 {
            let o = square.outline;
            let width = draw_size + o * 2.0;
            p = fill_rect(p, draw_x - o, draw_y - o, width, o, border_color);
            p = fill_rect(
                p,
                draw_x - o,
                draw_y + draw_size,
                width,
                o,
                border_color,
            );
            p = fill_rect(p, draw_x - o, draw_y, o, draw_size, border_color);
            p = fill_rect(
                p,
                draw_x + draw_size,
                draw_y,
                o,
                draw_size,
                border_color,
            );
        }
        p = fill_rect(p, draw_x, draw_y, draw_size, draw_size, fill);

        let font_color = if slot.pressed {
            cfg.press_font_color
        } else {
            font_base
        };
        if let Some(label) = scene.labels.get(index) {
            p = centered_text(
                p,
                label,
                square.center_x(),
                square.center_y(),
                char_size,
                font_color,
            );
        }

        let font_color = font_base;
        let show_counter = style.and_then(|style| style.counter).unwrap_or(cfg.key_counter);
        if show_counter {
            let counter = slot.counter.to_string();
            p = centered_text(
                p,
                &counter,
                square.center_x(),
                square.top() + square.size + char_size,
                char_size,
                font_color,
            );
        }
    }

    if !cfg.stats_layer.enabled && (cfg.show_total || cfg.show_kps) {
        let label = stats_label(cfg, scene.kps, scene.total_presses);
        let size = ((cfg.key_size as f32) * 0.34).clamp(12.0, 40.0);
        let padding = 14.0;
        let (align, x) = match cfg.stats_position {
            crate::config::StatPosition::TopLeft
            | crate::config::StatPosition::BottomLeft => (CanvasTextAlign::Left, padding),
            crate::config::StatPosition::TopCenter
            | crate::config::StatPosition::BottomCenter => (CanvasTextAlign::Center, w / 2.0),
            crate::config::StatPosition::TopRight
            | crate::config::StatPosition::BottomRight => (CanvasTextAlign::Right, w - padding),
        };
        let y = match cfg.stats_position {
            crate::config::StatPosition::TopLeft
            | crate::config::StatPosition::TopCenter
            | crate::config::StatPosition::TopRight => padding + size / 2.0,
            crate::config::StatPosition::BottomLeft
            | crate::config::StatPosition::BottomCenter
            | crate::config::StatPosition::BottomRight => h - padding - size / 2.0,
        };
        p = p
            .fill_color(rgba_of(cfg.font_color))
            .font(&canvas_font(size))
            .text_align(align)
            .text_baseline(CanvasTextBaseline::Middle)
            .fill_text(&label, x, y);
    }

    p.restore()
}

/// Paints the live preview inside a settings-window canvas of `width` ×
/// `height` points. `ui_scale` is the settings scale factor (1.1 * user zoom);
/// `ratio` is the display's device pixels per point.
#[allow(clippy::too_many_arguments)]
pub fn paint_preview(
    p: Painter,
    width: f32,
    height: f32,
    ui_scale: f32,
    ratio: f32,
    config: &Config,
    squares: &[Square],
    labels: &[String],
    slots: &[KeySlot],
    background: Option<&Background>,
    total_presses: u64,
    kps: u32,
    dragging: Option<usize>,
) -> Painter {
    if width <= 0.0 || height <= 0.0 {
        return p;
    }
    // Checkerboard shows through a transparent background.
    let cell = (10.0 * ui_scale).max(4.0);
    let mut p = p
        .fill_color(hex_rgba(0x34343cff))
        .fill_rect(0.0, 0.0, width, height);
    let mut row = 0usize;
    let mut y = 0.0f32;
    while y < height {
        let mut col = 0usize;
        let mut x = 0.0f32;
        while x < width {
            let shade = if (row + col) % 2 == 0 {
                0x3a3a3eff
            } else {
                0x2c2c30ff
            };
            p = p.fill_color(hex_rgba(shade)).fill_rect(
                x,
                y,
                cell.min(width - x),
                cell.min(height - y),
            );
            x += cell;
            col += 1;
        }
        y += cell;
        row += 1;
    }

    let cw = config.window_width as f32;
    let ch = config.window_height as f32;
    if cw > 0.0 && ch > 0.0 {
        let (scale, ox, oy) = crate::layout::preview_transform(config, width, height, ratio);
        p = paint_scene(
            p.save().begin_path().rect(rect_bounds(ox, oy, cw * scale, ch * scale)).clip(),
            Scene {
                config,
                squares,
                labels,
                slots,
                background,
                total_presses,
                kps,
                scale,
                offset: (ox, oy),
            },
        ).restore();
        if let Some(index) = dragging {
            // At small preview scales show every nth line, still aligned to snap points.
            if config.grid_step > 1 {
                let spacing = config.grid_step as f32 * scale;
                let step = spacing * (6.0 / spacing).ceil().max(1.0);
                p = p.fill_color(hex_rgba(0x58a6ff65));
                let mut x = ox;
                while x < ox + cw * scale {
                    p = p.fill_rect(x, oy, 0.7, ch * scale);
                    x += step;
                }
                let mut y = oy;
                while y < oy + ch * scale {
                    p = p.fill_rect(ox, y, cw * scale, 0.7);
                    y += step;
                }
            }
            let s = squares[index];
            p = p.stroke_color(hex_rgba(0x58a6ffff)).line_width(2.0).begin_path()
                .rect(rect_bounds(ox + (s.x - s.outline) * scale,
                    oy + (s.top() - s.outline) * scale, s.width() * scale, s.width() * scale))
                .stroke();
        }
    }

    // Preview border, accent at about 31% alpha.
    p.save()
        .stroke_color(hex_rgba(0x58a6ff4f))
        .line_width(1.0)
        .begin_path()
        .rect(rect_bounds(0.5, 0.5, (width - 1.0).max(0.0), (height - 1.0).max(0.0)))
        .stroke()
        .restore()
}

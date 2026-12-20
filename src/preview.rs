//! Scripted animation used only by the settings preview.
//!
//! The preview test drives the same state machine as the real overlay
//! (`poll`, `update_press_animation`, `move_bars`) with synthetic key events.
//! It has its own slots, counters and KPS history, so it never touches the
//! overlay, saved counters or real input.

use crate::config::Config;
use crate::layout::Square;
use crate::state::{self, KeySlot};

const TAP_INTERVAL: f32 = 0.22;
const TAP_DURATION: f32 = 0.13;
const CYCLE_TAPS: u32 = 16;
/// 16 tap intervals, so the cycle wraps exactly on a tap boundary.
const CYCLE_SECONDS: f32 = TAP_INTERVAL * CYCLE_TAPS as f32;
/// The first key is held down over these tap slots to show the press
/// animation and the stretched hold bar.
const HOLD_START_TAP: u32 = 4;
const HOLD_END_TAP: u32 = 9;

pub struct PreviewTest {
    pub active: bool,
    pub slots: Vec<KeySlot>,
    pub total_presses: u64,
    pub kps: u32,
    pressed: Vec<bool>,
    presses: Vec<u32>,
    press_times: Vec<f32>,
    clock: f32,
    elapsed: f32,
}

impl PreviewTest {
    pub fn new() -> Self {
        Self {
            active: false,
            slots: Vec::new(),
            total_presses: 0,
            kps: 0,
            pressed: Vec::new(),
            presses: Vec::new(),
            press_times: Vec::new(),
            clock: 0.0,
            elapsed: 0.0,
        }
    }

    /// Starts a fresh scripted run with `count` keys.
    pub fn start(&mut self, count: usize) {
        self.active = true;
        self.slots = (0..count).map(|_| KeySlot::new()).collect();
        self.pressed = vec![false; count];
        self.presses = vec![0; count];
        self.press_times.clear();
        self.clock = 0.0;
        self.elapsed = 0.0;
        self.total_presses = 0;
        self.kps = 0;
    }

    /// Stops the run and drops its synthetic state.
    pub fn stop(&mut self) {
        self.active = false;
        self.slots.clear();
        self.pressed.clear();
        self.presses.clear();
        self.press_times.clear();
        self.total_presses = 0;
        self.kps = 0;
        self.clock = 0.0;
        self.elapsed = 0.0;
    }

    /// Resizes the synthetic state after the preset's key count changes.
    pub fn resize(&mut self, count: usize) {
        if self.slots.len() == count {
            return;
        }
        self.slots.resize_with(count, KeySlot::new);
        self.slots.truncate(count);
        self.pressed.resize(count, false);
        self.pressed.truncate(count);
        self.presses.resize(count, 0);
        self.presses.truncate(count);
    }

    /// Advances the scripted animation by one frame. Does nothing while the
    /// test is not active.
    pub fn advance(&mut self, config: &Config, squares: &[Square], dt: f32) {
        if !self.active {
            return;
        }
        let count = config.keys.len();
        self.resize(count);
        if !dt.is_finite() || dt <= 0.0 || count == 0 {
            return;
        }

        self.clock += dt;
        self.elapsed = (self.elapsed + dt).rem_euclid(CYCLE_SECONDS);
        let desired = self.desired_down(count);
        for index in 0..count {
            let down = desired[index];
            let was_down = self.pressed[index];
            self.presses[index] = u32::from(down && !was_down);
            self.pressed[index] = down;
            if self.presses[index] > 0 {
                self.total_presses = self.total_presses.saturating_add(1);
                self.press_times.push(self.clock);
            }
        }

        let cutoff = self.clock - 1.0;
        self.press_times.retain(|time| *time >= cutoff);
        self.kps = self.press_times.len() as u32;

        state::poll(&mut self.slots, &self.pressed, &self.presses);
        state::update_press_animation(
            &mut self.slots,
            dt,
            config.press_scale,
            config.press_duration_ms,
        );
        state::move_bars(
            &mut self.slots,
            squares,
            config.outline_thickness,
            dt,
            config.bar_speed,
        );
    }

    /// One key is held for a stretch while the other keys are tapped in a
    /// steady rhythm. With a single key, taps pause during the hold.
    fn desired_down(&self, count: usize) -> Vec<bool> {
        let mut down = vec![false; count];
        if count == 0 {
            return down;
        }
        let tap_index_f = (self.elapsed / TAP_INTERVAL).floor();
        let tap_index = (tap_index_f as u32) % CYCLE_TAPS;
        let phase = self.elapsed - tap_index_f * TAP_INTERVAL;
        let holding = (HOLD_START_TAP..HOLD_END_TAP).contains(&tap_index);
        if holding {
            down[0] = true;
        }
        if phase < TAP_DURATION {
            let base = tap_index as usize % count;
            let key = if holding && base == 0 {
                if count > 1 {
                    Some(1 + (tap_index as usize / 2) % (count - 1))
                } else {
                    None
                }
            } else {
                Some(base)
            };
            if let Some(key) = key {
                down[key] = true;
            }
        }
        down
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{BackgroundMode, Color, KeyStyle, StatPosition};
    use crate::lang::Language;
    use crate::layout;

    fn config(keys: &[&str]) -> Config {
        Config {
            window_width: 240,
            window_height: 700,
            keys: keys.iter().map(|key| key.to_string()).collect(),
            display_keys: vec![String::new(); keys.len()],
            key_styles: vec![KeyStyle::default(); keys.len()],
            key_positions: vec![None; keys.len()],
            grid_step: 10,
            key_size: 70,
            bar_speed: 600.0,
            margin: 25,
            outline_thickness: 5,
            fading: true,
            key_counter: true,
            show_total: true,
            show_kps: true,
            stats_layer: Default::default(),
            text_layer: Default::default(),
            layer_text: String::new(),
            stats_position: StatPosition::TopLeft,
            counter_persistent: false,
            press_scale: 20,
            press_duration_ms: 120,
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
            language: Language::En,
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

    fn make_squares(count: usize, cfg: &Config) -> Vec<Square> {
        layout::create_squares(
            count as u32,
            cfg.outline_thickness,
            cfg.key_size,
            cfg.margin,
            cfg.window_width,
            cfg.window_height as f32 / 960.0,
        )
    }

    #[test]
    fn scripted_run_drives_counters_kps_press_animation_and_bars() {
        let cfg = config(&["Z", "X"]);
        let squares = make_squares(2, &cfg);
        let mut test = PreviewTest::new();
        test.start(2);

        for _ in 0..60 {
            test.advance(&cfg, &squares, 1.0 / 60.0);
        }

        assert!(test.total_presses > 0);
        assert!(test.kps > 0);
        assert_eq!(
            test.slots.iter().map(|slot| slot.counter as u64).sum::<u64>(),
            test.total_presses
        );
        // At 1.0s the first key is inside the long hold: full press animation
        // and a bar that has moved above its spawn position.
        assert!(test.slots[0].pressed);
        assert!(test.slots[0].anim > 0.9);
        let spawn_y = squares[0].top() - cfg.outline_thickness as f32;
        assert!(
            test.slots
                .iter()
                .flat_map(|slot| slot.bars.iter())
                .any(|bar| bar.y < spawn_y)
        );

        // Keep running past the hold and through a cycle wrap.
        for _ in 0..240 {
            test.advance(&cfg, &squares, 1.0 / 60.0);
        }
        assert!(test.total_presses > 10);
        assert!(test.kps > 0 && test.kps <= test.total_presses as u32);
        assert!(test.slots.iter().all(|slot| slot.bars.len() < 100));
    }

    #[test]
    fn stop_clears_state_and_inactive_advance_is_a_noop() {
        let cfg = config(&["Z", "X"]);
        let squares = make_squares(2, &cfg);
        let mut test = PreviewTest::new();
        assert!(!test.active);
        test.advance(&cfg, &squares, 0.016);
        assert_eq!(test.total_presses, 0);
        assert!(test.slots.is_empty());

        test.start(2);
        for _ in 0..30 {
            test.advance(&cfg, &squares, 1.0 / 60.0);
        }
        assert!(test.total_presses > 0);
        test.stop();
        assert!(!test.active);
        assert!(test.slots.is_empty());
        assert_eq!(test.total_presses, 0);
        assert_eq!(test.kps, 0);

        test.advance(&cfg, &squares, 1.0 / 60.0);
        assert_eq!(test.total_presses, 0);
        assert!(test.slots.is_empty());
    }

    #[test]
    fn key_count_changes_resize_the_synthetic_state() {
        let cfg = config(&["Z", "X"]);
        let squares = make_squares(2, &cfg);
        let mut test = PreviewTest::new();
        test.start(2);
        test.advance(&cfg, &squares, 1.0 / 60.0);

        let more = config(&["Z", "X", "C"]);
        let more_squares = make_squares(3, &more);
        test.advance(&more, &more_squares, 1.0 / 60.0);
        assert_eq!(test.slots.len(), 3);
        assert_eq!(test.pressed.len(), 3);

        let fewer = config(&["Z"]);
        let fewer_squares = make_squares(1, &fewer);
        test.advance(&fewer, &fewer_squares, 1.0 / 60.0);
        assert_eq!(test.slots.len(), 1);
        assert_eq!(test.pressed.len(), 1);
    }
}

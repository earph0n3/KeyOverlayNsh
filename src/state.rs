//! Per-key state machine - port of `Key` and `AppWindow.MoveBars`.

use crate::layout::Square;

pub struct Bar {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub struct KeySlot {
    /// Frames the key has been held for; `0` while released.
    pub hold: u32,
    /// Taps that happened between frames and still need a bar.
    pub pending: u32,
    pub counter: u32,
    pub pressed: bool,
    pub bars: Vec<Bar>,
    /// Press animation progress: 0 released, 1 fully pressed.
    pub anim: f32,
}

impl KeySlot {
    pub fn new() -> Self {
        Self {
            hold: 0,
            pending: 0,
            counter: 0,
            pressed: false,
            bars: Vec::new(),
            anim: 0.0,
        }
    }
}

/// Advances the press animation easing toward the current pressed state.
pub fn update_press_animation(
    slots: &mut [KeySlot],
    dt: f32,
    press_scale: i32,
    press_duration_ms: u32,
) {
    let enabled = press_scale > 0 && press_duration_ms > 0;
    let step = if enabled {
        dt * 1000.0 / press_duration_ms as f32
    } else {
        1.0
    };
    for slot in slots {
        if !enabled {
            slot.anim = 0.0;
            continue;
        }
        if slot.pressed {
            slot.anim = (slot.anim + step).min(1.0);
        } else {
            slot.anim = (slot.anim - step).max(0.0);
        }
    }
}

/// Refresh the pressed state, turning keys held now into a hold and keeping
/// key-down transitions that were released again before this frame.
pub fn poll(slots: &mut [KeySlot], pressed: &[bool], presses: &[u32]) {
    for (index, slot) in slots.iter_mut().enumerate() {
        let down = pressed.get(index).copied().unwrap_or(false);
        let count = presses.get(index).copied().unwrap_or(0);
        let was_pressed = slot.pressed;
        slot.pressed = down;
        if down {
            if !was_pressed {
                slot.hold = 1;
                slot.pending = slot.pending.saturating_add(count.saturating_sub(1));
            } else {
                slot.hold = slot.hold.saturating_add(1);
                slot.pending = slot.pending.saturating_add(count);
            }
        } else {
            slot.hold = 0;
            slot.pending = slot.pending.saturating_add(count);
        }
    }
}

fn spawn_bar(slot: &mut KeySlot, square: &Square, outline: f32, height: f32) {
    slot.bars.push(Bar {
        x: square.x - outline,
        y: square.top() - outline,
        w: square.size + outline * 2.0,
        h: height,
    });
    slot.counter = slot.counter.saturating_add(1);
}

/// Port of `AppWindow.MoveBars`: a new press spawns a bar, holding stretches the
/// newest one, every bar travels up by the frame distance and fully faded bars
/// are dropped.
pub fn move_bars(
    slots: &mut [KeySlot],
    squares: &[Square],
    outline: i32,
    dt: f32,
    bar_speed: f32,
) {
    let move_dist = dt * bar_speed;
    let outline = outline as f32;

    for (slot, square) in slots.iter_mut().zip(squares) {
        if slot.hold == 1 {
            spawn_bar(slot, square, outline, move_dist);
        } else if slot.hold > 1
            && let Some(last) = slot.bars.last_mut()
        {
            last.h += move_dist;
        }
        for _ in 0..slot.pending {
            spawn_bar(slot, square, outline, move_dist);
        }
        slot.pending = 0;

        for bar in slot.bars.iter_mut() {
            bar.y -= move_dist;
        }

        slot.bars.retain(|bar| bar.y + bar.h >= 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> Square {
        Square {
            x: 25.0,
            y: 500.0,
            size: 70.0,
            outline: 5.0,
        }
    }

    #[test]
    fn a_tap_between_frames_still_counts_and_spawns_a_bar() {
        let mut slots = vec![KeySlot::new()];
        poll(&mut slots, &[false], &[1]);
        move_bars(&mut slots, &[square()], 5, 0.016, 600.0);
        assert_eq!(slots[0].counter, 1);
        assert_eq!(slots[0].bars.len(), 1);
        assert!(!slots[0].pressed);
        assert_eq!(slots[0].hold, 0);
    }

    #[test]
    fn all_expired_bars_are_dropped_in_the_same_frame() {
        let mut slots = vec![KeySlot::new()];
        poll(&mut slots, &[false], &[2]);
        move_bars(&mut slots, &[square()], 5, 0.016, 600.0);
        assert_eq!(slots[0].bars.len(), 2);
        slots[0].bars[0].y = -600.0;
        slots[0].bars[1].y = -10.0;
        move_bars(&mut slots, &[square()], 5, 0.016, 600.0);
        assert!(slots[0].bars.is_empty());
    }

    #[test]
    fn press_animation_eases_in_and_out() {
        let mut slots = vec![KeySlot::new()];
        poll(&mut slots, &[true], &[1]);
        update_press_animation(&mut slots, 0.05, 10, 100);
        assert!((slots[0].anim - 0.5).abs() < 0.001);
        update_press_animation(&mut slots, 0.1, 10, 100);
        assert_eq!(slots[0].anim, 1.0);
        poll(&mut slots, &[false], &[0]);
        update_press_animation(&mut slots, 0.05, 10, 100);
        assert!((slots[0].anim - 0.5).abs() < 0.001);
        update_press_animation(&mut slots, 1.0, 0, 100);
        assert_eq!(slots[0].anim, 0.0);
    }
}

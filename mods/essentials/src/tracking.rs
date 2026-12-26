//! Rolling measurements behind the widgets. Every function takes the time from its caller.

use std::collections::VecDeque;

/// Clicks within the last second, and the most seen.
#[derive(Debug, Default)]
pub struct Clicks {
    times: VecDeque<f64>,
    pub peak: usize,
}

impl Clicks {
    /// Records `pressed` at `now` seconds and returns the clicks within the last second.
    pub fn update(&mut self, now: f64, pressed: bool) -> usize {
        if pressed {
            self.times.push_back(now);
        }
        while self.times.front().is_some_and(|time| now - time >= 1.0) {
            self.times.pop_front();
        }
        self.peak = self.peak.max(self.times.len());
        self.times.len()
    }
}

/// Seconds the blur's shutter stays open at full strength.
const SHUTTER: f32 = 1.0 / 30.0;
/// Radians a frame may smear; a sharper turn is a teleport or a snap of the view.
const MOST_SMEAR: f32 = 0.2;
/// Radians below which a smear is less than a pixel.
const LEAST_SMEAR: f32 = 0.0005;

/// Follows the view's rotation for motion blur.
#[derive(Debug, Default)]
pub struct Turning {
    last: Option<[f32; 2]>,
}

impl Turning {
    /// The yaw and pitch to smear by, from this frame's angles in radians and its length. None
    /// while the view is still or not the player's.
    pub fn update(&mut self, view: Option<([f32; 2], f32)>, strength: f32) -> Option<[f32; 2]> {
        let last = std::mem::replace(&mut self.last, view.map(|(angles, _)| angles));
        let (([yaw, pitch], seconds), [last_yaw, last_pitch]) = view.zip(last)?;
        let half = std::f32::consts::PI;
        let turned = [
            (yaw - last_yaw + half).rem_euclid(2.0 * half) - half,
            pitch - last_pitch,
        ];
        // The shutter's share of the frame keeps the smear the same at every frame rate.
        let share = strength * SHUTTER / seconds.max(1.0 / 1000.0);
        let smear = turned.map(|angle| (angle * share).clamp(-MOST_SMEAR, MOST_SMEAR));
        (smear.iter().any(|angle| angle.abs() >= LEAST_SMEAR)).then_some(smear)
    }
}

/// Seconds after an attack in which the target's hurt flash counts as this player's hit.
const HIT_WINDOW: f64 = 0.6;
/// Seconds without a hit that end a combo.
const COMBO_TIMEOUT: f64 = 3.0;

/// Counts consecutive hits. Observed hurt events name no attacker, so a hit is a hurt event on
/// the actor this player attacked just before.
#[derive(Debug, Default)]
pub struct Combat {
    target: Option<(u64, f64, f32)>,
    hits: u32,
    last_hit: f64,
    reach: Option<(f32, f64)>,
}

impl Combat {
    /// Records an attack this player sent on `actor` from `distance` blocks.
    pub fn attacked(&mut self, now: f64, actor: u64, distance: f32) {
        self.target = Some((actor, now, distance));
    }

    /// Records that `actor` was hurt; `local` is this player.
    pub fn hurt(&mut self, now: f64, actor: u64, local: bool) {
        if local {
            self.hits = 0;
            return;
        }
        if let Some((target, at, distance)) = self.target
            && target == actor
            && now - at <= HIT_WINDOW
        {
            self.hits = self.combo(now) + 1;
            self.last_hit = now;
            self.reach = Some((distance, now));
            self.target = None;
        }
    }

    /// The combo still running at `now`.
    pub fn combo(&self, now: f64) -> u32 {
        if now - self.last_hit < COMBO_TIMEOUT {
            self.hits
        } else {
            0
        }
    }

    /// The last hit's distance while it is at most `hold` seconds old.
    pub fn reach(&self, now: f64, hold: f64) -> Option<f32> {
        self.reach
            .filter(|(_, at)| now - at <= hold)
            .map(|(distance, _)| distance)
    }
}

/// The zoom factor, eased toward the held level.
#[derive(Debug)]
pub struct Zoom {
    level: f32,
    /// The scrolled level, kept while the key is held.
    target: Option<f32>,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            level: 1.0,
            target: None,
        }
    }
}

/// The most a zoom divides the view by: the host's narrowest field-of-view scale.
pub const MAX_ZOOM: f32 = 10.0;

impl Zoom {
    /// Advances by `seconds` and returns the factor to divide the view by; 1 is no zoom.
    pub fn update(
        &mut self,
        seconds: f32,
        held: bool,
        base: f32,
        scroll: f32,
        smooth: bool,
    ) -> f32 {
        let target = if held {
            let level = self.target.unwrap_or(base) * 1.15_f32.powf(scroll);
            *self.target.insert(level.clamp(1.0, MAX_ZOOM))
        } else {
            self.target = None;
            1.0
        };
        if smooth {
            self.level += (target - self.level) * (1.0 - (-seconds.max(0.0) * 16.0).exp());
            if (self.level - target).abs() < 0.005 {
                self.level = target;
            }
        } else {
            self.level = target;
        }
        self.level
    }
}

/// Horizontal, or full, speed in blocks per second from blocks per tick.
pub fn speed([x, y, z]: [f32; 3], vertical: bool) -> f32 {
    let y = if vertical { y } else { 0.0 };
    (x * x + y * y + z * z).sqrt() * mod_api::BEDROCK_TICKS_PER_SECOND as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_turn_smears_alike_at_every_frame_rate() {
        // One radian each second, across the point where yaw wraps.
        let smear = |rate: f32| {
            let mut turning = Turning::default();
            let near = std::f32::consts::PI - 0.5 / rate;
            assert_eq!(turning.update(Some(([near, 0.0], 1.0 / rate)), 1.0), None);
            let past = near + 1.0 / rate - 2.0 * std::f32::consts::PI;
            turning
                .update(Some(([past, 0.0], 1.0 / rate)), 1.0)
                .unwrap()[0]
        };
        assert!((smear(60.0) - SHUTTER).abs() < 1e-4);
        assert!((smear(240.0) - SHUTTER).abs() < 1e-4);
    }

    #[test]
    fn a_still_or_missing_view_does_not_smear() {
        let mut turning = Turning::default();
        let view = Some(([1.0, 0.5], 0.01));
        assert_eq!(turning.update(view, 1.0), None);
        assert_eq!(turning.update(view, 1.0), None);
        assert_eq!(turning.update(None, 1.0), None);
        assert_eq!(turning.update(Some(([2.0, 0.5], 0.01)), 1.0), None);
        assert_eq!(
            turning.update(Some(([3.1, 0.5], 0.01)), 1.0),
            Some([MOST_SMEAR, 0.0])
        );
    }

    #[test]
    fn clicks_expire_after_a_second_and_keep_their_peak() {
        let mut clicks = Clicks::default();
        for step in 0..5 {
            clicks.update(f64::from(step) * 0.1, true);
        }
        assert_eq!(clicks.update(0.9, false), 5);
        assert_eq!(clicks.update(1.15, false), 3);
        assert_eq!(clicks.update(5.0, false), 0);
        assert_eq!(clicks.peak, 5);
    }

    #[test]
    fn combos_count_only_hurt_targets_and_end_when_hit_or_idle() {
        let mut combat = Combat::default();
        combat.hurt(0.0, 7, false);
        assert_eq!(combat.combo(0.0), 0);
        for hit in 0..3 {
            let now = f64::from(hit);
            combat.attacked(now, 7, 2.5 + hit as f32 * 0.1);
            combat.hurt(now + 0.1, 8, false);
            combat.hurt(now + 0.2, 7, false);
        }
        assert_eq!(combat.combo(2.3), 3);
        assert_eq!(combat.reach(2.3, 3.0), Some(2.7));
        assert_eq!(combat.reach(9.0, 3.0), None);
        assert_eq!(combat.combo(5.3), 0);
        combat.attacked(5.4, 7, 3.0);
        combat.hurt(5.5, 7, false);
        assert_eq!(combat.combo(5.5), 1);
        combat.hurt(5.6, 1, true);
        assert_eq!(combat.combo(5.6), 0);
        combat.attacked(6.0, 7, 3.0);
        combat.hurt(7.0, 7, false);
        assert_eq!(
            combat.combo(7.0),
            0,
            "a hurt long after the attack is someone else's"
        );
    }

    #[test]
    fn zoom_eases_scrolls_within_bounds_and_releases() {
        let mut zoom = Zoom::default();
        assert_eq!(zoom.update(0.016, true, 4.0, 0.0, false), 4.0);
        assert!(zoom.update(0.016, true, 4.0, 1.0, false) > 4.5);
        assert_eq!(zoom.update(0.016, true, 4.0, 90.0, false), MAX_ZOOM);
        assert_eq!(zoom.update(0.016, false, 4.0, 0.0, false), 1.0);
        let first = zoom.update(0.016, true, 4.0, 0.0, true);
        assert!((1.0..4.0).contains(&first));
        for _ in 0..60 {
            zoom.update(0.016, true, 4.0, 0.0, true);
        }
        assert_eq!(zoom.update(0.016, true, 4.0, 0.0, true), 4.0);
    }

    #[test]
    fn speed_ignores_falling_unless_asked() {
        assert_eq!(speed([0.3, -2.0, 0.4], false), 10.0);
        assert!(speed([0.3, -2.0, 0.4], true) > 40.0);
    }
}

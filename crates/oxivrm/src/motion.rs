//! Smooth motion that does not depend on the frame rate.

use glam::Vec3;

/// The rate at which [`decay`] gets within 1% of the goal in `seconds`.
pub(crate) fn rate(seconds: f32) -> f32 {
    6.64 / seconds.max(1e-3)
}

/// Brings `x`, moving at `v`, to rest at zero without swinging past it on its
/// own. This is the exact solution of a critically damped spring, so many small
/// steps end up where one large step does.
pub(crate) fn decay(x: &mut Vec3, v: &mut Vec3, rate: f32, dt: f32) {
    let pull = *v + *x * rate;
    let left = (-rate * dt).exp();
    *x = (*x + pull * dt) * left;
    *v = (*v - pull * rate * dt) * left;
}

/// A value that moves smoothly to a goal, which may change at any time.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Ease {
    pub at: Vec3,
    pub speed: Vec3,
}

impl Ease {
    pub fn toward(&mut self, goal: Vec3, seconds: f32, dt: f32) -> Vec3 {
        let mut way = self.at - goal;
        decay(&mut way, &mut self.speed, rate(seconds), dt);
        self.at = goal + way;
        self.at
    }
}

/// Random numbers that are the same for the same seed.
#[derive(Debug, Clone)]
pub(crate) struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        // Spreads similar seeds far apart, and is never zero.
        Self(seed.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn between(&mut self, low: f32, high: f32) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        low + (high - low) * ((self.0 >> 40) as f32 / (1u64 << 24) as f32)
    }
}

/// Goes from 0 to 1 without a sudden start or end.
pub(crate) fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Moves `value` toward `goal` by at most `rate * dt`.
pub(crate) fn approach(value: f32, goal: f32, rate: f32, dt: f32) -> f32 {
    if rate.is_infinite() { goal } else { value + (goal - value).clamp(-rate * dt, rate * dt) }
}

/// Change per second for something that takes `seconds`.
pub(crate) fn per_second(seconds: f32) -> f32 {
    if seconds > 0.0 { 1.0 / seconds } else { f32::INFINITY }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_of_any_size_land_on_the_same_curve() {
        let run = |steps: u32| {
            let (mut x, mut v) = (Vec3::X, Vec3::Y);
            (0..steps).for_each(|_| decay(&mut x, &mut v, rate(0.4), 0.2 / steps as f32));
            x
        };
        assert!((run(1) - run(48)).length() < 1e-5);
    }
}

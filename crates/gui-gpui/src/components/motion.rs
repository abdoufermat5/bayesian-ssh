//! Lightweight 60fps UI motion engine with exponential smoothing and cubic easing.
//!
//! All transitions honor `reduced_motion` (snapping cleanly to their target with zero
//! animation frames when reduced motion is enabled) and return `false` from `tick()`
//! once settled so idle CPU usage remains 0%.

use std::time::Instant;

/// Smooth deceleration curve (`1 - (1 - t)^3`).
#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Linearly interpolates between `a` and `b` using factor `t` clamped to `0.0..=1.0`.
#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    a + (b - a) * t
}

/// Critically damped exponential approach value for interruption-safe UI transitions.
///
/// Unlike fixed-duration timers, exponential smoothing reverses mid-flight with zero
/// visual jump (e.g. hovering on and immediately off the bottom dock).
#[derive(Clone, Copy, Debug)]
pub struct AnimatedValue {
    pub value: f32,
    pub target: f32,
    /// Convergence rate per second (higher = snappier; ~16.0 settles in ~180ms).
    pub rate: f32,
}

impl AnimatedValue {
    /// Creates an already-settled animated value at `initial`.
    pub const fn new(initial: f32, rate: f32) -> Self {
        Self {
            value: initial,
            target: initial,
            rate,
        }
    }

    /// Updates the desired target (`0.0..=1.0`).
    #[inline]
    pub fn set_target(&mut self, target: f32) {
        self.target = target.clamp(0.0, 1.0);
    }

    /// Immediately jumps to `value` (used for reset or reduced motion).
    #[inline]
    pub fn snap(&mut self, value: f32) {
        let clamped = value.clamp(0.0, 1.0);
        self.value = clamped;
        self.target = clamped;
    }

    /// Returns `true` when the value has not yet reached its target.
    #[inline]
    pub fn is_animating(&self) -> bool {
        (self.target - self.value).abs() > 0.002
    }

    /// Advances by `dt_secs`, returning `true` if `value` changed.
    pub fn step(&mut self, dt_secs: f32, reduced_motion: bool) -> bool {
        if !self.is_animating() {
            if (self.value - self.target).abs() > f32::EPSILON {
                self.value = self.target;
                return true;
            }
            return false;
        }
        if reduced_motion {
            self.value = self.target;
            return true;
        }
        let alpha = 1.0 - (-self.rate * dt_secs.clamp(0.001, 0.064)).exp();
        self.value += (self.target - self.value) * alpha;
        if (self.target - self.value).abs() <= 0.002 {
            self.value = self.target;
        }
        true
    }
}

/// Centralized per-workspace motion channels ticked by the 16ms UI loop.
#[derive(Debug)]
pub struct MotionState {
    /// Bottom floating dock expansion (`0.0` collapsed pill -> `1.0` full 6-mode dock).
    pub dock_expand: AnimatedValue,
    /// Top-left Workspace Switcher popover reveal (`0.0` hidden -> `1.0` open).
    pub switcher_open: AnimatedValue,
    /// Modal / overlay entrance reveal (`0.0` -> `1.0`).
    pub overlay_reveal: AnimatedValue,
    /// Onboarding page / step transition reveal (`0.0` -> `1.0`).
    pub onboarding_reveal: AnimatedValue,
    /// Live Topology hovered node highlight glow (`0.0` -> `1.0`).
    pub topology_hover: AnimatedValue,
    last_tick: Instant,
}

impl Default for MotionState {
    fn default() -> Self {
        Self::new()
    }
}

impl MotionState {
    /// Initializes all motion channels in their resting state.
    pub fn new() -> Self {
        Self {
            dock_expand: AnimatedValue::new(0.0, 17.5),
            switcher_open: AnimatedValue::new(0.0, 20.0),
            overlay_reveal: AnimatedValue::new(1.0, 20.0),
            onboarding_reveal: AnimatedValue::new(1.0, 16.0),
            topology_hover: AnimatedValue::new(0.0, 18.0),
            last_tick: Instant::now(),
        }
    }

    /// Triggers a fresh entrance fade/slide for overlays or modals.
    pub fn trigger_overlay_enter(&mut self, reduced_motion: bool) {
        if reduced_motion {
            self.overlay_reveal.snap(1.0);
        } else {
            self.overlay_reveal.value = 0.0;
            self.overlay_reveal.target = 1.0;
            self.last_tick = Instant::now();
        }
    }

    /// Triggers a fresh entrance transition when switching onboarding steps.
    pub fn trigger_onboarding_step(&mut self, reduced_motion: bool) {
        if reduced_motion {
            self.onboarding_reveal.snap(1.0);
        } else {
            self.onboarding_reveal.value = 0.0;
            self.onboarding_reveal.target = 1.0;
            self.last_tick = Instant::now();
        }
    }

    /// Returns `true` when every motion channel has reached its target.
    pub fn is_idle(&self) -> bool {
        !self.dock_expand.is_animating()
            && !self.switcher_open.is_animating()
            && !self.overlay_reveal.is_animating()
            && !self.onboarding_reveal.is_animating()
            && !self.topology_hover.is_animating()
    }

    /// Advances every active motion channel; returns `true` only if something visibly moved.
    pub fn tick(&mut self, reduced_motion: bool) -> bool {
        let now = Instant::now();
        let dt = now.saturating_duration_since(self.last_tick).as_secs_f32();
        self.last_tick = now;

        let mut changed = false;
        changed |= self.dock_expand.step(dt, reduced_motion);
        changed |= self.switcher_open.step(dt, reduced_motion);
        changed |= self.overlay_reveal.step(dt, reduced_motion);
        changed |= self.onboarding_reveal.step(dt, reduced_motion);
        changed |= self.topology_hover.step(dt, reduced_motion);
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animated_value_converges_and_respects_reduced_motion() {
        let mut anim = AnimatedValue::new(0.0, 18.0);
        anim.set_target(1.0);
        assert!(anim.is_animating());

        // Partial step moves smoothly between 0 and 1.
        assert!(anim.step(0.016, false));
        assert!(anim.value > 0.1 && anim.value < 0.9);

        // Many steps converge cleanly to target.
        for _ in 0..60 {
            anim.step(0.016, false);
        }
        assert!((anim.value - 1.0).abs() < 1e-4);
        assert!(!anim.step(0.016, false));

        // Reduced motion snaps in a single tick.
        anim.set_target(0.0);
        assert!(anim.step(0.016, true));
        assert_eq!(anim.value, 0.0);
        assert!(!anim.is_animating());
    }

    #[test]
    fn ease_out_cubic_preserves_endpoints_and_accelerates_early() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert!(ease_out_cubic(0.5) > 0.8);
    }
}

//! Lightweight, local-only motion primitives for the native Cafe UI.
//!
//! An earlier all-frame snapshot implementation was deliberately removed after profiling:
//! rebuilding and alpha-blending a whole 200% DPI window per tick cannot feel fluid on the
//! CPU. Only two animations were kept, both bounded to a few pixels of local damage:
//!
//! * Settings toggle knobs travel between their endpoints. The retained compositor restores
//!   just the control rectangle from its neutral baseline and repaints that clip with the
//!   interpolated value.
//! * A toast rises 8 px while fading in inside its own rectangle over a cached underlay.
//!
//! Hover tint, selection, menus, page changes and scrolling are immediate. One shared timer
//! runs only while something is moving or a real background task needs a spinner. Curves are
//! pure wall-clock functions. Windows' "Show animations" preference (or a headless test)
//! collapses these two animations to their final state without removing feedback.

use std::time::{Duration, Instant};

/// Toast entrance: the design contract's 240 ms upward fade.
pub const TOAST_IN_MS: f32 = 240.0;
/// Vertical distance of the toast entrance in logical pixels.
pub const TOAST_RISE: f32 = 8.0;
/// Toggle knob travel.
pub const TOGGLE_MS: f32 = 180.0;

/// The design token `cubic-bezier(.2, 0, 0, 1)`: confident deceleration, no overshoot.
pub fn ease_standard(t: f32) -> f32 {
    cubic_bezier(0.2, 0.0, 0.0, 1.0, t)
}

/// CSS-style cubic-bezier timing between `(0,0)` and `(1,1)`.
pub fn cubic_bezier(p1x: f32, p1y: f32, p2x: f32, p2y: f32, x: f32) -> f32 {
    if x.is_nan() || x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let sample = |t: f32, a: f32, b: f32| {
        let inv = 1.0 - t;
        3.0 * inv * inv * t * a + 3.0 * inv * t * t * b + t * t * t
    };
    let slope = |t: f32, a: f32, b: f32| {
        let inv = 1.0 - t;
        3.0 * inv * inv * a + 6.0 * inv * t * (b - a) + 3.0 * t * t * (1.0 - b)
    };
    let mut t = x;
    for _ in 0..8 {
        let err = sample(t, p1x, p2x) - x;
        if err.abs() < 1e-6 {
            return sample(t, p1y, p2y).clamp(0.0, 1.0);
        }
        let d = slope(t, p1x, p2x);
        if d.abs() < 1e-6 {
            break;
        }
        t = (t - err / d).clamp(0.0, 1.0);
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..20 {
        let mid = (lo + hi) * 0.5;
        if sample(mid, p1x, p2x) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    sample((lo + hi) * 0.5, p1y, p2y).clamp(0.0, 1.0)
}

/// Linear interpolation with a clamped factor; non-finite factors settle at the target.
#[inline]
pub fn lerp(from: f32, to: f32, t: f32) -> f32 {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 1.0 };
    from + (to - from) * t
}

/// Raw 0..=1 wall-clock progress of an animation started at `start`.
pub fn progress(start: Instant, dur_ms: f32, now: Instant) -> f32 {
    if !dur_ms.is_finite() || dur_ms <= 0.0 {
        return 1.0;
    }
    let elapsed = now.saturating_duration_since(start).as_secs_f32() * 1000.0;
    (elapsed / dur_ms).clamp(0.0, 1.0)
}

/// A two-ended control tween (toggle knob). Retargeting starts from the current on-screen
/// value, so reversing mid-flight never jumps.
#[derive(Clone, Copy, Debug)]
pub struct ToggleTween {
    pub from: f32,
    pub to: f32,
    pub start: Instant,
    pub dur_ms: f32,
}

impl ToggleTween {
    pub fn raw(&self, now: Instant) -> f32 {
        progress(self.start, self.dur_ms, now)
    }
    pub fn value(&self, now: Instant) -> f32 {
        lerp(self.from, self.to, ease_standard(self.raw(now)))
    }
    pub fn active(&self, now: Instant) -> bool {
        self.raw(now) < 1.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleKind {
    Autostart = 0,
    Mask = 1,
    Proxy = 2,
    /// Subordinate "minimize to tray on start" switch; only travels while autostart is on.
    Tray = 3,
}

impl ToggleKind {
    pub const ALL: [ToggleKind; 4] =
        [ToggleKind::Autostart, ToggleKind::Tray, ToggleKind::Mask, ToggleKind::Proxy];
}

/// Small UI-owned state for directly-interpolated controls. Free of Win32 handles so it is
/// fully unit-testable.
#[derive(Clone, Debug)]
pub struct MotionState {
    pub reduced: bool,
    toggles: [Option<ToggleTween>; 4],
}

impl MotionState {
    pub fn new(reduced: bool) -> Self {
        Self { reduced, toggles: [None, None, None, None] }
    }

    /// Current animated 0..=1 value for a toggle, or `None` when it is at rest.
    pub fn toggle_value(&self, kind: ToggleKind, now: Instant) -> Option<f32> {
        self.toggles[kind as usize].as_ref().map(|t| t.value(now))
    }

    /// Start or reverse a toggle animation from the value currently on screen.
    pub fn retarget_toggle(&mut self, kind: ToggleKind, current: f32, target: f32, now: Instant) {
        if self.reduced || (current - target).abs() < 1e-4 {
            self.toggles[kind as usize] = None;
            return;
        }
        self.toggles[kind as usize] = Some(ToggleTween {
            from: current.clamp(0.0, 1.0),
            to: target.clamp(0.0, 1.0),
            start: now,
            dur_ms: TOGGLE_MS,
        });
    }

    /// Cancel a running tween (for example when its owner dialog closes).
    pub fn stop_toggle(&mut self, kind: ToggleKind) {
        self.toggles[kind as usize] = None;
    }

    pub fn stop_all_tweens(&mut self) {
        self.toggles = [None, None, None, None];
    }

    /// Update the accessibility preference. Turning reduced motion on cancels travel so the
    /// next paint uses the real on/off values immediately.
    pub fn set_reduced(&mut self, reduced: bool) {
        self.reduced = reduced;
        if reduced {
            self.stop_all_tweens();
        }
    }

    /// True while at least one knob is still travelling.
    pub fn has_active_tween(&self, now: Instant) -> bool {
        self.toggles.iter().flatten().any(|t| t.active(now))
    }

    /// True when any tween is still stored, including one whose wall-clock end has just been
    /// reached but whose final local repaint has not happened yet.
    pub fn has_stored_tween(&self) -> bool {
        self.toggles.iter().any(Option::is_some)
    }

    /// Called once per frame tick before painting. Returns true when a tween existed at the
    /// start of this tick (active now or just finished), so the caller knows one more local
    /// repaint is due. Finished tweens are then dropped and the painter falls back to the
    /// actual on/off values.
    pub fn service_tweens(&mut self, now: Instant) -> bool {
        let mut any = false;
        for slot in &mut self.toggles {
            if let Some(t) = slot {
                any = true;
                if !t.active(now) {
                    *slot = None;
                }
            }
        }
        any
    }
}

/// Plain visual values handed to the Settings painter for one frame.
#[derive(Clone, Copy, Debug)]
pub struct SettingsFx {
    /// Knob travel 0 = off, 1 = on. Always the target value when reduced motion is requested.
    pub autostart: f32,
    /// Travel of the subordinate tray switch (drawn only while autostart is on).
    pub tray: f32,
    pub mask: f32,
    pub proxy: f32,
}

impl SettingsFx {
    pub fn settled(autostart_on: bool, minimize_to_tray: bool, mask_keys: bool, proxy_enabled: bool) -> Self {
        Self {
            autostart: if autostart_on { 1.0 } else { 0.0 },
            tray: if minimize_to_tray { 1.0 } else { 0.0 },
            mask: if mask_keys { 1.0 } else { 0.0 },
            proxy: if proxy_enabled { 1.0 } else { 0.0 },
        }
    }
}

/// Convenience for tests that need a Duration from milliseconds.
pub fn ms(v: f32) -> Duration {
    Duration::from_secs_f32(v.max(0.0) / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_curve_is_bounded_monotone_decelerating_and_pinned_at_ends() {
        assert_eq!(ease_standard(0.0), 0.0);
        assert_eq!(ease_standard(1.0), 1.0);
        let mut prev = 0.0;
        for i in 0..=100 {
            let v = ease_standard(i as f32 / 100.0);
            assert!((0.0..=1.0).contains(&v), "left range at {i}: {v}");
            assert!(v + 1e-5 >= prev, "moved backwards at {i}");
            prev = v;
        }
        // Strongly decelerating: most of the travel happens early; no overshoot or bounce.
        assert!(ease_standard(0.5) > 0.8);
        assert_eq!(ease_standard(f32::NAN), 0.0);
        assert_eq!(ease_standard(f32::INFINITY), 1.0);
    }

    #[test]
    fn wall_clock_progress_is_clamped() {
        let t0 = Instant::now();
        assert_eq!(progress(t0, 240.0, t0), 0.0);
        assert_eq!(progress(t0, 240.0, t0 + ms(60.0)), 0.25);
        assert_eq!(progress(t0, 240.0, t0 + ms(9999.0)), 1.0);
        assert_eq!(progress(t0, 0.0, t0), 1.0);
        assert_eq!(progress(t0, f32::NAN, t0), 1.0);
    }

    #[test]
    fn toggle_retargets_from_live_value_without_jumping() {
        let t0 = Instant::now();
        let mut m = MotionState::new(false);
        assert_eq!(m.toggle_value(ToggleKind::Mask, t0), None);
        m.retarget_toggle(ToggleKind::Mask, 0.0, 1.0, t0);
        let mid = m.toggle_value(ToggleKind::Mask, t0 + ms(90.0)).unwrap();
        assert!(mid > 0.3 && mid < 1.0, "mid-flight value {mid}");
        assert!(m.has_active_tween(t0 + ms(90.0)));
        m.retarget_toggle(ToggleKind::Mask, mid, 0.0, t0 + ms(90.0));
        let just_after = m.toggle_value(ToggleKind::Mask, t0 + ms(90.0)).unwrap();
        assert!((just_after - mid).abs() < 1e-3, "reversal must start from on-screen value");
        assert_eq!(m.toggle_value(ToggleKind::Mask, t0 + ms(90.0) + ms(TOGGLE_MS)), Some(0.0));
        assert!(!m.has_active_tween(t0 + ms(90.0) + ms(TOGGLE_MS)));
        // Other control untouched.
        assert_eq!(m.toggle_value(ToggleKind::Autostart, t0), None);
    }

    #[test]
    fn service_tweens_requests_one_final_repaint_then_drops_finished_tweens() {
        let t0 = Instant::now();
        let mut m = MotionState::new(false);
        m.retarget_toggle(ToggleKind::Autostart, 0.0, 1.0, t0);
        let end = t0 + ms(TOGGLE_MS) + ms(1.0);
        assert!(m.has_active_tween(t0 + ms(TOGGLE_MS - 1.0)));
        // Tick that crosses the end: still reports work so the final local frame is painted.
        assert!(m.service_tweens(end));
        assert!(!m.has_stored_tween());
        assert_eq!(m.toggle_value(ToggleKind::Autostart, end), None);
        // Subsequent idle tick does nothing.
        assert!(!m.service_tweens(end + ms(16.0)));
        assert!(!m.has_active_tween(end + ms(16.0)));
    }

    #[test]
    fn reduced_motion_collapses_tweens_and_lerp_clamps() {
        let t0 = Instant::now();
        let mut m = MotionState::new(true);
        m.retarget_toggle(ToggleKind::Autostart, 0.0, 1.0, t0);
        assert_eq!(m.toggle_value(ToggleKind::Autostart, t0), None);
        assert!(!m.has_active_tween(t0));
        assert!(!m.has_stored_tween());
        assert_eq!(lerp(4.0, 8.0, 0.25), 5.0);
        assert_eq!(lerp(4.0, 8.0, -3.0), 4.0);
        assert_eq!(lerp(4.0, 8.0, 2.0), 8.0);
        assert_eq!(lerp(4.0, 8.0, f32::NAN), 8.0);
        let fx = SettingsFx::settled(true, true, false, true);
        assert_eq!((fx.autostart, fx.tray, fx.mask, fx.proxy), (1.0, 1.0, 0.0, 1.0));
    }

    #[test]
    fn turning_reduced_motion_on_mid_flight_cancels_travel() {
        let t0 = Instant::now();
        let mut m = MotionState::new(false);
        m.retarget_toggle(ToggleKind::Mask, 0.0, 1.0, t0);
        assert!(m.has_stored_tween());
        m.set_reduced(true);
        assert!(!m.has_active_tween(t0));
        assert!(!m.has_stored_tween());
        assert_eq!(m.toggle_value(ToggleKind::Mask, t0), None);
    }
}
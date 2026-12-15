use std::sync::Mutex;
use std::time::Duration;

use crate::geometry::{SizeI, Vec2};

/// A rectangle in output-space pixels (floating point, for smooth zooming).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct ViewRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl ViewRect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self { x, y, width, height }
    }
}

pub struct ZoomView;

impl ZoomView {
    /// The part of the output shown when magnified around `focus`, kept inside the output.
    pub fn around(output: SizeI, focus: Vec2, level: f32) -> ViewRect {
        let w = output.width as f32 / level;
        let h = output.height as f32 / level;
        // max/min rather than clamp: clamp panics when the bounds cross (level below 1).
        let x = (focus.x - w / 2.0).max(0.0).min(output.width as f32 - w);
        let y = (focus.y - h / 2.0).max(0.0).min(output.height as f32 - h);
        ViewRect::new(x, y, w, h)
    }
}

struct Inner {
    enabled: bool,
    target: f32,
    level: f32,
    center: Option<Vec2>,
}

/// Audience zoom that follows the pointer smoothly. Toggled from the UI thread, ticked on the
/// render thread; methods are thread-safe.
pub struct ZoomFollower {
    inner: Mutex<Inner>,
}

impl Default for ZoomFollower {
    fn default() -> Self {
        Self { inner: Mutex::new(Inner { enabled: false, target: 2.0, level: 1.0, center: None }) }
    }
}

const HALF_LIFE_MS: f64 = 70.0;

impl ZoomFollower {
    pub const MIN_LEVEL: f32 = 1.5;
    pub const MAX_LEVEL: f32 = 4.0;

    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn enabled(&self) -> bool {
        self.lock().enabled
    }

    pub fn set_enabled(&self, on: bool) {
        self.lock().enabled = on;
    }

    pub fn target_level(&self) -> f32 {
        self.lock().target
    }

    pub fn set_target_level(&self, level: f32) {
        self.lock().target = level.clamp(Self::MIN_LEVEL, Self::MAX_LEVEL);
    }

    /// True while zoomed in or easing in/out: the renderer should keep drawing frames.
    pub fn animating(&self) -> bool {
        let g = self.lock();
        g.enabled || g.level > 1.0
    }

    /// Advances the animation; returns the view to show, or None when not zoomed. `focused` false
    /// (a tiled window the pointer isn't over) eases back out while zoom stays enabled.
    pub fn tick(&self, dt: Duration, pointer: Option<Vec2>, output: SizeI, focused: bool) -> Option<ViewRect> {
        let mut g = self.lock();
        let k = (1.0 - 0.5f64.powf(dt.as_secs_f64() * 1000.0 / HALF_LIFE_MS)) as f32;
        let zoom_in = g.enabled && focused;
        let goal = if zoom_in { g.target } else { 1.0 };
        g.level += (goal - g.level) * k;
        if (goal - g.level).abs() < 0.005 {
            g.level = goal;
        }
        if g.level <= 1.0 {
            g.level = 1.0;
            if !zoom_in {
                g.center = None;
                return None;
            }
        }
        let focus = pointer.or(g.center).unwrap_or(Vec2::new(output.width as f32 / 2.0, output.height as f32 / 2.0));
        let mut center = match g.center {
            Some(c) => c + (focus - c) * k,
            None => focus,
        };
        if center.distance(focus) < 0.5 {
            center = focus;
        }
        g.center = Some(center);
        Some(ZoomView::around(output, center, g.level))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: SizeI = SizeI::new(1000, 500);
    const FRAME: Duration = Duration::from_millis(16);

    fn v(x: f32, y: f32) -> Vec2 {
        Vec2::new(x, y)
    }

    fn zoomed(level: f32) -> ZoomFollower {
        let f = ZoomFollower::new();
        f.set_target_level(level);
        f.set_enabled(true);
        f
    }

    #[test]
    fn view_centred_on_point_at_level() {
        assert_eq!(ViewRect::new(250.0, 125.0, 500.0, 250.0), ZoomView::around(OUTPUT, v(500.0, 250.0), 2.0));
    }

    #[test]
    fn view_stays_inside_output() {
        assert_eq!(ViewRect::new(0.0, 0.0, 500.0, 250.0), ZoomView::around(OUTPUT, v(10.0, 10.0), 2.0));
        assert_eq!(ViewRect::new(500.0, 250.0, 500.0, 250.0), ZoomView::around(OUTPUT, v(990.0, 499.0), 2.0));
    }

    #[test]
    fn follower_off_has_no_view() {
        let f = ZoomFollower::new();
        assert_eq!(None, f.tick(FRAME, Some(v(100.0, 100.0)), OUTPUT, true));
        assert!(!f.animating());
    }

    #[test]
    fn follower_zooms_in_smoothly_then_settles() {
        let f = zoomed(2.0);
        let first = f.tick(FRAME, Some(v(500.0, 250.0)), OUTPUT, true).unwrap();
        assert!(first.width < 1000.0 && first.width > 500.0, "first step {}", first.width);
        assert!(f.animating());
        let mut last = first;
        for _ in 0..120 {
            last = f.tick(FRAME, Some(v(500.0, 250.0)), OUTPUT, true).unwrap();
        }
        assert!((last.width - 500.0).abs() < 1.0);
    }

    #[test]
    fn follower_zooms_out_then_stops() {
        let f = zoomed(2.0);
        for _ in 0..120 {
            f.tick(FRAME, Some(v(500.0, 250.0)), OUTPUT, true);
        }
        f.set_enabled(false);
        let mut view = None;
        for _ in 0..120 {
            view = f.tick(FRAME, Some(v(500.0, 250.0)), OUTPUT, true);
        }
        assert_eq!(None, view);
        assert!(!f.animating());
    }

    #[test]
    fn follower_pointer_outside_keeps_last_centre() {
        let f = zoomed(2.0);
        for _ in 0..120 {
            f.tick(FRAME, Some(v(300.0, 200.0)), OUTPUT, true);
        }
        let held = f.tick(FRAME, None, OUTPUT, true).unwrap();
        assert!((held.x + held.width / 2.0 - 300.0).abs() < 1.0);
    }

    #[test]
    fn level_is_clamped() {
        let f = ZoomFollower::new();
        f.set_target_level(40.0);
        assert_eq!(ZoomFollower::MAX_LEVEL, f.target_level());
        f.set_target_level(0.5);
        assert_eq!(ZoomFollower::MIN_LEVEL, f.target_level());
    }

    #[test]
    fn unfocused_eases_back_out_while_enabled() {
        let f = ZoomFollower::new();
        f.set_enabled(true);
        for _ in 0..120 {
            f.tick(FRAME, Some(v(300.0, 200.0)), OUTPUT, true);
        }
        let mut view = Some(ViewRect::default());
        for _ in 0..200 {
            view = f.tick(FRAME, None, OUTPUT, false);
        }
        assert_eq!(None, view);
    }
}

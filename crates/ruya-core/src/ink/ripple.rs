use std::sync::Mutex;
use std::time::Duration;

use crate::geometry::Vec2;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RippleFrame {
    pub center: Vec2,
    pub radius: f32,
    pub opacity: f32,
}

/// Click ripples drawn into the output in Live. Thread-safe. Times are offsets from any fixed start.
#[derive(Default)]
pub struct RippleModel {
    ripples: Mutex<Vec<(Vec2, Duration)>>,
}

impl RippleModel {
    pub const LIFETIME: Duration = Duration::from_millis(400);
    pub const MAX_RADIUS: f32 = 28.0;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&self, center: Vec2, now: Duration) {
        self.ripples.lock().unwrap_or_else(|e| e.into_inner()).push((center, now));
    }

    /// Current ripple frames; expired ripples are pruned.
    pub fn active(&self, now: Duration) -> Vec<RippleFrame> {
        let mut r = self.ripples.lock().unwrap_or_else(|e| e.into_inner());
        r.retain(|&(_, start)| now.saturating_sub(start) < Self::LIFETIME);
        r.iter()
            .map(|&(center, start)| {
                let t = (now.saturating_sub(start).as_secs_f64() / Self::LIFETIME.as_secs_f64()) as f32;
                RippleFrame { center, radius: Self::MAX_RADIUS * t, opacity: 1.0 - t }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn ripple_interpolates_and_expires() {
        let m = RippleModel::new();
        m.add(Vec2::new(10.0, 10.0), Duration::ZERO);
        assert_eq!(RippleFrame { center: Vec2::new(10.0, 10.0), radius: 0.0, opacity: 1.0 }, m.active(Duration::ZERO)[0]);
        let mid = m.active(ms(200))[0];
        assert!((mid.radius - 14.0).abs() < 1e-3);
        assert!((mid.opacity - 0.5).abs() < 1e-3);
        assert!(m.active(ms(401)).is_empty());
    }

    #[test]
    fn constants_match_spec() {
        assert_eq!(ms(400), RippleModel::LIFETIME);
        assert_eq!(28.0, RippleModel::MAX_RADIUS);
    }

    #[test]
    fn overlapping_ripples_each_tracked() {
        let m = RippleModel::new();
        m.add(Vec2::new(0.0, 0.0), Duration::ZERO);
        m.add(Vec2::new(5.0, 5.0), ms(300));
        assert_eq!(2, m.active(ms(350)).len());
        assert_eq!(1, m.active(ms(450)).len());
    }
}

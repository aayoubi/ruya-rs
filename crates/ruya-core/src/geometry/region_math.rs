use super::{PointI, RectI, clamp};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NudgeDirection {
    Left,
    Up,
    Right,
    Down,
}

pub struct RegionMath;

impl RegionMath {
    pub const MIN_SIZE: i32 = 32;

    /// Keeps a region on a single monitor: the one containing its center, else the one nearest to
    /// its center. Enforces [`Self::MIN_SIZE`] and shifts (or shrinks) it inside.
    ///
    /// Panics when `monitors` is empty (C# throws).
    pub fn clamp_to_monitor(region: RectI, monitors: &[RectI]) -> RectI {
        assert!(!monitors.is_empty(), "no monitors");
        let c = region.center();
        let m = monitors
            .iter()
            .copied()
            .find(|b| b.contains(c))
            .unwrap_or_else(|| *monitors.iter().min_by_key(|b| distance_squared(b, c)).expect("monitors is not empty"));
        let w = clamp(region.width, Self::MIN_SIZE, m.width);
        let h = clamp(region.height, Self::MIN_SIZE, m.height);
        let x = clamp(region.x, m.x, m.right() - w);
        let y = clamp(region.y, m.y, m.bottom() - h);
        RectI::new(x, y, w, h)
    }

    /// Arrow-key move (or Shift+arrow resize of the right/bottom edge), kept inside `bounds`.
    pub fn nudge(r: RectI, d: NudgeDirection, resize: bool, step: i32, bounds: RectI) -> RectI {
        let (dx, dy) = match d {
            NudgeDirection::Left => (-step, 0),
            NudgeDirection::Right => (step, 0),
            NudgeDirection::Up => (0, -step),
            NudgeDirection::Down => (0, step),
        };
        if resize {
            let w = clamp(r.width + dx, Self::MIN_SIZE, Self::MIN_SIZE.max(bounds.right() - r.x));
            let h = clamp(r.height + dy, Self::MIN_SIZE, Self::MIN_SIZE.max(bounds.bottom() - r.y));
            return RectI { width: w, height: h, ..r };
        }
        RectI {
            x: clamp(r.x + dx, bounds.x, bounds.x.max(bounds.right() - r.width)),
            y: clamp(r.y + dy, bounds.y, bounds.y.max(bounds.bottom() - r.height)),
            ..r
        }
    }
}

fn distance_squared(r: &RectI, p: PointI) -> i64 {
    let dx = if p.x < r.x {
        (r.x - p.x) as i64
    } else if p.x >= r.right() {
        (p.x - (r.right() - 1)) as i64
    } else {
        0
    };
    let dy = if p.y < r.y {
        (r.y - p.y) as i64
    } else if p.y >= r.bottom() {
        (p.y - (r.bottom() - 1)) as i64
    } else {
        0
    };
    dx * dx + dy * dy
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::SizeI;

    const TWO_MONITORS: [RectI; 2] = [RectI::new(0, 0, 1920, 1080), RectI::new(1920, 0, 2560, 1440)];

    #[test]
    fn clamp_to_monitor_spanning_region_snaps_to_monitor_containing_center() {
        assert_eq!(RectI::new(1920, 100, 600, 400), RegionMath::clamp_to_monitor(RectI::new(1800, 100, 600, 400), &TWO_MONITORS));
    }

    #[test]
    fn clamp_to_monitor_enforces_min_size() {
        assert_eq!(SizeI::new(32, 32), RegionMath::clamp_to_monitor(RectI::new(10, 10, 5, 5), &TWO_MONITORS).size());
    }

    #[test]
    fn clamp_to_monitor_larger_than_monitor_shrinks() {
        assert_eq!(RectI::new(0, 0, 1920, 1080), RegionMath::clamp_to_monitor(RectI::new(-100, -100, 2000, 1300), &TWO_MONITORS));
    }

    #[test]
    fn clamp_to_monitor_center_off_all_monitors_uses_nearest() {
        assert_eq!(RectI::new(1950, 1340, 100, 100), RegionMath::clamp_to_monitor(RectI::new(1950, 1500, 100, 100), &TWO_MONITORS));
    }

    #[test]
    fn nudge_move_and_resize() {
        let b = RectI::new(0, 0, 1920, 1080);
        assert_eq!(RectI::new(110, 100, 200, 100), RegionMath::nudge(RectI::new(100, 100, 200, 100), NudgeDirection::Right, false, 10, b));
        assert_eq!(RectI::new(100, 100, 200, 110), RegionMath::nudge(RectI::new(100, 100, 200, 100), NudgeDirection::Down, true, 10, b));
        assert_eq!(
            RectI::new(1720, 100, 200, 100),
            RegionMath::nudge(RectI::new(1715, 100, 200, 100), NudgeDirection::Right, false, 10, b)
        );
        assert_eq!(32, RegionMath::nudge(RectI::new(0, 0, 35, 35), NudgeDirection::Left, true, 10, b).width);
    }

    #[test]
    fn nudge_resize_grow_stops_at_bounds() {
        assert_eq!(
            RectI::new(1800, 0, 120, 100),
            RegionMath::nudge(RectI::new(1800, 0, 115, 100), NudgeDirection::Right, true, 10, RectI::new(0, 0, 1920, 1080))
        );
    }
}

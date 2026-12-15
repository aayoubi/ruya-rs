use super::{PointI, RectI, SizeI, area, clamp};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PlacementResult {
    pub position: PointI,
    pub overlaps_region: bool,
}

/// Places the output window so it doesn't end up inside the captured region.
pub struct OutputPlacement;

impl OutputPlacement {
    pub const OFFSCREEN_MARGIN: i32 = 100;

    /// Where the output window is parked by default: right of every monitor, so it touches none at
    /// any size and growing (right/down) keeps it off-screen. Window capture still gets every frame.
    /// Panics when `monitors` is empty.
    pub fn offscreen(monitors: &[RectI]) -> PointI {
        assert!(!monitors.is_empty(), "no monitors");
        PointI::new(
            monitors.iter().map(|m| m.right()).max().unwrap_or_default() + Self::OFFSCREEN_MARGIN,
            monitors.iter().map(|m| m.y).min().unwrap_or_default(),
        )
    }

    /// Where a window shown on screen goes after it grew: moved left/up just enough to fit the work
    /// area it is on (the one holding its top-left corner, else the one it overlaps most). Too big
    /// to fit: top-left. Panics when `work_areas` is empty.
    pub fn keep_on_screen(bounds: RectI, work_areas: &[RectI]) -> PointI {
        assert!(!work_areas.is_empty(), "no work areas");
        let home = work_areas
            .iter()
            .copied()
            .find(|w| w.contains(bounds.top_left()))
            .unwrap_or_else(|| max_by_first(work_areas, |w| area(w.intersect(&bounds))));
        let x = clamp(bounds.x, home.x, home.x.max(home.right() - bounds.width));
        let y = clamp(bounds.y, home.y, home.y.max(home.bottom() - bounds.height));
        PointI::new(x, y)
    }

    /// Panics when `work_areas` is empty.
    pub fn choose(region: RectI, work_areas: &[RectI], output: SizeI) -> PlacementResult {
        assert!(!work_areas.is_empty(), "no work areas");
        // 1. Another monitor entirely.
        if let Some(wa) = work_areas.iter().find(|wa| !wa.intersects(&region)) {
            return PlacementResult { position: wa.top_left(), overlaps_region: false };
        }
        // 2. Beside the region on its own monitor: right, left, below.
        let home = work_areas.iter().copied().find(|w| w.contains(region.center())).unwrap_or(work_areas[0]);
        let clamp_y = clamp(region.y, home.y, home.y.max(home.bottom() - output.height));
        let clamp_x = clamp(region.x, home.x, home.x.max(home.right() - output.width));
        let candidates =
            [PointI::new(region.right(), clamp_y), PointI::new(region.x - output.width, clamp_y), PointI::new(clamp_x, region.bottom())];
        for p in candidates {
            let r = RectI::new(p.x, p.y, output.width, output.height);
            if r.intersect(&home) == r && !r.intersects(&region) {
                return PlacementResult { position: p, overlaps_region: false };
            }
        }
        // 3. Bottom-right of the work area; the caller warns about the overlap.
        PlacementResult {
            position: PointI::new(home.x.max(home.right() - output.width), home.y.max(home.bottom() - output.height)),
            overlaps_region: true,
        }
    }
}

/// LINQ `MaxBy`: the first element with the largest key.
pub(crate) fn max_by_first<T: Copy, K: PartialOrd>(items: &[T], key: impl Fn(&T) -> K) -> T {
    let mut best = items[0];
    let mut best_key = key(&best);
    for it in &items[1..] {
        let k = key(it);
        if k > best_key {
            best = *it;
            best_key = k;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    fn placed(x: i32, y: i32) -> PlacementResult {
        PlacementResult { position: PointI::new(x, y), overlaps_region: false }
    }

    #[test]
    fn choose_prefers_other_monitor() {
        let r = OutputPlacement::choose(
            RectI::new(0, 0, 1920, 1040),
            &[RectI::new(0, 0, 1920, 1040), RectI::new(1920, 0, 2560, 1400)],
            SizeI::new(1920, 1040),
        );
        assert_eq!(placed(1920, 0), r);
    }

    #[test]
    fn choose_beside_region_on_same_monitor() {
        assert_eq!(
            placed(800, 100),
            OutputPlacement::choose(RectI::new(100, 100, 700, 500), &[RectI::new(0, 0, 1920, 1040)], SizeI::new(700, 500))
        );
    }

    #[test]
    fn choose_left_of_region_when_right_does_not_fit() {
        assert_eq!(
            placed(400, 100),
            OutputPlacement::choose(RectI::new(1100, 100, 700, 500), &[RectI::new(0, 0, 1920, 1040)], SizeI::new(700, 500))
        );
    }

    #[test]
    fn choose_single_monitor_full_region_flags_overlap() {
        let r = OutputPlacement::choose(RectI::new(0, 0, 1920, 1040), &[RectI::new(0, 0, 1920, 1040)], SizeI::new(1920, 1040));
        assert!(r.overlaps_region);
        assert_eq!(PointI::new(0, 0), r.position);
    }

    #[rstest]
    #[case(640, 360)]
    #[case(7680, 4320)]
    fn offscreen_right_of_every_monitor_touching_none(#[case] w: i32, #[case] h: i32) {
        let monitors = [RectI::new(-1920, 200, 1920, 1080), RectI::new(0, 0, 2560, 1440), RectI::new(2560, -300, 1080, 1920)];
        let p = OutputPlacement::offscreen(&monitors);
        assert_eq!(PointI::new(3640 + OutputPlacement::OFFSCREEN_MARGIN, -300), p);
        assert!(monitors.iter().all(|m| !RectI::new(p.x, p.y, w, h).intersects(m)));
    }

    #[test]
    fn keep_on_screen_leaves_a_window_that_fits() {
        assert_eq!(PointI::new(100, 100), OutputPlacement::keep_on_screen(RectI::new(100, 100, 800, 600), &[RectI::new(0, 0, 1920, 1040)]));
    }

    #[test]
    fn keep_on_screen_pulls_a_grown_window_back_inside_on_its_own_monitor() {
        let work = [RectI::new(0, 0, 1920, 1040), RectI::new(1920, 0, 2560, 1400)];
        assert_eq!(PointI::new(2556, 200), OutputPlacement::keep_on_screen(RectI::new(3000, 200, 1924, 1084), &work));
        assert_eq!(PointI::new(900, 0), OutputPlacement::keep_on_screen(RectI::new(1000, 300, 1020, 1084), &work[..1]));
    }

    #[test]
    fn keep_on_screen_too_big_for_the_work_area_aligns_top_left() {
        assert_eq!(PointI::new(0, 0), OutputPlacement::keep_on_screen(RectI::new(1000, 500, 1924, 1084), &[RectI::new(0, 0, 1920, 1040)]));
    }
}

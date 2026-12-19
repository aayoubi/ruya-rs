use super::{PointI, RectI, SizeI, area};

/// A monitor: its full bounds and the work area left over by the taskbar. Physical pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Display {
    pub bounds: RectI,
    pub work_area: RectI,
}

impl Display {
    pub const fn new(bounds: RectI, work_area: RectI) -> Self {
        Self { bounds, work_area }
    }
}

/// The display that holds most of `rect`, if any touches it. Ties keep the first (LINQ's stable
/// `OrderByDescending(...).FirstOrDefault()`).
pub(crate) fn display_holding_most(displays: &[Display], rect: RectI) -> Option<Display> {
    let mut best: Option<(Display, i64)> = None;
    for d in displays.iter().filter(|d| d.bounds.intersects(&rect)) {
        let a = area(d.bounds.intersect(&rect));
        if best.is_none_or(|(_, b)| a > b) {
            best = Some((*d, a));
        }
    }
    best.map(|(d, _)| d).filter(|d| d.bounds.width > 0)
}

/// Where the floating control panel goes. Physical pixels.
pub struct PanelPlacement;

impl PanelPlacement {
    pub const MARGIN: i32 = 16;

    /// The saved spot, pulled fully into the work area of the monitor holding most of the panel
    /// (taskbar included, so a panel dropped on the taskbar or past an edge is nudged back, not moved
    /// away). The bottom-right of the primary work area when there is no saved spot or no monitor
    /// under it.
    pub fn choose(saved: Option<PointI>, panel: SizeI, displays: &[Display], primary_work_area: RectI) -> PointI {
        if let Some(p) = saved {
            let rect = RectI::new(p.x, p.y, panel.width, panel.height);
            if let Some(best) = display_holding_most(displays, rect) {
                let a = best.work_area;
                // A panel larger than the work area keeps its top-left edge on screen.
                return PointI::new(p.x.min(a.right() - panel.width).max(a.x), p.y.min(a.bottom() - panel.height).max(a.y));
            }
        }
        PointI::new(primary_work_area.right() - panel.width - Self::MARGIN, primary_work_area.bottom() - panel.height - Self::MARGIN)
    }
}

impl PanelPlacement {
    /// Where a placed panel goes when its size changes (idle ⇄ sharing, content wrapping): it keeps
    /// its top-left, except that a panel sitting on the bottom margin of its work area (or lower)
    /// keeps its bottom and grows upward, so it never runs into the taskbar, and one on the right
    /// margin keeps its right edge. Then pulled into the work area as in [`choose`](Self::choose).
    pub fn resize(was: RectI, panel: SizeI, displays: &[Display], primary_work_area: RectI) -> PointI {
        let area = display_holding_most(displays, was).map(|d| d.work_area);
        let bottom_anchored = area.is_some_and(|a| was.bottom() >= a.bottom() - Self::MARGIN);
        let right_anchored = area.is_some_and(|a| was.right() >= a.right() - Self::MARGIN);
        let y = if bottom_anchored { was.bottom() - panel.height } else { was.y };
        let x = if right_anchored { was.right() - panel.width } else { was.x };
        Self::choose(Some(PointI::new(x, y)), panel, displays, primary_work_area)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY: Display = Display::new(RectI::new(0, 0, 1920, 1080), RectI::new(0, 0, 1920, 1040));
    const LEFT: Display = Display::new(RectI::new(-1600, 0, 1600, 900), RectI::new(-1600, 0, 1600, 860));
    const PANEL: SizeI = SizeI::new(300, 120);

    fn choose(saved: Option<(i32, i32)>, displays: &[Display]) -> PointI {
        PanelPlacement::choose(saved.map(|(x, y)| PointI::new(x, y)), PANEL, displays, PRIMARY.work_area)
    }

    #[test]
    fn no_saved_bottom_right_of_primary() {
        assert_eq!(PointI::new(1604, 904), choose(None, &[PRIMARY]));
    }

    #[test]
    fn saved_inside_kept() {
        assert_eq!(PointI::new(100, 100), choose(Some((100, 100)), &[PRIMARY]));
    }

    #[test]
    fn saved_on_second_monitor_kept() {
        assert_eq!(PointI::new(-1500, 40), choose(Some((-1500, 40)), &[PRIMARY, LEFT]));
    }

    #[test]
    fn saved_on_unplugged_monitor_falls_back() {
        assert_eq!(PointI::new(1604, 904), choose(Some((-1500, 40)), &[PRIMARY]));
    }

    #[test]
    fn saved_partly_off_screen_pulled_in() {
        assert_eq!(PointI::new(1620, 920), choose(Some((1800, 1000)), &[PRIMARY]));
    }

    #[test]
    fn saved_past_top_left_edge_pulled_in() {
        assert_eq!(PointI::new(0, 0), choose(Some((-10, -10)), &[PRIMARY]));
    }

    #[test]
    fn saved_over_taskbar_pulled_in() {
        assert_eq!(PointI::new(100, 920), choose(Some((100, 1050)), &[PRIMARY]));
    }

    #[test]
    fn saved_across_seam_goes_to_monitor_with_most_of_it() {
        assert_eq!(PointI::new(-300, 40), choose(Some((-250, 40)), &[PRIMARY, LEFT]));
    }

    #[test]
    fn resize_on_the_bottom_margin_grows_upward() {
        let was = RectI::new(1604, 904, 300, 120); // the default spot: bottom-right, 16 px margin
        let p = PanelPlacement::resize(was, SizeI::new(300, 200), &[PRIMARY], PRIMARY.work_area);
        assert_eq!(PointI::new(1604, 824), p);
    }

    #[test]
    fn resize_elsewhere_keeps_the_top_left() {
        let was = RectI::new(100, 100, 300, 120);
        assert_eq!(PointI::new(100, 100), PanelPlacement::resize(was, SizeI::new(300, 200), &[PRIMARY], PRIMARY.work_area));
    }

    #[test]
    fn resize_shrinking_on_the_bottom_margin_keeps_the_bottom() {
        let was = RectI::new(1604, 824, 300, 200);
        assert_eq!(PointI::new(1604, 904), PanelPlacement::resize(was, SizeI::new(300, 120), &[PRIMARY], PRIMARY.work_area));
    }

    #[test]
    fn resize_on_the_right_margin_keeps_the_right_edge() {
        let was = RectI::new(1644, 904, 260, 120); // bottom-right: the idle panel
        assert_eq!(PointI::new(1564, 824), PanelPlacement::resize(was, SizeI::new(340, 200), &[PRIMARY], PRIMARY.work_area));
        let was = RectI::new(1604, 100, 300, 120); // on the right margin, high up
        assert_eq!(PointI::new(1644, 100), PanelPlacement::resize(was, SizeI::new(260, 120), &[PRIMARY], PRIMARY.work_area));
    }
}

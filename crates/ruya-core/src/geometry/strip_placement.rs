use super::panel_placement::display_holding_most;
use super::{Display, PointI, RectI, SizeI};

/// Where the control panel's strip goes while sharing: flush to the right edge of a work area.
pub struct StripPlacement;

impl StripPlacement {
    /// The strip's top-left on the monitor holding most of `anchor` (the full panel's rect), or the
    /// primary work area when none does. `saved_top` None centres it; any top is pulled into the
    /// work area.
    pub fn choose(anchor: RectI, saved_top: Option<i32>, strip: SizeI, displays: &[Display], primary_work_area: RectI) -> PointI {
        let work = display_holding_most(displays, anchor).map_or(primary_work_area, |d| d.work_area);
        let top = saved_top.unwrap_or(work.y + (work.height - strip.height) / 2);
        PointI::new(work.right() - strip.width, work.y.max(top.min(work.bottom() - strip.height)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY: Display = Display::new(RectI::new(0, 0, 1920, 1080), RectI::new(0, 0, 1920, 1040));
    const LEFT: Display = Display::new(RectI::new(-1600, 0, 1600, 900), RectI::new(-1600, 0, 1600, 860));
    const STRIP: SizeI = SizeI::new(46, 200);
    const ON_PRIMARY: RectI = RectI::new(1500, 500, 300, 500);
    const ON_LEFT: RectI = RectI::new(-400, 40, 300, 500);

    fn choose(anchor: RectI, top: Option<i32>) -> PointI {
        StripPlacement::choose(anchor, top, STRIP, &[PRIMARY, LEFT], PRIMARY.work_area)
    }

    #[test]
    fn right_edge_of_primary_centred_when_no_saved_top() {
        assert_eq!(PointI::new(1874, 420), choose(ON_PRIMARY, None));
    }

    #[test]
    fn saved_top_kept() {
        assert_eq!(PointI::new(1874, 100), choose(ON_PRIMARY, Some(100)));
    }

    #[test]
    fn saved_top_past_bottom_clamped_above_taskbar() {
        assert_eq!(PointI::new(1874, 840), choose(ON_PRIMARY, Some(1000)));
    }

    #[test]
    fn saved_top_above_screen_clamped() {
        assert_eq!(PointI::new(1874, 0), choose(ON_PRIMARY, Some(-50)));
    }

    #[test]
    fn anchor_mostly_on_left_monitor_uses_its_right_edge() {
        assert_eq!(PointI::new(-46, 100), choose(ON_LEFT, Some(100)));
    }

    #[test]
    fn anchor_on_no_monitor_falls_back_to_primary() {
        assert_eq!(1874, choose(RectI::new(5000, 0, 300, 500), None).x);
    }

    #[test]
    fn saved_top_from_a_taller_monitor_clamped_to_this_one() {
        assert_eq!(PointI::new(-46, 660), choose(ON_LEFT, Some(1000)));
    }
}

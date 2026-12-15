use super::{PointI, RectI};
use crate::window::WindowId;

/// "Fit to window": which window the shared region should take the bounds of.
pub struct WindowFit;

impl WindowFit {
    /// The foreground window when it is one of `windows` (shareable, not ours); otherwise the
    /// front-most window under the region's centre. Windows are in z-order, front first.
    pub fn pick(foreground: Option<WindowId>, windows: &[(WindowId, RectI)], region: RectI) -> Option<RectI> {
        if let Some(&(_, b)) = windows.iter().find(|(h, _)| Some(*h) == foreground) {
            return Some(b);
        }
        let centre = PointI::new(region.x + region.width / 2, region.y + region.height / 2);
        windows.iter().find(|(_, b)| b.contains(centre)).map(|&(_, b)| b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGION: RectI = RectI::new(100, 100, 400, 300);
    const WINDOWS: [(WindowId, RectI); 3] = [
        (WindowId(1), RectI::new(0, 0, 300, 200)),
        (WindowId(2), RectI::new(200, 150, 800, 600)),
        (WindowId(3), RectI::new(0, 0, 1920, 1080)),
    ];

    #[test]
    fn foreground_is_the_current_window() {
        assert_eq!(Some(WINDOWS[2].1), WindowFit::pick(Some(WindowId(3)), &WINDOWS, REGION));
    }

    #[test]
    fn foreground_not_shareable_uses_the_front_window_under_the_region_centre() {
        assert_eq!(Some(WINDOWS[1].1), WindowFit::pick(Some(WindowId(99)), &WINDOWS, REGION));
        assert_eq!(Some(WINDOWS[1].1), WindowFit::pick(None, &WINDOWS, REGION));
    }

    #[test]
    fn nothing_under_the_region_returns_none() {
        assert_eq!(None, WindowFit::pick(None, &[(WindowId(1), RectI::new(0, 0, 10, 10))], REGION));
    }
}

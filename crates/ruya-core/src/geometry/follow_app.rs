use super::{CropInsets, RectI, area};
use crate::window::WindowId;

/// "Follow app": turns a region share into a share of the window it sits in, cropped to the same
/// area, so it follows the window and nothing on top of it leaks.
pub struct FollowApp;

impl FollowApp {
    /// How much of the region must lie on the window for it to count as that window's.
    pub const MIN_OVERLAP: f64 = 0.9;

    /// The front-most window under the region's centre and the insets that crop it to the region,
    /// when at least [`Self::MIN_OVERLAP`] of the region lies on it. Windows are in z-order, front first.
    pub fn suggest(windows: &[(WindowId, RectI)], region: RectI) -> Option<(WindowId, CropInsets)> {
        let &(hwnd, b) = windows.iter().find(|(_, b)| b.contains(region.center()))?;
        let on = region.intersect(&b);
        if (area(on) as f64) < Self::MIN_OVERLAP * region.width as f64 * region.height as f64 {
            return None;
        }
        Some((hwnd, CropInsets::new(on.x - b.x, on.y - b.y, b.right() - on.right(), b.bottom() - on.bottom())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDGE: RectI = RectI::new(100, 100, 1000, 800);
    const W11: WindowId = WindowId(11);
    const W22: WindowId = WindowId(22);

    #[test]
    fn region_inside_a_window_follows_it_cropped_to_the_same_area() {
        assert_eq!(Some((W11, CropInsets::new(50, 120, 650, 380))), FollowApp::suggest(&[(W11, EDGE)], RectI::new(150, 220, 300, 300)));
    }

    #[test]
    fn region_slightly_past_the_window_edge_cropped_to_the_window() {
        assert_eq!(Some((W11, CropInsets::new(0, 100, 600, 400))), FollowApp::suggest(&[(W11, EDGE)], RectI::new(84, 200, 416, 300)));
    }

    #[test]
    fn region_across_two_windows_no_suggestion() {
        assert_eq!(None, FollowApp::suggest(&[(W11, EDGE), (W22, RectI::new(1100, 100, 600, 800))], RectI::new(900, 200, 400, 300)));
    }

    #[test]
    fn front_most_window_under_the_centre_wins() {
        let s = FollowApp::suggest(&[(W22, RectI::new(200, 200, 400, 400)), (W11, EDGE)], RectI::new(250, 250, 200, 200));
        assert_eq!(Some(W22), s.map(|(h, _)| h));
    }

    #[test]
    fn nothing_under_the_region_no_suggestion() {
        assert_eq!(None, FollowApp::suggest(&[(W11, EDGE)], RectI::new(1500, 1500, 100, 100)));
    }
}

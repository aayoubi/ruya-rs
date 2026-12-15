use super::{PointI, RectI};

/// Which tiled windows cover which (desktop z-order), so a window's presenter overlays can leave out
/// the parts a tiled window in front hides: the presenter then sees what the audience sees, and
/// clicks there reach the front window.
pub struct TileStacking;

impl TileStacking {
    /// The rectangles of the windows in front of window `index` (lower `z_ranks`; 0 is topmost)
    /// that overlap it. A None rectangle (closed, not on screen) covers nothing and is covered by nothing.
    pub fn in_front(rects: &[Option<RectI>], z_ranks: &[i32], index: usize) -> Vec<RectI> {
        let Some(own) = rects[index] else { return Vec::new() };
        rects
            .iter()
            .enumerate()
            .filter(|&(i, r)| i != index && z_ranks[i] < z_ranks[index] && r.is_some_and(|r| r.intersects(&own)))
            .filter_map(|(_, r)| *r)
            .collect()
    }

    /// The parts of screen `occluders` inside an overlay placed at `placed`, in its own coordinates.
    pub fn local_holes(placed: RectI, occluders: &[RectI]) -> Vec<RectI> {
        occluders
            .iter()
            .map(|o| o.intersect(&placed))
            .filter(|part| !part.size().is_empty())
            .map(|part| part.offset(PointI::new(-placed.x, -placed.y)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: RectI = RectI::new(100, 100, 320, 240);
    const B: RectI = RectI::new(300, 200, 320, 240);
    const C: RectI = RectI::new(1000, 100, 200, 200);

    #[test]
    fn in_front_back_window_gets_the_front_windows_rect() {
        assert_eq!(vec![B], TileStacking::in_front(&[Some(A), Some(B)], &[1, 0], 0));
    }

    #[test]
    fn in_front_front_window_gets_nothing() {
        assert!(TileStacking::in_front(&[Some(A), Some(B)], &[1, 0], 1).is_empty());
    }

    #[test]
    fn in_front_swapped_ranks_swap() {
        assert!(TileStacking::in_front(&[Some(A), Some(B)], &[0, 1], 0).is_empty());
        assert_eq!(vec![A], TileStacking::in_front(&[Some(A), Some(B)], &[0, 1], 1));
    }

    #[test]
    fn in_front_non_overlapping_window_in_front_is_left_out() {
        assert!(TileStacking::in_front(&[Some(A), Some(C)], &[1, 0], 0).is_empty());
    }

    #[test]
    fn in_front_missing_rects_are_skipped() {
        assert!(TileStacking::in_front(&[Some(A), None], &[1, 0], 0).is_empty());
        assert!(TileStacking::in_front(&[None, Some(B)], &[1, 0], 0).is_empty());
    }

    #[test]
    fn in_front_three_windows_only_those_above() {
        assert_eq!(vec![B], TileStacking::in_front(&[Some(A), Some(B), Some(RectI::new(150, 150, 50, 50))], &[1, 0, 2], 0));
    }

    #[test]
    fn local_holes_translates_and_clips_to_the_overlay() {
        assert_eq!(vec![RectI::new(212, 112, 132, 152)], TileStacking::local_holes(RectI::new(88, 88, 344, 264), &[B]));
    }

    #[test]
    fn local_holes_occluder_outside_the_overlay_is_dropped() {
        assert!(TileStacking::local_holes(RectI::new(88, 88, 344, 264), &[C]).is_empty());
    }
}

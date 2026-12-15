use super::{PointI, RectI, RegionMath};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum FrameHit {
    None,
    Move,
    Left,
    Top,
    Right,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl FrameHit {
    pub(crate) fn has_left(self) -> bool {
        matches!(self, FrameHit::Left | FrameHit::TopLeft | FrameHit::BottomLeft)
    }
    pub(crate) fn has_right(self) -> bool {
        matches!(self, FrameHit::Right | FrameHit::TopRight | FrameHit::BottomRight)
    }
    pub(crate) fn has_top(self) -> bool {
        matches!(self, FrameHit::Top | FrameHit::TopLeft | FrameHit::TopRight)
    }
    pub(crate) fn has_bottom(self) -> bool {
        matches!(self, FrameHit::Bottom | FrameHit::BottomLeft | FrameHit::BottomRight)
    }
}

/// Hit-testing and dragging for the presenter-side frame.
pub struct FrameHitTest;

impl FrameHitTest {
    /// The grab band straddles each edge (±band/2). Corners win over edges and reach `band` pixels
    /// along each edge. The top edge (outside corners) moves the frame; the interior is
    /// click-through ([`FrameHit::None`]).
    pub fn hit_test(frame: RectI, p: PointI, band: i32) -> FrameHit {
        let h = band / 2;
        let in_x = p.x >= frame.x - h && p.x <= frame.right() + h;
        let in_y = p.y >= frame.y - h && p.y <= frame.bottom() + h;
        if !in_x || !in_y {
            return FrameHit::None;
        }
        let left = (p.x - frame.x).abs() <= h;
        let right = (p.x - frame.right()).abs() <= h;
        let top = (p.y - frame.y).abs() <= h;
        let bottom = (p.y - frame.bottom()).abs() <= h;
        let near_left = p.x - frame.x <= band;
        let near_right = frame.right() - p.x <= band;
        let near_top = p.y - frame.y <= band;
        let near_bottom = frame.bottom() - p.y <= band;
        if (top && near_left) || (left && near_top) {
            FrameHit::TopLeft
        } else if (top && near_right) || (right && near_top) {
            FrameHit::TopRight
        } else if (bottom && near_left) || (left && near_bottom) {
            FrameHit::BottomLeft
        } else if (bottom && near_right) || (right && near_bottom) {
            FrameHit::BottomRight
        } else if top {
            FrameHit::Move
        } else if left {
            FrameHit::Left
        } else if right {
            FrameHit::Right
        } else if bottom {
            FrameHit::Bottom
        } else {
            FrameHit::None
        }
    }

    /// Applies a drag from `start`; the opposite edge stays pinned at [`RegionMath::MIN_SIZE`].
    pub fn apply_drag(start: RectI, hit: FrameHit, delta: PointI) -> RectI {
        if hit == FrameHit::Move {
            return start.offset(delta);
        }
        let (mut l, mut t, mut r, mut b) = (start.x, start.y, start.right(), start.bottom());
        let min = RegionMath::MIN_SIZE;
        if hit.has_left() {
            l = (l + delta.x).min(r - min);
        }
        if hit.has_right() {
            r = (r + delta.x).max(l + min);
        }
        if hit.has_top() {
            t = (t + delta.y).min(b - min);
        }
        if hit.has_bottom() {
            b = (b + delta.y).max(t + min);
        }
        RectI::from_edges(l, t, r, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    const F: RectI = RectI::new(100, 100, 400, 300);

    #[rstest]
    #[case(100, 100, FrameHit::TopLeft)]
    #[case(500, 400, FrameHit::BottomRight)]
    #[case(498, 102, FrameHit::TopRight)]
    #[case(95, 405, FrameHit::BottomLeft)]
    #[case(300, 100, FrameHit::Move)]
    #[case(100, 250, FrameHit::Left)]
    #[case(500, 250, FrameHit::Right)]
    #[case(300, 400, FrameHit::Bottom)]
    #[case(300, 250, FrameHit::None)]
    #[case(10, 10, FrameHit::None)]
    fn hit_test(#[case] x: i32, #[case] y: i32, #[case] expected: FrameHit) {
        assert_eq!(expected, FrameHitTest::hit_test(F, PointI::new(x, y), 12));
    }

    #[test]
    fn apply_drag_resize_top_left_pins_bottom_right() {
        assert_eq!(RectI::new(120, 130, 380, 270), FrameHitTest::apply_drag(F, FrameHit::TopLeft, PointI::new(20, 30)));
    }

    #[test]
    fn apply_drag_move() {
        assert_eq!(RectI::new(90, 150, 400, 300), FrameHitTest::apply_drag(F, FrameHit::Move, PointI::new(-10, 50)));
    }

    #[test]
    fn apply_drag_resize_below_min_size_pins_opposite_edge() {
        assert_eq!(RectI::new(468, 100, 32, 300), FrameHitTest::apply_drag(F, FrameHit::Left, PointI::new(1000, 0)));
    }
}

use super::{FrameHit, RectI};

/// Frame edges snap to nearby window and screen edges while dragging.
pub struct SnapMath;

impl SnapMath {
    pub fn snap(r: RectI, hit: FrameHit, targets: &[RectI], threshold: i32) -> RectI {
        // Only edges of targets alongside the frame count, so a window far below doesn't pull it sideways.
        let xs: Vec<i32> =
            targets.iter().filter(|t| overlaps(t.y, t.bottom(), r.y, r.bottom(), threshold)).flat_map(|t| [t.x, t.right()]).collect();
        let ys: Vec<i32> =
            targets.iter().filter(|t| overlaps(t.x, t.right(), r.x, r.right(), threshold)).flat_map(|t| [t.y, t.bottom()]).collect();
        let (mut l, mut ri, mut tp, mut b) = (r.x, r.right(), r.y, r.bottom());
        if hit == FrameHit::Move {
            let dx = best(&[l, ri], &xs, threshold);
            let dy = best(&[tp, b], &ys, threshold);
            return RectI::new(r.x + dx, r.y + dy, r.width, r.height);
        }
        if hit.has_left() {
            l += best(&[l], &xs, threshold);
        }
        if hit.has_right() {
            ri += best(&[ri], &xs, threshold);
        }
        if hit.has_top() {
            tp += best(&[tp], &ys, threshold);
        }
        if hit.has_bottom() {
            b += best(&[b], &ys, threshold);
        }
        RectI::from_edges(l, tp, ri, b)
    }
}

fn overlaps(a0: i32, a1: i32, b0: i32, b1: i32, slack: i32) -> bool {
    a0 <= b1 + slack && b0 <= a1 + slack
}

/// The smallest shift (within the threshold) that puts one of the edges on a target edge; 0 if none.
/// Ties keep the first found, as in C#.
fn best(edges: &[i32], targets: &[i32], threshold: i32) -> i32 {
    let (mut best, mut best_abs) = (0, threshold + 1);
    for e in edges {
        for t in targets {
            let d = t - e;
            if d.abs() < best_abs {
                best = d;
                best_abs = d.abs();
            }
        }
    }
    if best_abs <= threshold { best } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIN: RectI = RectI::new(100, 100, 800, 600);
    const T: i32 = 12;

    #[test]
    fn move_snaps_nearest_edges() {
        assert_eq!(RectI::new(100, 100, 300, 200), SnapMath::snap(RectI::new(108, 95, 300, 200), FrameHit::Move, &[WIN], T));
    }

    #[test]
    fn move_right_edge_snaps_to_right_edge() {
        assert_eq!(RectI::new(600, 300, 300, 200), SnapMath::snap(RectI::new(606, 300, 300, 200), FrameHit::Move, &[WIN], T));
    }

    #[test]
    fn move_far_away_unchanged() {
        assert_eq!(RectI::new(300, 300, 200, 200), SnapMath::snap(RectI::new(300, 300, 200, 200), FrameHit::Move, &[WIN], T));
    }

    #[test]
    fn move_ignores_edges_of_windows_beside_it() {
        let below = RectI::new(100, 2000, 800, 600);
        assert_eq!(RectI::new(108, 300, 200, 200), SnapMath::snap(RectI::new(108, 300, 200, 200), FrameHit::Move, &[below], T));
    }

    #[test]
    fn resize_only_moves_dragged_edge() {
        assert_eq!(RectI::new(300, 300, 600, 200), SnapMath::snap(RectI::new(300, 300, 595, 200), FrameHit::Right, &[WIN], T));
    }

    #[test]
    fn resize_corner_snaps_both_dragged_edges() {
        assert_eq!(RectI::new(100, 100, 305, 196), SnapMath::snap(RectI::new(105, 96, 300, 200), FrameHit::TopLeft, &[WIN], T));
    }
}

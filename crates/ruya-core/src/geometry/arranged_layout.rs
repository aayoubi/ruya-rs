use std::collections::HashMap;

use super::{PointI, RectI, SizeI, TileLayout, area};
use crate::window::WindowId;

/// One picture of an arranged share: `origin` is the canvas's top-left on screen, `placed[i]` is
/// tile i's rectangle in canvas coordinates (not clipped: drawing clips it), and `back_to_front`
/// lists tile indices in drawing order (the front window last).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Arrangement {
    pub canvas: SizeI,
    pub origin: PointI,
    pub placed: Vec<RectI>,
    pub back_to_front: Vec<usize>,
}

/// Geometry of the "As arranged" tiled layout: windows drawn 1:1 where they sit on the desktop.
pub struct ArrangedLayout;

impl ArrangedLayout {
    /// The canvas is the union of the windows' (cropped) screen rectangles, clipped to `monitor`.
    /// `z_ranks`: 0 is topmost; equal ranks keep input order. None when nothing is on the monitor.
    pub fn arrange(screen_rects: &[RectI], z_ranks: &[i32], monitor: RectI) -> Option<Arrangement> {
        let union = screen_rects.iter().fold(RectI::default(), |u, r| u.union(r));
        let canvas = union.intersect(&monitor);
        if canvas.size().is_empty() {
            return None;
        }
        let origin = canvas.top_left();
        let placed = screen_rects.iter().map(|r| r.offset(PointI::new(-origin.x, -origin.y))).collect();
        let mut order: Vec<usize> = (0..screen_rects.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(z_ranks[i])); // stable
        Some(Arrangement { canvas: canvas.size(), origin, placed, back_to_front: order })
    }

    /// The monitor holding the largest part of every window, when it is the same one for all; otherwise None.
    pub fn common_monitor(screen_rects: &[RectI], monitors: &[RectI]) -> Option<usize> {
        let mut common: Option<usize> = None;
        for r in screen_rects {
            let mut best: Option<usize> = None;
            let mut best_area = 0i64;
            for (m, mon) in monitors.iter().enumerate() {
                let a = area(r.intersect(mon));
                if a > best_area {
                    best = Some(m);
                    best_area = a;
                }
            }
            let best = best?;
            if common.is_some_and(|c| c != best) {
                return None;
            }
            common = Some(best);
        }
        common
    }

    /// The size the output should have: the picture's while Live (the grid's canvas without an
    /// arrangement), else unchanged.
    pub fn output_size(live: bool, arranged: Option<&Arrangement>, current: SizeI) -> SizeI {
        if live { arranged.map_or(TileLayout::CANVAS, |a| a.canvas) } else { current }
    }
}

/// Each window's last rectangle that was on a monitor: a minimised window reports one far off-screen.
#[derive(Default, Debug)]
pub struct ArrangedRects {
    last: HashMap<WindowId, RectI>,
}

impl ArrangedRects {
    pub fn new() -> Self {
        Self::default()
    }

    /// The rectangle to place the window at: `rect` when it touches a monitor, else the last one
    /// that did. None when it is off every monitor and was never seen on one (minimised before): it
    /// is left out of the picture, like a closed window, rather than forcing the monitor fallback.
    pub fn update(&mut self, hwnd: WindowId, rect: RectI, monitors: &[RectI]) -> Option<RectI> {
        if monitors.iter().any(|m| m.intersects(&rect)) {
            self.last.insert(hwnd, rect);
            return Some(rect);
        }
        self.last.get(&hwnd).copied()
    }

    pub fn forget(&mut self, hwnd: WindowId) {
        self.last.remove(&hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY: RectI = RectI::new(0, 0, 1920, 1080);
    const RIGHT: RectI = RectI::new(1920, 0, 1920, 1080);
    const TWO: [RectI; 2] = [RectI::new(100, 100, 800, 600), RectI::new(500, 300, 900, 500)];
    const MINIMISED: RectI = RectI::new(-32000, -32000, 160, 28);
    const W1: WindowId = WindowId(1);

    #[test]
    fn arrange_two_overlapping_union_and_offsets() {
        let a = ArrangedLayout::arrange(&TWO, &[0, 1], PRIMARY).unwrap();
        assert_eq!(SizeI::new(1300, 700), a.canvas);
        assert_eq!(PointI::new(100, 100), a.origin);
        assert_eq!(vec![RectI::new(0, 0, 800, 600), RectI::new(400, 200, 900, 500)], a.placed);
        assert_eq!(vec![1, 0], a.back_to_front);
    }

    #[test]
    fn arrange_ranks_swapped_draw_order_swaps() {
        assert_eq!(vec![0, 1], ArrangedLayout::arrange(&TWO, &[1, 0], PRIMARY).unwrap().back_to_front);
    }

    #[test]
    fn arrange_equal_ranks_keep_input_order() {
        assert_eq!(vec![0, 1], ArrangedLayout::arrange(&TWO, &[0, 0], PRIMARY).unwrap().back_to_front);
    }

    #[test]
    fn arrange_partly_off_monitor_clips_canvas() {
        let a = ArrangedLayout::arrange(&[RectI::new(1500, 100, 800, 400), RectI::new(1000, 200, 400, 300)], &[0, 1], PRIMARY).unwrap();
        assert_eq!(SizeI::new(920, 400), a.canvas);
        assert_eq!(PointI::new(1000, 100), a.origin);
        assert_eq!(RectI::new(500, 0, 800, 400), a.placed[0]);
    }

    #[test]
    fn arrange_maximised_window_clips_to_monitor() {
        let a = ArrangedLayout::arrange(&[RectI::new(-8, -8, 1936, 1096), RectI::new(200, 200, 400, 300)], &[1, 0], PRIMARY).unwrap();
        assert_eq!(SizeI::new(1920, 1080), a.canvas);
        assert_eq!(PointI::new(0, 0), a.origin);
        assert_eq!(RectI::new(-8, -8, 1936, 1096), a.placed[0]);
    }

    #[test]
    fn arrange_negative_monitor_translates_from_canvas_origin() {
        let a = ArrangedLayout::arrange(
            &[RectI::new(-1800, 100, 600, 400), RectI::new(-1500, 300, 600, 400)],
            &[0, 1],
            RectI::new(-1920, 0, 1920, 1080),
        )
        .unwrap();
        assert_eq!(PointI::new(-1800, 100), a.origin);
        assert_eq!(vec![RectI::new(0, 0, 600, 400), RectI::new(300, 200, 600, 400)], a.placed);
    }

    #[test]
    fn arrange_all_outside_monitor_returns_none() {
        assert_eq!(None, ArrangedLayout::arrange(&[RectI::new(2000, 100, 400, 300), RectI::new(2500, 100, 400, 300)], &[0, 1], PRIMARY));
    }

    #[test]
    fn arrange_same_inputs_are_equal() {
        let r = [RectI::new(1, 2, 30, 40), RectI::new(5, 6, 70, 80)];
        assert_eq!(ArrangedLayout::arrange(&r, &[0, 1], PRIMARY), ArrangedLayout::arrange(&r, &[0, 1], PRIMARY));
    }

    #[test]
    fn common_monitor_same_monitor_returns_index() {
        assert_eq!(
            Some(1),
            ArrangedLayout::common_monitor(&[RectI::new(2000, 100, 400, 300), RectI::new(2500, 100, 400, 300)], &[PRIMARY, RIGHT])
        );
    }

    #[test]
    fn common_monitor_split_across_monitors_returns_none() {
        assert_eq!(
            None,
            ArrangedLayout::common_monitor(&[RectI::new(100, 100, 400, 300), RectI::new(2500, 100, 400, 300)], &[PRIMARY, RIGHT])
        );
    }

    #[test]
    fn common_monitor_straddling_window_largest_part_wins() {
        assert_eq!(
            Some(1),
            ArrangedLayout::common_monitor(&[RectI::new(1800, 100, 400, 300), RectI::new(2500, 100, 400, 300)], &[PRIMARY, RIGHT])
        );
    }

    #[test]
    fn common_monitor_window_on_no_monitor_returns_none() {
        assert_eq!(None, ArrangedLayout::common_monitor(&[RectI::new(100, 100, 400, 300), MINIMISED], &[PRIMARY, RIGHT]));
    }

    #[test]
    fn output_size_live_uses_arrangement_or_grid_canvas() {
        let a = ArrangedLayout::arrange(&TWO, &[0, 1], PRIMARY);
        assert_eq!(SizeI::new(1300, 700), ArrangedLayout::output_size(true, a.as_ref(), SizeI::new(1920, 1080)));
        assert_eq!(TileLayout::CANVAS, ArrangedLayout::output_size(true, None, SizeI::new(1300, 700)));
    }

    #[test]
    fn output_size_not_live_keeps_current() {
        let a = ArrangedLayout::arrange(&TWO, &[0, 1], PRIMARY);
        assert_eq!(SizeI::new(1920, 1080), ArrangedLayout::output_size(false, a.as_ref(), SizeI::new(1920, 1080)));
        assert_eq!(SizeI::new(1300, 700), ArrangedLayout::output_size(false, None, SizeI::new(1300, 700)));
    }

    #[test]
    fn arranged_rects_minimised_keeps_last_on_screen_rect() {
        let mut rects = ArrangedRects::new();
        assert_eq!(Some(RectI::new(100, 100, 400, 300)), rects.update(W1, RectI::new(100, 100, 400, 300), &[PRIMARY]));
        assert_eq!(Some(RectI::new(100, 100, 400, 300)), rects.update(W1, MINIMISED, &[PRIMARY]));
    }

    #[test]
    fn arranged_rects_off_screen_without_memory_is_left_out() {
        assert_eq!(None, ArrangedRects::new().update(W1, MINIMISED, &[PRIMARY]));
    }

    #[test]
    fn arranged_rects_forget_drops_memory() {
        let mut rects = ArrangedRects::new();
        rects.update(W1, RectI::new(100, 100, 400, 300), &[PRIMARY]);
        rects.forget(W1);
        assert_eq!(None, rects.update(W1, MINIMISED, &[PRIMARY]));
    }
}

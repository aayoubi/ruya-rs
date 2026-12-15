use super::{PointI, RectI, SizeI};

/// Lays 2–4 shared windows out in one output picture, in physical pixels.
pub struct TileLayout;

impl TileLayout {
    pub const CANVAS: SizeI = SizeI::new(1920, 1080);
    pub const GAP: i32 = 8;
    pub const MAX_TILES: usize = 4;

    /// Cells for `count` tiles. The gap is the outer margin and the spacing between cells. Two tiles
    /// sit side by side; three put two on top and one centred below; four form a 2×2 grid.
    ///
    /// Panics unless `count` is 2 to 4 (C# throws `ArgumentOutOfRangeException`).
    pub fn cells(count: usize, canvas: SizeI, gap: i32) -> Vec<RectI> {
        assert!((2..=Self::MAX_TILES).contains(&count), "a tile layout holds 2 to 4 windows, not {count}");
        if count == 2 {
            let cell_width = (canvas.width - 3 * gap) / 2;
            let cell_height = canvas.height - 2 * gap;
            return vec![RectI::new(gap, gap, cell_width, cell_height), RectI::new(gap + cell_width + gap, gap, cell_width, cell_height)];
        }
        let w = (canvas.width - 3 * gap) / 2;
        let h = (canvas.height - 3 * gap) / 2;
        let top = gap;
        let bottom = gap + h + gap;
        let mut grid = vec![RectI::new(gap, top, w, h), RectI::new(gap + w + gap, top, w, h)];
        if count == 3 {
            grid.push(RectI::new((canvas.width - w) / 2, bottom, w, h));
        } else {
            grid.push(RectI::new(gap, bottom, w, h));
            grid.push(RectI::new(gap + w + gap, bottom, w, h));
        }
        grid
    }

    /// The largest aspect-preserving rectangle for `content`, centred in `cell`. Scales up as well as down.
    pub fn fit(content: SizeI, cell: RectI) -> RectI {
        let scale = (cell.width as f64 / content.width as f64).min(cell.height as f64 / content.height as f64);
        // MidpointRounding.AwayFromZero, which is what f64::round does.
        let width = (content.width as f64 * scale).round() as i32;
        let height = (content.height as f64 * scale).round() as i32;
        RectI::new(cell.x + (cell.width - width) / 2, cell.y + (cell.height - height) / 2, width, height)
    }

    /// How much the content is scaled to fill its fitted rectangle horizontally (content width over fitted width).
    pub fn fx_scale(content: SizeI, cell: RectI) -> f32 {
        content.width as f32 / Self::fit(content, cell).width as f32
    }

    /// The index of the rectangle containing `p` with the lowest `z_rank` (0 is topmost), or None.
    pub fn pick(rects: &[RectI], z_rank: &[i32], p: PointI) -> Option<usize> {
        let mut best: Option<usize> = None;
        for (i, r) in rects.iter().enumerate() {
            if !r.contains(p) {
                continue;
            }
            if best.is_none_or(|b| z_rank[i] < z_rank[b]) {
                best = Some(i);
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[test]
    fn two_side_by_side() {
        assert_eq!(vec![RectI::new(8, 8, 948, 1064), RectI::new(964, 8, 948, 1064)], TileLayout::cells(2, TileLayout::CANVAS, 8));
    }

    #[test]
    fn three_two_on_top_one_centred_below() {
        assert_eq!(
            vec![RectI::new(8, 8, 948, 528), RectI::new(964, 8, 948, 528), RectI::new(486, 544, 948, 528)],
            TileLayout::cells(3, TileLayout::CANVAS, 8)
        );
    }

    #[test]
    fn four_corners() {
        assert_eq!(
            vec![RectI::new(8, 8, 948, 528), RectI::new(964, 8, 948, 528), RectI::new(8, 544, 948, 528), RectI::new(964, 544, 948, 528)],
            TileLayout::cells(4, TileLayout::CANVAS, 8)
        );
    }

    #[rstest]
    #[case(1)]
    #[case(5)]
    #[should_panic]
    fn out_of_range_throws(#[case] n: usize) {
        TileLayout::cells(n, TileLayout::CANVAS, 8);
    }

    #[test]
    fn fit_wide_height_bound() {
        assert_eq!(RectI::new(12, 8, 939, 528), TileLayout::fit(SizeI::new(1920, 1080), RectI::new(8, 8, 948, 528)));
    }

    #[test]
    fn fit_tall_pillarboxes() {
        assert_eq!(RectI::new(100, (1000 - 800) / 2, 400, 800), TileLayout::fit(SizeI::new(200, 400), RectI::new(100, 0, 400, 1000)));
    }

    #[test]
    fn fit_small_scales_up() {
        assert_eq!(RectI::new(0, 0, 400, 200), TileLayout::fit(SizeI::new(100, 50), RectI::new(0, 0, 400, 200)));
    }

    #[test]
    fn fx_scale_is_content_over_fitted() {
        assert_eq!(2.0, TileLayout::fx_scale(SizeI::new(800, 400), RectI::new(0, 0, 400, 400)));
    }

    #[test]
    fn pick_topmost_containing_wins() {
        assert_eq!(Some(1), TileLayout::pick(&[RectI::new(0, 0, 100, 100), RectI::new(50, 50, 100, 100)], &[1, 0], PointI::new(60, 60)));
    }

    #[test]
    fn pick_outside_is_none() {
        assert_eq!(None, TileLayout::pick(&[RectI::new(0, 0, 10, 10)], &[0], PointI::new(50, 50)));
    }
}

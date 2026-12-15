//! Rectangles, crops, placement and layout math (C#: `Ruya.Core/Geometry`). Physical pixels.
//!
//! JSON: these types are written the way C#'s System.Text.Json writes the records, computed
//! properties included (`right`, `bottom`, `topLeft`, `size`, `center`, `isEmpty`), so files stay
//! byte-compatible; reading ignores the computed ones.

mod arranged_layout;
mod follow_app;
mod frame_hit;
mod output_placement;
mod panel_placement;
mod preview_size;
mod rect;
mod region_math;
mod snap;
mod strip_placement;
mod tile_layout;
mod tile_stacking;
mod vec2;
mod window_fit;

pub use arranged_layout::{ArrangedLayout, ArrangedRects, Arrangement};
pub use follow_app::FollowApp;
pub use frame_hit::{FrameHit, FrameHitTest};
pub use output_placement::{OutputPlacement, PlacementResult};
pub use panel_placement::{Display, PanelPlacement};
pub use preview_size::PreviewSize;
pub use rect::{CropInsets, PointI, RectI, SizeI};
pub use region_math::{NudgeDirection, RegionMath};
pub use snap::SnapMath;
pub use strip_placement::StripPlacement;
pub use tile_layout::TileLayout;
pub use tile_stacking::TileStacking;
pub use vec2::Vec2;
pub use window_fit::WindowFit;

/// C#'s `Math.Clamp` for the cases the port needs. C# throws when `min > max`; this returns
/// `max` then, so a degenerate monitor can't crash Ruya.
pub(crate) fn clamp(v: i32, min: i32, max: i32) -> i32 {
    v.max(min).min(max)
}

/// `(long)r.Width * r.Height`.
pub(crate) fn area(r: RectI) -> i64 {
    r.width as i64 * r.height as i64
}

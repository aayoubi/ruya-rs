use std::ops::{Add, Sub};

use serde::ser::SerializeStruct;
use serde::{Deserialize, Serialize, Serializer};

/// A point in physical pixels.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PointI {
    pub x: i32,
    pub y: i32,
}

impl PointI {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

impl Add for PointI {
    type Output = PointI;
    fn add(self, o: PointI) -> PointI {
        PointI::new(self.x + o.x, self.y + o.y)
    }
}

impl Sub for PointI {
    type Output = PointI;
    fn sub(self, o: PointI) -> PointI {
        PointI::new(self.x - o.x, self.y - o.y)
    }
}

/// A size in physical pixels.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SizeI {
    pub width: i32,
    pub height: i32,
}

impl SizeI {
    pub const fn new(width: i32, height: i32) -> Self {
        Self { width, height }
    }

    pub fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }
}

impl Serialize for SizeI {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("SizeI", 3)?;
        st.serialize_field("width", &self.width)?;
        st.serialize_field("height", &self.height)?;
        st.serialize_field("isEmpty", &self.is_empty())?;
        st.end()
    }
}

/// An axis-aligned rectangle in physical pixels; right and bottom are exclusive.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RectI {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl RectI {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }

    pub const fn from_edges(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self::new(left, top, right - left, bottom - top)
    }

    pub fn right(&self) -> i32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.height
    }

    pub fn top_left(&self) -> PointI {
        PointI::new(self.x, self.y)
    }

    pub fn size(&self) -> SizeI {
        SizeI::new(self.width, self.height)
    }

    pub fn center(&self) -> PointI {
        PointI::new(self.x + self.width / 2, self.y + self.height / 2)
    }

    pub fn contains(&self, p: PointI) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }

    pub fn intersects(&self, o: &RectI) -> bool {
        !self.size().is_empty()
            && !o.size().is_empty()
            && self.x < o.right()
            && o.x < self.right()
            && self.y < o.bottom()
            && o.y < self.bottom()
    }

    /// The overlap, or an empty (all-zero) rectangle when the two don't intersect.
    pub fn intersect(&self, o: &RectI) -> RectI {
        if !self.intersects(o) {
            return RectI::default();
        }
        RectI::from_edges(self.x.max(o.x), self.y.max(o.y), self.right().min(o.right()), self.bottom().min(o.bottom()))
    }

    /// The smallest rectangle covering both; an empty one counts as nothing.
    pub fn union(&self, o: &RectI) -> RectI {
        if self.size().is_empty() {
            return *o;
        }
        if o.size().is_empty() {
            return *self;
        }
        RectI::from_edges(self.x.min(o.x), self.y.min(o.y), self.right().max(o.right()), self.bottom().max(o.bottom()))
    }

    pub fn offset(&self, d: PointI) -> RectI {
        RectI { x: self.x + d.x, y: self.y + d.y, ..*self }
    }
}

impl Serialize for RectI {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("RectI", 9)?;
        st.serialize_field("x", &self.x)?;
        st.serialize_field("y", &self.y)?;
        st.serialize_field("width", &self.width)?;
        st.serialize_field("height", &self.height)?;
        st.serialize_field("right", &self.right())?;
        st.serialize_field("bottom", &self.bottom())?;
        st.serialize_field("topLeft", &self.top_left())?;
        st.serialize_field("size", &self.size())?;
        st.serialize_field("center", &self.center())?;
        st.end()
    }
}

/// A crop as distances from the captured content's edges, so it follows window resizes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CropInsets {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl CropInsets {
    pub const NONE: CropInsets = CropInsets::new(0, 0, 0, 0);

    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }

    /// The crop rectangle inside content of the given size, or None when nothing is left.
    pub fn resolve(&self, content: SizeI) -> Option<RectI> {
        let w = content.width - self.left - self.right;
        let h = content.height - self.top - self.bottom;
        (w >= 1 && h >= 1).then(|| RectI::new(self.left, self.top, w, h))
    }

    pub fn from_rect(content: SizeI, crop: RectI) -> CropInsets {
        let c = crop.intersect(&RectI::new(0, 0, content.width, content.height));
        if c.size().is_empty() {
            return CropInsets::NONE;
        }
        CropInsets::new(c.x, c.y, content.width - c.right(), content.height - c.bottom())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // RectITests
    #[test]
    fn contains_is_half_open() {
        let r = RectI::new(10, 10, 100, 50);
        assert!(r.contains(PointI::new(10, 10)));
        assert!(!r.contains(PointI::new(110, 10)));
        assert!(!r.contains(PointI::new(10, 60)));
    }

    #[test]
    fn intersect_disjoint_is_empty() {
        assert!(RectI::new(0, 0, 10, 10).intersect(&RectI::new(20, 20, 5, 5)).size().is_empty());
    }

    #[test]
    fn intersect_overlap() {
        assert_eq!(RectI::new(5, 5, 5, 5), RectI::new(0, 0, 10, 10).intersect(&RectI::new(5, 5, 10, 10)));
    }

    #[test]
    fn intersects_touching_edges_is_false() {
        assert!(!RectI::new(0, 0, 10, 10).intersects(&RectI::new(10, 0, 10, 10)));
    }

    #[test]
    fn center_and_from_edges() {
        assert_eq!(PointI::new(60, 35), RectI::new(10, 10, 100, 50).center());
        assert_eq!(RectI::new(1, 2, 3, 4), RectI::from_edges(1, 2, 4, 6));
    }

    #[test]
    fn offset_and_point_arithmetic() {
        assert_eq!(RectI::new(15, 5, 10, 10), RectI::new(10, 10, 10, 10).offset(PointI::new(5, -5)));
        assert_eq!(PointI::new(3, 4), PointI::new(5, 7) - PointI::new(2, 3));
        assert_eq!(PointI::new(7, 10), PointI::new(5, 7) + PointI::new(2, 3));
    }

    #[test]
    fn union_covers_both() {
        assert_eq!(RectI::new(100, 100, 1300, 700), RectI::new(100, 100, 800, 600).union(&RectI::new(500, 300, 900, 500)));
    }

    #[test]
    fn union_with_empty_is_the_other() {
        assert_eq!(RectI::new(5, 5, 10, 10), RectI::default().union(&RectI::new(5, 5, 10, 10)));
    }

    // CropInsetsTests
    #[test]
    fn resolve_hides_url_bar() {
        assert_eq!(Some(RectI::new(0, 80, 1200, 720)), CropInsets::new(0, 80, 0, 0).resolve(SizeI::new(1200, 800)));
    }

    #[test]
    fn resolve_follows_resize() {
        assert_eq!(Some(RectI::new(10, 80, 1580, 1010)), CropInsets::new(10, 80, 10, 10).resolve(SizeI::new(1600, 1100)));
    }

    #[test]
    fn resolve_content_smaller_than_insets_returns_none() {
        assert_eq!(None, CropInsets::new(0, 80, 0, 0).resolve(SizeI::new(300, 60)));
    }

    #[test]
    fn resolve_exactly_consumed_returns_none() {
        assert_eq!(None, CropInsets::new(0, 80, 0, 20).resolve(SizeI::new(300, 100)));
    }

    #[test]
    fn none_returns_full_content() {
        assert_eq!(Some(RectI::new(0, 0, 640, 480)), CropInsets::NONE.resolve(SizeI::new(640, 480)));
    }

    #[test]
    fn from_rect_round_trips() {
        let c = CropInsets::from_rect(SizeI::new(1200, 800), RectI::new(20, 80, 1000, 600));
        assert_eq!(CropInsets::new(20, 80, 180, 120), c);
        assert_eq!(Some(RectI::new(20, 80, 1000, 600)), c.resolve(SizeI::new(1200, 800)));
    }

    #[test]
    fn from_rect_clamps_outside_crop() {
        assert_eq!(CropInsets::new(0, 0, 0, 0), CropInsets::from_rect(SizeI::new(100, 100), RectI::new(-10, -10, 200, 200)));
    }

    // JSON shape (System.Text.Json writes computed properties).
    #[test]
    fn rect_json_has_the_csharp_shape_and_reads_back() {
        let r = RectI::new(100, 200, 1280, 720);
        let j = serde_json::to_value(r).unwrap();
        assert_eq!(
            j,
            serde_json::json!({"x":100,"y":200,"width":1280,"height":720,"right":1380,"bottom":920,
                "topLeft":{"x":100,"y":200},"size":{"width":1280,"height":720,"isEmpty":false},"center":{"x":740,"y":560}})
        );
        assert_eq!(serde_json::from_value::<RectI>(j).unwrap(), r);
    }
}

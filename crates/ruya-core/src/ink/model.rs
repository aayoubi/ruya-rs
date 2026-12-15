use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::geometry::Vec2;

/// Drawing tools.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum InkTool {
    #[default]
    Pen,
    Line,
    Rectangle,
    Ellipse,
}

/// How a stroke looks; kept per stroke so a colour change doesn't recolour old ink.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct InkPen {
    pub tool: InkTool,
    /// Straight (not premultiplied) RGBA, 0–1.
    pub color_rgba: [f32; 4],
    pub width: f32,
}

/// One annotation in output-space pixels. Pen strokes are polylines; shapes are two points (start
/// and end corner, or line ends). Without a pen it is a freehand stroke in the default style.
#[derive(Clone, PartialEq, Debug)]
pub struct InkStroke {
    pub points: Arc<[Vec2]>,
    pub pen: Option<InkPen>,
}

impl InkStroke {
    pub fn new(points: impl Into<Arc<[Vec2]>>, pen: Option<InkPen>) -> Self {
        Self { points: points.into(), pen }
    }

    pub fn tool(&self) -> InkTool {
        self.pen.map_or(InkTool::Pen, |p| p.tool)
    }
}

/// In draw mode the modifier held when the drag starts picks the shape.
pub struct InkGesture;

impl InkGesture {
    /// Ctrl: rectangle, Shift: line, Alt: ellipse, none: pen. With several held, Ctrl wins, then Alt.
    pub fn tool_for(ctrl: bool, shift: bool, alt: bool) -> InkTool {
        if ctrl {
            InkTool::Rectangle
        } else if alt {
            InkTool::Ellipse
        } else if shift {
            InkTool::Line
        } else {
            InkTool::Pen
        }
    }
}

pub(crate) type Strokes = Arc<Vec<InkStroke>>;

/// A change of a model's finished strokes, for [`super::InkHistory`].
pub(crate) struct Commit {
    pub model: u64,
    pub before: Strokes,
    pub after: Strokes,
}

pub(crate) type Journal = Arc<Mutex<Vec<Commit>>>;

type Listener = Arc<dyn Fn() + Send + Sync>;

struct Inner {
    done: Strokes,
    current: Option<Vec<Vec2>>,
    pen: Option<InkPen>,
    revision: u64,
    journal: Option<Journal>,
}

/// Annotation strokes in output space. Written from the UI thread, read by the render thread via
/// [`InkModel::snapshot`]; all methods are thread-safe.
///
/// C# raised a `Committed` event that `InkHistory` subscribed to; here the history hands the
/// model a journal to append to (see [`super::InkHistory::keep`]).
pub struct InkModel {
    id: u64,
    inner: Mutex<Inner>,
    changed: Mutex<Option<Listener>>,
}

const MIN_SEGMENT: f32 = 1.0;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl Default for InkModel {
    fn default() -> Self {
        Self::new()
    }
}

impl InkModel {
    pub fn new() -> Self {
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            inner: Mutex::new(Inner { done: Arc::default(), current: None, pen: None, revision: 0, journal: None }),
            changed: Mutex::new(None),
        }
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Called (outside the lock) whenever the strokes change, to request a redraw.
    pub fn on_changed(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.changed.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(f));
    }

    fn raise_changed(&self) {
        let f = self.changed.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(f) = f {
            f();
        }
    }

    pub(crate) fn set_journal(&self, journal: Option<Journal>) {
        self.lock().journal = journal;
    }

    pub fn revision(&self) -> u64 {
        self.lock().revision
    }

    /// A stroke is being drawn (begin without end yet).
    pub fn is_stroking(&self) -> bool {
        self.lock().current.is_some()
    }

    pub fn begin(&self, p: Vec2, pen: Option<InkPen>) {
        {
            let mut g = self.lock();
            let before = g.done.clone();
            Self::finish(&mut g);
            g.pen = pen;
            g.current = Some(vec![p]);
            g.revision += 1;
            Self::record(&self.id, &mut g, before);
        }
        self.raise_changed();
    }

    pub fn add(&self, p: Vec2) {
        {
            let mut g = self.lock();
            let tool = g.pen.map_or(InkTool::Pen, |p| p.tool);
            let Some(cur) = g.current.as_mut() else { return };
            if tool != InkTool::Pen {
                // Shapes keep the start point and follow the pointer with the end point.
                if cur.len() == 2 && cur[1] == p {
                    return;
                }
                if cur.len() == 2 {
                    cur[1] = p;
                } else {
                    cur.push(p);
                }
            } else {
                if cur.last().is_some_and(|l| l.distance(p) < MIN_SEGMENT) {
                    return;
                }
                cur.push(p);
            }
            g.revision += 1;
        }
        self.raise_changed();
    }

    pub fn end(&self) {
        let mut g = self.lock();
        if g.current.is_none() {
            return;
        }
        let before = g.done.clone();
        Self::finish(&mut g);
        g.current = None;
        Self::record(&self.id, &mut g, before);
    }

    pub fn clear(&self) {
        {
            let mut g = self.lock();
            let before = std::mem::take(&mut g.done);
            g.current = None;
            g.revision += 1;
            if !before.is_empty() {
                Self::record(&self.id, &mut g, before);
            }
        }
        self.raise_changed();
    }

    /// Sets the finished strokes (undo/redo). Raises changed, records nothing.
    pub(crate) fn restore(&self, done: Strokes) {
        {
            let mut g = self.lock();
            g.done = done;
            g.revision += 1;
        }
        self.raise_changed();
    }

    /// All strokes, including the one being drawn.
    pub fn snapshot(&self) -> Vec<InkStroke> {
        let g = self.lock();
        let mut all = (*g.done).clone();
        if let Some(cur) = g.current.as_ref().filter(|c| !c.is_empty()) {
            all.push(InkStroke::new(cur.as_slice(), g.pen));
        }
        all
    }

    /// Moves the stroke being drawn into the finished ones, if it is worth keeping (a shape needs
    /// two points; a pen click is a dot).
    fn finish(g: &mut Inner) {
        let Some(cur) = g.current.as_ref().filter(|c| !c.is_empty()) else { return };
        if g.pen.is_some_and(|p| p.tool != InkTool::Pen) && cur.len() < 2 {
            return;
        }
        let stroke = InkStroke::new(cur.as_slice(), g.pen);
        Arc::make_mut(&mut g.done).push(stroke);
    }

    fn record(id: &u64, g: &mut Inner, before: Strokes) {
        if Arc::ptr_eq(&before, &g.done) {
            return;
        }
        if let Some(j) = &g.journal {
            j.lock().unwrap_or_else(|e| e.into_inner()).push(Commit { model: *id, before, after: g.done.clone() });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

    fn pen(t: InkTool) -> Option<InkPen> {
        Some(InkPen { tool: t, color_rgba: RED, width: 4.0 })
    }

    fn v(x: f32, y: f32) -> Vec2 {
        Vec2::new(x, y)
    }

    // InkModelTests
    #[test]
    fn add_drops_sub_pixel_points() {
        let m = InkModel::new();
        m.begin(v(0.0, 0.0), None);
        m.add(v(0.5, 0.0));
        m.add(v(2.0, 0.0));
        m.end();
        assert_eq!(2, m.snapshot()[0].points.len());
    }

    #[test]
    fn add_without_begin_ignored() {
        let m = InkModel::new();
        m.add(v(5.0, 5.0));
        assert!(m.snapshot().is_empty());
    }

    #[test]
    fn snapshot_includes_in_progress_stroke_and_is_immutable() {
        let m = InkModel::new();
        m.begin(v(0.0, 0.0), None);
        m.add(v(5.0, 5.0));
        let snap = m.snapshot();
        m.add(v(9.0, 9.0));
        assert_eq!(2, snap[0].points.len());
        assert_eq!(3, m.snapshot()[0].points.len());
    }

    #[test]
    fn multiple_strokes_kept_in_order() {
        let m = InkModel::new();
        m.begin(v(0.0, 0.0), None);
        m.end();
        m.begin(v(10.0, 10.0), None);
        m.end();
        assert_eq!(v(10.0, 10.0), m.snapshot()[1].points[0]);
    }

    #[test]
    fn clear_empties_and_bumps_revision_and_raises_changed() {
        let m = InkModel::new();
        m.begin(v(0.0, 0.0), None);
        m.end();
        let raised = Arc::new(AtomicUsize::new(0));
        let r2 = raised.clone();
        m.on_changed(move || {
            r2.fetch_add(1, Ordering::Relaxed);
        });
        let r = m.revision();
        m.clear();
        assert!(m.snapshot().is_empty());
        assert!(m.revision() > r);
        assert_eq!(1, raised.load(Ordering::Relaxed));
    }

    #[test]
    fn clear_during_stroke_drops_it_and_later_adds_ignored() {
        let m = InkModel::new();
        m.begin(v(0.0, 0.0), None);
        m.clear();
        m.add(v(9.0, 9.0));
        m.end();
        assert!(m.snapshot().is_empty());
    }

    // InkShapeTests
    #[test]
    fn shape_keeps_start_and_latest_point() {
        let m = InkModel::new();
        m.begin(v(0.0, 0.0), pen(InkTool::Rectangle));
        m.add(v(5.0, 5.0));
        m.add(v(10.0, 20.0));
        m.end();
        assert_eq!(&[v(0.0, 0.0), v(10.0, 20.0)][..], &*m.snapshot()[0].points);
    }

    #[test]
    fn shape_click_without_drag_is_dropped() {
        let m = InkModel::new();
        m.begin(v(3.0, 3.0), pen(InkTool::Ellipse));
        m.end();
        assert!(m.snapshot().is_empty());
    }

    #[test]
    fn pen_click_without_drag_is_a_dot() {
        let m = InkModel::new();
        m.begin(v(3.0, 3.0), pen(InkTool::Pen));
        m.end();
        assert_eq!(1, m.snapshot().len());
    }

    #[test]
    fn stroke_keeps_its_pen() {
        let m = InkModel::new();
        m.begin(v(0.0, 0.0), pen(InkTool::Line));
        m.add(v(9.0, 0.0));
        m.end();
        assert_eq!(pen(InkTool::Line), m.snapshot()[0].pen);
        assert_eq!(InkTool::Line, m.snapshot()[0].tool());
    }

    #[test]
    fn old_style_stroke_is_pen_with_default_look() {
        let m = InkModel::new();
        m.begin(v(0.0, 0.0), None);
        m.add(v(9.0, 0.0));
        m.end();
        assert_eq!(None, m.snapshot()[0].pen);
        assert_eq!(InkTool::Pen, m.snapshot()[0].tool());
    }

    #[rstest::rstest]
    #[case(false, false, false, InkTool::Pen)]
    #[case(true, false, false, InkTool::Rectangle)]
    #[case(false, true, false, InkTool::Line)]
    #[case(false, false, true, InkTool::Ellipse)]
    #[case(true, true, true, InkTool::Rectangle)]
    #[case(false, true, true, InkTool::Ellipse)]
    fn gesture_modifier_picks_the_shape(#[case] ctrl: bool, #[case] shift: bool, #[case] alt: bool, #[case] expected: InkTool) {
        assert_eq!(expected, InkGesture::tool_for(ctrl, shift, alt));
    }

    #[test]
    fn restore_raises_changed_not_committed() {
        let m = InkModel::new();
        let journal: Journal = Arc::default();
        m.set_journal(Some(journal.clone()));
        let changed = Arc::new(AtomicUsize::new(0));
        let c2 = changed.clone();
        m.on_changed(move || {
            c2.fetch_add(1, Ordering::Relaxed);
        });
        let rev = m.revision();
        m.restore(Arc::new(vec![InkStroke::new(vec![v(1.0, 1.0)], None)]));
        assert_eq!(1, changed.load(Ordering::Relaxed));
        assert!(journal.lock().unwrap().is_empty());
        assert!(m.revision() > rev);
        assert_eq!(1, m.snapshot().len());
    }
}

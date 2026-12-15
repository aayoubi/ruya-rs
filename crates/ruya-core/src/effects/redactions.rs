use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::geometry::Vec2;
use crate::window::WindowId;

/// An area the audience sees blurred, in output-space pixels.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct RedactBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl RedactBox {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self { x, y, width, height }
    }

    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.x && p.x < self.x + self.width && p.y >= self.y && p.y < self.y + self.height
    }

    pub fn between(a: Vec2, b: Vec2) -> RedactBox {
        RedactBox::new(a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs())
    }

    fn big_enough(&self) -> bool {
        self.width >= Redactions::MIN_SIZE && self.height >= Redactions::MIN_SIZE
    }
}

pub type Boxes = Arc<Vec<RedactBox>>;

#[derive(Default)]
struct Inner {
    boxes: Boxes,
    start: Option<Vec2>,
    end: Vec2,
}

type Listener = Arc<dyn Fn() + Send + Sync>;

/// Redacted areas. In redact mode a drag adds a box, blurred as soon as the drag starts; a click (a
/// drag shorter than [`Self::MIN_SIZE`]) on a box removes the top one. Thread-safe: the UI thread
/// edits, the render thread reads snapshots.
#[derive(Default)]
pub struct Redactions {
    inner: Mutex<Inner>,
    changed: Mutex<Option<Listener>>,
}

impl Redactions {
    pub const MIN_SIZE: f32 = 8.0;

    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn on_changed(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.changed.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(f));
    }

    fn raise_changed(&self) {
        let f = self.changed.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(f) = f {
            f();
        }
    }

    pub fn begin(&self, p: Vec2) {
        let mut g = self.lock();
        g.start = Some(p);
        g.end = p;
    }

    pub fn update(&self, p: Vec2) {
        {
            let mut g = self.lock();
            if g.start.is_none() {
                return;
            }
            g.end = p;
        }
        self.raise_changed();
    }

    pub fn end(&self) {
        {
            let mut g = self.lock();
            let Some(s) = g.start.take() else { return };
            let b = RedactBox::between(s, g.end);
            if b.big_enough() {
                Arc::make_mut(&mut g.boxes).push(b);
            } else if let Some(i) = g.boxes.iter().rposition(|x| x.contains(s)) {
                Arc::make_mut(&mut g.boxes).remove(i);
            }
        }
        self.raise_changed();
    }

    pub fn clear(&self) {
        {
            let mut g = self.lock();
            g.boxes = Arc::default();
            g.start = None;
        }
        self.raise_changed();
    }

    /// The finished boxes (not a drag in progress).
    pub fn boxes(&self) -> Boxes {
        self.lock().boxes.clone()
    }

    /// Replaces the boxes (and drops a drag in progress), so a hidden area stays hidden when its
    /// window moves to another pipeline.
    pub fn set(&self, boxes: Boxes) {
        {
            let mut g = self.lock();
            g.boxes = boxes;
            g.start = None;
        }
        self.raise_changed();
    }

    /// The boxes, plus the one being dragged (when it is big enough to count).
    pub fn snapshot(&self) -> Vec<RedactBox> {
        let g = self.lock();
        let mut all = (*g.boxes).clone();
        if let Some(s) = g.start {
            let b = RedactBox::between(s, g.end);
            if b.big_enough() {
                all.push(b);
            }
        }
        all
    }
}

/// The redaction boxes of each shared window, kept for a whole session: a window that leaves the
/// share (a tile unticked, tiling left for one window, a scene switch) gets its boxes back when it
/// returns, so a hidden secret never comes back unredacted. Thread-safe.
#[derive(Default)]
pub struct WindowRedactions {
    boxes: Mutex<HashMap<WindowId, Boxes>>,
}

impl WindowRedactions {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<WindowId, Boxes>> {
        self.boxes.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Remembers a window's finished boxes (none: forgets it). [`WindowId::NONE`] (a region) is ignored.
    pub fn remember(&self, window: WindowId, redactions: &Redactions) {
        if window.is_none() {
            return;
        }
        let boxes = redactions.boxes();
        let mut g = self.lock();
        if boxes.is_empty() {
            g.remove(&window);
        } else {
            g.insert(window, boxes);
        }
    }

    /// Gives a window's remembered boxes (none if never redacted) to `into`, replacing its own.
    pub fn restore(&self, window: WindowId, into: &Redactions) {
        let boxes = self.lock().get(&window).cloned().unwrap_or_default();
        into.set(boxes);
    }

    /// Adds a window's remembered boxes to `into`'s own (a single share switching to that window keeps
    /// the boxes it had and gains the window's). Nothing remembered: unchanged.
    pub fn merge(&self, window: WindowId, into: &Redactions) {
        let Some(stored) = self.lock().get(&window).cloned() else { return };
        let own = into.boxes();
        let added: Vec<RedactBox> = stored.iter().filter(|b| !own.contains(b)).copied().collect();
        if !added.is_empty() {
            let mut all = (*own).clone();
            all.extend(added);
            into.set(Arc::new(all));
        }
    }

    pub fn clear(&self) {
        self.lock().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn v(x: f32, y: f32) -> Vec2 {
        Vec2::new(x, y)
    }

    fn counter(r: &Redactions) -> Arc<AtomicUsize> {
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        r.on_changed(move || {
            n2.fetch_add(1, Ordering::Relaxed);
        });
        n
    }

    fn redact(r: &Redactions, b: RedactBox) {
        r.begin(v(b.x, b.y));
        r.update(v(b.x + b.width, b.y + b.height));
        r.end();
    }

    #[test]
    fn drag_adds_a_box_in_any_direction_shown_while_dragging() {
        let r = Redactions::new();
        let changes = counter(&r);
        r.begin(v(100.0, 80.0));
        r.update(v(40.0, 20.0));
        assert_eq!(vec![RedactBox::new(40.0, 20.0, 60.0, 60.0)], r.snapshot());
        r.end();
        assert_eq!(vec![RedactBox::new(40.0, 20.0, 60.0, 60.0)], r.snapshot());
        assert_eq!(2, changes.load(Ordering::Relaxed));
    }

    #[test]
    fn click_on_a_box_removes_the_top_one_click_elsewhere_does_nothing() {
        let r = Redactions::new();
        r.begin(v(0.0, 0.0));
        r.update(v(100.0, 100.0));
        r.end();
        r.begin(v(50.0, 50.0));
        r.update(v(150.0, 150.0));
        r.end();
        r.begin(v(300.0, 300.0));
        r.end();
        assert_eq!(2, r.snapshot().len());
        r.begin(v(75.0, 75.0));
        r.update(v(77.0, 76.0));
        r.end();
        assert_eq!(vec![RedactBox::new(0.0, 0.0, 100.0, 100.0)], r.snapshot());
    }

    #[test]
    fn clear_removes_everything() {
        let r = Redactions::new();
        r.begin(v(0.0, 0.0));
        r.update(v(100.0, 100.0));
        r.end();
        r.clear();
        assert!(r.snapshot().is_empty());
    }

    #[test]
    fn box_contains() {
        assert!(RedactBox::new(10.0, 10.0, 20.0, 20.0).contains(v(29.0, 11.0)));
    }

    #[test]
    fn restore_gives_a_window_its_remembered_boxes_replacing_those_there() {
        let store = WindowRedactions::new();
        let a = Redactions::new();
        redact(&a, RedactBox::new(0.0, 0.0, 100.0, 100.0));
        a.begin(v(200.0, 200.0));
        a.update(v(300.0, 260.0)); // still dragging: not remembered
        store.remember(WindowId(11), &a);
        let into = Redactions::new();
        redact(&into, RedactBox::new(500.0, 500.0, 100.0, 100.0));
        let changes = counter(&into);
        store.restore(WindowId(11), &into);
        assert_eq!(vec![RedactBox::new(0.0, 0.0, 100.0, 100.0)], into.snapshot());
        assert_eq!(1, changes.load(Ordering::Relaxed));
        a.end();
        assert_eq!(1, into.snapshot().len()); // a copy: later edits to the source don't reach it
    }

    #[test]
    fn boxes_stay_per_window_until_cleared() {
        let store = WindowRedactions::new();
        let a = Redactions::new();
        redact(&a, RedactBox::new(0.0, 0.0, 50.0, 50.0));
        let b = Redactions::new();
        redact(&b, RedactBox::new(10.0, 10.0, 40.0, 40.0));
        store.remember(WindowId(11), &a);
        store.remember(WindowId(22), &b);
        a.clear();
        let for_b = Redactions::new();
        store.restore(WindowId(22), &for_b);
        let for_a = Redactions::new();
        store.restore(WindowId(11), &for_a);
        let for_c = Redactions::new();
        redact(&for_c, RedactBox::new(1.0, 1.0, 20.0, 20.0));
        store.restore(WindowId(33), &for_c);
        assert_eq!(vec![RedactBox::new(10.0, 10.0, 40.0, 40.0)], for_b.snapshot());
        assert_eq!(vec![RedactBox::new(0.0, 0.0, 50.0, 50.0)], for_a.snapshot());
        assert!(for_c.snapshot().is_empty());
        store.clear();
        let after = Redactions::new();
        store.restore(WindowId(22), &after);
        assert!(after.snapshot().is_empty());
    }

    #[test]
    fn remember_with_no_boxes_forgets_the_window_and_ignores_no_window() {
        let store = WindowRedactions::new();
        let a = Redactions::new();
        redact(&a, RedactBox::new(0.0, 0.0, 50.0, 50.0));
        store.remember(WindowId(11), &a);
        store.remember(WindowId::NONE, &a);
        store.remember(WindowId(11), &Redactions::new());
        let for_a = Redactions::new();
        store.restore(WindowId(11), &for_a);
        let for_none = Redactions::new();
        store.restore(WindowId::NONE, &for_none);
        assert!(for_a.snapshot().is_empty());
        assert!(for_none.snapshot().is_empty());
    }

    #[test]
    fn merge_adds_a_windows_remembered_boxes_keeping_those_there() {
        let store = WindowRedactions::new();
        let b = Redactions::new();
        redact(&b, RedactBox::new(10.0, 10.0, 40.0, 40.0));
        redact(&b, RedactBox::new(0.0, 0.0, 20.0, 20.0));
        store.remember(WindowId(22), &b);
        let into = Redactions::new();
        redact(&into, RedactBox::new(0.0, 0.0, 20.0, 20.0));
        redact(&into, RedactBox::new(60.0, 60.0, 30.0, 30.0));
        store.merge(WindowId(22), &into);
        store.merge(WindowId(33), &into);
        assert_eq!(
            vec![RedactBox::new(0.0, 0.0, 20.0, 20.0), RedactBox::new(60.0, 60.0, 30.0, 30.0), RedactBox::new(10.0, 10.0, 40.0, 40.0)],
            into.snapshot()
        );
    }
}

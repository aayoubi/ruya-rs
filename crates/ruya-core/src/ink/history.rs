use std::sync::Arc;

use super::InkModel;
use super::model::{Commit, Journal, Strokes};

struct Part {
    model: Arc<InkModel>,
    before: Strokes,
    after: Strokes,
}

/// Undo/redo for the ink of a whole share: one time-ordered list of actions across every tile's
/// [`InkModel`]. An action is a finished stroke or a clear; it remembers each model's finished
/// strokes before and after, and undo restores them. Used from the UI thread only.
#[derive(Default)]
pub struct InkHistory {
    undo: Vec<Vec<Part>>,
    redo: Vec<Vec<Part>>,
    models: Vec<Arc<InkModel>>,
    journal: Journal,
}

impl InkHistory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn can_undo(&mut self) -> bool {
        self.collect();
        !self.undo.is_empty()
    }

    pub fn can_redo(&mut self) -> bool {
        self.collect();
        !self.redo.is_empty()
    }

    /// Follows exactly these models; parts of models no longer followed are dropped (a tile left).
    pub fn keep(&mut self, models: &[Arc<InkModel>]) {
        self.collect();
        for gone in self.models.iter().filter(|m| !models.iter().any(|k| Arc::ptr_eq(k, m))) {
            gone.set_journal(None);
        }
        self.models.retain(|m| models.iter().any(|k| Arc::ptr_eq(k, m)));
        for m in models {
            if !self.models.iter().any(|k| Arc::ptr_eq(k, m)) {
                m.set_journal(Some(self.journal.clone()));
                self.models.push(m.clone());
            }
        }
        let models = &self.models;
        for stack in [&mut self.undo, &mut self.redo] {
            for entry in stack.iter_mut() {
                entry.retain(|p| models.iter().any(|k| Arc::ptr_eq(k, &p.model)));
            }
            stack.retain(|e| !e.is_empty());
        }
    }

    /// Everything committed inside `action` becomes one step (Clear ink across tiles).
    pub fn batch(&mut self, action: impl FnOnce()) {
        self.collect();
        action();
        let parts = self.drain();
        if !parts.is_empty() {
            self.record(parts);
        }
    }

    /// Takes back the last action; false when there is none or a stroke is being drawn.
    pub fn undo(&mut self) -> bool {
        self.collect();
        if self.undo.is_empty() || self.models.iter().any(|m| m.is_stroking()) {
            return false;
        }
        let entry = self.undo.pop().expect("checked above");
        for p in entry.iter().rev() {
            p.model.restore(p.before.clone());
        }
        self.redo.push(entry);
        true
    }

    /// Does the last undone action again; false when there is none or a stroke is being drawn.
    pub fn redo(&mut self) -> bool {
        self.collect();
        if self.redo.is_empty() || self.models.iter().any(|m| m.is_stroking()) {
            return false;
        }
        let entry = self.redo.pop().expect("checked above");
        for p in &entry {
            p.model.restore(p.after.clone());
        }
        self.undo.push(entry);
        true
    }

    /// Forgets every step (a new target, or the share stopped); keeps following the same models.
    pub fn reset(&mut self) {
        self.drain();
        self.undo.clear();
        self.redo.clear();
    }

    /// Records each commit made since the last call as its own step, in time order.
    fn collect(&mut self) {
        for part in self.drain() {
            self.record(vec![part]);
        }
    }

    fn drain(&mut self) -> Vec<Part> {
        let commits: Vec<Commit> = std::mem::take(&mut *self.journal.lock().unwrap_or_else(|e| e.into_inner()));
        commits
            .into_iter()
            .filter_map(|c| {
                let model = self.models.iter().find(|m| m.id() == c.model)?.clone();
                Some(Part { model, before: c.before, after: c.after })
            })
            .collect()
    }

    fn record(&mut self, parts: Vec<Part>) {
        self.undo.push(parts);
        self.redo.clear();
    }
}

impl Drop for InkHistory {
    fn drop(&mut self) {
        for m in &self.models {
            m.set_journal(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Vec2;

    fn stroke(m: &InkModel, y: f32) {
        m.begin(Vec2::new(0.0, y), None);
        m.add(Vec2::new(10.0, y));
        m.end();
    }

    fn two() -> (InkHistory, Arc<InkModel>, Arc<InkModel>) {
        let a = Arc::new(InkModel::new());
        let b = Arc::new(InkModel::new());
        let mut h = InkHistory::new();
        h.keep(&[a.clone(), b.clone()]);
        (h, a, b)
    }

    #[test]
    fn undo_removes_last_stroke_redo_brings_it_back() {
        let (mut h, a, _) = two();
        stroke(&a, 0.0);
        stroke(&a, 5.0);
        assert!(h.undo());
        assert_eq!(1, a.snapshot().len());
        assert!(h.redo());
        assert_eq!(2, a.snapshot().len());
    }

    #[test]
    fn undo_follows_time_order_across_tiles() {
        let (mut h, a, b) = two();
        stroke(&a, 0.0);
        stroke(&b, 0.0);
        h.undo();
        assert_eq!(1, a.snapshot().len());
        assert!(b.snapshot().is_empty());
    }

    #[test]
    fn undo_clear_restores_every_tile() {
        let (mut h, a, b) = two();
        stroke(&a, 0.0);
        stroke(&b, 0.0);
        h.batch(|| {
            a.clear();
            b.clear();
        });
        assert!(h.undo());
        assert_eq!(1, a.snapshot().len());
        assert_eq!(1, b.snapshot().len());
        assert!(h.undo()); // the next step back is b's stroke, not the other half of the clear
        assert_eq!(1, a.snapshot().len());
        assert!(b.snapshot().is_empty());
    }

    #[test]
    fn clear_of_nothing_is_not_a_step() {
        let (mut h, a, _) = two();
        a.clear();
        assert!(!h.can_undo());
    }

    #[test]
    fn new_stroke_empties_redo() {
        let (mut h, a, _) = two();
        stroke(&a, 0.0);
        h.undo();
        stroke(&a, 5.0);
        assert!(!h.can_redo());
        assert!(!h.redo());
    }

    #[test]
    fn undo_while_stroking_does_nothing() {
        let (mut h, a, _) = two();
        stroke(&a, 0.0);
        a.begin(Vec2::new(0.0, 9.0), None);
        a.add(Vec2::new(4.0, 9.0));
        assert!(a.is_stroking());
        assert!(!h.undo());
        assert_eq!(2, a.snapshot().len());
        a.end();
        assert!(h.undo()); // the finished stroke went in
        assert_eq!(1, a.snapshot().len());
    }

    #[test]
    fn begin_finishing_an_unended_stroke_records_it() {
        let (mut h, a, _) = two();
        a.begin(Vec2::new(0.0, 0.0), None);
        a.add(Vec2::new(5.0, 0.0));
        a.begin(Vec2::new(0.0, 5.0), None);
        a.end();
        assert!(h.undo());
        assert!(h.undo());
        assert!(a.snapshot().is_empty());
    }

    #[test]
    fn keep_drops_removed_models() {
        let (mut h, a, b) = two();
        stroke(&a, 0.0);
        stroke(&b, 0.0);
        h.batch(|| {
            a.clear();
            b.clear();
        });
        h.keep(std::slice::from_ref(&b));
        assert!(h.undo());
        assert!(a.snapshot().is_empty());
        assert_eq!(1, b.snapshot().len());
        stroke(&a, 0.0); // no longer followed
        assert!(h.undo()); // b's own stroke
        assert!(b.snapshot().is_empty());
        assert!(!h.can_undo()); // a's first stroke entry held only a: dropped
    }

    #[test]
    fn empty_undo_redo_return_false() {
        let mut h = InkHistory::new();
        assert!(!h.undo());
        assert!(!h.redo());
    }

    #[test]
    fn reset_forgets_everything() {
        let (mut h, a, _) = two();
        stroke(&a, 0.0);
        stroke(&a, 0.0);
        h.undo();
        h.reset();
        assert!(!h.can_undo());
        assert!(!h.can_redo());
        stroke(&a, 0.0); // still followed after a reset
        assert!(h.can_undo());
    }
}

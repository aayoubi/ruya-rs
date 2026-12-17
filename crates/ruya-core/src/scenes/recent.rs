//! The windows the presenter brought to the front, most recent first, so the panel's window list
//! leads with them (C#: `RecentWindows`). Windows not seen since Ruya started keep their z-order
//! after those.

use crate::scenes::WindowCandidate;
use crate::window::WindowId;

#[derive(Debug, Default, Clone)]
pub struct RecentWindows {
    /// Front = most recent.
    recent: Vec<WindowId>,
}

impl RecentWindows {
    pub const CAPACITY: usize = 64;

    pub fn new() -> Self {
        Self::default()
    }

    /// The window came to the front.
    pub fn touch(&mut self, w: WindowId) {
        self.recent.retain(|r| *r != w);
        self.recent.insert(0, w);
        self.recent.truncate(Self::CAPACITY);
    }

    /// The candidates used most recently first, then the rest in the order given (z-order).
    /// Closed windows are simply not among the candidates.
    pub fn order(&self, mut candidates: Vec<WindowCandidate>) -> Vec<WindowCandidate> {
        // A stable sort: untouched windows (rank CAPACITY) keep their given order.
        candidates.sort_by_key(|c| self.recent.iter().position(|r| *r == c.hwnd).unwrap_or(Self::CAPACITY));
        candidates
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(r: &RecentWindows, given: &[isize]) -> Vec<isize> {
        let c = given.iter().map(|&h| WindowCandidate::new(WindowId(h), "a.exe", "Cls", &format!("w{h}"))).collect();
        r.order(c).into_iter().map(|c| c.hwnd.0).collect()
    }

    fn touched(hs: &[isize]) -> RecentWindows {
        let mut r = RecentWindows::new();
        for &h in hs {
            r.touch(WindowId(h));
        }
        r
    }

    #[test]
    fn untouched_keeps_given_order() {
        assert_eq!(vec![1, 2, 3], order(&RecentWindows::new(), &[1, 2, 3]));
    }

    #[test]
    fn most_recent_first_then_the_rest() {
        assert_eq!(vec![2, 3, 1, 4], order(&touched(&[3, 2]), &[1, 2, 3, 4]));
    }

    #[test]
    fn minimized_recent_window_stays_first() {
        // A minimized window sits at the bottom of the z-order; having been used last still puts it first.
        assert_eq!(vec![5, 1, 2], order(&touched(&[5]), &[1, 2, 5]));
    }

    #[test]
    fn touch_again_moves_to_front_once() {
        assert_eq!(vec![1, 2], order(&touched(&[1, 2, 1]), &[1, 2]));
    }

    #[test]
    fn closed_windows_are_ignored() {
        assert_eq!(vec![1, 2], order(&touched(&[9, 1]), &[1, 2]));
    }

    #[test]
    fn remembers_at_most_64() {
        let all: Vec<isize> = (1..=RecentWindows::CAPACITY as isize + 1).collect();
        assert_eq!(vec![2, 1], order(&touched(&all), &[1, 2])); // 1 was dropped, 2 is still remembered
    }
}

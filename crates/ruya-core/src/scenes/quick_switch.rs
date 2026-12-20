use std::collections::HashMap;

use crate::geometry::{CropInsets, RectI};
use crate::window::WindowId;

/// Something picked for quick switching: a window, or a whole screen (its bounds).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SwitchItem {
    Window(WindowId),
    Screen(RectI),
}

impl SwitchItem {
    pub fn window(&self) -> Option<WindowId> {
        match self {
            SwitchItem::Window(h) => Some(*h),
            SwitchItem::Screen(_) => None,
        }
    }
}

/// The windows and screens picked in the panel's lists, shown as one-click chips. Kept for as long as
/// Ruya runs; window handles don't survive a restart. Remembers each window's crop so switching back
/// to it shows the same area. Also keeps the last region shared (only one), as its own chip.
#[derive(Default, Debug)]
pub struct QuickSwitch {
    items: Vec<SwitchItem>,
    crops: HashMap<WindowId, CropInsets>,
    region: Option<RectI>,
}

impl QuickSwitch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn items(&self) -> &[SwitchItem] {
        &self.items
    }

    /// The last region shared, for one-click switching back. Not in [`Self::items`]: lists, "Share
    /// selected" and tiling deal in windows and screens only.
    pub fn region(&self) -> Option<RectI> {
        self.region
    }

    /// Replaces the remembered region. A whole screen is not a region (screens have their own chips).
    pub fn remember_region(&mut self, region: RectI, screens: &[RectI]) {
        if !screens.contains(&region) {
            self.region = Some(region);
        }
    }

    pub fn forget_region(&mut self) {
        self.region = None;
    }

    pub fn contains(&self, item: &SwitchItem) -> bool {
        self.items.contains(item)
    }

    /// Moves the item at `from` to `to` (dragging a chip); out-of-range indexes change nothing.
    pub fn move_item(&mut self, from: usize, to: usize) {
        if from < self.items.len() && to < self.items.len() && from != to {
            let item = self.items.remove(from);
            self.items.insert(to, item);
        }
    }

    /// Adds the item at the end, or removes it. True when it is now in the list.
    pub fn toggle(&mut self, item: SwitchItem) -> bool {
        if let Some(i) = self.items.iter().position(|x| *x == item) {
            self.items.remove(i);
            return false;
        }
        self.items.push(item);
        true
    }

    /// Drops closed windows, unplugged screens and a region left on no screen. True when anything
    /// was dropped.
    pub fn prune(&mut self, window_alive: impl Fn(WindowId) -> bool, screens: &[RectI]) -> bool {
        let before = self.items.len();
        self.items.retain(|i| match i {
            SwitchItem::Screen(b) => screens.contains(b),
            SwitchItem::Window(h) => window_alive(*h),
        });
        let mut removed = before - self.items.len();
        if let Some(r) = self.region
            && !screens.iter().any(|s| s.intersects(&r))
        {
            self.region = None;
            removed += 1;
        }
        self.crops.retain(|h, _| window_alive(*h));
        removed > 0
    }

    pub fn remember_crop(&mut self, hwnd: WindowId, insets: CropInsets) {
        self.crops.insert(hwnd, insets);
    }

    pub fn crop_for(&self, hwnd: WindowId) -> CropInsets {
        self.crops.get(&hwnd).copied().unwrap_or(CropInsets::NONE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDGE: SwitchItem = SwitchItem::Window(WindowId(11));
    const CODE: SwitchItem = SwitchItem::Window(WindowId(22));
    const SCREEN2: SwitchItem = SwitchItem::Screen(RectI::new(0, 0, 2560, 1440));
    const MAIN: RectI = RectI::new(0, 0, 2560, 1440);

    #[test]
    fn toggle_adds_in_pick_order_and_removes() {
        let mut q = QuickSwitch::new();
        assert!(q.toggle(EDGE));
        assert!(q.toggle(SCREEN2));
        assert!(q.toggle(CODE));
        assert_eq!(&[EDGE, SCREEN2, CODE], q.items());
        assert!(!q.toggle(SCREEN2));
        assert_eq!(&[EDGE, CODE], q.items());
        assert!(q.contains(&CODE));
        assert!(!q.contains(&SCREEN2));
    }

    #[test]
    fn prune_drops_closed_windows_and_unplugged_screens() {
        let mut q = QuickSwitch::new();
        q.toggle(EDGE);
        q.toggle(CODE);
        q.toggle(SCREEN2);
        assert!(q.prune(|h| h == WindowId(22), &[RectI::new(-1920, 0, 1920, 1080)]));
        assert_eq!(&[CODE], q.items());
        assert!(!q.prune(|_| true, &[]));
    }

    #[test]
    fn crop_remembered_per_window_none_until_then() {
        let mut q = QuickSwitch::new();
        assert_eq!(CropInsets::NONE, q.crop_for(WindowId(11)));
        q.remember_crop(WindowId(11), CropInsets::new(0, 80, 0, 0));
        assert_eq!(CropInsets::new(0, 80, 0, 0), q.crop_for(WindowId(11)));
        assert_eq!(CropInsets::NONE, q.crop_for(WindowId(22)));
    }

    #[test]
    fn region_keeps_only_the_last_one_and_stays_out_of_the_items() {
        let mut q = QuickSwitch::new();
        assert_eq!(None, q.region());
        q.remember_region(RectI::new(100, 100, 800, 600), &[MAIN]);
        q.remember_region(RectI::new(200, 150, 640, 360), &[MAIN]);
        assert_eq!(Some(RectI::new(200, 150, 640, 360)), q.region());
        assert!(q.items().is_empty());
    }

    #[test]
    fn region_a_whole_screen_is_not_a_region() {
        let mut q = QuickSwitch::new();
        q.remember_region(RectI::new(100, 100, 800, 600), &[MAIN]);
        q.remember_region(MAIN, &[MAIN]);
        assert_eq!(Some(RectI::new(100, 100, 800, 600)), q.region());
    }

    #[test]
    fn region_forgotten_on_right_click() {
        let mut q = QuickSwitch::new();
        q.remember_region(RectI::new(100, 100, 800, 600), &[MAIN]);
        q.forget_region();
        assert_eq!(None, q.region());
    }

    #[test]
    fn prune_drops_a_region_on_an_unplugged_screen() {
        let mut q = QuickSwitch::new();
        let left = RectI::new(-1920, 0, 1920, 1080);
        q.remember_region(RectI::new(-1000, 100, 800, 600), &[MAIN, left]);
        assert!(!q.prune(|_| true, &[MAIN, left]));
        assert!(q.region().is_some());
        assert!(q.prune(|_| true, &[MAIN]));
        assert_eq!(None, q.region());
    }

    #[test]
    fn a_dragged_chip_moves_to_where_it_is_dropped() {
        let (a, b, c) = (SwitchItem::Window(WindowId(1)), SwitchItem::Window(WindowId(2)), SwitchItem::Window(WindowId(3)));
        let mut q = QuickSwitch::new();
        for i in [a, b, c] {
            q.toggle(i);
        }
        q.move_item(0, 2);
        assert_eq!(q.items(), [b, c, a]);
        q.move_item(2, 0);
        assert_eq!(q.items(), [a, b, c]);
        q.move_item(1, 9);
        assert_eq!(q.items(), [a, b, c]);
    }
}

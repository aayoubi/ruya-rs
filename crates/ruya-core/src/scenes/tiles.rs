use super::SwitchItem;
use crate::geometry::TileLayout;
use crate::window::WindowId;

/// What the panel's Tile button offers for the ticked windows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TileButton {
    /// Fewer than two windows ticked.
    Hidden,
    Enabled,
    /// More than [`TileLayout::MAX_TILES`] windows ticked: shown, but disabled.
    TooMany,
}

/// The panel's ticks (quick-switch picks) as tiling input.
pub struct TilePicks;

impl TilePicks {
    /// The ticked windows, in tick order. Ticked screens are ignored.
    pub fn windows(picks: &[SwitchItem]) -> Vec<WindowId> {
        let mut out: Vec<WindowId> = Vec::new();
        for h in picks.iter().filter_map(SwitchItem::window) {
            if !out.contains(&h) {
                out.push(h);
            }
        }
        out
    }

    pub fn button(ticked_windows: usize) -> TileButton {
        if ticked_windows < 2 {
            TileButton::Hidden
        } else if ticked_windows <= TileLayout::MAX_TILES {
            TileButton::Enabled
        } else {
            TileButton::TooMany
        }
    }

    /// While tiled, a window was ticked (added at the end) or unticked (removed): the tiled windows
    /// after it, or None when that would be a fifth tile (refused). A window is never tiled twice.
    /// Closed windows (`alive` false) drop out and don't count toward the cap.
    pub fn after_tick(tiled: &[WindowId], hwnd: WindowId, ticked: bool, alive: Option<&dyn Fn(WindowId) -> bool>) -> Option<Vec<WindowId>> {
        let tiled: Vec<WindowId> = tiled.iter().copied().filter(|h| alive.is_none_or(|a| a(*h))).collect();
        if !ticked {
            return Some(tiled.into_iter().filter(|h| *h != hwnd).collect());
        }
        if tiled.contains(&hwnd) {
            return Some(tiled);
        }
        if tiled.len() >= TileLayout::MAX_TILES {
            return None;
        }
        let mut out = tiled;
        out.push(hwnd);
        Some(out)
    }
}

/// The windows picked to be tiled into one shared picture, in the order they were picked. Kept for
/// as long as Ruya runs; window handles don't survive a restart.
#[derive(Default, Debug)]
pub struct TileSet {
    windows: Vec<WindowId>,
}

impl TileSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn windows(&self) -> &[WindowId] {
        &self.windows
    }

    pub fn len(&self) -> usize {
        self.windows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    /// Tiling needs two to four windows.
    pub fn can_tile(&self) -> bool {
        (2..=TileLayout::MAX_TILES).contains(&self.len())
    }

    /// Replaces the set, keeping the given order. False and unchanged when there are more than
    /// [`TileLayout::MAX_TILES`].
    pub fn try_set(&mut self, ordered: &[WindowId]) -> bool {
        if ordered.len() > TileLayout::MAX_TILES {
            return false;
        }
        self.windows = ordered.to_vec();
        true
    }

    /// Drops windows that are no longer alive, keeping the order. True when anything was dropped.
    pub fn prune(&mut self, alive: impl Fn(WindowId) -> bool) -> bool {
        let before = self.windows.len();
        self.windows.retain(|h| alive(*h));
        self.windows.len() != before
    }

    pub fn clear(&mut self) {
        self.windows.clear();
    }
}

/// What is shared now, as far as adding a window to it goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SharedKind {
    Window,
    Tiled,
    RegionOrScreen,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FrontAppResult {
    /// Share these windows tiled, in this order.
    TileWindows(Vec<WindowId>),
    /// Nothing changes; tell the presenter why.
    Refuse(&'static str),
}

/// The "add the app in front" hotkey: tiles the foreground window with what is shared.
pub struct FrontAppAdd;

impl FrontAppAdd {
    /// `shared`: the shared window (\[W\]) or the tiled windows in order; empty for a region or screen.
    /// `front_shareable`: whether the window list would offer `front`.
    pub fn decide(kind: SharedKind, shared: &[WindowId], front: WindowId, front_shareable: bool) -> FrontAppResult {
        use FrontAppResult::Refuse;
        if !front_shareable {
            return Refuse("Bring the app you want to add to the front first");
        }
        if kind == SharedKind::RegionOrScreen {
            return Refuse("Adding works when sharing windows");
        }
        if shared.contains(&front) {
            return Refuse(if kind == SharedKind::Window { "Already sharing this window" } else { "Already in the share" });
        }
        match TilePicks::after_tick(shared, front, true, None) {
            Some(tiles) => FrontAppResult::TileWindows(tiles),
            None => Refuse("Tile up to 4 windows"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::RectI;
    use rstest::rstest;

    fn w(ids: &[isize]) -> Vec<WindowId> {
        ids.iter().map(|&i| WindowId(i)).collect()
    }

    #[test]
    fn windows_in_tick_order_screens_ignored() {
        let picks = [
            SwitchItem::Window(WindowId(30)),
            SwitchItem::Screen(RectI::new(0, 0, 1920, 1080)),
            SwitchItem::Window(WindowId(10)),
            SwitchItem::Window(WindowId(20)),
        ];
        assert_eq!(w(&[30, 10, 20]), TilePicks::windows(&picks));
    }

    #[rstest]
    #[case(0, TileButton::Hidden)]
    #[case(1, TileButton::Hidden)]
    #[case(2, TileButton::Enabled)]
    #[case(4, TileButton::Enabled)]
    #[case(5, TileButton::TooMany)]
    fn button_shows_from_two_disabled_past_four(#[case] ticked: usize, #[case] expected: TileButton) {
        assert_eq!(expected, TilePicks::button(ticked));
    }

    fn after(tiled: &[isize], h: isize, ticked: bool) -> Option<Vec<WindowId>> {
        TilePicks::after_tick(&w(tiled), WindowId(h), ticked, None)
    }

    #[test]
    fn after_tick_adds_at_the_end() {
        assert_eq!(Some(w(&[1, 2, 3])), after(&[1, 2], 3, true));
    }

    #[test]
    fn after_tick_fifth_refused() {
        assert_eq!(None, after(&[1, 2, 3, 4], 5, true));
    }

    #[test]
    fn after_tick_untick_removes_keeps_order() {
        assert_eq!(Some(w(&[1, 3])), after(&[1, 2, 3], 2, false));
        assert_eq!(Some(w(&[3])), after(&[1, 3], 1, false));
    }

    #[test]
    fn after_tick_window_not_in_the_tiling_no_duplicate_no_change() {
        assert_eq!(Some(w(&[1, 2])), after(&[1, 2], 2, true));
        assert_eq!(Some(w(&[1, 2])), after(&[1, 2], 9, false));
        assert_eq!(Some(w(&[1, 2, 3, 4])), after(&[1, 2, 3, 4], 4, true));
    }

    #[test]
    fn after_tick_closed_windows_dont_count_toward_the_cap() {
        let not_3_or_4 = |h: WindowId| !matches!(h.0, 3 | 4);
        assert_eq!(Some(w(&[1, 2, 5])), TilePicks::after_tick(&w(&[1, 2, 3, 4]), WindowId(5), true, Some(&not_3_or_4)));
        let only_5 = |h: WindowId| h.0 == 5;
        assert_eq!(Some(w(&[5])), TilePicks::after_tick(&w(&[1, 2, 3, 4]), WindowId(5), true, Some(&only_5)));
        let not_3 = |h: WindowId| h.0 != 3;
        assert_eq!(Some(w(&[2])), TilePicks::after_tick(&w(&[1, 2, 3]), WindowId(1), false, Some(&not_3)));
    }

    #[test]
    fn try_set_keeps_order() {
        let mut set = TileSet::new();
        assert!(set.try_set(&w(&[3, 1, 2])));
        assert_eq!(&w(&[3, 1, 2]), set.windows());
        assert_eq!(3, set.len());
    }

    #[test]
    fn try_set_five_refused_unchanged() {
        let mut set = TileSet::new();
        set.try_set(&w(&[3, 1]));
        assert!(!set.try_set(&w(&[1, 2, 3, 4, 5])));
        assert_eq!(&w(&[3, 1]), set.windows());
    }

    #[test]
    fn can_tile_only_for_two_to_four() {
        let mut set = TileSet::new();
        assert!(!set.can_tile());
        set.try_set(&w(&[1]));
        assert!(!set.can_tile());
        set.try_set(&w(&[1, 2]));
        assert!(set.can_tile());
        set.try_set(&w(&[1, 2, 3, 4]));
        assert!(set.can_tile());
    }

    #[test]
    fn prune_drops_dead_keeps_order() {
        let mut set = TileSet::new();
        set.try_set(&w(&[3, 1, 2]));
        assert!(set.prune(|h| h.0 != 1));
        assert_eq!(&w(&[3, 2]), set.windows());
        assert!(!set.prune(|_| true));
    }

    #[test]
    fn clear_empties() {
        let mut set = TileSet::new();
        set.try_set(&w(&[1, 2]));
        set.clear();
        assert!(set.is_empty());
    }

    const A: WindowId = WindowId(1);
    const B: WindowId = WindowId(2);
    const C: WindowId = WindowId(3);
    const D: WindowId = WindowId(4);
    const E: WindowId = WindowId(5);

    fn refused(r: FrontAppResult) -> &'static str {
        match r {
            FrontAppResult::Refuse(n) => n,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn front_app_not_shareable_asks_to_bring_the_app_forward() {
        assert_eq!("Bring the app you want to add to the front first", refused(FrontAppAdd::decide(SharedKind::Window, &[A], B, false)));
    }

    #[test]
    fn front_app_region_or_screen_refused() {
        assert_eq!("Adding works when sharing windows", refused(FrontAppAdd::decide(SharedKind::RegionOrScreen, &[], B, true)));
    }

    #[test]
    fn front_app_one_window_same_as_front_already_shared() {
        assert_eq!("Already sharing this window", refused(FrontAppAdd::decide(SharedKind::Window, &[A], A, true)));
    }

    #[test]
    fn front_app_one_window_other_front_tiles_both() {
        assert_eq!(FrontAppResult::TileWindows(vec![A, B]), FrontAppAdd::decide(SharedKind::Window, &[A], B, true));
    }

    #[test]
    fn front_app_tiled_new_front_added_at_the_end() {
        assert_eq!(FrontAppResult::TileWindows(vec![A, B, C]), FrontAppAdd::decide(SharedKind::Tiled, &[A, B], C, true));
    }

    #[test]
    fn front_app_tiled_front_already_in_refused() {
        assert_eq!("Already in the share", refused(FrontAppAdd::decide(SharedKind::Tiled, &[A, B], B, true)));
    }

    #[test]
    fn front_app_tiled_full_refused() {
        assert_eq!("Tile up to 4 windows", refused(FrontAppAdd::decide(SharedKind::Tiled, &[A, B, C, D], E, true)));
    }
}

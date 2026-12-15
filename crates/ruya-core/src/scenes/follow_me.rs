use super::SwitchItem;
use crate::presentation::PresentationState;
use crate::window::WindowId;

/// Follow me: while sharing, the share switches to a quick-switch window the presenter moves into by
/// a click, Alt+Tab, Win+Tab or the taskbar. Only right after presenter input, so an app that brings
/// itself to the front never pulls the share away.
pub struct FollowMe;

impl FollowMe {
    /// How recent the presenter's click or key must be for an activation to count as theirs.
    pub const INPUT_WINDOW_MS: u64 = 500;

    /// Keys that move between apps: Tab, Alt (either side), Win (either side).
    pub fn is_presenter_key(vk: u32) -> bool {
        matches!(vk, 0x09 | 0x12 | 0xA4 | 0xA5 | 0x5B | 0x5C)
    }

    /// The window to switch to, or None. `shared` is the shared window (NONE for a region or
    /// screen); `activated` is the root owner of the window that came to the front, so a dialog
    /// counts as its app.
    #[allow(clippy::too_many_arguments)]
    pub fn decide(
        enabled: bool,
        state: PresentationState,
        tiled: bool,
        shared: WindowId,
        activated: WindowId,
        items: &[SwitchItem],
        ms_since_input: u64,
    ) -> Option<WindowId> {
        if !enabled || state != PresentationState::Live || tiled {
            return None;
        }
        if activated.is_none() || activated == shared || ms_since_input > Self::INPUT_WINDOW_MS {
            return None;
        }
        items.contains(&SwitchItem::Window(activated)).then_some(activated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::RectI;

    const A: WindowId = WindowId(0x100);
    const B: WindowId = WindowId(0x200);

    fn items() -> [SwitchItem; 3] {
        [SwitchItem::Window(A), SwitchItem::Window(B), SwitchItem::Screen(RectI::new(0, 0, 1920, 1080))]
    }

    fn decide(activated: WindowId) -> Option<WindowId> {
        FollowMe::decide(true, PresentationState::Live, false, A, activated, &items(), 100)
    }

    #[test]
    fn decide_ticked_window_after_input_switches() {
        assert_eq!(Some(B), decide(B));
    }

    #[test]
    fn decide_disabled_no_switch() {
        assert_eq!(None, FollowMe::decide(false, PresentationState::Live, false, A, B, &items(), 100));
    }

    #[rstest::rstest]
    #[case(PresentationState::Frozen)]
    #[case(PresentationState::Covered)]
    fn decide_frozen_or_covered_no_switch(#[case] state: PresentationState) {
        assert_eq!(None, FollowMe::decide(true, state, false, A, B, &items(), 100));
    }

    #[test]
    fn decide_tiled_no_switch() {
        assert_eq!(None, FollowMe::decide(true, PresentationState::Live, true, A, B, &items(), 100));
    }

    #[test]
    fn decide_already_shared_no_switch() {
        assert_eq!(None, decide(A));
    }

    #[test]
    fn decide_dialog_of_shared_app_no_switch() {
        assert_eq!(None, decide(A)); // the watcher reports a dialog's root owner: A
    }

    #[test]
    fn decide_unticked_window_no_switch() {
        assert_eq!(None, decide(WindowId(0x300)));
        assert_eq!(None, decide(WindowId::NONE));
    }

    #[test]
    fn decide_no_recent_input_no_switch() {
        assert_eq!(None, FollowMe::decide(true, PresentationState::Live, false, A, B, &items(), 501));
        assert_eq!(Some(B), FollowMe::decide(true, PresentationState::Live, false, A, B, &items(), 500));
    }

    #[test]
    fn decide_from_region_switches_to_ticked_window() {
        assert_eq!(Some(B), FollowMe::decide(true, PresentationState::Live, false, WindowId::NONE, B, &items(), 100));
    }

    #[test]
    fn is_presenter_key_cases() {
        for vk in [0x09, 0x12, 0xA4, 0xA5, 0x5B, 0x5C] {
            assert!(FollowMe::is_presenter_key(vk), "0x{vk:X}");
        }
        for vk in [0x41, 0x10, 0x11] {
            assert!(!FollowMe::is_presenter_key(vk), "0x{vk:X}");
        }
    }
}

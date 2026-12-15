//! What the audience sees, and what the compositor does about it (C#: `Ruya.Core/Presentation`).

/// What the audience sees.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum PresentationState {
    #[default]
    Live,
    Frozen,
    Covered,
}

/// What the compositor should do for the next render.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FrameAction {
    Skip,
    PresentLiveAndRetain,
    PresentRetained,
    PresentPlaceholder,
}

/// Decides what the output shows. The retained frame is only ever updated by
/// [`FrameAction::PresentLiveAndRetain`], so Frozen always shows the last frame the audience saw
/// live, never anything captured while Covered. Owned by the render thread.
#[derive(Debug, Default)]
pub struct FrameSelector {
    state: PresentationState,
    force_redraw: bool,
    has_retained: bool,
}

impl FrameSelector {
    pub fn new(state: PresentationState) -> Self {
        Self { state, ..Self::default() }
    }

    pub fn state(&self) -> PresentationState {
        self.state
    }

    pub fn set_state(&mut self, value: PresentationState) {
        if self.state == value {
            return;
        }
        self.state = value;
        self.force_redraw = true;
    }

    pub fn has_retained(&self) -> bool {
        self.has_retained
    }

    pub fn next(&mut self, has_new_frame: bool, needs_redraw: bool) -> FrameAction {
        let redraw = needs_redraw || self.force_redraw;
        self.force_redraw = false;
        match self.state {
            PresentationState::Live if has_new_frame => {
                self.has_retained = true;
                FrameAction::PresentLiveAndRetain
            }
            PresentationState::Live | PresentationState::Frozen => {
                if !redraw {
                    FrameAction::Skip
                } else if self.has_retained {
                    FrameAction::PresentRetained
                } else {
                    FrameAction::PresentPlaceholder
                }
            }
            PresentationState::Covered => {
                if redraw {
                    FrameAction::PresentPlaceholder
                } else {
                    FrameAction::Skip
                }
            }
        }
    }

    /// The retained texture was filled from another pipeline's last live frame (a window leaving
    /// tiling keeps what its tile showed), so Frozen shows it instead of the placeholder.
    pub fn adopt_retained(&mut self) {
        self.has_retained = true;
        self.force_redraw = true;
    }

    /// The retained texture is gone (crop size changed).
    pub fn invalidate_retained(&mut self) {
        self.has_retained = false;
        self.force_redraw = true;
    }
}

/// The two toggle hotkeys.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StateToggle {
    Freeze,
    Cover,
}

impl StateToggle {
    /// Next state for a toggle hotkey. `before_cover`: the state the presenter was in when the
    /// output was last covered.
    pub fn next(self, current: PresentationState, before_cover: Option<PresentationState>) -> PresentationState {
        use PresentationState::*;
        match self {
            // Unfreezing goes live; freezing from Covered shows the last frame seen live.
            StateToggle::Freeze => {
                if current == Frozen {
                    Live
                } else {
                    Frozen
                }
            }
            StateToggle::Cover => {
                if current == Covered {
                    before_cover.unwrap_or(Live)
                } else {
                    Covered
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FrameAction::*;
    use super::PresentationState::*;
    use super::*;

    fn s() -> FrameSelector {
        FrameSelector::new(Live)
    }

    #[test]
    fn live_new_frame_presents_live_and_retains() {
        let mut s = s();
        assert_eq!(PresentLiveAndRetain, s.next(true, false));
        assert!(s.has_retained());
    }

    #[test]
    fn live_idle_skips() {
        let mut s = s();
        s.next(true, false);
        assert_eq!(Skip, s.next(false, false));
    }

    #[test]
    fn live_redraw_only_presents_retained() {
        let mut s = s();
        s.next(true, false);
        assert_eq!(PresentRetained, s.next(false, true));
    }

    #[test]
    fn live_redraw_before_any_frame_presents_placeholder() {
        assert_eq!(PresentPlaceholder, s().next(false, true));
    }

    #[test]
    fn frozen_ignores_new_frames() {
        let mut s = s();
        s.next(true, false);
        s.set_state(Frozen);
        assert_eq!(PresentRetained, s.next(true, false));
        assert_eq!(Skip, s.next(true, false));
    }

    #[test]
    fn frozen_before_any_frame_presents_placeholder() {
        assert_eq!(PresentPlaceholder, FrameSelector::new(Frozen).next(false, true));
    }

    #[test]
    fn covered_presents_placeholder_on_redraw_skips_on_new_frames() {
        let mut s = s();
        s.set_state(Covered);
        assert_eq!(PresentPlaceholder, s.next(true, false));
        assert_eq!(Skip, s.next(true, false));
        assert_eq!(PresentPlaceholder, s.next(false, true));
    }

    #[test]
    fn covered_then_frozen_shows_last_live_frame() {
        let mut s = s();
        s.next(true, false);
        s.set_state(Covered);
        s.next(true, false);
        s.next(true, false);
        s.set_state(Frozen);
        assert_eq!(PresentRetained, s.next(true, false));
    }

    #[test]
    fn setting_same_state_does_not_force_redraw() {
        let mut s = s();
        s.next(true, false);
        s.set_state(Live);
        assert_eq!(Skip, s.next(false, false));
    }

    #[test]
    fn invalidate_retained_frozen_falls_back_to_placeholder() {
        let mut s = s();
        s.next(true, false);
        s.set_state(Frozen);
        s.invalidate_retained();
        assert_eq!(PresentPlaceholder, s.next(false, true));
    }

    #[test]
    fn adopt_retained_frozen_presents_it() {
        let mut s = FrameSelector::new(Frozen);
        s.adopt_retained();
        assert!(s.has_retained());
        assert_eq!(PresentRetained, s.next(false, false));
    }

    #[rstest::rstest]
    #[case(StateToggle::Freeze, Live, None, Frozen)]
    #[case(StateToggle::Freeze, Frozen, None, Live)]
    #[case(StateToggle::Freeze, Covered, Some(Live), Frozen)]
    #[case(StateToggle::Cover, Live, None, Covered)]
    #[case(StateToggle::Cover, Frozen, None, Covered)]
    #[case(StateToggle::Cover, Covered, Some(Frozen), Frozen)]
    #[case(StateToggle::Cover, Covered, Some(Live), Live)]
    #[case(StateToggle::Cover, Covered, None, Live)]
    fn state_toggles_next(
        #[case] toggle: StateToggle,
        #[case] current: PresentationState,
        #[case] before: Option<PresentationState>,
        #[case] expected: PresentationState,
    ) {
        assert_eq!(expected, toggle.next(current, before));
    }
}

mod overlays;
pub use overlays::{InkStyle, RenderOverlays, SpotlightFx, TiledOverlays};

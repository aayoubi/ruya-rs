//! Follow me (C#: `FollowMeController`): remembers when the presenter last clicked or pressed an
//! app-switching key and, when a window comes to the front, switches the share to it if
//! [`FollowMe::decide`] says so.
//!
//! On Windows the platform thread notes input inline in its hooks and sends the time with each
//! foreground event ([`FollowMeController::on_activated_after`]); the `note_*` methods serve
//! callers that see the input themselves.

use std::cell::Cell;

use ruya_core::scenes::{FollowMe, SwitchItem};
use ruya_core::window::WindowId;

use crate::session::{SessionEvent, SessionView};

/// Switches the share; an error is a notice for the presenter (the switch didn't happen).
pub type SwitchTo = Box<dyn Fn(SwitchItem) -> Result<(), String>>;
pub type Clock = Box<dyn Fn() -> i64>;

pub struct FollowMeController {
    switch_to: SwitchTo,
    now_ms: Clock,
    last_input_ms: Cell<Option<i64>>,
    switching: Cell<bool>,
    listening: Cell<bool>,
}

impl FollowMeController {
    /// `now_ms`: a monotonic clock in milliseconds (tests pass their own).
    pub fn new(switch_to: SwitchTo, now_ms: Option<Clock>) -> Self {
        let start = std::time::Instant::now();
        Self {
            switch_to,
            now_ms: now_ms.unwrap_or_else(|| Box::new(move || start.elapsed().as_millis() as i64)),
            last_input_ms: Cell::new(None),
            switching: Cell::new(false),
            listening: Cell::new(true),
        }
    }

    /// Feed it every session event. Any switch (a picker, a chip, a scene, or Follow me itself)
    /// uses up the input that led to it: when a picker closes, Windows re-activates the window
    /// behind it, and that must not undo the pick.
    pub fn on_session_event(&self, e: &SessionEvent) {
        if self.listening.get() && *e == SessionEvent::TargetSwitched {
            self.forget_input();
        }
    }

    /// Stops listening to the session (C#: `Dispose`).
    pub fn disconnect(&self) {
        self.listening.set(false);
    }

    pub fn forget_input(&self) {
        self.last_input_ms.set(None);
    }

    pub fn note_mouse_down(&self) {
        self.last_input_ms.set(Some((self.now_ms)()));
    }

    /// Releases count too: a long Alt+Tab browse switches when Alt goes up.
    pub fn note_key(&self, vk: u32, _down: bool) {
        if FollowMe::is_presenter_key(vk) {
            self.note_mouse_down();
        }
    }

    /// A window came to the front (`root`: its root owner), timed by the input noted here.
    pub fn on_activated(&self, root: WindowId, session: SessionView, items: &[SwitchItem], enabled: bool) -> Result<(), String> {
        let since = self.last_input_ms.get().map(|t| ((self.now_ms)() - t).max(0) as u64);
        self.on_activated_after(root, since, session, items, enabled)
    }

    /// A window came to the front, `ms_since_input` after the presenter's last click or
    /// app-switching key (`None`: none since the last switch).
    pub fn on_activated_after(
        &self,
        root: WindowId,
        ms_since_input: Option<u64>,
        session: SessionView,
        items: &[SwitchItem],
        enabled: bool,
    ) -> Result<(), String> {
        // Mid-switch (creating a capture can deliver another foreground event), or a late event after Stop.
        if self.switching.get() || !session.active {
            return Ok(());
        }
        let Some(ms) = ms_since_input else { return Ok(()) };
        let Some(next) = FollowMe::decide(enabled, session.state, session.tiled, session.shared, root, items, ms) else {
            return Ok(());
        };
        self.switching.set(true);
        let result = (self.switch_to)(SwitchItem::Window(next));
        self.switching.set(false);
        result
    }
}

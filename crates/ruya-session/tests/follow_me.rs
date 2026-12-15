//! C#: `FollowMeControllerTests`, on the fake desktop.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ruya_core::geometry::{CropInsets, RectI};
use ruya_core::presentation::PresentationState;
use ruya_core::scenes::{QuickSwitch, SwitchItem};
use ruya_core::settings::AppSettings;
use ruya_core::window::WindowId;
use ruya_session::fake::{FakeBackend, PRIMARY};
use ruya_session::{CaptureTarget, FollowMeController, Session, SessionView, starter};

struct Fixture {
    b: FakeBackend,
    a: WindowId,
    w2: WindowId,
    session: Rc<RefCell<Session<FakeBackend>>>,
    quick: Rc<RefCell<QuickSwitch>>,
    switched: Rc<RefCell<Vec<SwitchItem>>>,
    notices: Rc<RefCell<Vec<String>>>,
    now: Rc<Cell<i64>>,
    enabled: bool,
}

impl Fixture {
    fn new() -> Self {
        let b = FakeBackend::new();
        let a = b.add_window(RectI::new(300, 300, 320, 240), "A");
        let w2 = b.add_window(RectI::new(700, 300, 320, 240), "B");
        let mut quick = QuickSwitch::new();
        quick.toggle(SwitchItem::Window(a));
        quick.toggle(SwitchItem::Window(w2));
        let mut s = Session::new(b.clone(), AppSettings::default());
        s.start(CaptureTarget::window(a, CropInsets::NONE)).unwrap();
        Self {
            b,
            a,
            w2,
            session: Rc::new(RefCell::new(s)),
            quick: Rc::new(RefCell::new(quick)),
            switched: Rc::default(),
            notices: Rc::default(),
            now: Rc::new(Cell::new(1_000_000)),
            enabled: true,
        }
    }

    fn clock(&self) -> Option<ruya_session::follow_me::Clock> {
        let now = self.now.clone();
        Some(Box::new(move || now.get()))
    }

    /// Records the switches it asks for.
    fn recording(&self) -> FollowMeController {
        let switched = self.switched.clone();
        FollowMeController::new(
            Box::new(move |item| {
                switched.borrow_mut().push(item);
                Ok(())
            }),
            self.clock(),
        )
    }

    /// Switches for real, as the app does.
    fn real(&self) -> FollowMeController {
        let (s, q, n) = (self.session.clone(), self.quick.clone(), self.notices.clone());
        FollowMeController::new(
            Box::new(move |item| {
                starter::try_switch_to(&mut s.borrow_mut(), &mut q.borrow_mut(), item, &mut |m| n.borrow_mut().push(m));
                Ok(())
            }),
            self.clock(),
        )
    }

    fn view(&self) -> SessionView {
        self.session.borrow().view()
    }

    fn activate(&self, c: &FollowMeController, w: WindowId) -> Result<(), String> {
        let items = self.quick.borrow().items().to_vec();
        c.on_activated(w, self.view(), &items, self.enabled)
    }

    /// Hands the session's events to the controller, as the app does.
    fn pass_events(&self, c: &FollowMeController) {
        for e in self.session.borrow_mut().take_events() {
            c.on_session_event(&e);
        }
    }

    fn switched(&self) -> Vec<SwitchItem> {
        self.switched.borrow().clone()
    }

    fn shared(&self) -> WindowId {
        self.view().shared
    }
}

#[test]
fn controller_click_then_activate_switches_to_ticked() {
    let f = Fixture::new();
    let c = f.recording();
    c.note_mouse_down();
    f.now.set(f.now.get() + 100);
    f.activate(&c, f.w2).unwrap();
    assert_eq!(f.switched(), [SwitchItem::Window(f.w2)]);
}

#[test]
fn controller_alt_tab_switches() {
    let f = Fixture::new();
    let c = f.recording();
    c.note_key(0xA4, true);
    f.now.set(f.now.get() + 100);
    f.activate(&c, f.w2).unwrap();
    assert_eq!(f.switched(), [SwitchItem::Window(f.w2)]);
}

#[test]
fn controller_alt_released_after_long_alt_tab_switches() {
    // Alt held while browsing the Alt+Tab view for seconds: the switch happens when Alt goes up.
    let f = Fixture::new();
    let c = f.recording();
    c.note_key(0xA4, true);
    c.note_key(0x09, true);
    f.now.set(f.now.get() + 3000);
    c.note_key(0xA4, false);
    f.now.set(f.now.get() + 50);
    f.activate(&c, f.w2).unwrap();
    assert_eq!(f.switched(), [SwitchItem::Window(f.w2)]);
}

#[test]
fn controller_switch_by_another_path_forgets_input() {
    // A picker click shares B; the picker closes and Windows re-activates A. Follow me must not undo the pick.
    let f = Fixture::new();
    let c = f.recording();
    c.note_mouse_down();
    f.session.borrow_mut().switch_target(CaptureTarget::window(f.w2, CropInsets::NONE)).unwrap();
    f.pass_events(&c);
    f.now.set(f.now.get() + 50);
    f.activate(&c, f.a).unwrap();
    assert!(f.switched().is_empty());
}

#[test]
fn controller_after_stop_no_switch() {
    // A late event after Stop must never restart the share the presenter just stopped.
    let f = Fixture::new();
    let c = f.recording();
    c.note_mouse_down();
    f.session.borrow_mut().stop();
    f.activate(&c, f.w2).unwrap();
    assert!(f.switched().is_empty());
}

#[test]
fn controller_covered_no_switch() {
    let f = Fixture::new();
    f.session.borrow_mut().set_state(PresentationState::Covered);
    let c = f.recording();
    c.note_mouse_down();
    f.activate(&c, f.w2).unwrap();
    assert!(f.switched().is_empty());
}

#[test]
fn controller_tiled_no_switch() {
    // A tiled session (M8) reports itself through the view; the controller leaves it alone.
    let f = Fixture::new();
    let c = f.recording();
    c.note_mouse_down();
    let items = f.quick.borrow().items().to_vec();
    c.on_activated(f.w2, SessionView { tiled: true, ..f.view() }, &items, true).unwrap();
    assert!(f.switched().is_empty());
}

#[test]
fn controller_sharing_a_region_switches_to_the_ticked_window() {
    let f = Fixture::new();
    f.session.borrow_mut().switch_target(CaptureTarget::region(RectI::new(100, 100, 400, 300), PRIMARY)).unwrap();
    let c = f.recording();
    c.note_mouse_down();
    f.activate(&c, f.w2).unwrap();
    assert_eq!(f.switched(), [SwitchItem::Window(f.w2)]);
}

#[test]
fn controller_click_too_long_ago_no_switch() {
    let f = Fixture::new();
    let c = f.recording();
    c.note_mouse_down();
    f.now.set(f.now.get() + 501);
    f.activate(&c, f.w2).unwrap();
    assert!(f.switched().is_empty());
}

#[test]
fn controller_unticked_window_no_switch() {
    let f = Fixture::new();
    f.quick.borrow_mut().toggle(SwitchItem::Window(f.w2)); // unticked: the list is read on every activation
    let c = f.recording();
    c.note_mouse_down();
    f.activate(&c, f.w2).unwrap();
    assert!(f.switched().is_empty());
}

#[test]
fn controller_disposed_no_longer_listens_to_the_session() {
    let f = Fixture::new();
    let c = f.recording();
    c.disconnect();
    c.note_mouse_down();
    f.session.borrow_mut().switch_target(CaptureTarget::window(f.w2, CropInsets::NONE)).unwrap(); // would forget the click if still listening
    f.pass_events(&c);
    f.activate(&c, f.a).unwrap();
    assert_eq!(f.switched(), [SwitchItem::Window(f.a)]);
}

#[test]
fn controller_a_switch_that_throws_does_not_block_the_next_one() {
    let f = Fixture::new();
    let calls = Rc::new(Cell::new(0));
    let (n, switched) = (calls.clone(), f.switched.clone());
    let c = FollowMeController::new(
        Box::new(move |item| {
            n.set(n.get() + 1);
            if n.get() == 1 {
                return Err("boom".into());
            }
            switched.borrow_mut().push(item);
            Ok(())
        }),
        f.clock(),
    );
    c.note_mouse_down();
    assert_eq!(f.activate(&c, f.w2), Err("boom".into()));
    c.note_mouse_down();
    f.activate(&c, f.w2).unwrap();
    assert_eq!(f.switched(), [SwitchItem::Window(f.w2)]);
}

#[test]
fn controller_other_key_no_switch() {
    let f = Fixture::new();
    let c = f.recording();
    c.note_key(0x41, true);
    f.activate(&c, f.w2).unwrap();
    assert!(f.switched().is_empty());
}

#[test]
fn controller_no_input_yet_no_switch() {
    let f = Fixture::new();
    f.activate(&f.recording(), f.w2).unwrap();
    assert!(f.switched().is_empty());
}

#[test]
fn controller_disabled_no_switch() {
    let mut f = Fixture::new();
    f.enabled = false;
    let c = f.recording();
    c.note_mouse_down();
    f.activate(&c, f.w2).unwrap();
    assert!(f.switched().is_empty());
}

#[test]
fn controller_frozen_no_switch() {
    let f = Fixture::new();
    f.session.borrow_mut().set_state(PresentationState::Frozen);
    let c = f.recording();
    c.note_mouse_down();
    f.activate(&c, f.w2).unwrap();
    assert!(f.switched().is_empty());
}

#[test]
fn controller_closed_window_does_not_throw() {
    let f = Fixture::new();
    f.b.close_window(f.w2);
    let c = f.real();
    c.note_mouse_down();
    f.activate(&c, f.w2).unwrap();
    assert!(f.notices.borrow().contains(&"That window has closed.".to_string()));
    assert_eq!(f.shared(), f.a);
}

/// The controller in an `Rc`, so a switch can call back into it as a foreground event during
/// the switch would.
fn reentrant(f: &Fixture, during: usize) -> (Rc<Cell<usize>>, Rc<Cell<usize>>) {
    let switches = Rc::new(Cell::new(0));
    let depth = Rc::new(Cell::new(0));
    let slot: Rc<RefCell<Option<Rc<FollowMeController>>>> = Rc::default();
    let (s, q, n) = (f.session.clone(), f.quick.clone(), f.notices.clone());
    let (sw, d, me) = (switches.clone(), depth.clone(), slot.clone());
    let w2 = f.w2;
    let c = Rc::new(FollowMeController::new(
        Box::new(move |item| {
            sw.set(sw.get() + 1);
            d.set(d.get() + 1);
            let c = me.borrow().clone().unwrap();
            for _ in 0..during {
                // Another foreground event for B while this switch runs (one click often sends two).
                let view = s.borrow().view();
                let items = q.borrow().items().to_vec();
                c.on_activated(w2, view, &items, true).unwrap();
            }
            starter::try_switch_to(&mut s.borrow_mut(), &mut q.borrow_mut(), item, &mut |m| n.borrow_mut().push(m));
            d.set(d.get() - 1);
            Ok(())
        }),
        f.clock(),
    ));
    *slot.borrow_mut() = Some(c.clone());
    c.note_mouse_down();
    f.activate(&c, f.w2).unwrap();
    *slot.borrow_mut() = None;
    (switches, depth)
}

#[test]
fn controller_wired_to_watcher_foreground_events_during_the_switch_switch_once_and_survive() {
    let f = Fixture::new();
    let (switches, depth) = reentrant(&f, 20);
    assert_eq!(switches.get(), 1);
    assert_eq!(depth.get(), 0);
    assert_eq!(f.shared(), f.w2);
    for i in 0..10 {
        f.b.move_window(f.w2, RectI::new(700 + i * 5, 300, 320, 240));
    }
    f.session.borrow_mut().process_inputs();
    assert_eq!(f.session.borrow().target_screen_rect(), Some(RectI::new(745, 300, 320, 240)));
    assert_eq!(f.b.live_watches(), 1); // no tracker leaked by a nested switch
}

#[test]
fn controller_activation_during_its_own_switch_is_ignored() {
    let f = Fixture::new();
    let (switches, _) = reentrant(&f, 1);
    assert_eq!(switches.get(), 1);
}

#[test]
fn controller_real_switch_keeps_output_window() {
    let f = Fixture::new();
    let before = f.session.borrow().output_id();
    let c = f.real();
    c.note_mouse_down();
    f.activate(&c, f.w2).unwrap();
    assert_eq!(f.shared(), f.w2);
    assert_ne!(before, WindowId::NONE);
    assert_eq!(f.session.borrow().output_id(), before);
}

#[test]
fn controller_platform_input_time_switches_and_none_does_not() {
    // On Windows the platform thread times the input and sends it with the foreground event.
    let f = Fixture::new();
    let c = f.recording();
    let items = f.quick.borrow().items().to_vec();
    c.on_activated_after(f.w2, None, f.view(), &items, true).unwrap();
    assert!(f.switched().is_empty());
    c.on_activated_after(f.w2, Some(120), f.view(), &items, true).unwrap();
    assert_eq!(f.switched(), [SwitchItem::Window(f.w2)]);
}

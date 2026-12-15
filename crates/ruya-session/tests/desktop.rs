//! The session on the real platform (M4 exit): Windows Graphics Capture, the render loop and the
//! output window, around solid-colour test windows. Desktop lane: no input is injected.
#![cfg(windows)]

#[path = "../../ruya-win/tests/common/mod.rs"]
mod common;

use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{PumpThread, SolidColorTestWindow, per_monitor_dpi};
use ruya_core::geometry::{CropInsets, RectI};
use ruya_core::presentation::{FrameAction, PresentationState, StateToggle};
use ruya_core::settings::AppSettings;
use ruya_core::window::WindowId;
use ruya_session::win::WinBackend;
use ruya_session::{CaptureTarget, Session, SessionEvent, starter};
use ruya_win::graphics::Gpu;
use ruya_win::output::PreviewFrame;
use ruya_win::windowing::enumerator::id;

thread_local! {
    static SESSION: RefCell<Option<Session<WinBackend>>> = const { RefCell::new(None) };
}

/// A session living on the pump thread (its window watch calls back there).
struct Desk {
    pump: PumpThread,
    events: Arc<Mutex<Vec<SessionEvent>>>,
}

impl Desk {
    fn new(backend: impl FnOnce(WinBackend) -> WinBackend, settings: AppSettings) -> Self {
        per_monitor_dpi();
        let pump = PumpThread::new();
        let b = backend(WinBackend::new(Arc::new(Gpu::new().unwrap())));
        pump.invoke(move || SESSION.with_borrow_mut(|s| *s = Some(Session::new(b, settings))));
        Self { pump, events: Arc::default() }
    }

    /// Runs `f` on the session, after handling what is pending; keeps the events.
    fn on<T: Send + 'static>(&self, f: impl FnOnce(&mut Session<WinBackend>) -> T + Send + 'static) -> T {
        let events = self.events.clone();
        self.pump.invoke(move || {
            SESSION.with_borrow_mut(|s| {
                let s = s.as_mut().unwrap();
                s.process_inputs();
                let r = f(s);
                events.lock().unwrap().extend(s.take_events());
                r
            })
        })
    }

    /// Waits up to 3 s for `ok` to hold of the session.
    fn until(&self, what: &str, ok: impl Fn(&Session<WinBackend>) -> bool + Send + Sync + Clone + 'static) {
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            let ok = ok.clone();
            if self.on(move |s| ok(s)) {
                return;
            }
            assert!(Instant::now() < end, "no {what} within 3 s");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn events(&self) -> Vec<SessionEvent> {
        self.events.lock().unwrap().clone()
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.pump.invoke(|| drop(SESSION.with_borrow_mut(|s| s.take())));
    }
}

fn blue() -> SolidColorTestWindow {
    SolidColorTestWindow::new(0xFF0000AA, RectI::new(300, 300, 320, 240))
}

#[test]
#[ignore = "desktop"]
fn win_session_target_closed_switches_to_covered() {
    let desk = Desk::new(|b| b, AppSettings::default());
    let mut w = blue();
    let target = CaptureTarget::window(id(w.hwnd()), CropInsets::new(0, 20, 0, 0));
    desk.on(move |s| s.start(target).unwrap());
    assert_eq!(desk.on(|s| s.target_screen_rect()), Some(RectI::new(300, 320, 320, 220)));
    w.close();
    desk.until("Covered", |s| s.state() == PresentationState::Covered);
    std::thread::sleep(Duration::from_millis(300)); // let the second close signal arrive
    desk.on(|_| ());
    let closed = desk.events().iter().filter(|e| matches!(e, SessionEvent::Notice(n) if n.contains("closed"))).count();
    assert_eq!(closed, 1);
}

#[test]
#[ignore = "desktop"]
fn win_session_window_moved_updates_target_screen_rect() {
    let desk = Desk::new(|b| b, AppSettings::default());
    let w = blue();
    let target = CaptureTarget::window(id(w.hwnd()), CropInsets::new(10, 20, 10, 10));
    desk.on(move |s| s.start(target).unwrap());
    w.move_to(RectI::new(400, 350, 320, 240));
    desk.until("the moved rect", |s| s.target_screen_rect() == Some(RectI::new(410, 370, 300, 210)));
}

#[test]
#[ignore = "desktop"]
fn win_session_start_on_invalid_window_fails_and_leaves_idle() {
    let desk = Desk::new(|b| b, AppSettings::default());
    let (failed, active) = desk.on(|s| (s.start(CaptureTarget::window(WindowId(0x7FFF0001), CropInsets::NONE)).is_err(), s.is_active()));
    assert!(failed);
    assert!(!active);
    assert!(!desk.events().contains(&SessionEvent::Started));
    let mut n = Vec::new();
    let notices = desk.on(|s| {
        let mut n = Vec::new();
        starter::try_start(s, CaptureTarget::window(WindowId(0x7FFF0001), CropInsets::NONE), &mut |m| n.push(m));
        n
    });
    n.extend(notices);
    assert!(n[0].starts_with("Could not start sharing"), "{n:?}");
}

#[test]
#[ignore = "desktop"]
fn win_session_switch_target_keeps_output_window_and_state() {
    let desk = Desk::new(|b| b, AppSettings::default());
    let a = blue();
    let b = SolidColorTestWindow::new(0xFF00AA00, RectI::new(700, 320, 400, 260));
    let (ta, tb) = (CaptureTarget::window(id(a.hwnd()), CropInsets::NONE), CaptureTarget::window(id(b.hwnd()), CropInsets::NONE));
    let (before, after, rect, state) = desk.on(move |s| {
        s.start(ta).unwrap();
        let before = s.output_id();
        s.set_state(PresentationState::Frozen);
        s.switch_target(tb).unwrap();
        (before, s.output_id(), s.target_screen_rect(), s.state())
    });
    assert_ne!(before, WindowId::NONE);
    assert_eq!(after, before); // the meeting app keeps sharing the same window
    assert_eq!(rect, Some(RectI::new(700, 320, 400, 260)));
    assert_eq!(state, PresentationState::Frozen);
}

#[test]
#[ignore = "desktop"]
fn win_session_start_covered_no_live_frame_until_uncovered() {
    let actions = Arc::new(Mutex::new(Vec::new()));
    let sink = actions.clone();
    let desk = Desk::new(
        move |b| b.with_rendered(Arc::new(move |a| sink.lock().unwrap().push(a))),
        AppSettings { start_covered: true, ..AppSettings::default() },
    );
    let w = blue();
    let target = CaptureTarget::window(id(w.hwnd()), CropInsets::NONE);
    desk.on(move |s| s.start(target).unwrap());
    std::thread::sleep(Duration::from_millis(500));
    assert!(!actions.lock().unwrap().contains(&FrameAction::PresentLiveAndRetain));
    desk.on(|s| s.toggle(StateToggle::Cover)); // Win+Alt+C
    let end = Instant::now() + Duration::from_secs(3);
    while !actions.lock().unwrap().contains(&FrameAction::PresentLiveAndRetain) {
        assert!(Instant::now() < end, "no live frame after uncovering");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "desktop"]
fn win_session_preview_shows_the_shared_window_and_stops_with_the_share() {
    let centre = Arc::new(AtomicU32::new(0));
    let frames = Arc::new(AtomicU32::new(0));
    let (c, n) = (centre.clone(), frames.clone());
    let desk = Desk::new(
        move |b| {
            b.with_preview(Arc::new(move |f: PreviewFrame| {
                c.store(f.pixel(f.width / 2, f.height / 2), Ordering::SeqCst);
                n.fetch_add(1, Ordering::SeqCst);
            }))
        },
        AppSettings::default(),
    );
    let w = blue();
    let target = CaptureTarget::window(id(w.hwnd()), CropInsets::NONE);
    desk.on(move |s| {
        s.set_preview_enabled(true);
        s.start(target).unwrap();
    });
    let end = Instant::now() + Duration::from_secs(3);
    while centre.load(Ordering::SeqCst) != 0xFF0000AA {
        assert!(Instant::now() < end, "preview centre {:08X}", centre.load(Ordering::SeqCst));
        std::thread::sleep(Duration::from_millis(20));
    }
    desk.on(|s| s.stop());
    let after_stop = frames.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(frames.load(Ordering::SeqCst), after_stop);
}

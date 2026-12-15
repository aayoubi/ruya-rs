//! The platform thread: commands in, events out. Desktop lane; `interactive` clicks the mouse.
#![cfg(windows)]

mod common;

use std::time::{Duration, Instant};

use common::{SolidColorTestWindow, notify_win_event, per_monitor_dpi};
use ruya_core::geometry::RectI;
use ruya_core::input::{HotkeyChord, Modifiers, vk};
use ruya_win::input::HotkeyRegistration;
use ruya_win::platform::{Platform, PlatformCommand, PlatformEvent};
use ruya_win::windowing::enumerator::{self, id};
use ruya_win::windowing::tracker::TrackerEvent;
use windows::Win32::UI::WindowsAndMessaging::EVENT_SYSTEM_FOREGROUND;

const F11: HotkeyChord = HotkeyChord::new(Modifiers(Modifiers::CTRL.0 | Modifiers::ALT.0 | Modifiers::SHIFT.0), vk::F1 + 10);

fn next(rx: &async_channel::Receiver<PlatformEvent>, what: &str, ok: impl Fn(&PlatformEvent) -> bool) -> PlatformEvent {
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end {
        match rx.try_recv() {
            Ok(e) if ok(&e) => return e,
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    panic!("no {what} within 3 s");
}

fn window(r: RectI) -> SolidColorTestWindow {
    per_monitor_dpi();
    SolidColorTestWindow::new(0xFF00AA00, r)
}

#[test]
#[ignore = "desktop"]
fn platform_registers_hotkeys_and_reports_conflicts() {
    let (p, rx) = Platform::start().unwrap();
    let (q, rx2) = Platform::start().unwrap();
    p.send(PlatformCommand::RegisterHotkey { id: "covered".into(), chord: F11 });
    let e = next(&rx, "registration", |e| matches!(e, PlatformEvent::HotkeyRegistered { .. }));
    assert_eq!(e, PlatformEvent::HotkeyRegistered { id: "covered".into(), result: HotkeyRegistration::Ok });
    q.send(PlatformCommand::RegisterHotkey { id: "frozen".into(), chord: F11 });
    let e = next(&rx2, "registration", |e| matches!(e, PlatformEvent::HotkeyRegistered { .. }));
    assert_eq!(e, PlatformEvent::HotkeyRegistered { id: "frozen".into(), result: HotkeyRegistration::Conflict });
    drop(p); // stopping the thread frees its chords
    q.send(PlatformCommand::RegisterHotkey { id: "frozen".into(), chord: F11 });
    let e = next(&rx2, "registration", |e| matches!(e, PlatformEvent::HotkeyRegistered { .. }));
    assert_eq!(e, PlatformEvent::HotkeyRegistered { id: "frozen".into(), result: HotkeyRegistration::Ok });
}

#[test]
#[ignore = "desktop"]
fn platform_reports_foreground_windows() {
    let w = window(RectI::new(100, 100, 200, 150));
    let (_p, rx) = Platform::start().unwrap();
    notify_win_event(EVENT_SYSTEM_FOREGROUND, w.hwnd(), 0);
    next(&rx, "foreground", |e| matches!(e, PlatformEvent::Foreground { window, .. } if *window == id(w.hwnd())));
}

#[test]
#[ignore = "desktop"]
fn platform_tracks_one_window_at_a_time() {
    let a = window(RectI::new(200, 200, 320, 240));
    let b = window(RectI::new(600, 200, 320, 240));
    let (p, rx) = Platform::start().unwrap();
    p.send(PlatformCommand::Track(Some(id(a.hwnd()))));
    a.move_to(RectI::new(260, 200, 320, 240));
    let e = next(&rx, "a moved", |e| matches!(e, PlatformEvent::Tracked { .. }));
    assert_eq!(e, PlatformEvent::Tracked { window: id(a.hwnd()), event: TrackerEvent::Bounds(RectI::new(260, 200, 320, 240)) });
    p.send(PlatformCommand::Track(Some(id(b.hwnd()))));
    assert_eq!(p.call(Duration::from_secs(1), || ()), Some(())); // the switch is done
    while rx.try_recv().is_ok() {}
    a.move_to(RectI::new(300, 200, 320, 240));
    b.move_to(RectI::new(640, 200, 320, 240));
    let e = next(&rx, "b moved", |e| matches!(e, PlatformEvent::Tracked { .. }));
    assert_eq!(e, PlatformEvent::Tracked { window: id(b.hwnd()), event: TrackerEvent::Bounds(RectI::new(640, 200, 320, 240)) });
}

#[test]
#[ignore = "desktop"]
fn platform_call_runs_on_the_platform_thread_and_drop_stops_it() {
    let (p, rx) = Platform::start().unwrap();
    let name = p.call(Duration::from_secs(1), || std::thread::current().name().map(str::to_string));
    assert_eq!(name, Some(Some("Ruya platform".to_string())));
    drop(p);
    // The thread is gone: its sender with it.
    let end = Instant::now() + Duration::from_secs(1);
    while !rx.is_closed() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(rx.is_closed());
}

/// M3 exit: a hung app never delays the platform thread. The tracked window's thread stops
/// answering; the platform thread keeps answering at once, enumerates windows (titles without
/// messages) and keeps reporting other windows' events.
#[test]
#[ignore = "desktop"]
fn hung_app_never_delays_the_platform_thread() {
    let hung = window(RectI::new(200, 200, 320, 240));
    let other = window(RectI::new(600, 200, 320, 240));
    let (p, rx) = Platform::start().unwrap();
    p.send(PlatformCommand::Track(Some(id(hung.hwnd()))));
    let hung_id = id(hung.hwnd());
    hung.hang(Duration::from_secs(3));
    std::thread::sleep(Duration::from_millis(200)); // it is hanging now
    let mut worst = Duration::ZERO;
    for _ in 0..10 {
        let t = Instant::now();
        let listed = p.call(Duration::from_secs(2), move || {
            let all = enumerator::candidates(false, true);
            all.iter().any(|c| c.hwnd == hung_id)
        });
        worst = worst.max(t.elapsed());
        assert_eq!(listed, Some(true), "the hung window is still listed");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(worst < Duration::from_millis(150), "the platform thread took {worst:?} to answer");
    notify_win_event(EVENT_SYSTEM_FOREGROUND, other.hwnd(), 0);
    let t = Instant::now();
    next(&rx, "foreground of another window", |e| matches!(e, PlatformEvent::Foreground { window, .. } if *window == id(other.hwnd())));
    assert!(t.elapsed() < Duration::from_millis(300), "foreground event took {:?}", t.elapsed());
    // Icons ask the window itself (with a timeout): that stays off the platform thread.
    let t = Instant::now();
    let _ = enumerator::small_icon(hung.hwnd());
    assert!(t.elapsed() < Duration::from_millis(500), "small_icon took {:?} on a hung window", t.elapsed());
}

/// These click the mouse.
mod interactive {
    use super::*;
    use common::click;
    use ruya_win::windowing::enumerator::frame_bounds;

    #[test]
    #[ignore = "desktop-input"]
    fn platform_reports_clicks_outside_the_watched_windows() {
        let inside = window(RectI::new(200, 200, 200, 150));
        let outside = window(RectI::new(600, 200, 200, 150));
        let (p, rx) = Platform::start().unwrap();
        p.send(PlatformCommand::WatchOutsideClicks(vec![id(inside.hwnd())]));
        assert_eq!(p.call(Duration::from_secs(1), || ()), Some(()));
        let r = frame_bounds(inside.hwnd());
        click(r.x + 20, r.y + 20);
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            !std::iter::from_fn(|| rx.try_recv().ok()).any(|e| matches!(e, PlatformEvent::OutsideClick(_))),
            "a click inside is not outside"
        );
        let r = frame_bounds(outside.hwnd());
        click(r.x + 20, r.y + 20);
        next(&rx, "outside click", |e| matches!(e, PlatformEvent::OutsideClick(_)));
    }

    #[test]
    #[ignore = "desktop-input"]
    fn platform_foreground_after_a_click_carries_the_input_time() {
        let w = window(RectI::new(200, 200, 200, 150));
        let (_p, rx) = Platform::start().unwrap();
        let r = frame_bounds(w.hwnd());
        click(r.x + 20, r.y + 20);
        std::thread::sleep(Duration::from_millis(100));
        notify_win_event(EVENT_SYSTEM_FOREGROUND, w.hwnd(), 0);
        let e = next(&rx, "foreground", |e| matches!(e, PlatformEvent::Foreground { window, .. } if *window == id(w.hwnd())));
        let PlatformEvent::Foreground { ms_since_input: Some(ms), .. } = e else { panic!("no input time in {e:?}") };
        assert!(ms < 2000, "{ms} ms");
    }
}

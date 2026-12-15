//! C#: `ForegroundWatcherTests`, `WindowTrackerTests`, `WindowEnumeratorTests`,
//! `CaptureExclusionTests`. Desktop lane; the tests in `interactive` press keys or take the
//! foreground (`make test-input`, never while you are typing).
#![cfg(windows)]

mod common;

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{PumpThread, SolidColorTestWindow, notify_win_event, per_monitor_dpi};
use ruya_core::geometry::{PointI, RectI};
use ruya_core::window::WindowId;
use ruya_win::capture::{FrameSource, WgcFrameSource, item_for_monitor};
use ruya_win::graphics::Gpu;
use ruya_win::output::OutputWindow;
use ruya_win::windowing::enumerator::{self, frame_bounds, id};
use ruya_win::windowing::foreground::ForegroundWatcher;
use ruya_win::windowing::tracker::{TrackerEvent, WindowTracker, WindowVisibility};
use ruya_win::windowing::{exclusion, monitors};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;

const FOREGROUND: u32 = EVENT_SYSTEM_FOREGROUND;

fn window(argb: u32, r: RectI) -> SolidColorTestWindow {
    per_monitor_dpi();
    SolidColorTestWindow::new(argb, r)
}

fn green() -> SolidColorTestWindow {
    window(0xFF00AA00, RectI::new(100, 100, 200, 150))
}

/// A foreground watcher on the pump thread, reporting into a channel.
fn watcher(pump: &PumpThread) -> Receiver<isize> {
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    pump.keep(move || {
        ForegroundWatcher::new(move |h| {
            let _ = tx.lock().unwrap().send(h.0 as isize);
        })
    });
    rx
}

/// Raises foreground events for `h` and collects what was reported for a moment.
fn reported(rx: &Receiver<isize>, h: HWND, id_object: i32) -> Vec<isize> {
    while rx.try_recv().is_ok() {}
    for _ in 0..3 {
        notify_win_event(FOREGROUND, h, id_object);
    }
    std::thread::sleep(Duration::from_millis(400));
    rx.try_iter().collect()
}

#[test]
#[ignore = "desktop"]
fn foreground_watcher_reports_an_owned_window_as_its_owner() {
    // A dialog (Save As) of a shared app must count as that app, so Follow me neither switches away nor to it.
    let pump = PumpThread::new();
    let owner = green();
    let owner_h = owner.hwnd().0 as isize;
    let dialog = pump.invoke(move || unsafe {
        // An owned popup, the way apps create dialogs: hWndParent of a WS_POPUP is its owner.
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            windows::core::w!("STATIC"),
            windows::core::w!("dialog"),
            WS_POPUP,
            150,
            150,
            120,
            90,
            Some(HWND(owner_h as *mut _)),
            None,
            None,
            None,
        )
        .unwrap()
        .0 as isize
    });
    let dialog = HWND(dialog as *mut _);
    assert_eq!(unsafe { GetWindow(dialog, GW_OWNER) }.unwrap(), owner.hwnd()); // precondition
    let rx = watcher(&pump);
    let got = reported(&rx, dialog, 0); // the desktop's own foreground changes may show up too
    assert!(got.contains(&owner_h));
    assert!(!got.contains(&(dialog.0 as isize)));
    pump.drop_kept();
    let d = dialog.0 as isize;
    pump.invoke(move || unsafe {
        let _ = DestroyWindow(HWND(d as *mut _));
    });
}

#[test]
#[ignore = "desktop"]
fn foreground_watcher_ignores_events_not_about_a_window() {
    let pump = PumpThread::new();
    let w = green();
    let rx = watcher(&pump);
    assert!(!reported(&rx, w.hwnd(), OBJID_CLIENT.0).contains(&(w.hwnd().0 as isize)));
    pump.drop_kept();
}

#[test]
#[ignore = "desktop"]
fn foreground_watcher_reports_nothing_once_disposed() {
    let pump = PumpThread::new();
    let w = green();
    let rx = watcher(&pump);
    assert!(!reported(&rx, w.hwnd(), 0).is_empty()); // precondition: it reports while alive
    pump.drop_kept();
    assert!(reported(&rx, w.hwnd(), 0).is_empty());
}

/// A tracker on the pump thread, reporting into a channel.
fn tracker(pump: &PumpThread, h: HWND) -> (Receiver<TrackerEvent>, RectI) {
    let (tx, rx) = channel();
    let (btx, brx) = channel();
    let tx = Mutex::new(tx);
    let raw = h.0 as isize;
    pump.keep(move || {
        let t = WindowTracker::new(HWND(raw as *mut _), move |e| {
            let _ = tx.lock().unwrap().send(e);
        });
        btx.send(t.bounds()).unwrap();
        t
    });
    (rx, brx.recv().unwrap())
}

fn wait_for(rx: &Receiver<TrackerEvent>, what: &str, ok: impl Fn(&TrackerEvent) -> bool) -> TrackerEvent {
    let end = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        match rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
            Ok(e) if ok(&e) => return e,
            Ok(_) => {}
            Err(_) => panic!("no {what} within 2 s"),
        }
    }
}

#[test]
#[ignore = "desktop"]
fn tracker_reports_move_minimize_destroy() {
    let pump = PumpThread::new();
    let mut w = window(0xFF00AA00, RectI::new(200, 200, 320, 240));
    let (rx, bounds) = tracker(&pump, w.hwnd());
    assert_eq!(bounds, RectI::new(200, 200, 320, 240));
    w.move_to(RectI::new(300, 300, 320, 240));
    let moved = wait_for(&rx, "move", |e| matches!(e, TrackerEvent::Bounds(b) if b.x == 300));
    assert_eq!(moved, TrackerEvent::Bounds(RectI::new(300, 300, 320, 240)));
    w.minimize();
    wait_for(&rx, "minimise", |e| *e == TrackerEvent::Visibility(WindowVisibility::Minimized));
    w.close();
    wait_for(&rx, "destroy", |e| *e == TrackerEvent::Destroyed);
    pump.drop_kept();
}

#[test]
#[ignore = "desktop"]
fn tracker_reports_title_changes() {
    let pump = PumpThread::new();
    let w = window(0xFF00AA00, RectI::new(200, 200, 320, 240));
    let (rx, _) = tracker(&pump, w.hwnd());
    unsafe { SetWindowTextW(w.hwnd(), windows::core::w!("Quarterly review")).unwrap() };
    wait_for(&rx, "title", |e| *e == TrackerEvent::Title("Quarterly review".into()));
    pump.drop_kept();
}

#[test]
#[ignore = "desktop"]
fn tracker_dropped_without_dispose_never_crashes_on_later_events() {
    let pump = PumpThread::new();
    let w = window(0xFF00AA00, RectI::new(200, 200, 320, 240));
    let raw = w.hwnd().0 as isize;
    pump.invoke(move || drop(WindowTracker::new(HWND(raw as *mut _), |_| {})));
    for i in 0..10 {
        w.move_to(RectI::new(200 + i * 5, 200, 320, 240));
    }
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(pump.invoke(|| 1), 1);
}

#[test]
#[ignore = "desktop"]
fn foreground_watcher_dropped_without_dispose_never_crashes_on_later_events() {
    let pump = PumpThread::new();
    let w = window(0xFF00AA00, RectI::new(200, 200, 320, 240));
    pump.invoke(|| drop(ForegroundWatcher::new(|_| {})));
    for _ in 0..10 {
        notify_win_event(FOREGROUND, w.hwnd(), 0);
    }
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(pump.invoke(|| 1), 1);
}

#[test]
#[ignore = "desktop"]
fn tracker_reports_nothing_once_disposed() {
    let pump = PumpThread::new();
    let w = window(0xFF00AA00, RectI::new(200, 200, 320, 240));
    let (rx, _) = tracker(&pump, w.hwnd());
    w.move_to(RectI::new(250, 200, 320, 240));
    wait_for(&rx, "move", |e| matches!(e, TrackerEvent::Bounds(_))); // precondition: it reports while alive
    pump.drop_kept();
    while rx.try_recv().is_ok() {}
    for i in 0..5 {
        w.move_to(RectI::new(300 + i * 5, 200, 320, 240));
    }
    std::thread::sleep(Duration::from_millis(400));
    assert!(rx.try_recv().is_err());
}

// ---- CaptureExclusionTests ----

#[test]
#[ignore = "desktop"]
fn try_exclude_sets_affinity() {
    let w = window(0xFF123456, RectI::new(300, 300, 100, 100));
    assert!(exclusion::try_exclude(w.hwnd()));
    assert_eq!(exclusion::affinity(w.hwnd()), 0x11); // WDA_EXCLUDEFROMCAPTURE
}

#[test]
#[ignore = "desktop"]
fn try_exclude_when_disabled_leaves_the_window_capturable() {
    // --demo: Ruya's own windows stay visible to screen shares.
    let w = window(0xFF123456, RectI::new(300, 300, 100, 100));
    exclusion::set_disabled(true);
    let excluded = exclusion::try_exclude(w.hwnd());
    exclusion::set_disabled(false);
    assert!(!excluded);
    assert_eq!(exclusion::affinity(w.hwnd()), 0); // WDA_NONE
}

#[test]
#[ignore = "desktop"]
fn excluded_window_is_absent_from_monitor_capture() {
    // Magenta window excluded from capture: the monitor capture must not contain magenta there.
    per_monitor_dpi();
    let mon = monitors::monitors()[0];
    let w = window(0xFFFF00FF, RectI::new(mon.bounds.x + 200, mon.bounds.y + 200, 120, 120));
    assert!(exclusion::try_exclude(w.hwnd()));
    std::thread::sleep(Duration::from_millis(200));
    let gpu = Arc::new(Gpu::new().unwrap());
    let src = WgcFrameSource::new(gpu.clone(), item_for_monitor(mon.hmonitor()).unwrap(), false).unwrap();
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    let frames = std::sync::atomic::AtomicU32::new(0);
    src.set_frame_sink(Some(Arc::new(move |f| {
        if frames.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 2 {
            let _ = tx.lock().unwrap().send(gpu.read_pixel(&f.texture, 260, 260).unwrap());
        }
    })));
    src.start().unwrap();
    assert_ne!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 0xFFFF00FF);
}

// ---- WindowEnumeratorTests ----

fn blue_at(r: RectI) -> SolidColorTestWindow {
    window(0xFF336699, r)
}

#[test]
#[ignore = "desktop"]
fn window_at_finds_topmost_test_window_skips_excluded() {
    let w = blue_at(RectI::new(400, 400, 200, 150));
    let found = enumerator::window_at(PointI::new(500, 475), &HashSet::new(), false).expect("a window");
    assert_eq!(found.hwnd, id(w.hwnd()));
    assert_eq!(found.bounds, RectI::new(400, 400, 200, 150));
    let other = enumerator::window_at(PointI::new(500, 475), &HashSet::from([id(w.hwnd())]), false);
    assert_ne!(other.map(|o| o.hwnd), Some(id(w.hwnd())));
}

#[test]
#[ignore = "desktop"]
fn window_at_skips_own_process_by_default() {
    let w = blue_at(RectI::new(400, 400, 200, 150));
    assert_ne!(enumerator::window_at(PointI::new(500, 475), &HashSet::new(), true).map(|o| o.hwnd), Some(id(w.hwnd())));
}

#[test]
#[ignore = "desktop"]
fn frame_bounds_matches_window() {
    let w = blue_at(RectI::new(420, 410, 180, 120));
    assert_eq!(frame_bounds(w.hwnd()), RectI::new(420, 410, 180, 120));
}

#[test]
#[ignore = "desktop"]
fn candidates_describe_windows_with_app_and_class_in_z_order() {
    let back = blue_at(RectI::new(400, 400, 200, 150));
    let front = window(0xFF993366, RectI::new(450, 450, 200, 150));
    let all = enumerator::candidates(false, false);
    let exe = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_string();
    let i_front = all.iter().position(|c| c.hwnd == id(front.hwnd())).expect("front listed");
    let i_back = all.iter().position(|c| c.hwnd == id(back.hwnd())).expect("back listed");
    assert!(i_back > i_front, "front {i_front}, back {i_back}");
    let c = &all[i_front];
    assert!(c.exe.eq_ignore_ascii_case(&exe), "{} vs {exe}", c.exe);
    assert!(c.window_class.starts_with("RuyaTest"));
    assert_eq!(*c, enumerator::describe(front.hwnd()));
    assert!(!enumerator::candidates(true, false).iter().any(|x| x.hwnd == id(front.hwnd()))); // own process skipped by default
}

#[test]
#[ignore = "desktop"]
fn candidates_list_minimized_windows_only_when_asked() {
    let w = blue_at(RectI::new(400, 400, 200, 150));
    w.minimize();
    std::thread::sleep(Duration::from_millis(100));
    assert!(!enumerator::candidates(false, false).iter().any(|c| c.hwnd == id(w.hwnd()))); // can't capture it
    assert!(enumerator::candidates(false, true).iter().any(|c| c.hwnd == id(w.hwnd())));
}

#[test]
#[ignore = "desktop"]
fn small_icon_from_the_window_class() {
    per_monitor_dpi();
    let gpu = Arc::new(Gpu::new().unwrap());
    let output = OutputWindow::new(gpu, ruya_core::geometry::SizeI::new(64, 64), None).unwrap();
    let mut wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, ..Default::default() };
    unsafe {
        GetClassInfoExW(
            Some(windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap().into()),
            windows::core::w!("RuyaOutput"),
            &mut wc,
        )
        .unwrap()
    };
    assert_eq!(enumerator::small_icon(output.hwnd()), wc.hIconSm.0 as isize);
    assert_eq!(enumerator::small_icon(HWND(0x7FFF0001 as *mut _)), 0); // gone: no icon, no panic
    let (w, h, px) = enumerator::icon_bgra(wc.hIconSm.0 as isize).expect("icon pixels");
    assert!(w > 0 && h > 0 && px.len() == (w * h * 4) as usize);
    assert!(px.chunks(4).any(|p| p[3] == 255), "some opaque pixels");
}

#[test]
#[ignore = "desktop"]
fn z_order_ranks_newest_window_in_front() {
    let back = blue_at(RectI::new(400, 400, 200, 150));
    let front = window(0xFF993366, RectI::new(450, 450, 200, 150));
    let gone = WindowId(0x7FFF0001);
    assert_eq!(enumerator::z_order_ranks(&[id(back.hwnd()), id(front.hwnd()), gone]), [1, 0, i32::MAX]);
}

#[test]
#[ignore = "desktop"]
fn bounds_same_windows_as_candidates_with_their_frames() {
    let w = blue_at(RectI::new(400, 400, 200, 150));
    let bounds = enumerator::bounds(false);
    assert!(bounds.contains(&(id(w.hwnd()), RectI::new(400, 400, 200, 150))));
    let c: Vec<WindowId> = enumerator::candidates(false, false).iter().map(|c| c.hwnd).collect();
    assert_eq!(c, bounds.iter().map(|b| b.0).collect::<Vec<_>>());
}

/// These press keys or take the foreground.
mod interactive {
    use super::*;
    use common::key_chord;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsIconic, SetForegroundWindow};

    #[test]
    #[ignore = "desktop-input"]
    fn foreground_watcher_raises_activated_window() {
        let pump = PumpThread::new();
        let first = window(0xFF00AA00, RectI::new(100, 100, 200, 150));
        let second = window(0xFFAA0000, RectI::new(350, 100, 200, 150));
        let rx = watcher(&pump);
        let want = second.hwnd().0 as isize;
        let mut seen = false;
        for _ in 0..15 {
            key_chord(&[0x10]); // Shift: lets this process take the foreground
            unsafe {
                let _ = SetForegroundWindow(first.hwnd()); // second may already be in front: move away first
            }
            std::thread::sleep(Duration::from_millis(100));
            unsafe {
                let _ = SetForegroundWindow(second.hwnd());
            }
            std::thread::sleep(Duration::from_millis(200));
            if rx.try_iter().any(|h| h == want) {
                seen = true;
                break;
            }
        }
        assert!(seen, "second window's activation was not reported");
        pump.drop_kept();
    }

    #[test]
    #[ignore = "desktop-input"]
    fn bring_to_front_restores_a_minimized_window() {
        let w = blue_at(RectI::new(400, 400, 200, 150));
        w.minimize();
        enumerator::bring_to_front(w.hwnd());
        assert!(!unsafe { IsIconic(w.hwnd()) }.as_bool());
        assert_eq!(frame_bounds(w.hwnd()), RectI::new(400, 400, 200, 150));
    }

    #[test]
    #[ignore = "desktop-input"]
    fn z_order_ranks_front_window_is_zero() {
        let back = blue_at(RectI::new(400, 400, 200, 150));
        let front = window(0xFF993366, RectI::new(450, 450, 200, 150));
        let gone = WindowId(0x7FFF0001);
        let (b, f) = (id(back.hwnd()), id(front.hwnd()));
        assert_eq!(enumerator::z_order_ranks(&[b, f, gone]), [1, 0, i32::MAX]);
        // A Shift tap makes this process the last input source, so it may set the foreground.
        for _ in 0..10 {
            if unsafe { GetForegroundWindow() } == back.hwnd() {
                break;
            }
            key_chord(&[0x10]);
            unsafe {
                let _ = SetForegroundWindow(back.hwnd());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        assert_eq!(unsafe { GetForegroundWindow() }, back.hwnd()); // precondition
        assert_eq!(enumerator::z_order_ranks(&[b, f]), [0, 1]);
        assert_eq!(enumerator::z_order_ranks(&[f, b]), [1, 0]);
    }
}

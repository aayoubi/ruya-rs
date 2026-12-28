//! Presenter-window patches and capture exclusion on plain hidden windows (no input, no desktop).

#![cfg(windows)]

mod common;

use std::time::{Duration, Instant};

use ruya_win::windowing::{exclusion, info, presenter};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

fn plain_window(title: &str) -> HWND {
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            &windows::core::HSTRING::from(title),
            WS_POPUP,
            0,
            0,
            50,
            50,
            None,
            None,
            None,
            None,
        )
        .unwrap()
    }
}

fn pump_for(d: Duration) {
    let t = Instant::now();
    let mut msg = MSG::default();
    while t.elapsed() < d {
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe {
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn non_activating_sets_the_style() {
    let h = plain_window("na");
    assert!(!presenter::is_non_activating(h));
    presenter::make_non_activating(h).unwrap();
    assert!(presenter::is_non_activating(h));
    // The subclass answers WM_MOUSEACTIVATE with MA_NOACTIVATE.
    let r = unsafe { SendMessageW(h, WM_MOUSEACTIVATE, None, None) };
    assert_eq!(r.0, MA_NOACTIVATE as isize);
    unsafe { DestroyWindow(h).unwrap() };
}

#[test]
fn exclude_sets_the_affinity() {
    let h = plain_window("ex");
    exclusion::exclude(h).unwrap();
    assert_eq!(exclusion::affinity(h), exclusion::EXCLUDED);
    unsafe { DestroyWindow(h).unwrap() };
}

#[test]
fn the_net_excludes_new_windows_except_the_capturable_one() {
    let _net = exclusion::ExclusionNet::install().unwrap();
    let a = plain_window("net a");
    pump_for(Duration::from_millis(100)); // out-of-context events arrive through this thread's queue
    assert_eq!(exclusion::affinity(a), exclusion::EXCLUDED, "{}", info::describe(a));

    // The output window: created, marked capturable, then shown (EVENT_OBJECT_SHOW fires again).
    let out = plain_window("🟢 Ruya Sharing Window");
    exclusion::set_capturable(Some(out));
    unsafe {
        SetWindowDisplayAffinity(out, WDA_NONE).unwrap(); // its CREATE event may have run before marking
        let _ = ShowWindow(out, SW_SHOWNOACTIVATE);
    }
    pump_for(Duration::from_millis(100));
    assert_eq!(exclusion::affinity(out), 0);
    exclusion::set_capturable(None);
    unsafe {
        DestroyWindow(a).unwrap();
        DestroyWindow(out).unwrap();
    }
}

#[test]
fn info_reads_title_and_class() {
    let h = plain_window("Ruya info test");
    assert_eq!(info::window_text(h), "Ruya info test");
    assert_eq!(info::class_name(h).to_ascii_lowercase(), "static");
    assert_eq!(info::process_id(h), std::process::id());
    unsafe { DestroyWindow(h).unwrap() };
}

/// Hidden apps: the sampler lists visible windows front first with their exe, and Ruya's own
/// windows (excluded from capture: what they cover still reaches the audience) never occlude.
#[test]
#[ignore = "desktop"]
fn sampler_lists_a_test_window_with_its_exe_front_first() {
    use ruya_core::geometry::RectI;
    use ruya_win::windowing::{desktop::DesktopSampler, enumerator};
    let back = common::SolidColorTestWindow::new(0xFFFF0000, RectI::new(300, 300, 200, 150));
    let front = common::SolidColorTestWindow::new(0xFF00FF00, RectI::new(350, 350, 200, 150));
    let exe = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_lowercase();
    let windows = DesktopSampler::new().windows();
    let at = |h: HWND| windows.iter().position(|w| w.id == enumerator::id(h)).expect("listed");
    let (b, f) = (at(back.hwnd()), at(front.hwnd()));
    assert!(f < b, "front first: {f} {b}");
    assert_eq!(windows[f].exe, exe);
    assert_eq!(windows[f].owner_exe, exe);
    assert_eq!(windows[f].bounds, RectI::new(350, 350, 200, 150));
    assert!(!windows[f].occludes);
}

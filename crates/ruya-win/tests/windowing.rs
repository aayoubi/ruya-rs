//! Presenter-window patches and capture exclusion on plain hidden windows (no input, no desktop).

#![cfg(windows)]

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

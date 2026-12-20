//! C#: `OutputWindowTests`. Desktop lane: the window shows on screen (never activated).
#![cfg(windows)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::per_monitor_dpi;
use ruya_core::geometry::{PointI, RectI, SizeI};
use ruya_core::presentation::{FrameAction, RenderOverlays};
use ruya_win::graphics::{Compositor, Gpu};
use ruya_win::output::window::{self, BORDER_DIP};
use ruya_win::output::{OutputWindow, RenderTarget};
use ruya_win::windowing::exclusion;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

fn gpu() -> Arc<Gpu> {
    per_monitor_dpi();
    Arc::new(Gpu::new().unwrap())
}

fn window_text(h: HWND) -> String {
    ruya_win::windowing::info::window_text(h)
}

fn bounds(h: HWND) -> RectI {
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r).unwrap() };
    RectI::from_edges(r.left, r.top, r.right, r.bottom)
}

#[test]
#[ignore = "desktop"]
fn output_window_chrome() {
    let w = OutputWindow::new(gpu(), SizeI::new(320, 200), None).unwrap();
    let h = w.hwnd();
    assert_eq!(window_text(h), "🟢 Ruya Sharing Window");
    let style = unsafe { GetWindowLongW(h, GWL_STYLE) } as u32;
    assert_eq!(style & WS_MINIMIZEBOX.0, 0);
    assert_eq!(style & WS_MAXIMIZEBOX.0, 0);
    assert_ne!(style & WS_CAPTION.0, WS_CAPTION.0); // no title bar: the window is just the content
    assert_eq!(style & WS_THICKFRAME.0, 0);
    let ex = unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32;
    assert_ne!(ex & WS_EX_APPWINDOW.0, 0); // still on the taskbar and in meeting-app pickers
    w.resize(SizeI::new(640, 360)).unwrap();
    let mut rc = RECT::default();
    unsafe { GetClientRect(h, &mut rc).unwrap() };
    assert_eq!((rc.right - rc.left, rc.bottom - rc.top), (640, 360));
    assert_eq!(w.size(), SizeI::new(640, 360));
    assert_eq!(w.outer_size(), SizeI::new(640, 360)); // no frame around the content
    w.move_to(PointI::new(150, 120), false);
    assert_eq!(w.screen_bounds(), RectI::new(150, 120, 640, 360));
    // Dragging the top strip moves the window; the rest is plain content.
    let hit =
        |x: i32, y: i32| unsafe { SendMessageW(h, WM_NCHITTEST, Some(WPARAM(0)), Some(LPARAM(((y << 16) | (x & 0xFFFF)) as isize))).0 };
    assert_eq!(hit(150 + 320, 120 + 5), HTCAPTION as isize);
    assert_eq!(hit(150 + 320, 120 + 200), HTCLIENT as isize);
    assert_eq!(exclusion::affinity(h), 0); // WDA_NONE: meeting apps must be able to capture it
}

/// The ring's top-left pixel as it paints itself (0xRRGGBB): PrintWindow asks it to draw into our DC.
fn ring_pixel(h: HWND) -> u32 {
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, 8, 8);
        let old = SelectObject(dc, bmp.into());
        let _ = PrintWindow(h, dc, PRINT_WINDOW_FLAGS(0));
        let c = GetPixel(dc, 0, 0).0; // 0x00BBGGRR
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
    }
}

#[test]
#[ignore = "desktop"]
fn ring_color_repaints_an_open_ring() {
    // The ring follows Ruya's accent, which changes with Windows' light/dark mode.
    let w = OutputWindow::new(gpu(), SizeI::new(320, 200), None).unwrap();
    let before = window::ring_color();
    window::set_ring_color(0xC4B5FD);
    assert_eq!(ring_pixel(w.border_hwnd()), 0xC4B5FD);
    window::set_ring_color(0x6D4AD8);
    assert_eq!(ring_pixel(w.border_hwnd()), 0x6D4AD8);
    window::set_ring_color(before);
}

#[test]
#[ignore = "desktop"]
fn output_window_thin_border_around_only_for_the_presenter() {
    // Without a title bar the window's edges vanish against the desktop. A thin ring is drawn
    // around it by a separate window: anything on the output window itself would reach the audience.
    let w = OutputWindow::new(gpu(), SizeI::new(320, 200), None).unwrap();
    let border = w.border_hwnd();
    assert!(!border.is_invalid());
    assert_eq!(unsafe { GetWindow(border, GW_OWNER) }.unwrap(), w.hwnd()); // stays just above it
    let t = BORDER_DIP * unsafe { GetDpiForWindow(w.hwnd()) } as i32 / 96;
    w.move_to(PointI::new(150, 120), false);
    assert_eq!(bounds(border), RectI::new(150 - t, 120 - t, 320 + 2 * t, 200 + 2 * t));
    w.resize(SizeI::new(640, 360)).unwrap();
    assert_eq!(bounds(border), RectI::new(150 - t, 120 - t, 640 + 2 * t, 360 + 2 * t));
    // A ring: the content inside stays visible and the ring never takes clicks or focus.
    unsafe {
        let rgn = CreateRectRgn(0, 0, 0, 0);
        assert_ne!(GetWindowRgn(border, rgn).0, 0);
        assert!(PtInRegion(rgn, 0, 0).as_bool());
        assert!(!PtInRegion(rgn, t + 320, t + 180).as_bool());
        let _ = DeleteObject(rgn.into());
    }
    let ex = unsafe { GetWindowLongW(border, GWL_EXSTYLE) } as u32;
    let want = WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0;
    assert_eq!(ex & want, want);
    assert_eq!(ex & WS_EX_TOPMOST.0, 0); // behind other windows whenever the output window is
    assert!(unsafe { IsWindowVisible(border) }.as_bool());
    assert_eq!(exclusion::affinity(border), exclusion::EXCLUDED); // not even a monitor share shows it
}

#[test]
#[ignore = "desktop"]
fn output_window_caption_sits_on_the_ring_only_for_the_presenter() {
    let w = OutputWindow::new(gpu(), SizeI::new(320, 200), None).unwrap();
    let label = w.label_hwnd();
    assert!(!label.is_invalid());
    assert_eq!(unsafe { GetWindow(label, GW_OWNER) }.unwrap(), w.hwnd());
    let dpi = unsafe { GetDpiForWindow(w.hwnd()) } as i32;
    let (t, lw, lh) = (BORDER_DIP * dpi / 96, window::LABEL_DIP.0 * dpi / 96, window::LABEL_DIP.1 * dpi / 96);
    w.move_to(PointI::new(150, 220), false);
    assert_eq!(bounds(label), RectI::new(150 - t, 220 - t - lh, lw, lh)); // above the ring's top-left
    let ex = unsafe { GetWindowLongW(label, GWL_EXSTYLE) } as u32;
    let want = WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0;
    assert_eq!(ex & want, want);
    assert!(unsafe { IsWindowVisible(label) }.as_bool());
    assert_eq!(exclusion::affinity(label), exclusion::EXCLUDED);
}

#[test]
#[ignore = "desktop"]
fn output_window_class_has_icons() {
    // The taskbar and Alt+Tab show the class icon, not the generic Windows one.
    let _w = OutputWindow::new(gpu(), SizeI::new(64, 64), None).unwrap();
    let mut wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, ..Default::default() };
    unsafe { GetClassInfoExW(Some(GetModuleHandleW(None).unwrap().into()), w!("RuyaOutput"), &mut wc).unwrap() };
    assert!(!wc.hIcon.is_invalid());
    assert!(!wc.hIconSm.is_invalid());
}

#[test]
#[ignore = "desktop"]
fn output_window_second_instance_raises_its_own_closed() {
    // The window class is registered once per process. Each instance's messages must still reach
    // that instance, not the instance that registered the class.
    let gpu = gpu();
    let first = OutputWindow::new(gpu.clone(), SizeI::new(64, 64), None).unwrap();
    let first_closed = Arc::new(AtomicUsize::new(0));
    let fc = first_closed.clone();
    first.on_closed(Some(Arc::new(move || {
        fc.fetch_add(1, Ordering::SeqCst);
    })));
    drop(first);
    let second = OutputWindow::new(gpu, SizeI::new(64, 64), None).unwrap();
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    second.on_closed(Some(Arc::new(move || {
        let _ = tx.lock().unwrap().send(());
    })));
    unsafe { PostMessageW(Some(second.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap() };
    rx.recv_timeout(Duration::from_secs(5)).expect("second window's closed was not raised");
    assert_eq!(first_closed.load(Ordering::SeqCst), 0);
}

#[test]
#[ignore = "desktop"]
fn output_window_new_instance_after_previous_collected_does_not_crash() {
    let gpu = gpu();
    drop(OutputWindow::new(gpu.clone(), SizeI::new(64, 64), None).unwrap());
    let w = OutputWindow::new(gpu, SizeI::new(64, 64), None).unwrap();
    assert!(!w.hwnd().is_invalid());
}

#[test]
#[ignore = "desktop"]
fn output_window_presents_without_error() {
    let gpu = gpu();
    let w = OutputWindow::new(gpu.clone(), SizeI::new(64, 64), None).unwrap();
    let c = Compositor::new(gpu.clone()).unwrap();
    for size in [SizeI::new(64, 64), SizeI::new(100, 80)] {
        w.resize(size).unwrap();
        {
            let back = w.back_buffer().unwrap();
            let ctx = gpu.context();
            c.render(
                &ctx,
                &back,
                FrameAction::PresentPlaceholder,
                None,
                RectI::new(0, 0, size.width, size.height),
                &RenderOverlays::empty(),
            )
            .unwrap();
        }
        w.present().unwrap();
    }
}

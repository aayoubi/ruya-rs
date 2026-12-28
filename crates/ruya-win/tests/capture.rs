//! C#: `WgcFrameSourceTests`, `WgcResizeTests`, `OffscreenCaptureTests`. Desktop lane: real
//! windows and Windows Graphics Capture (`make test-desktop`).
#![cfg(windows)]

mod common;

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{PumpThread, SolidColorTestWindow, per_monitor_dpi};
use ruya_core::geometry::{OutputPlacement, RectI, SizeI};
use ruya_core::presentation::{FrameAction, RenderOverlays};
use ruya_win::capture::{FrameSource, WgcFrameSource, includes_secondary_windows, item_for_monitor, item_for_window};
use ruya_win::graphics::{Compositor, Gpu, SolidPlaceholder};
use ruya_win::output::{OutputWindow, RenderTarget};
use ruya_win::windowing::monitors;

const TIMEOUT: Duration = Duration::from_secs(3);

fn gpu() -> Arc<Gpu> {
    per_monitor_dpi();
    Arc::new(Gpu::new().unwrap())
}

#[test]
#[ignore = "desktop"]
fn captures_window_pixels() {
    let w = SolidColorTestWindow::new(0xFFFF00FF, RectI::new(200, 200, 320, 240));
    let gpu = gpu();
    let src = WgcFrameSource::new(gpu.clone(), item_for_window(w.hwnd()).unwrap(), true).unwrap();
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    let g = gpu.clone();
    src.set_frame_sink(Some(Arc::new(move |f| {
        let px = g.read_pixel(&f.texture, f.content_size.width as u32 / 2, f.content_size.height as u32 / 2).unwrap();
        let _ = tx.lock().unwrap().send((px, f.content_size));
    })));
    src.start().unwrap();
    let (px, size) = rx.recv_timeout(TIMEOUT).expect("a frame");
    assert_eq!(px, 0xFFFF00FF);
    assert_eq!(size, SizeI::new(320, 240));
}

/// A modal dialog is a separate window owned by the app's window: the audience sees it in a window
/// share (Windows 11 24H2+, where captures include secondary windows).
#[test]
#[ignore = "desktop"]
fn window_capture_includes_owned_dialog() {
    let w = SolidColorTestWindow::new(0xFFFF00FF, RectI::new(200, 200, 320, 240));
    let dialog = SolidColorTestWindow::owned(0xFF00FF00, RectI::new(300, 280, 120, 80), w.hwnd());
    let gpu = gpu();
    let src = WgcFrameSource::new(gpu.clone(), item_for_window(w.hwnd()).unwrap(), true).unwrap();
    if !includes_secondary_windows() {
        eprintln!("skipped: this Windows can't include secondary windows in a capture (needs 24H2)");
        return;
    }
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    let g = gpu.clone();
    src.set_frame_sink(Some(Arc::new(move |f| {
        // The dialog's centre, in the window's coordinates.
        if let Ok(px) = g.read_pixel(&f.texture, 160, 120)
            && px == 0xFF00FF00
        {
            let _ = tx.lock().unwrap().send(());
        }
    })));
    src.start().unwrap();
    rx.recv_timeout(TIMEOUT).expect("a frame showing the dialog");
    drop(dialog);
}

#[test]
#[ignore = "desktop"]
fn closing_window_raises_closed() {
    // Like the app: the item is created on a thread that pumps messages.
    let pump = PumpThread::new();
    let mut w = SolidColorTestWindow::new(0xFF00FF00, RectI::new(250, 250, 200, 150));
    let gpu = gpu();
    let h = w.hwnd().0 as isize;
    let src = pump.invoke(move || {
        let hwnd = windows::Win32::Foundation::HWND(h as *mut _);
        Arc::new(WgcFrameSource::new(gpu, item_for_window(hwnd).unwrap(), true).unwrap())
    });
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    src.set_closed_sink(Some(Arc::new(move || {
        let _ = tx.lock().unwrap().send(());
    })));
    src.set_frame_sink(Some(Arc::new(drop)));
    src.start().unwrap();
    w.close();
    rx.recv_timeout(TIMEOUT).expect("Closed raised");
    pump.invoke(move || drop(src));
}

#[test]
#[ignore = "desktop"]
fn captures_monitor() {
    let gpu = gpu();
    let mon = monitors::monitors()[0];
    let src = WgcFrameSource::new(gpu, item_for_monitor(mon.hmonitor()).unwrap(), true).unwrap();
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    src.set_frame_sink(Some(Arc::new(move |f| {
        let _ = tx.lock().unwrap().send(f.content_size);
    })));
    src.start().unwrap();
    assert_eq!(rx.recv_timeout(TIMEOUT).expect("a frame"), mon.bounds.size());
}

#[test]
#[ignore = "desktop"]
fn monitors_non_empty_work_area_inside_bounds() {
    per_monitor_dpi();
    let mons = monitors::monitors();
    assert!(!mons.is_empty());
    for m in &mons {
        assert_eq!(m.work_area, m.work_area.intersect(&m.bounds));
    }
    let b = mons[0].bounds;
    assert_eq!(mons[0].handle, monitors::from_rect(RectI::new(b.x + 10, b.y + 10, 50, 50)).handle);
}

#[test]
#[ignore = "desktop"]
fn window_resize_frames_report_new_content_size_and_pixels_stay_valid() {
    let w = SolidColorTestWindow::new(0xFFFF00FF, RectI::new(200, 200, 320, 240));
    let gpu = gpu();
    let src = WgcFrameSource::new(gpu.clone(), item_for_window(w.hwnd()).unwrap(), true).unwrap();
    let clipped = Arc::new(AtomicUsize::new(0));
    let (first_tx, first) = channel();
    let (painted_tx, painted) = channel();
    let (first_tx, painted_tx) = (Mutex::new(first_tx), Mutex::new(painted_tx));
    let (g, c) = (gpu.clone(), clipped.clone());
    src.set_frame_sink(Some(Arc::new(move |f| {
        let (tw, th) = ruya_win::graphics::gpu::texture_size(&f.texture);
        if (tw as i32) < f.content_size.width || (th as i32) < f.content_size.height {
            c.fetch_add(1, Ordering::SeqCst);
        }
        let _ = first_tx.lock().unwrap().send(());
        // The newly exposed area is blank until the window paints it; wait for the painted frame.
        if f.content_size == SizeI::new(500, 300) && g.read_pixel(&f.texture, 490, 290).unwrap() == 0xFFFF00FF {
            let _ = painted_tx.lock().unwrap().send(());
        }
    })));
    src.start().unwrap();
    first.recv_timeout(TIMEOUT).expect("a first frame");
    w.move_to(RectI::new(200, 200, 500, 300));
    painted.recv_timeout(TIMEOUT).expect("a painted 500x300 frame");
    assert_eq!(clipped.load(Ordering::SeqCst), 0); // no frame ever reported more content than its texture holds
}

/// The output window is parked off-screen by default, which only works because window capture
/// keeps delivering live frames there. Meeting apps use the same Windows Graphics Capture.
#[rstest::rstest]
#[case(640, 360)]
#[case(3840, 2160)] // bigger than most screens
#[ignore = "desktop"]
fn output_window_parked_offscreen_still_captured_live_and_whole(#[case] width: i32, #[case] height: i32) {
    let gpu = gpu();
    let mons: Vec<RectI> = monitors::monitors().iter().map(|m| m.bounds).collect();
    let w = OutputWindow::new(gpu.clone(), SizeI::new(width, height), Some(OutputPlacement::offscreen(&mons))).unwrap();
    assert!(!mons.iter().any(|m| m.intersects(&w.screen_bounds())), "parked on a monitor: {:?}", w.screen_bounds());
    let src = WgcFrameSource::new(gpu.clone(), item_for_window(w.hwnd()).unwrap(), true).unwrap();
    let corner = Arc::new(AtomicU32::new(0));
    let size = Arc::new(Mutex::new(SizeI::default()));
    let (g, c, s) = (gpu.clone(), corner.clone(), size.clone());
    src.set_frame_sink(Some(Arc::new(move |f| {
        let cs = f.content_size;
        c.store(g.read_pixel(&f.texture, cs.width as u32 - 5, cs.height as u32 - 5).unwrap(), Ordering::SeqCst);
        *s.lock().unwrap() = cs;
    })));
    src.start().unwrap();
    let comp = Compositor::new(gpu.clone()).unwrap();
    let show = |rgba: [f32; 4]| {
        comp.set_placeholder(Box::new(SolidPlaceholder(rgba)));
        for _ in 0..15 {
            {
                let back = w.back_buffer().unwrap();
                let ctx = gpu.context();
                comp.render(&ctx, &back, FrameAction::PresentPlaceholder, None, RectI::new(0, 0, width, height), &RenderOverlays::empty())
                    .unwrap();
            }
            w.present().unwrap();
            std::thread::sleep(Duration::from_millis(50));
        }
        corner.load(Ordering::SeqCst)
    };
    assert_eq!(show([1.0, 0.0, 0.0, 1.0]), 0xFFFF0000);
    assert_eq!(show([0.0, 1.0, 0.0, 1.0]), 0xFF00FF00); // keeps updating, not a frozen first frame
    assert_eq!(*size.lock().unwrap(), SizeI::new(width, height)); // the far corner too: nothing clipped
    drop(src);
}

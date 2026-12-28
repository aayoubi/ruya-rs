//! C#: `RenderLoopTests`, `PreviewTapTargetTests` (WARP, off-screen targets: no desktop needed).
#![cfg(windows)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ruya_core::geometry::{PreviewSize, RectI, SizeI};
use ruya_core::presentation::{FrameAction, PresentationState, RenderOverlays};
use ruya_win::capture::FakeFrameSource;
use ruya_win::graphics::{Compositor, Gpu};
use ruya_win::output::{OffscreenTarget, PreviewFrame, PreviewTap, RenderLoop, RenderTarget};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

const RED: u32 = 0xFFFF0000;
const GREEN: u32 = 0xFF00FF00;
const BLUE: u32 = 0xFF0000FF;
const BLACK: u32 = 0xFF000000;
const TIMEOUT: Duration = Duration::from_secs(3);

fn empty() -> Arc<dyn Fn() -> RenderOverlays + Send + Sync> {
    Arc::new(RenderOverlays::empty)
}

/// Waits for the next render whose action matches, ignoring others.
fn wait_for(rx: &Receiver<FrameAction>, action: FrameAction) {
    let end = Instant::now() + TIMEOUT;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(a) if a == action => return,
            Ok(_) => {}
            Err(_) => panic!("no {action:?} render within {TIMEOUT:?}"),
        }
    }
}

struct T {
    gpu: Arc<Gpu>,
    target: Arc<OffscreenTarget>,
    src: Arc<FakeFrameSource>,
    crop: Arc<Mutex<Option<RectI>>>,
    lp: RenderLoop,
    rx: Receiver<FrameAction>,
}

impl T {
    fn new() -> Self {
        let gpu = Arc::new(Gpu::warp().unwrap());
        let c = Arc::new(Compositor::new(gpu.clone()).unwrap());
        let target = Arc::new(OffscreenTarget::new(gpu.clone(), SizeI::new(32, 32)).unwrap());
        let lp = RenderLoop::new(gpu.clone(), c, target.clone(), empty(), None).unwrap();
        let src = Arc::new(FakeFrameSource::new());
        let crop = Arc::new(Mutex::new(Some(RectI::new(0, 0, 32, 32))));
        let cr = crop.clone();
        lp.attach(src.clone(), Arc::new(move |_| *cr.lock().unwrap()));
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        lp.on_rendered(Some(Arc::new(move |a| {
            let _ = tx.lock().unwrap().send(a);
        })));
        Self { gpu, target, src, crop, lp, rx }
    }

    fn solid(&self, argb: u32) -> ID3D11Texture2D {
        self.gpu.solid(32, 32, argb).unwrap()
    }

    fn pixel(&self) -> u32 {
        self.gpu.read_pixel(&self.target.texture(), 16, 16).unwrap()
    }

    fn wait(&self, action: FrameAction) {
        wait_for(&self.rx, action);
    }

    fn drain(&self) {
        while self.rx.try_recv().is_ok() {}
    }
}

const S32: SizeI = SizeI::new(32, 32);

#[test]
fn render_loop_frozen_after_cover_shows_last_live_frame() {
    let t = T::new();
    let (red, green) = (t.solid(RED), t.solid(GREEN));
    t.src.emit(&red, S32);
    t.wait(FrameAction::PresentLiveAndRetain);
    assert_eq!(t.pixel(), RED);
    t.lp.set_state(PresentationState::Covered);
    t.wait(FrameAction::PresentPlaceholder);
    assert_eq!(t.pixel(), BLACK);
    t.src.emit(&green, S32); // capture continues while covered
    t.lp.set_state(PresentationState::Frozen);
    t.wait(FrameAction::PresentRetained);
    assert_eq!(t.pixel(), RED);
    t.lp.set_state(PresentationState::Live);
    t.src.emit(&green, S32);
    t.wait(FrameAction::PresentLiveAndRetain);
    assert_eq!(t.pixel(), GREEN);
}

#[test]
fn render_loop_uncover_shows_the_newest_frame_at_once_even_if_the_screen_then_stays_still() {
    // Capture only sends frames when something changes. A share started Covered over a still
    // screen must go live on uncovering, with what is on screen now, without waiting for a change.
    let t = T::new();
    let (red, green) = (t.solid(RED), t.solid(GREEN));
    t.lp.set_state(PresentationState::Covered);
    t.wait(FrameAction::PresentPlaceholder);
    t.src.emit(&red, S32);
    t.src.emit(&green, S32); // the newest
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(t.pixel(), BLACK); // still covered: nothing captured reaches the output
    t.drain();
    t.lp.set_state(PresentationState::Live); // no new frame emitted
    t.wait(FrameAction::PresentLiveAndRetain);
    assert_eq!(t.pixel(), GREEN);
}

#[test]
fn render_loop_crop_resolver_null_keeps_retained() {
    let t = T::new();
    let (red, blue) = (t.solid(RED), t.solid(BLUE));
    t.src.emit(&red, S32);
    t.wait(FrameAction::PresentLiveAndRetain);
    *t.crop.lock().unwrap() = None;
    t.src.emit(&blue, S32);
    t.lp.request_redraw();
    t.wait(FrameAction::PresentRetained);
    assert_eq!(t.pixel(), RED);
}

#[test]
fn render_loop_crop_size_change_resizes_target() {
    let t = T::new();
    let big = t.gpu.solid(64, 64, BLUE).unwrap();
    *t.crop.lock().unwrap() = Some(RectI::new(0, 0, 48, 40));
    t.src.emit(&big, SizeI::new(64, 64));
    t.wait(FrameAction::PresentLiveAndRetain);
    assert_eq!(t.target.size(), SizeI::new(48, 40));
    assert_eq!(t.gpu.read_pixel(&t.target.texture(), 47, 39).unwrap(), BLUE);
}

#[test]
fn render_loop_frozen_ignores_crop_change() {
    let t = T::new();
    let red = t.solid(RED);
    t.src.emit(&red, S32);
    t.wait(FrameAction::PresentLiveAndRetain);
    t.lp.set_state(PresentationState::Frozen);
    t.wait(FrameAction::PresentRetained);
    *t.crop.lock().unwrap() = Some(RectI::new(0, 0, 20, 20)); // presented window resized while frozen
    t.src.emit(&red, S32);
    t.lp.request_redraw();
    t.wait(FrameAction::PresentRetained);
    assert_eq!(t.target.size(), S32);
    assert_eq!(t.pixel(), RED);
}

#[test]
fn render_loop_adopted_retained_frozen_shows_it_at_its_size() {
    // Leaving tiling while Frozen: the single share starts with the frame its window's tile showed live.
    let gpu = Arc::new(Gpu::warp().unwrap());
    let red = gpu.solid(50, 50, RED).unwrap();
    let scratch = gpu.solid(50, 50, 0).unwrap();
    let from = Compositor::new(gpu.clone()).unwrap();
    {
        let ctx = gpu.context();
        from.render(&ctx, &scratch, FrameAction::PresentLiveAndRetain, Some(&red), RectI::new(0, 0, 40, 30), &RenderOverlays::empty())
            .unwrap();
    }
    let c = Arc::new(Compositor::new(gpu.clone()).unwrap());
    let size = c.copy_retained_from(&from).unwrap();
    let target = Arc::new(OffscreenTarget::new(gpu.clone(), SizeI::new(64, 64)).unwrap());
    {
        let lp = RenderLoop::new(gpu.clone(), c, target.clone(), empty(), size).unwrap();
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        lp.on_rendered(Some(Arc::new(move |a| {
            let _ = tx.lock().unwrap().send(a);
        })));
        lp.set_state(PresentationState::Frozen);
        assert_eq!(rx.recv_timeout(TIMEOUT).unwrap(), FrameAction::PresentRetained);
    }
    assert_eq!(target.size(), SizeI::new(40, 30));
    assert_eq!(gpu.read_pixel(&target.texture(), 20, 15).unwrap(), RED);
}

#[test]
fn render_loop_drop_unsubscribes_from_the_source() {
    let t = T::new();
    let src = t.src.clone();
    assert!(src.has_frame_sink());
    drop(t);
    assert!(!src.has_frame_sink());
}

// ---- PreviewTapTargetTests ----

struct P {
    gpu: Arc<Gpu>,
    tap: Arc<PreviewTap>,
    src: Arc<FakeFrameSource>,
    crop: Arc<Mutex<Option<RectI>>>,
    lp: RenderLoop,
}

impl P {
    fn new() -> Self {
        Self::with(empty())
    }

    fn with(overlays: Arc<dyn Fn() -> RenderOverlays + Send + Sync>) -> Self {
        let gpu = Arc::new(Gpu::warp().unwrap());
        let c = Arc::new(Compositor::new(gpu.clone()).unwrap());
        let inner = Arc::new(OffscreenTarget::new(gpu.clone(), SizeI::new(64, 36)).unwrap());
        let tap = Arc::new(PreviewTap::new(gpu.clone(), inner, Duration::from_millis(50)));
        tap.set_enabled(true);
        let lp = RenderLoop::new(gpu.clone(), c, tap.clone(), overlays, None).unwrap();
        let src = Arc::new(FakeFrameSource::new());
        let crop = Arc::new(Mutex::new(Some(RectI::new(0, 0, 64, 36))));
        let cr = crop.clone();
        lp.attach(src.clone(), Arc::new(move |_| *cr.lock().unwrap()));
        Self { gpu, tap, src, crop, lp }
    }

    fn red(&self) -> ID3D11Texture2D {
        self.gpu.solid(64, 36, RED).unwrap()
    }

    /// The first preview frame that matches, from now on.
    fn next_frame(&self, until: impl Fn(&PreviewFrame) -> bool + Send + Sync + 'static) -> Receiver<PreviewFrame> {
        let (tx, rx) = channel();
        let tx = Mutex::new(Some(tx));
        self.tap.on_frame(Some(Arc::new(move |f| {
            if until(&f)
                && let Some(tx) = tx.lock().unwrap().take()
            {
                let _ = tx.send(f);
            }
        })));
        rx
    }
}

fn centre(f: &PreviewFrame) -> u32 {
    f.pixel(f.width / 2, f.height / 2)
}

const S64X36: SizeI = SizeI::new(64, 36);

#[test]
fn enabled_shows_what_was_presented_at_the_fitted_size() {
    let p = P::new();
    let red = p.red();
    let f = p.next_frame(|f| centre(f) == RED);
    p.src.emit(&red, S64X36);
    let frame = f.recv_timeout(TIMEOUT).expect("a red preview");
    assert_eq!(SizeI::new(frame.width as i32, frame.height as i32), PreviewSize::fit(S64X36, PreviewSize::MAX));
}

#[test]
fn cover_right_after_a_live_frame_still_reaches_the_preview() {
    // A still screen: nothing renders after the cover. The preview must not keep showing Live.
    let p = P::new();
    let red = p.red();
    let live = p.next_frame(|f| centre(f) == RED);
    p.src.emit(&red, S64X36);
    live.recv_timeout(TIMEOUT).expect("a red preview");
    let covered = p.next_frame(|f| centre(f) == BLACK);
    p.lp.set_state(PresentationState::Covered);
    covered.recv_timeout(TIMEOUT).expect("a black preview");
}

#[test]
fn output_resize_resizes_the_preview() {
    let p = P::new();
    let red = p.red();
    let first = p.next_frame(|f| f.width == 64);
    p.src.emit(&red, S64X36);
    first.recv_timeout(TIMEOUT).expect("a 64-wide preview");
    *p.crop.lock().unwrap() = Some(RectI::new(0, 0, 32, 32));
    let resized = p.next_frame(|f| f.width == 32 && f.height == 32);
    p.src.emit(&red, S64X36);
    resized.recv_timeout(TIMEOUT).expect("a 32x32 preview");
}

#[test]
fn disabled_nothing_arrives() {
    let p = P::new();
    p.tap.set_enabled(false);
    let frames = Arc::new(AtomicUsize::new(0));
    let n = frames.clone();
    p.tap.on_frame(Some(Arc::new(move |_| {
        n.fetch_add(1, Ordering::SeqCst);
    })));
    let red = p.red();
    p.src.emit(&red, S64X36);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(frames.load(Ordering::SeqCst), 0);
}

#[test]
fn dispose_stops_events() {
    let p = P::new();
    let red = p.red();
    let disposed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let after = Arc::new(AtomicUsize::new(0));
    let (d, a) = (disposed.clone(), after.clone());
    p.tap.on_frame(Some(Arc::new(move |_| {
        if d.load(Ordering::SeqCst) {
            a.fetch_add(1, Ordering::SeqCst);
        }
    })));
    p.src.emit(&red, S64X36); // a readback may be in flight while disposing
    p.tap.dispose();
    disposed.store(true, Ordering::SeqCst);
    p.src.emit(&red, S64X36); // the loop keeps presenting through a disposed tap: no crash, no event
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(after.load(Ordering::SeqCst), 0);
}

// ---- the preview shows exactly what the audience gets (F3, M9) ----

#[test]
fn the_preview_shows_the_ink_the_audience_sees() {
    use ruya_core::geometry::Vec2;
    use ruya_core::ink::{InkPen, InkStroke, InkTool};
    let pen = InkPen { tool: InkTool::Pen, color_rgba: [0.0, 1.0, 0.0, 1.0], width: 12.0 };
    let stroke = InkStroke::new(vec![Vec2::new(0.0, 18.0), Vec2::new(64.0, 18.0)], Some(pen));
    let p = P::with(Arc::new(move || RenderOverlays { ink: Arc::from([stroke.clone()]), show_ink: true, ..RenderOverlays::empty() }));
    let red = p.red();
    let inked = p.next_frame(|f| centre(f) == GREEN);
    p.src.emit(&red, S64X36);
    inked.recv_timeout(TIMEOUT).expect("the green stroke in the preview, over the red frame");
}

#[test]
fn the_preview_shows_the_zoomed_view_the_audience_sees() {
    use ruya_core::effects::ViewRect;
    // Blue top-left quarter, red elsewhere; zoomed onto that quarter, the whole picture is blue.
    let zoom = ViewRect { x: 0.0, y: 0.0, width: 32.0, height: 18.0 };
    let p = P::with(Arc::new(move || RenderOverlays { zoom: Some(zoom), ..RenderOverlays::empty() }));
    let frame = p.gpu.texture_with(64, 36, |x, y| if x < 32 && y < 18 { BLUE } else { RED }).unwrap();
    let zoomed = p.next_frame(|f| centre(f) == BLUE);
    p.src.emit(&frame, S64X36);
    zoomed.recv_timeout(TIMEOUT).expect("the zoomed view in the preview");
}

/// Hidden apps: a hidden app's window on the captured screen is grayed in the live frame, and the
/// frozen picture keeps the gray. The test window stands in for the hidden app (this test's exe).
#[test]
#[ignore = "desktop"]
fn render_loop_grays_a_hidden_apps_window_live_and_frozen() {
    use ruya_core::effects::{HiddenApps, Hiding};
    use ruya_core::geometry::PointI;
    let t = T::new();
    let _w = common::SolidColorTestWindow::new(BLUE, RectI::new(500, 500, 20, 20));
    let exe = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_lowercase();
    let apps = HiddenApps { exes: vec![exe], notifications: false };
    // The 32×32 frame shows the screen from (484, 484): the window sits in its middle.
    t.lp.set_hiding(Some(Hiding { apps, origin: PointI::new(484, 484), color: [0.0, 1.0, 0.0, 1.0] }));
    let red = t.solid(RED);
    t.src.emit(&red, S32);
    t.wait(FrameAction::PresentLiveAndRetain);
    assert_eq!(t.pixel(), GREEN);
    t.lp.set_state(PresentationState::Frozen);
    t.wait(FrameAction::PresentRetained);
    assert_eq!(t.pixel(), GREEN);
    t.lp.set_state(PresentationState::Live);
    t.lp.set_hiding(None);
    t.src.emit(&red, S32);
    t.wait(FrameAction::PresentLiveAndRetain);
    assert_eq!(t.pixel(), RED);
}

/// Hidden apps: turning hiding on while the screen stays still (no new frame) grays what the
/// audience sees at once, and so does turning it on while Frozen.
#[rstest::rstest]
#[case(PresentationState::Live)]
#[case(PresentationState::Frozen)]
#[ignore = "desktop"]
fn render_loop_hiding_turned_on_grays_the_picture_without_a_new_frame(#[case] state: PresentationState) {
    use ruya_core::effects::{HiddenApps, Hiding};
    use ruya_core::geometry::PointI;
    let t = T::new();
    let _w = common::SolidColorTestWindow::new(BLUE, RectI::new(500, 500, 20, 20));
    let red = t.solid(RED);
    t.src.emit(&red, S32);
    t.wait(FrameAction::PresentLiveAndRetain);
    assert_eq!(t.pixel(), RED);
    if state == PresentationState::Frozen {
        t.lp.set_state(state);
        t.wait(FrameAction::PresentRetained);
    }
    let exe = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_lowercase();
    let apps = HiddenApps { exes: vec![exe], notifications: false };
    t.drain();
    t.lp.set_hiding(Some(Hiding { apps, origin: PointI::new(484, 484), color: [0.0, 1.0, 0.0, 1.0] }));
    t.wait(FrameAction::PresentRetained);
    assert_eq!(t.pixel(), GREEN);
}

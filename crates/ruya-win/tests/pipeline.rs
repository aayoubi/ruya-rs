//! The whole M2 pipeline as `ruya-cli --share-region` builds it, watched the way a meeting app
//! watches it: Windows Graphics Capture of the off-screen "Sharing Region" window (QA B1–B2).
//! Desktop lane.
#![cfg(windows)]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use common::{SolidColorTestWindow, per_monitor_dpi};
use ruya_core::geometry::{OutputPlacement, PointI, RectI};
use ruya_core::presentation::{PresentationState, RenderOverlays};
use ruya_win::capture::{FrameSource, WgcFrameSource, item_for_monitor, item_for_window};
use ruya_win::graphics::{Compositor, Gpu};
use ruya_win::output::{OutputWindow, RenderLoop};
use ruya_win::windowing::monitors;

const MAGENTA: u32 = 0xFFFF00FF;
const BLACK: u32 = 0xFF000000;

/// Polls the audience's centre pixel until `ok`, for up to 3 s.
fn until(audience: &AtomicU32, what: &str, ok: impl Fn(u32) -> bool) -> u32 {
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        let px = audience.load(Ordering::SeqCst);
        if ok(px) {
            return px;
        }
        assert!(Instant::now() < end, "the audience never saw {what} (last {px:08X})");
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
#[ignore = "desktop"]
fn share_region_live_freeze_cover_as_the_audience_sees_it() {
    per_monitor_dpi();
    let mon = monitors::monitors()[0];
    let region = RectI::new(mon.bounds.x + 120, mon.bounds.y + 120, 320, 200);
    let mut shown = SolidColorTestWindow::new(MAGENTA, region);

    // The presenter side, as in ruya-cli.
    let gpu = Arc::new(Gpu::new().unwrap());
    let bounds: Vec<RectI> = monitors::monitors().iter().map(|m| m.bounds).collect();
    let output = Arc::new(OutputWindow::new(gpu.clone(), region.size(), Some(OutputPlacement::offscreen(&bounds))).unwrap());
    let render = RenderLoop::new(
        gpu.clone(),
        Arc::new(Compositor::new(gpu.clone()).unwrap()),
        output.clone(),
        Arc::new(RenderOverlays::empty),
        None,
    )
    .unwrap();
    let source = Arc::new(WgcFrameSource::new(gpu.clone(), item_for_monitor(mon.hmonitor()).unwrap(), false).unwrap());
    let crop = region.offset(PointI::new(-mon.bounds.x, -mon.bounds.y));
    render.attach(source.clone(), Arc::new(move |_| Some(crop)));
    source.start().unwrap();

    // The audience side: a window capture of "Sharing Region", like Teams.
    let audience = Arc::new(AtomicU32::new(0));
    let viewer = WgcFrameSource::new(gpu.clone(), item_for_window(output.hwnd()).unwrap(), false).unwrap();
    let (g, a) = (gpu.clone(), audience.clone());
    viewer.set_frame_sink(Some(Arc::new(move |f| {
        let c = f.content_size;
        a.store(g.read_pixel(&f.texture, c.width as u32 / 2, c.height as u32 / 2).unwrap(), Ordering::SeqCst);
    })));
    viewer.start().unwrap();

    until(&audience, "the region live", |p| p == MAGENTA);
    render.set_state(PresentationState::Frozen);
    shown.move_to(RectI::new(region.x + 2000, region.y, 320, 200)); // the region changes…
    std::thread::sleep(Duration::from_millis(400));
    until(&audience, "the frozen frame", |p| p == MAGENTA); // …but the audience keeps the frozen frame
    render.set_state(PresentationState::Covered);
    until(&audience, "the cover", |p| p == BLACK);
    render.set_state(PresentationState::Live);
    until(&audience, "the region live again", |p| p != MAGENTA && p != BLACK && p != 0);
    shown.move_to(region);
    until(&audience, "the window back in the region", |p| p == MAGENTA);

    drop(viewer);
    drop(render);
    drop(source);
    shown.close();
}

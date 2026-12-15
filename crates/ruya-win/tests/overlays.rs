//! The presenter overlays (C#: `FrameOverlayTests`, `FrameFollowsWindowTests`, `InkOverlayTests`,
//! `OverlayOwnershipSpikeTests`; spike S11). Desktop: real windows, no input injected (drags and
//! strokes are simulated on the overlay thread).
#![cfg(windows)]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::SolidColorTestWindow;
use ruya_core::effects::Redactions;
use ruya_core::geometry::{PointI, RectI};
use ruya_core::ink::{InkModel, InkTool};
use ruya_core::window::WindowId;
use ruya_win::overlay::{BAND, BORDER, FrameSpec, InkSpec, OverlayCommand, OverlayEvent, Overlays, Simulated};
use ruya_win::windowing::{enumerator, exclusion, monitors};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::*;

const GUTTER: i32 = BAND / 2 + BORDER;

fn start() -> (Overlays, async_channel::Receiver<OverlayEvent>) {
    common::per_monitor_dpi();
    Overlays::start().expect("overlay thread")
}

fn frame_spec(region: RectI, follow: Option<HWND>, region_share: bool) -> FrameSpec {
    FrameSpec {
        region,
        color: 0xE5484D,
        dashed: false,
        editable: true,
        region_share,
        follow: follow.map(enumerator::id),
        note: None,
        zoom: None,
        occluders: Vec::new(),
    }
}

fn win_rect(h: HWND) -> RectI {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    RectI::from_edges(r.left, r.top, r.right, r.bottom)
}

fn visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() }
}

fn ex_style(h: HWND) -> isize {
    unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) }
}

fn topmost(h: HWND) -> bool {
    ex_style(h) & WS_EX_TOPMOST.0 as isize != 0
}

fn owner(h: HWND) -> Option<HWND> {
    unsafe { GetWindow(h, GW_OWNER).ok() }
}

/// Is `a` anywhere above `b` in the z-order?
fn above(a: HWND, b: HWND) -> bool {
    let mut h = unsafe { GetWindow(b, GW_HWNDPREV) };
    while let Ok(w) = h {
        if w == a {
            return true;
        }
        h = unsafe { GetWindow(w, GW_HWNDPREV) };
    }
    false
}

/// An ordinary (not always-on-top) window, at the top of the normal band. HWND_TOP is ignored for
/// a background process; topmost-then-not puts the window at the top of the normal band.
fn untopmost_to_front(h: HWND) {
    unsafe {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        let _ = SetWindowPos(h, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
    }
}

fn wait(what: impl Fn() -> bool, ms: u64) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    what()
}

fn next_request(rx: &async_channel::Receiver<OverlayEvent>) -> Option<RectI> {
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        if let Ok(OverlayEvent::FrameRequested(0, r)) = rx.try_recv() {
            return Some(r);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

/// A region well inside the primary screen.
fn primary() -> RectI {
    // The primary screen holds the origin.
    monitors::monitors().into_iter().find(|m| m.bounds.contains(PointI::new(0, 0))).expect("a primary monitor").bounds
}

// ---- frame ----

#[test]
#[ignore = "desktop"]
fn frame_shows_around_the_region_topmost_and_excluded() {
    let (o, _) = start();
    let p = primary();
    let region = RectI::new(p.x + 200, p.y + 200, 400, 300);
    o.send(OverlayCommand::Frame(Some(frame_spec(region, None, true))));
    assert!(o.flush());
    let f = o.frame_hwnd();
    assert!(visible(f));
    assert_eq!(win_rect(f), RectI::new(region.x - GUTTER, region.y - GUTTER, region.width + 2 * GUTTER, region.height + 2 * GUTTER));
    assert!(topmost(f), "a region's frame stays on top");
    assert_eq!(owner(f), None);
    assert_eq!(exclusion::affinity(f), exclusion::EXCLUDED);
    o.send(OverlayCommand::Frame(None));
    assert!(o.flush());
    assert!(!visible(f), "hidden with no share");
}

#[test]
#[ignore = "desktop"]
fn frame_drag_moves_and_snaps_to_the_screen_edge() {
    let (o, rx) = start();
    let p = primary();
    let region = RectI::new(p.x + 40, p.y + 200, 400, 300);
    o.send(OverlayCommand::Frame(Some(frame_spec(region, None, true))));
    assert!(o.flush());
    // The top edge (between the corners) moves the frame.
    let grab = PointI::new(region.x + 200, region.y);
    o.send(OverlayCommand::Simulate(Simulated::FrameDrag {
        from: grab,
        to: PointI::new(grab.x + 50, grab.y + 20),
        shift: false,
        release: false,
    }));
    assert_eq!(next_request(&rx), Some(RectI::new(region.x + 50, region.y + 20, 400, 300)), "moved");
    // Left edge would land 5 px from the screen's: it snaps there.
    let to = PointI::new(grab.x - (region.x - p.x) + 5, grab.y + 20);
    o.send(OverlayCommand::Simulate(Simulated::FrameDrag { from: grab, to, shift: false, release: true }));
    assert_eq!(next_request(&rx).map(|r| r.x), Some(p.x), "snapped to the screen's left edge");
}

#[test]
#[ignore = "desktop"]
fn frame_corner_resizes() {
    let (o, rx) = start();
    let p = primary();
    let region = RectI::new(p.x + 300, p.y + 300, 400, 300);
    o.send(OverlayCommand::Frame(Some(frame_spec(region, None, false))));
    assert!(o.flush());
    let corner = PointI::new(region.right(), region.bottom());
    o.send(OverlayCommand::Simulate(Simulated::FrameDrag {
        from: corner,
        to: PointI::new(corner.x + 60, corner.y + 40),
        shift: false,
        release: true,
    }));
    assert_eq!(next_request(&rx), Some(RectI::new(region.x, region.y, 460, 340)));
}

#[test]
#[ignore = "desktop"]
fn a_frame_that_cannot_be_edited_ignores_drags() {
    let (o, rx) = start();
    let p = primary();
    let region = RectI::new(p.x + 300, p.y + 300, 400, 300);
    o.send(OverlayCommand::Frame(Some(FrameSpec { editable: false, ..frame_spec(region, None, false) })));
    assert!(o.flush());
    let grab = PointI::new(region.x + 200, region.y);
    o.send(OverlayCommand::Simulate(Simulated::FrameDrag {
        from: grab,
        to: PointI::new(grab.x + 50, grab.y),
        shift: false,
        release: true,
    }));
    assert!(o.flush());
    assert!(rx.try_recv().is_err());
}

// ---- frames follow their window (C#: FrameFollowsWindowTests) ----

#[test]
#[ignore = "desktop"]
fn window_share_another_app_in_front_covers_the_frame_and_bringing_the_app_back_shows_it() {
    let (o, _) = start();
    let p = primary();
    let s_rect = RectI::new(p.x + 200, p.y + 150, 220, 200);
    let shared = SolidColorTestWindow::new(0xFFC03030, s_rect);
    let other = SolidColorTestWindow::new(0xFF3030C0, RectI::new(s_rect.right() - 20, p.y + 120, 200, 260));
    untopmost_to_front(shared.hwnd());
    untopmost_to_front(other.hwnd());
    o.send(OverlayCommand::Frame(Some(frame_spec(s_rect, Some(shared.hwnd()), false))));
    assert!(o.flush());
    let f = o.frame_hwnd();
    assert_eq!(owner(f), Some(shared.hwnd()), "owned by the shared window");
    assert!(!topmost(f), "in the normal band, like the app");
    assert!(wait(|| above(f, shared.hwnd()), 1000), "just above the app");
    assert!(above(other.hwnd(), f), "the other app in front covers the frame");
    untopmost_to_front(shared.hwnd());
    assert!(wait(|| above(f, other.hwnd()), 1000), "bringing the app back brings its frame");
}

#[test]
#[ignore = "desktop"]
fn always_on_top_app_its_frame_is_topmost_too() {
    let (o, _) = start();
    let p = primary();
    let s_rect = RectI::new(p.x + 200, p.y + 150, 220, 200);
    let shared = SolidColorTestWindow::new(0xFFC03030, s_rect); // test windows are always on top
    o.send(OverlayCommand::Frame(Some(frame_spec(s_rect, Some(shared.hwnd()), false))));
    assert!(o.flush());
    let f = o.frame_hwnd();
    assert!(wait(|| topmost(f), 1000), "topmost like its app");
    assert!(wait(|| above(f, shared.hwnd()), 1000));
}

#[test]
#[ignore = "desktop"]
fn switching_the_shared_window_moves_the_overlays_and_a_region_puts_them_back_on_top() {
    let (o, _) = start();
    let p = primary();
    let a = SolidColorTestWindow::new(0xFFC03030, RectI::new(p.x + 100, p.y + 100, 200, 150));
    let b = SolidColorTestWindow::new(0xFF30C030, RectI::new(p.x + 400, p.y + 100, 200, 150));
    untopmost_to_front(a.hwnd());
    untopmost_to_front(b.hwnd());
    let f = o.frame_hwnd();
    o.send(OverlayCommand::Frame(Some(frame_spec(win_rect(a.hwnd()), Some(a.hwnd()), false))));
    assert!(o.flush());
    assert_eq!(owner(f), Some(a.hwnd()));
    o.send(OverlayCommand::Frame(Some(frame_spec(win_rect(b.hwnd()), Some(b.hwnd()), false))));
    assert!(o.flush());
    assert_eq!(owner(f), Some(b.hwnd()), "moved to the new window");
    o.send(OverlayCommand::Frame(Some(frame_spec(RectI::new(p.x + 100, p.y + 400, 300, 200), None, true))));
    assert!(o.flush());
    assert_eq!(owner(f), None);
    assert!(wait(|| topmost(f), 1000), "a region's frame is on top again");
}

// ---- ownership (S11; C#: OverlayOwnershipSpikeTests) ----

#[test]
#[ignore = "desktop"]
fn an_owned_overlay_keeps_its_input_queue_detached_from_the_app() {
    let (o, _) = start();
    let p = primary();
    let app = SolidColorTestWindow::new(0xFFC03030, RectI::new(p.x + 200, p.y + 150, 220, 200));
    untopmost_to_front(app.hwnd());
    o.send(OverlayCommand::Frame(Some(frame_spec(win_rect(app.hwnd()), Some(app.hwnd()), false))));
    assert!(o.flush());
    let f = o.frame_hwnd();
    let (overlay_thread, app_thread) = unsafe { (GetWindowThreadProcessId(f, None), GetWindowThreadProcessId(app.hwnd(), None)) };
    // Detaching succeeds only if the threads were attached.
    let attached = unsafe { AttachThreadInput(overlay_thread, app_thread, false).as_bool() };
    assert!(!attached, "owning attached the input queues");
    assert_ne!(overlay_thread, unsafe { GetCurrentThreadId() });
}

#[test]
#[ignore = "desktop"]
fn when_its_owner_is_destroyed_the_overlay_loses_it_and_lives() {
    let (o, _) = start();
    let p = primary();
    let mut app = SolidColorTestWindow::new(0xFFC03030, RectI::new(p.x + 200, p.y + 150, 220, 200));
    o.send(OverlayCommand::Frame(Some(frame_spec(win_rect(app.hwnd()), Some(app.hwnd()), false))));
    assert!(o.flush());
    let f = o.frame_hwnd();
    app.close();
    std::thread::sleep(Duration::from_millis(200));
    assert!(unsafe { IsWindow(Some(f)).as_bool() }, "not destroyed across threads");
    // Ruya closes or retargets it itself (the session hears that the window closed).
    o.send(OverlayCommand::Frame(None));
    assert!(o.flush());
    assert!(!visible(f));
}

#[test]
#[ignore = "desktop"]
fn a_hung_app_does_not_stall_its_overlay() {
    let (o, _) = start();
    let p = primary();
    let app = SolidColorTestWindow::new(0xFFC03030, RectI::new(p.x + 200, p.y + 150, 220, 200));
    untopmost_to_front(app.hwnd());
    app.hang(Duration::from_millis(3000));
    std::thread::sleep(Duration::from_millis(100));
    let started = Instant::now();
    o.send(OverlayCommand::Frame(Some(frame_spec(win_rect(app.hwnd()), Some(app.hwnd()), false))));
    assert!(o.flush());
    let r = RectI::new(p.x + 260, p.y + 150, 220, 200);
    o.send(OverlayCommand::Frame(Some(frame_spec(r, Some(app.hwnd()), false))));
    assert!(o.flush());
    let took = started.elapsed();
    assert!(took < Duration::from_millis(1000), "following and moving took {took:?} with the app hung");
}

// ---- ink (C#: InkOverlayTests) ----

struct Ink {
    ink: Arc<InkModel>,
    redactions: Arc<Redactions>,
}

fn ink_spec(region: RectI, drawing: bool, redacting: bool) -> (InkSpec, Ink) {
    let (ink, redactions) = (Arc::new(InkModel::new()), Arc::new(Redactions::new()));
    let spec = InkSpec {
        region,
        follow: None::<WindowId>,
        drawing,
        redacting,
        ink: ink.clone(),
        redactions: redactions.clone(),
        pen_rgba: [1.0, 0.23, 0.19, 1.0],
        pen_width: 4.0,
        occluders: Vec::new(),
    };
    (spec, Ink { ink, redactions })
}

#[test]
#[ignore = "desktop"]
fn draw_mode_catches_the_mouse_and_the_modifier_at_the_press_picks_the_shape() {
    let (o, _) = start();
    let p = primary();
    let region = RectI::new(p.x + 200, p.y + 200, 400, 300);
    let (spec, m) = ink_spec(region, false, false);
    o.send(OverlayCommand::Ink(Some(spec.clone())));
    assert!(o.flush());
    let h = o.ink_hwnd();
    assert!(!visible(h), "nothing to show, not drawing: no window over the app");
    o.send(OverlayCommand::Ink(Some(InkSpec { drawing: true, ..spec })));
    assert!(o.flush());
    assert!(visible(h));
    assert_eq!(win_rect(h), region, "exactly over the shared area");
    assert_eq!(ex_style(h) & WS_EX_TRANSPARENT.0 as isize, 0, "catches the mouse");
    assert_ne!(ex_style(h) & WS_EX_NOACTIVATE.0 as isize, 0, "never activates");
    let at = |x: i32, y: i32| PointI::new(region.x + x, region.y + y);
    for (mods, tool) in [
        ((false, false, false), InkTool::Pen),
        ((true, false, false), InkTool::Rectangle),
        ((false, true, false), InkTool::Line),
        ((false, false, true), InkTool::Ellipse),
    ] {
        o.send(OverlayCommand::Simulate(Simulated::InkStroke { points: vec![at(20, 20), at(80, 60), at(140, 90)], modifiers: mods }));
        assert!(o.flush());
        assert_eq!(m.ink.snapshot().last().map(|s| s.tool()), Some(tool), "{mods:?}");
    }
    assert_eq!(m.ink.snapshot().len(), 4);
    let first = &m.ink.snapshot()[0];
    assert_eq!((first.points[0].x, first.points[0].y), (20.0, 20.0), "in output space (the shared area's top-left is 0,0)");
    assert!(m.redactions.snapshot().is_empty());
}

#[test]
#[ignore = "desktop"]
fn redact_mode_drag_adds_a_box_and_outside_points_are_dropped() {
    let (o, _) = start();
    let p = primary();
    let region = RectI::new(p.x + 200, p.y + 200, 400, 300);
    let (spec, m) = ink_spec(region, false, true);
    o.send(OverlayCommand::Ink(Some(spec)));
    let at = |x: i32, y: i32| PointI::new(region.x + x, region.y + y);
    o.send(OverlayCommand::Simulate(Simulated::InkStroke { points: vec![at(20, 20), at(120, 80)], modifiers: (true, false, false) }));
    assert!(o.flush());
    assert_eq!(m.redactions.snapshot().len(), 1, "a redaction box");
    assert!(m.ink.snapshot().is_empty(), "not a rectangle drawing");
    // A press outside the shared area starts nothing.
    o.send(OverlayCommand::Simulate(Simulated::InkStroke { points: vec![at(-30, 20), at(100, 100)], modifiers: (false, false, false) }));
    assert!(o.flush());
    assert_eq!(m.redactions.snapshot().len(), 1);
}

#[test]
#[ignore = "desktop"]
fn draw_off_lets_clicks_through_and_keeps_showing_the_ink() {
    let (o, _) = start();
    let p = primary();
    let region = RectI::new(p.x + 200, p.y + 200, 400, 300);
    let (spec, m) = ink_spec(region, true, false);
    o.send(OverlayCommand::Ink(Some(spec.clone())));
    let at = |x: i32, y: i32| PointI::new(region.x + x, region.y + y);
    o.send(OverlayCommand::Simulate(Simulated::InkStroke { points: vec![at(20, 20), at(120, 80)], modifiers: (false, false, false) }));
    o.send(OverlayCommand::Ink(Some(InkSpec { drawing: false, ..spec })));
    assert!(o.flush());
    let h = o.ink_hwnd();
    assert!(visible(h), "the ink stays visible to the presenter");
    assert_ne!(ex_style(h) & WS_EX_TRANSPARENT.0 as isize, 0, "clicks reach the app");
    m.ink.clear(); // as Clear ink does, from another thread
    assert!(wait(|| !visible(h), 1000), "nothing left to show: the overlay goes");
}

// ---- tiled (C#: TiledOverlayTests) ----

fn tile_hwnds(o: &Overlays, tile: usize) -> (HWND, HWND) {
    let t = o.inspect(tile);
    let h = |x: Option<(isize, Vec<RectI>)>| HWND(x.map_or(0, |(h, _)| h) as *mut _);
    (h(t.frame), h(t.ink))
}

#[test]
#[ignore = "desktop"]
fn two_tiles_two_frames_and_two_ink_overlays_over_their_windows() {
    let (o, _) = start();
    let p = primary();
    let (ra, rb) = (RectI::new(p.x + 100, p.y + 150, 320, 240), RectI::new(p.x + 600, p.y + 150, 320, 240));
    let (ia, _ma) = ink_spec(ra, true, false);
    let (ib, _mb) = ink_spec(rb, true, false);
    o.send(OverlayCommand::Frames(vec![Some(frame_spec(ra, None, false)), Some(frame_spec(rb, None, false))]));
    o.send(OverlayCommand::Inks(vec![Some(ia), Some(ib)]));
    assert!(o.flush());
    let ((fa, ka), (fb, kb)) = (tile_hwnds(&o, 0), tile_hwnds(&o, 1));
    assert!(fa != fb && ka != kb, "a frame and an ink overlay each");
    assert!(visible(fa) && visible(fb) && visible(ka) && visible(kb));
    assert_eq!(win_rect(fb), RectI::new(rb.x - GUTTER, rb.y - GUTTER, rb.width + 2 * GUTTER, rb.height + 2 * GUTTER));
    assert_eq!(win_rect(kb), rb);
    for h in [fb, kb] {
        assert_eq!(exclusion::affinity(h), exclusion::EXCLUDED, "tile overlays are excluded from capture too");
    }
    // Back to one tile: the second tile's overlays go.
    o.send(OverlayCommand::Frame(Some(frame_spec(ra, None, false))));
    o.send(OverlayCommand::Ink(None));
    assert!(o.flush());
    assert!(!visible(fb) && !visible(kb) && !visible(ka));
    assert!(visible(fa));
}

#[test]
#[ignore = "desktop"]
fn a_stroke_over_window_2_lands_in_tile_2() {
    let (o, _) = start();
    let p = primary();
    let (ra, rb) = (RectI::new(p.x + 100, p.y + 150, 320, 240), RectI::new(p.x + 600, p.y + 150, 320, 240));
    let (ia, ma) = ink_spec(ra, true, false);
    let (ib, mb) = ink_spec(rb, true, false);
    o.send(OverlayCommand::Inks(vec![Some(ia), Some(ib)]));
    let at = |x: i32, y: i32| PointI::new(rb.x + x, rb.y + y);
    o.send(OverlayCommand::Simulate(Simulated::InkStroke { points: vec![at(20, 20), at(120, 80)], modifiers: (false, false, false) }));
    assert!(o.flush());
    assert!(ma.ink.snapshot().is_empty());
    assert_eq!(mb.ink.snapshot().len(), 1);
    assert_eq!((mb.ink.snapshot()[0].points[0].x, mb.ink.snapshot()[0].points[0].y), (20.0, 20.0), "in tile 2's own space");
}

#[test]
#[ignore = "desktop"]
fn where_b_covers_a_the_overlays_of_a_leave_a_hole_and_strokes_go_to_b() {
    let (o, _) = start();
    let p = primary();
    let ra = RectI::new(p.x + 100, p.y + 150, 400, 300);
    let rb = RectI::new(p.x + 300, p.y + 250, 400, 300); // in front, over A's bottom-right
    let (ia, ma) = ink_spec(ra, true, false);
    let (ib, mb) = ink_spec(rb, true, false);
    let ia = InkSpec { occluders: vec![rb], ..ia };
    o.send(OverlayCommand::Frames(vec![
        Some(FrameSpec { occluders: vec![rb], ..frame_spec(ra, None, false) }),
        Some(frame_spec(rb, None, false)),
    ]));
    o.send(OverlayCommand::Inks(vec![Some(ia), Some(ib)]));
    assert!(o.flush());
    let t = o.inspect(0);
    let hole = RectI::new(200, 100, 200, 200); // B's part over A, in A's ink overlay's own coordinates
    assert_eq!(t.ink.as_ref().map(|i| i.1.clone()), Some(vec![hole]));
    assert!(t.frame.as_ref().is_some_and(|f| !f.1.is_empty()), "the frame leaves it out too");
    assert!(o.inspect(1).ink.is_some_and(|i| i.1.is_empty()), "nothing covers B");
    // A press where B covers A goes to B.
    let at = PointI::new(rb.x + 40, rb.y + 40);
    o.send(OverlayCommand::Simulate(Simulated::InkStroke {
        points: vec![at, PointI::new(at.x + 60, at.y + 30)],
        modifiers: (false, false, false),
    }));
    assert!(o.flush());
    assert!(ma.ink.snapshot().is_empty(), "nothing drawn on the back window");
    assert_eq!(mb.ink.snapshot().len(), 1);
    // Clicks there reach what is under it: A's ink overlay isn't hit (alpha 0).
    let (_, ka) = tile_hwnds(&o, 0);
    let hit = unsafe { WindowFromPoint(windows::Win32::Foundation::POINT { x: ra.x + hole.x + 150, y: ra.y + hole.y + 150 }) };
    assert_ne!(hit, ka, "A's overlay is click-through in the hole");
}

#[test]
#[ignore = "desktop"]
fn bringing_the_back_window_forward_moves_the_hole() {
    let (o, _) = start();
    let p = primary();
    let ra = RectI::new(p.x + 100, p.y + 150, 400, 300);
    let rb = RectI::new(p.x + 300, p.y + 250, 400, 300);
    let (ia, _ma) = ink_spec(ra, true, false);
    let (ib, _mb) = ink_spec(rb, true, false);
    o.send(OverlayCommand::Inks(vec![Some(InkSpec { occluders: vec![rb], ..ia.clone() }), Some(ib.clone())]));
    assert!(o.flush());
    assert!(!o.inspect(0).ink.unwrap().1.is_empty());
    o.send(OverlayCommand::Inks(vec![Some(ia), Some(InkSpec { occluders: vec![ra], ..ib })]));
    assert!(o.flush());
    assert!(o.inspect(0).ink.unwrap().1.is_empty());
    assert_eq!(o.inspect(1).ink.unwrap().1, vec![RectI::new(0, 0, 200, 200)]);
}

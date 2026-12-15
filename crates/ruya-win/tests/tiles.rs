//! C#: `TileCompositorTests`, `TileTargetTests`, `TiledRenderLoopBasicsTests`, `TiledRenderLoopTests`
//! (WARP: no desktop needed).
#![cfg(windows)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ruya_core::effects::ViewRect;
use ruya_core::geometry::{Arrangement, PointI, RectI, SizeI, TileLayout, Vec2};
use ruya_core::presentation::{PresentationState, SpotlightFx, TiledOverlays};
use ruya_win::graphics::placeholder::Placeholder;
use ruya_win::graphics::{Gpu, SolidPlaceholder, TileCompositor};
use ruya_win::output::{OffscreenTarget, RenderTarget, TileTarget, TiledRenderLoop};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{D2D1_INTERPOLATION_MODE_LINEAR, ID2D1Bitmap1, ID2D1DeviceContext};

use PresentationState::*;

const RED: u32 = 0xFFFF0000;
const GREEN: u32 = 0xFF00FF00;
const BLUE: u32 = 0xFF0000FF;
const WHITE: u32 = 0xFFFFFFFF;
const BACKGROUND: u32 = 0xFF1E1E1E;

struct Fixture {
    gpu: Arc<Gpu>,
    c: TileCompositor,
}

fn fixture() -> Fixture {
    let gpu = Arc::new(Gpu::warp().unwrap());
    Fixture { c: TileCompositor::new(gpu.clone()), gpu }
}

impl Fixture {
    fn target(&self, w: u32, h: u32) -> windows::Win32::Graphics::Direct3D11::ID3D11Texture2D {
        self.gpu.texture_with(w, h, |_, _| 0).unwrap()
    }

    fn tile(&self, color: Option<u32>) -> Arc<TileTarget> {
        let t = Arc::new(TileTarget::new(self.gpu.clone(), SizeI::new(192, 108)).unwrap());
        if let Some(c) = color {
            self.fill(&t, |_, _| c);
        }
        t
    }

    fn fill(&self, t: &TileTarget, argb: impl Fn(u32, u32) -> u32) {
        let s = t.size();
        let src = self.gpu.texture_with(s.width as u32, s.height as u32, argb).unwrap();
        {
            let ctx = self.gpu.context();
            unsafe { ctx.CopyResource(&t.back_buffer().unwrap(), &src) };
        }
        t.present().unwrap();
    }

    fn render(
        &self,
        t: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
        s: PresentationState,
        tiles: &[Arc<TileTarget>],
        fx: &TiledOverlays,
    ) {
        self.c.render(&self.gpu.context(), t, s, tiles, fx).unwrap();
    }

    fn px(&self, t: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D, x: u32, y: u32) -> u32 {
        self.gpu.read_pixel(t, x, y).unwrap()
    }
}

fn near(expected: u32, actual: u32, tol: i32) -> bool {
    (0..32).step_by(8).all(|s| (((actual >> s) & 0xFF) as i32 - ((expected >> s) & 0xFF) as i32).abs() <= tol)
}

#[track_caller]
fn assert_near(expected: u32, actual: u32) {
    assert!(near(expected, actual, 3), "expected {expected:#010X}, got {actual:#010X}");
}

#[track_caller]
fn assert_near_tol(expected: u32, actual: u32, tol: i32) {
    assert!(near(expected, actual, tol), "expected {expected:#010X}, got {actual:#010X}");
}

fn no_fx() -> TiledOverlays {
    TiledOverlays::default()
}

fn white() -> Box<dyn Placeholder> {
    Box::new(SolidPlaceholder([1.0, 1.0, 1.0, 1.0]))
}

/// Draws the last live picture when it has one, white otherwise.
struct LastFrame;

impl Placeholder for LastFrame {
    fn draw(&mut self, dc: &ID2D1DeviceContext, size: SizeI, last: Option<&ID2D1Bitmap1>) -> windows::core::Result<()> {
        unsafe {
            match last {
                None => dc.Clear(Some(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 })),
                Some(b) => {
                    let r = D2D_RECT_F { left: 0.0, top: 0.0, right: size.width as f32, bottom: size.height as f32 };
                    dc.DrawBitmap(b, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                }
            }
        }
        Ok(())
    }

    fn wants_last_frame(&self) -> bool {
        true
    }
}

// ---- the grid ----

#[test]
fn two_tiles_land_in_their_cells() {
    let f = fixture();
    let t = f.target(1920, 1080);
    f.render(&t, Live, &[f.tile(Some(RED)), f.tile(Some(BLUE))], &no_fx());
    let cells = TileLayout::cells(2, TileLayout::CANVAS, TileLayout::GAP);
    let mid = |c: RectI| ((c.x + c.width / 2) as u32, (c.y + c.height / 2) as u32);
    let (x, y) = mid(cells[0]);
    assert_near(RED, f.px(&t, x, y));
    let (x, y) = mid(cells[1]);
    assert_near(BLUE, f.px(&t, x, y));
    assert_eq!(BACKGROUND, f.px(&t, 4, 4));
}

#[test]
fn three_bottom_cell_centred() {
    let f = fixture();
    let t = f.target(1920, 1080);
    f.render(&t, Live, &[f.tile(Some(RED)), f.tile(Some(BLUE)), f.tile(Some(GREEN))], &no_fx());
    assert_near(GREEN, f.px(&t, 960, 808));
    assert_eq!(BACKGROUND, f.px(&t, 100, 808));
}

#[test]
fn a_tile_without_a_frame_shows_the_placeholder() {
    let f = fixture();
    f.c.set_placeholder(white());
    let t = f.target(1920, 1080);
    f.render(&t, Live, &[f.tile(Some(RED)), f.tile(None)], &no_fx());
    assert_eq!(WHITE, f.px(&t, 1438, 540));
    assert_near(RED, f.px(&t, 482, 540));
    assert_eq!(BACKGROUND, f.px(&t, 4, 4), "the placeholder stays inside its cell");
    assert_eq!(BACKGROUND, f.px(&t, 960, 540), "the gap between the cells");
}

#[test]
fn covered_draws_the_placeholder_everywhere() {
    let f = fixture();
    f.c.set_placeholder(white());
    let t = f.target(1920, 1080);
    f.render(&t, Covered, &[f.tile(Some(RED)), f.tile(Some(BLUE))], &no_fx());
    for (x, y) in [(482, 540), (1438, 540), (4, 4)] {
        assert_eq!(WHITE, f.px(&t, x, y));
    }
}

#[test]
fn spotlight_dims_the_other_cells() {
    let f = fixture();
    let t = f.target(1920, 1080);
    f.render(&t, Live, &[f.tile(Some(RED)), f.tile(Some(BLUE))], &TiledOverlays { spotlight_tile: Some(0), dim: 0.5, ..no_fx() });
    assert_near(RED, f.px(&t, 482, 540));
    assert_near_tol(0xFF000080, f.px(&t, 1438, 540), 8);
}

#[test]
fn covered_last_frame_is_the_last_live_picture() {
    let f = fixture();
    let t = f.target(1920, 1080);
    let tiles = [f.tile(Some(RED)), f.tile(Some(BLUE))];
    f.c.set_placeholder(Box::new(LastFrame));
    f.render(&t, Live, &tiles, &no_fx());
    for tile in &tiles {
        f.fill(tile, |_, _| GREEN);
    }
    f.render(&t, Frozen, &tiles, &no_fx());
    assert_near(GREEN, f.px(&t, 482, 540)); // frozen still draws the tiles (their loops decide what they hold)
    f.render(&t, Covered, &tiles, &no_fx());
    assert_near(RED, f.px(&t, 482, 540));
}

#[test]
fn covered_last_frame_leaves_out_the_spotlight_dim() {
    let f = fixture();
    let t = f.target(1920, 1080);
    let tiles = [f.tile(Some(RED)), f.tile(Some(BLUE))];
    f.c.set_placeholder(Box::new(LastFrame));
    f.render(&t, Live, &tiles, &TiledOverlays { spotlight_tile: Some(0), dim: 0.5, ..no_fx() });
    assert_near_tol(0xFF000080, f.px(&t, 1438, 540), 8);
    f.render(&t, Covered, &tiles, &no_fx());
    assert_near(BLUE, f.px(&t, 1438, 540));
}

// ---- as arranged ----

const CANVAS: SizeI = SizeI::new(500, 300);

fn arr(back_to_front: &[usize], at: &[(i32, i32)]) -> Arrangement {
    Arrangement {
        canvas: CANVAS,
        origin: PointI::new(0, 0),
        placed: at.iter().map(|&(x, y)| RectI::new(x, y, 192, 108)).collect(),
        back_to_front: back_to_front.to_vec(),
    }
}

fn arr_fx(a: Arrangement, spot: Option<SpotlightFx>, zoom: Option<ViewRect>) -> TiledOverlays {
    TiledOverlays { arranged: Some(a), spotlight: spot, zoom, ..no_fx() }
}

fn spot() -> SpotlightFx {
    SpotlightFx { center: Vec2::new(40.0, 40.0), radius: 20.0, dim: 0.5 }
}

#[test]
fn arranged_the_front_tile_wins_in_an_overlap() {
    let f = fixture();
    let t = f.target(500, 300);
    f.render(&t, Live, &[f.tile(Some(RED)), f.tile(Some(GREEN))], &arr_fx(arr(&[0, 1], &[(0, 0), (100, 50)]), None, None));
    assert_near(GREEN, f.px(&t, 150, 80));
    assert_near(RED, f.px(&t, 20, 20));
    assert_eq!(BACKGROUND, f.px(&t, 480, 280));
}

#[test]
fn arranged_swapped_order_swaps_the_overlap() {
    let f = fixture();
    let t = f.target(500, 300);
    f.render(&t, Live, &[f.tile(Some(RED)), f.tile(Some(GREEN))], &arr_fx(arr(&[1, 0], &[(0, 0), (100, 50)]), None, None));
    assert_near(RED, f.px(&t, 150, 80));
    assert_near(GREEN, f.px(&t, 250, 140));
}

#[test]
fn arranged_background_comes_from_the_background_placeholder() {
    let f = fixture();
    let t = f.target(500, 300);
    f.c.set_background(Box::new(SolidPlaceholder([0.0, 0.0, 1.0, 1.0])));
    f.render(&t, Live, &[f.tile(Some(RED)), f.tile(Some(GREEN))], &arr_fx(arr(&[0, 1], &[(0, 0), (100, 50)]), None, None));
    assert_eq!(BLUE, f.px(&t, 480, 280));
    assert_near(RED, f.px(&t, 20, 20));
}

#[test]
fn arranged_is_drawn_one_to_one() {
    let f = fixture();
    let t = f.target(500, 300);
    let striped = f.tile(None);
    f.fill(&striped, |x, _| if x == 10 { WHITE } else { RED });
    f.render(&t, Live, &[f.tile(Some(GREEN)), striped], &arr_fx(arr(&[0, 1], &[(300, 0), (37, 21)]), None, None));
    assert_eq!(WHITE, f.px(&t, 47, 60));
    assert_eq!(RED, f.px(&t, 46, 60));
    assert_eq!(RED, f.px(&t, 48, 60));
}

#[test]
fn arranged_a_tile_without_a_frame_shows_the_placeholder_in_its_rect() {
    let f = fixture();
    let t = f.target(500, 300);
    f.c.set_placeholder(white());
    f.render(&t, Live, &[f.tile(Some(RED)), f.tile(None)], &arr_fx(arr(&[0, 1], &[(0, 0), (250, 150)]), None, None));
    assert_eq!(WHITE, f.px(&t, 300, 200));
    assert_eq!(BACKGROUND, f.px(&t, 220, 20));
}

#[test]
fn frozen_keeps_the_last_live_layout_even_when_the_layout_changes() {
    let f = fixture();
    let t = f.target(500, 300);
    let tiles = [f.tile(Some(RED)), f.tile(Some(GREEN))];
    f.render(&t, Live, &tiles, &arr_fx(arr(&[0, 1], &[(0, 0), (100, 50)]), None, None));
    f.render(&t, Frozen, &tiles, &arr_fx(arr(&[1, 0], &[(0, 0), (300, 150)]), None, None));
    assert_near(GREEN, f.px(&t, 150, 80));
    assert_eq!(BACKGROUND, f.px(&t, 400, 200));
    f.render(&t, Frozen, &tiles, &no_fx()); // switched to the grid while Frozen
    assert_near(GREEN, f.px(&t, 150, 80));
    assert_near(RED, f.px(&t, 20, 20));
}

#[test]
fn frozen_tile_set_changed_keeps_each_window_at_its_live_place() {
    let f = fixture();
    let t = f.target(500, 300);
    let (red, green) = (f.tile(Some(RED)), f.tile(Some(GREEN)));
    f.render(&t, Live, &[red, green.clone()], &arr_fx(arr(&[0, 1], &[(0, 0), (100, 50)]), None, None));
    // Red unticked while Frozen: the tiles reflow to [green], whose new arrangement puts it at the origin.
    f.render(&t, Frozen, std::slice::from_ref(&green), &arr_fx(arr(&[0], &[(0, 0)]), None, None));
    assert_near(GREEN, f.px(&t, 150, 80));
    assert_eq!(BACKGROUND, f.px(&t, 20, 20), "red is gone");
}

#[test]
fn frozen_a_tile_added_while_frozen_is_not_drawn_until_live() {
    let f = fixture();
    let t = f.target(500, 300);
    let (red, green) = (f.tile(Some(RED)), f.tile(Some(GREEN)));
    f.render(&t, Live, std::slice::from_ref(&red), &arr_fx(arr(&[0], &[(0, 0)]), None, None));
    f.render(&t, Frozen, &[red, green], &arr_fx(arr(&[0, 1], &[(0, 0), (250, 150)]), None, None));
    assert_eq!(BACKGROUND, f.px(&t, 300, 200));
    assert_near(RED, f.px(&t, 20, 20));
}

#[test]
fn covered_ignores_the_arrangement() {
    let f = fixture();
    let t = f.target(500, 300);
    f.c.set_placeholder(white());
    f.render(&t, Covered, &[f.tile(Some(RED)), f.tile(Some(GREEN))], &arr_fx(arr(&[0, 1], &[(0, 0), (100, 50)]), None, None));
    assert_eq!(WHITE, f.px(&t, 20, 20));
    assert_eq!(WHITE, f.px(&t, 150, 80));
}

#[test]
fn arranged_spotlight_dims_across_tiles() {
    let f = fixture();
    let t = f.target(500, 300);
    f.render(&t, Live, &[f.tile(Some(RED)), f.tile(Some(GREEN))], &arr_fx(arr(&[0, 1], &[(0, 0), (100, 50)]), Some(spot()), None));
    assert_near(RED, f.px(&t, 40, 40));
    assert_near_tol(0xFF008000, f.px(&t, 280, 150), 8);
}

#[test]
fn arranged_spotlight_only_while_live() {
    let f = fixture();
    let t = f.target(500, 300);
    let tiles = [f.tile(Some(RED)), f.tile(Some(GREEN))];
    f.render(&t, Live, &tiles, &arr_fx(arr(&[0, 1], &[(0, 0), (100, 50)]), None, None));
    f.render(&t, Frozen, &tiles, &arr_fx(arr(&[0, 1], &[(0, 0), (100, 50)]), Some(spot()), None));
    assert_near(GREEN, f.px(&t, 280, 150));
}

#[test]
fn arranged_zoom_magnifies_across_tiles() {
    let f = fixture();
    let t = f.target(500, 300);
    let zoom = ViewRect { x: 100.0, y: 50.0, width: 250.0, height: 150.0 };
    f.render(&t, Live, &[f.tile(Some(RED)), f.tile(Some(GREEN))], &arr_fx(arr(&[0, 1], &[(0, 0), (100, 50)]), None, Some(zoom)));
    assert_near(GREEN, f.px(&t, 10, 10)); // canvas (105, 55)
    assert_eq!(BACKGROUND, f.px(&t, 490, 290)); // canvas (345, 195)
}

#[test]
fn arranged_retained_picture_has_no_spotlight() {
    let f = fixture();
    let t = f.target(500, 300);
    let tiles = [f.tile(Some(RED)), f.tile(Some(GREEN))];
    f.c.set_placeholder(Box::new(LastFrame));
    f.render(&t, Live, &tiles, &arr_fx(arr(&[0, 1], &[(0, 0), (100, 50)]), Some(spot()), None));
    f.render(&t, Covered, &tiles, &no_fx());
    assert_near(GREEN, f.px(&t, 280, 150));
}

// ---- the tile target ----

#[test]
fn present_tells_the_tiler_and_sets_has_frame() {
    let f = fixture();
    let t = TileTarget::new(f.gpu.clone(), SizeI::new(64, 48)).unwrap();
    let raised = Arc::new(AtomicUsize::new(0));
    let r = raised.clone();
    t.on_presented(Some(Arc::new(move || {
        r.fetch_add(1, Ordering::SeqCst);
    })));
    assert!(!t.has_frame());
    t.present().unwrap();
    assert!(t.has_frame());
    assert_eq!(1, raised.load(Ordering::SeqCst));
}

#[test]
fn resize_keeps_showing_the_last_presented_frame_until_the_next_present() {
    let f = fixture();
    let t = TileTarget::new(f.gpu.clone(), SizeI::new(64, 48)).unwrap();
    f.fill(&t, |_, _| RED);
    t.resize(SizeI::new(80, 30)).unwrap();
    assert_eq!(SizeI::new(80, 30), t.size(), "what the render loop draws at");
    let seen = {
        let _ctx = f.gpu.context();
        t.read(|tex, size| (size, tex.clone()))
    };
    assert_eq!(SizeI::new(64, 48), seen.0, "the tiler still reads the drawn frame");
    assert_eq!(RED, f.gpu.read_pixel(&seen.1, 10, 10).unwrap());
    f.fill(&t, |_, _| BLUE);
    let seen = {
        let _ctx = f.gpu.context();
        t.read(|tex, size| (size, tex.clone()))
    };
    assert_eq!(SizeI::new(80, 30), seen.0);
    assert_eq!(BLUE, f.gpu.read_pixel(&seen.1, 10, 10).unwrap());
}

// ---- the tiler ----

/// An offscreen output that counts what the tiler does.
struct Counting {
    inner: OffscreenTarget,
    presents: AtomicUsize,
    resizes: Mutex<Vec<SizeI>>,
}

impl RenderTarget for Counting {
    fn size(&self) -> SizeI {
        self.inner.size()
    }

    fn resize(&self, size: SizeI) -> windows::core::Result<()> {
        self.resizes.lock().unwrap().push(size);
        self.inner.resize(size)
    }

    fn back_buffer(&self) -> windows::core::Result<windows::Win32::Graphics::Direct3D11::ID3D11Texture2D> {
        self.inner.back_buffer()
    }

    fn present(&self) -> windows::core::Result<()> {
        self.presents.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn counting(gpu: &Arc<Gpu>) -> Arc<Counting> {
    Arc::new(Counting {
        inner: OffscreenTarget::new(gpu.clone(), SizeI::new(100, 100)).unwrap(),
        presents: AtomicUsize::new(0),
        resizes: Mutex::new(Vec::new()),
    })
}

fn until(what: impl Fn() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(3) {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    what()
}

type Fx = Arc<Mutex<TiledOverlays>>;

fn tiler(gpu: &Arc<Gpu>, out: &Arc<Counting>, state: PresentationState) -> (TiledRenderLoop, Fx) {
    let fx: Fx = Arc::new(Mutex::new(TiledOverlays::default()));
    let f = fx.clone();
    let l = TiledRenderLoop::new(
        gpu.clone(),
        Arc::new(TileCompositor::new(gpu.clone())),
        out.clone() as Arc<dyn RenderTarget>,
        Arc::new(move || f.lock().unwrap().clone()),
        state,
    );
    (l, fx)
}

#[test]
fn the_tiler_resizes_the_output_to_the_canvas() {
    let f = fixture();
    let out = counting(&f.gpu);
    let (_l, _) = tiler(&f.gpu, &out, Live);
    assert!(until(|| out.size() == TileLayout::CANVAS));
}

#[test]
fn a_tile_present_makes_a_picture() {
    let f = fixture();
    let out = counting(&f.gpu);
    let (l, _) = tiler(&f.gpu, &out, Live);
    let tiles = vec![f.tile(Some(RED)), f.tile(Some(BLUE))];
    l.set_tiles(tiles.clone());
    assert!(until(|| out.presents.load(Ordering::SeqCst) > 0));
    std::thread::sleep(Duration::from_millis(100));
    let before = out.presents.load(Ordering::SeqCst);
    f.fill(&tiles[0], |_, _| GREEN);
    assert!(until(|| out.presents.load(Ordering::SeqCst) > before));
}

#[test]
fn set_state_makes_a_picture() {
    let f = fixture();
    let out = counting(&f.gpu);
    let (l, _) = tiler(&f.gpu, &out, Live);
    assert!(until(|| out.presents.load(Ordering::SeqCst) > 0));
    std::thread::sleep(Duration::from_millis(100));
    let before = out.presents.load(Ordering::SeqCst);
    l.set_state(Covered);
    assert!(until(|| out.presents.load(Ordering::SeqCst) > before));
}

#[test]
fn set_tiles_lets_the_old_tiles_go() {
    let f = fixture();
    let out = counting(&f.gpu);
    let (l, _) = tiler(&f.gpu, &out, Live);
    let old = vec![f.tile(Some(RED)), f.tile(Some(BLUE))];
    l.set_tiles(old.clone());
    l.set_tiles(vec![f.tile(Some(GREEN)), f.tile(Some(BLUE))]);
    std::thread::sleep(Duration::from_millis(150));
    let before = out.presents.load(Ordering::SeqCst);
    f.fill(&old[0], |_, _| WHITE);
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(before, out.presents.load(Ordering::SeqCst), "an old tile no longer wakes the tiler");
}

#[test]
fn a_tiler_started_covered_never_presents_a_live_picture() {
    let f = fixture();
    let out = counting(&f.gpu);
    let (l, _) = tiler(&f.gpu, &out, Covered);
    l.set_tiles(vec![f.tile(Some(RED)), f.tile(Some(BLUE))]);
    assert!(until(|| out.presents.load(Ordering::SeqCst) > 0));
    std::thread::sleep(Duration::from_millis(100));
    // Black placeholder everywhere: never red.
    assert_eq!(0xFF000000, f.gpu.read_pixel(&out.back_buffer().unwrap(), 482, 540).unwrap());
}

#[test]
fn live_arranged_canvas_resizes_the_output() {
    let f = fixture();
    let out = counting(&f.gpu);
    let (l, fx) = tiler(&f.gpu, &out, Live);
    fx.lock().unwrap().arranged = Some(arr(&[0, 1], &[(0, 0), (100, 50)]));
    l.request_redraw();
    assert!(until(|| out.size() == CANVAS));
}

#[test]
fn a_frozen_layout_change_waits_for_live_to_resize() {
    let f = fixture();
    let out = counting(&f.gpu);
    let (l, fx) = tiler(&f.gpu, &out, Frozen);
    assert!(until(|| out.size() == TileLayout::CANVAS));
    fx.lock().unwrap().arranged = Some(arr(&[0, 1], &[(0, 0), (100, 50)]));
    l.request_redraw();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(TileLayout::CANVAS, out.size());
    l.set_state(Live);
    assert!(until(|| out.size() == CANVAS));
}

#[test]
fn animating_keeps_rendering_without_presents() {
    let f = fixture();
    let out = counting(&f.gpu);
    let (l, fx) = tiler(&f.gpu, &out, Live);
    fx.lock().unwrap().animating = true;
    l.request_redraw();
    std::thread::sleep(Duration::from_millis(100));
    let before = out.presents.load(Ordering::SeqCst);
    assert!(until(|| out.presents.load(Ordering::SeqCst) >= before + 5));
}

#[test]
fn dropping_the_tiler_while_a_tile_presents_is_fine() {
    let f = fixture();
    let out = counting(&f.gpu);
    let (l, _) = tiler(&f.gpu, &out, Live);
    let tile = f.tile(Some(RED));
    l.set_tiles(vec![tile.clone()]);
    drop(l);
    f.fill(&tile, |_, _| BLUE); // wakes nothing, panics nowhere
}

//! C#: `PlaceholderTests` (WARP: no desktop needed, except the video one).
#![cfg(windows)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rstest::rstest;
use ruya_core::geometry::RectI;
use ruya_core::presentation::{FrameAction, RenderOverlays};
use ruya_core::settings::{PlaceholderKind, PlaceholderSettings};
use ruya_win::graphics::placeholder::Placeholder;
use ruya_win::graphics::placeholders::{create, create_at, create_background_at};
use ruya_win::graphics::{Compositor, Gpu};

const RED: u32 = 0xFFFF0000;
const BLUE: u32 = 0xFF0000FF;
const BLACK: u32 = 0xFF000000;
const WHITE: u32 = 0xFFFFFFFF;

fn gpu() -> Arc<Gpu> {
    Arc::new(Gpu::warp().unwrap())
}

fn settings(kind: PlaceholderKind, path: Option<&str>, message: &str) -> PlaceholderSettings {
    PlaceholderSettings { kind, path: path.map(Into::into), message: message.into() }
}

/// Renders the placeholder into a `w`×`h` texture (first filled green) and reads it all back.
fn render_all(gpu: &Arc<Gpu>, p: Box<dyn Placeholder>, w: u32, h: u32) -> Vec<u32> {
    let c = Compositor::new(gpu.clone()).unwrap();
    c.set_placeholder(p);
    let t = gpu.texture_with(w, h, |_, _| 0xFF00FF00).unwrap();
    c.render(&gpu.context(), &t, FrameAction::PresentPlaceholder, None, RectI::new(0, 0, w as i32, h as i32), &RenderOverlays::empty())
        .unwrap();
    gpu.read_all(&t).unwrap()
}

fn at(px: &[u32], w: u32, x: u32, y: u32) -> u32 {
    px[(y * w + x) as usize]
}

fn rgb(px: u32) -> (u32, u32, u32) {
    ((px >> 16) & 0xFF, (px >> 8) & 0xFF, px & 0xFF)
}

/// A 24-bit BMP of one colour (WIC decodes it like any image).
fn bmp(path: &std::path::Path, w: u32, h: u32, rgb: (u8, u8, u8)) {
    let row = (w * 3).div_ceil(4) * 4;
    let size = 54 + row * h;
    let mut b = Vec::with_capacity(size as usize);
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&size.to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&(w as i32).to_le_bytes());
    b.extend_from_slice(&(h as i32).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    b.extend_from_slice(&[0; 24]);
    for _ in 0..h {
        for _ in 0..w {
            b.extend_from_slice(&[rgb.2, rgb.1, rgb.0]);
        }
        b.resize(b.len() + (row - w * 3) as usize, 0);
    }
    std::fs::write(path, b).unwrap();
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ruya-placeholder-tests-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[test]
fn image_letterboxed() {
    let g = gpu();
    let path = temp("red.bmp");
    bmp(&path, 100, 50, (255, 0, 0));
    let (p, error) = create(&g, &settings(PlaceholderKind::Image, Some(path.to_str().unwrap()), ""));
    assert_eq!(error, None);
    let px = render_all(&g, p, 100, 100);
    assert_eq!(at(&px, 100, 50, 50), RED, "the band in the middle");
    assert_eq!(at(&px, 100, 50, 5), BLACK, "bars above and below");
}

#[test]
fn missing_file_falls_back_to_black_with_an_error() {
    let g = gpu();
    let (p, error) = create(&g, &settings(PlaceholderKind::Image, Some(r"C:\nope\missing.png"), ""));
    assert!(error.is_some());
    assert_eq!(at(&render_all(&g, p, 100, 100), 100, 50, 50), BLACK);
}

#[test]
fn corrupt_image_falls_back_to_black_with_an_error() {
    let g = gpu();
    let path = temp("corrupt.png");
    std::fs::write(&path, "not an image").unwrap();
    let (p, error) = create(&g, &settings(PlaceholderKind::Image, Some(path.to_str().unwrap()), ""));
    assert!(error.is_some_and(|e| e.starts_with("Could not open image")));
    assert_eq!(at(&render_all(&g, p, 100, 100), 100, 50, 50), BLACK);
}

#[test]
fn white_and_black() {
    let g = gpu();
    let (p, error) = create(&g, &settings(PlaceholderKind::White, None, ""));
    assert_eq!(error, None);
    assert_eq!(at(&render_all(&g, p, 100, 100), 100, 50, 50), WHITE);
    let (p, _) = create(&g, &settings(PlaceholderKind::Black, None, ""));
    assert_eq!(at(&render_all(&g, p, 100, 100), 100, 50, 50), BLACK);
}

#[test]
fn gradient_is_a_dark_coloured_background_with_the_message() {
    let g = gpu();
    let (p, _) = create(&g, &settings(PlaceholderKind::Gradient, None, ""));
    let (r, gg, b) = rgb(at(&render_all(&g, p, 400, 200), 400, 5, 5));
    assert!((31..400).contains(&(r + gg + b)), "corner {:?}: not black, not bright", (r, gg, b));
    assert!(b > gg, "indigo tint {:?}", (r, gg, b));
    let (p, _) = create(&g, &settings(PlaceholderKind::Gradient, None, "One moment…"));
    let px = render_all(&g, p, 400, 200);
    let bright = (80..120).step_by(2).flat_map(|y| (100..300).step_by(2).map(move |x| (x, y))).filter(|&(x, y)| {
        let (r, g, b) = rgb(at(&px, 400, x, y));
        r + g + b > 500
    });
    let n = bright.count();
    assert!(n > 5, "text pixels: {n}");
}

#[test]
fn blurred_shows_the_last_live_frame_blurred() {
    let g = gpu();
    let c = Compositor::new(g.clone()).unwrap();
    c.set_placeholder(create(&g, &settings(PlaceholderKind::Blurred, None, "")).0);
    let src = g.texture_with(200, 100, |x, _| if x < 100 { RED } else { BLUE }).unwrap();
    let t = g.texture_with(200, 100, |_, _| 0).unwrap();
    let crop = RectI::new(0, 0, 200, 100);
    c.render(&g.context(), &t, FrameAction::PresentLiveAndRetain, Some(&src), crop, &RenderOverlays::empty()).unwrap();
    c.render(&g.context(), &t, FrameAction::PresentPlaceholder, None, crop, &RenderOverlays::empty()).unwrap();
    let left = rgb(g.read_pixel(&t, 10, 50).unwrap());
    let seam = rgb(g.read_pixel(&t, 100, 50).unwrap());
    assert!(left.0 > left.2 && left.0 < 0xF0, "left {left:?}: reddish, dimmed");
    assert!(seam.0 > 20 && seam.2 > 20, "seam {seam:?}: red and blue mixed");
}

#[test]
fn blurred_without_any_live_frame_falls_back_to_the_gradient() {
    let g = gpu();
    let (p, _) = create(&g, &settings(PlaceholderKind::Blurred, None, ""));
    let (_, gg, b) = rgb(at(&render_all(&g, p, 100, 100), 100, 5, 5));
    assert!(b > gg);
}

/// The middle of a 320×180 render (every 3rd pixel), then the top-left corner.
fn middle(g: &Arc<Gpu>, kind: PlaceholderKind, t: f64, message: &str) -> Vec<u32> {
    let (p, _) = create_at(g, &settings(kind, None, message), Some(t));
    let px = render_all(g, p, 320, 180);
    let mut v: Vec<u32> =
        (30..150).step_by(3).flat_map(|y| (100..220).step_by(3).map(move |x| (x, y))).map(|(x, y)| at(&px, 320, x, y)).collect();
    v.push(at(&px, 320, 3, 3));
    v
}

#[test]
fn pause_black_with_a_moving_animation_in_the_middle() {
    let g = gpu();
    let a = middle(&g, PlaceholderKind::Paused, 0.0, "");
    let b = middle(&g, PlaceholderKind::Paused, 0.7, "");
    assert_eq!(*a.last().unwrap(), BLACK, "black background");
    assert!(a.iter().any(|&p| {
        let (r, g, b) = rgb(p);
        r + g + b > 300
    }));
    let moved = a.iter().zip(&b).filter(|(x, y)| x != y).count();
    assert!(moved > 10, "the animation should move ({moved})");
}

#[rstest]
#[case(PlaceholderKind::Aurora)]
#[case(PlaceholderKind::Constellation)]
#[case(PlaceholderKind::Ripples)]
fn animations_draw_something_that_moves(#[case] kind: PlaceholderKind) {
    let g = gpu();
    let a = middle(&g, kind, 1.0, "");
    let b = middle(&g, kind, 1.6, ""); // half a ripple period on
    assert!(a.iter().any(|&p| {
        let (r, g, b) = rgb(p);
        r + g + b > 60
    }));
    let moved = a.iter().zip(&b).filter(|(x, y)| x != y).count();
    assert!(moved > 10, "{kind:?} should move ({moved})");
}

#[test]
fn pause_asks_for_redraws_while_shown_and_stops_when_no_longer_drawn() {
    let g = gpu();
    let (mut p, _) = create(&g, &settings(PlaceholderKind::Paused, None, ""));
    let ready = Arc::new(AtomicUsize::new(0));
    let r = ready.clone();
    p.set_frame_ready(Arc::new(move || {
        r.fetch_add(1, Ordering::SeqCst);
    }));
    let c = Compositor::new(g.clone()).unwrap();
    c.set_placeholder(p);
    let t = g.texture_with(64, 64, |_, _| 0).unwrap();
    for _ in 0..10 {
        // The render loop draws each time it is asked.
        c.render(&g.context(), &t, FrameAction::PresentPlaceholder, None, RectI::new(0, 0, 64, 64), &RenderOverlays::empty()).unwrap();
        std::thread::sleep(Duration::from_millis(40));
    }
    let n = ready.load(Ordering::SeqCst);
    assert!(n >= 5, "redraw requests while covered: {n}");
    std::thread::sleep(Duration::from_millis(500)); // uncovered: nobody draws it
    let settled = ready.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(ready.load(Ordering::SeqCst), settled, "idle: no more requests");
}

#[test]
fn background_of_blurred_is_solid_1e1e1e() {
    let g = gpu();
    let (p, error) = create_background_at(&g, &settings(PlaceholderKind::Blurred, None, "Back soon"), None);
    assert_eq!(error, None);
    assert_eq!(at(&render_all(&g, p, 64, 64), 64, 32, 32), 0xFF1E1E1E);
}

#[rstest]
#[case(PlaceholderKind::Gradient)]
#[case(PlaceholderKind::Aurora)]
#[case(PlaceholderKind::Paused)]
#[case(PlaceholderKind::Constellation)]
#[case(PlaceholderKind::Ripples)]
fn background_draws_no_message(#[case] kind: PlaceholderKind) {
    let g = gpu();
    let clock = Some(1.5);
    let background = render_all(&g, create_background_at(&g, &settings(kind, None, "XXXXXXXXXXXX"), clock).0, 640, 360);
    let without = render_all(&g, create_at(&g, &settings(kind, None, ""), clock).0, 640, 360);
    let shown = render_all(&g, create_at(&g, &settings(kind, None, "XXXXXXXXXXXX"), clock).0, 640, 360);
    assert!(without == background, "same as no message");
    assert!(shown != background, "the message would have shown");
}

/// Windows' own intro clip, as in spike S12.
const VIDEO: &str = r"C:\Windows\SystemApps\Microsoft.Windows.CloudExperienceHost_cw5n1h2txyewy\media\oobe-intro.mp4";

#[test]
#[ignore = "desktop: MediaPlayer on the real GPU"]
fn video_asks_for_a_redraw_within_3s_and_draws_its_frame() {
    if !std::path::Path::new(VIDEO).exists() {
        eprintln!("no clip at {VIDEO}: skipped");
        return;
    }
    unsafe {
        let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
    }
    let g = Arc::new(Gpu::new().unwrap());
    let (mut p, error) = create(&g, &settings(PlaceholderKind::Video, Some(VIDEO), ""));
    assert_eq!(error, None);
    let ready = Arc::new(AtomicUsize::new(0));
    let r = ready.clone();
    p.set_frame_ready(Arc::new(move || {
        r.fetch_add(1, Ordering::SeqCst);
    }));
    let started = Instant::now();
    while ready.load(Ordering::SeqCst) == 0 && started.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(ready.load(Ordering::SeqCst) > 0, "a frame within 3 s");
    // The clip fades in from black: look once it has played a while.
    while ready.load(Ordering::SeqCst) < 60 && started.elapsed() < Duration::from_secs(8) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let px = render_all(&g, p, 320, 180);
    let lit = px.iter().filter(|&&p| {
        let (r, g, b) = rgb(p);
        r + g + b > 30
    });
    assert!(lit.count() > 100, "the frame shows (not black)");
}

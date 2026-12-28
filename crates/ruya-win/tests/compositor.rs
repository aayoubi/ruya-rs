//! C#: `CompositorTests` (WARP: no desktop needed).
#![cfg(windows)]

use std::sync::Arc;

use rstest::rstest;
use ruya_core::effects::{HiddenZone, RedactBox, ViewRect};
use ruya_core::geometry::{RectI, SizeI, Vec2};
use ruya_core::ink::{InkPen, InkStroke, InkTool};
use ruya_core::presentation::{FrameAction, InkStyle, RenderOverlays, SpotlightFx};
use ruya_win::graphics::{Compositor, Gpu, SolidPlaceholder};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

const RED: u32 = 0xFFFF0000;
const GREEN: u32 = 0xFF00FF00;
const BLUE: u32 = 0xFF0000FF;
const WHITE: u32 = 0xFFFFFFFF;
const BLACK: u32 = 0xFF000000;

struct T {
    gpu: Arc<Gpu>,
    c: Compositor,
}

impl T {
    fn new() -> Self {
        let gpu = Arc::new(Gpu::warp().unwrap());
        let c = Compositor::new(gpu.clone()).unwrap();
        Self { gpu, c }
    }

    fn tex(&self, w: u32, h: u32, argb: impl Fn(u32, u32) -> u32) -> ID3D11Texture2D {
        self.gpu.texture_with(w, h, argb).unwrap()
    }

    fn render(&self, t: &ID3D11Texture2D, action: FrameAction, live: Option<&ID3D11Texture2D>, crop: RectI, o: &RenderOverlays) {
        let ctx = self.gpu.context();
        self.c.render(&ctx, t, action, live, crop, o).unwrap();
    }

    fn px(&self, t: &ID3D11Texture2D, x: u32, y: u32) -> u32 {
        self.gpu.read_pixel(t, x, y).unwrap()
    }
}

fn stroke(a: Vec2, b: Vec2) -> InkStroke {
    InkStroke::new(vec![a, b], None)
}

fn rgb(px: u32) -> (u8, u8, u8) {
    ((px >> 16) as u8, (px >> 8) as u8, px as u8)
}

#[rstest]
#[case(1.0, RED)]
#[case(3.0, GREEN)]
fn fx_scale_widens_ink(#[case] fx_scale: f32, #[case] expected: u32) {
    let t = T::new();
    let src = t.tex(100, 100, |_, _| RED);
    let out = t.tex(100, 100, |_, _| 0);
    let o = RenderOverlays {
        ink: Arc::from([stroke(Vec2::new(10.0, 50.0), Vec2::new(90.0, 50.0))]),
        show_ink: true,
        style: InkStyle::new([0.0, 1.0, 0.0, 1.0], 4.0),
        fx_scale,
        ..RenderOverlays::empty()
    };
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), RectI::new(0, 0, 100, 100), &o);
    assert_eq!(t.px(&out, 50, 55), expected);
}

#[rstest]
#[case(1.0, true)]
#[case(2.0, false)]
fn fx_scale_grows_cursor_highlight(#[case] fx_scale: f32, #[case] untinted: bool) {
    let t = T::new();
    let src = t.tex(100, 100, |_, _| RED);
    let out = t.tex(100, 100, |_, _| 0);
    let o = RenderOverlays { cursor: Some(Vec2::new(50.0, 50.0)), show_cursor_fx: true, fx_scale, ..RenderOverlays::empty() };
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), RectI::new(0, 0, 100, 100), &o);
    assert_eq!(t.px(&out, 50, 80) == RED, untinted);
}

#[test]
fn placeholder_black_and_white() {
    let t = T::new();
    let out = t.tex(64, 64, |_, _| RED);
    t.render(&out, FrameAction::PresentPlaceholder, None, RectI::new(0, 0, 64, 64), &RenderOverlays::empty());
    assert_eq!(t.px(&out, 32, 32), BLACK);
    t.c.set_placeholder(Box::new(SolidPlaceholder([1.0; 4])));
    t.render(&out, FrameAction::PresentPlaceholder, None, RectI::new(0, 0, 64, 64), &RenderOverlays::empty());
    assert_eq!(t.px(&out, 32, 32), WHITE);
}

#[test]
fn live_copies_crop_only() {
    // 200x200 source: left half red, right half blue; crop the right-top 100x100.
    let t = T::new();
    let src = t.tex(200, 200, |x, _| if x < 100 { RED } else { BLUE });
    let out = t.tex(100, 100, |_, _| 0);
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), RectI::new(100, 0, 100, 100), &RenderOverlays::empty());
    assert_eq!(t.px(&out, 0, 0), BLUE);
    assert_eq!(t.px(&out, 99, 99), BLUE);
}

#[test]
fn retained_survives_source_change() {
    let t = T::new();
    let red = t.tex(50, 50, |_, _| RED);
    let green = t.tex(50, 50, |_, _| GREEN);
    let out = t.tex(50, 50, |_, _| 0);
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&red), RectI::new(0, 0, 50, 50), &RenderOverlays::empty());
    t.render(&out, FrameAction::PresentRetained, Some(&green), RectI::new(0, 0, 50, 50), &RenderOverlays::empty());
    assert_eq!(t.px(&out, 25, 25), RED);
}

#[test]
fn crop_larger_than_source_is_clamped_not_thrown() {
    let t = T::new();
    let src = t.tex(40, 40, |_, _| BLUE);
    let out = t.tex(64, 64, |_, _| RED);
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), RectI::new(0, 0, 64, 64), &RenderOverlays::empty());
    assert_eq!(t.px(&out, 10, 10), BLUE);
}

#[rstest]
#[case(true, GREEN)]
#[case(false, RED)]
fn ink_drawn_only_when_show_ink(#[case] show_ink: bool, #[case] expected: u32) {
    let t = T::new();
    let src = t.tex(64, 64, |_, _| RED);
    let out = t.tex(64, 64, |_, _| 0);
    let o = RenderOverlays {
        ink: Arc::from([stroke(Vec2::new(10.0, 32.0), Vec2::new(54.0, 32.0))]),
        show_ink,
        style: InkStyle::new([0.0, 1.0, 0.0, 1.0], 6.0),
        ..RenderOverlays::empty()
    };
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), RectI::new(0, 0, 64, 64), &o);
    assert_eq!(t.px(&out, 32, 32), expected);
}

#[test]
fn ink_not_baked_into_retained_frame() {
    // Ink drawn in one frame must disappear after Clear: the retained frame stays clean.
    let t = T::new();
    let src = t.tex(64, 64, |_, _| RED);
    let out = t.tex(64, 64, |_, _| 0);
    let o = RenderOverlays {
        ink: Arc::from([stroke(Vec2::new(10.0, 32.0), Vec2::new(54.0, 32.0))]),
        show_ink: true,
        style: InkStyle::new([0.0, 1.0, 0.0, 1.0], 6.0),
        ..RenderOverlays::empty()
    };
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), RectI::new(0, 0, 64, 64), &o);
    t.render(&out, FrameAction::PresentRetained, None, RectI::new(0, 0, 64, 64), &RenderOverlays::empty());
    assert_eq!(t.px(&out, 32, 32), RED);
}

fn render_shape(tool: InkTool, a: Vec2, b: Vec2, probes: &[(u32, u32)]) -> Vec<u32> {
    let t = T::new();
    let src = t.tex(64, 64, |_, _| RED);
    let out = t.tex(64, 64, |_, _| 0);
    let pen = InkPen { tool, color_rgba: [0.0, 0.0, 1.0, 1.0], width: 4.0 };
    let o = RenderOverlays {
        ink: Arc::from([InkStroke::new(vec![a, b], Some(pen))]),
        show_ink: true,
        style: InkStyle::new([0.0, 1.0, 0.0, 1.0], 6.0),
        ..RenderOverlays::empty()
    };
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), RectI::new(0, 0, 64, 64), &o);
    probes.iter().map(|&(x, y)| t.px(&out, x, y)).collect()
}

#[test]
fn ink_pen_stroke_uses_its_own_colour() {
    assert_eq!(render_shape(InkTool::Pen, Vec2::new(10.0, 32.0), Vec2::new(54.0, 32.0), &[(32, 32)]), [BLUE]);
}

#[test]
fn ink_line() {
    assert_eq!(render_shape(InkTool::Line, Vec2::new(10.0, 10.0), Vec2::new(54.0, 54.0), &[(32, 32), (50, 14)]), [BLUE, RED]);
}

#[test]
fn ink_rectangle_is_an_outline() {
    assert_eq!(
        render_shape(InkTool::Rectangle, Vec2::new(54.0, 54.0), Vec2::new(10.0, 10.0), &[(10, 32), (32, 54), (32, 32)]),
        [BLUE, BLUE, RED]
    );
}

#[test]
fn ink_ellipse_is_an_outline() {
    assert_eq!(
        render_shape(InkTool::Ellipse, Vec2::new(10.0, 10.0), Vec2::new(54.0, 54.0), &[(32, 10), (10, 32), (32, 32), (12, 12)]),
        [BLUE, BLUE, RED, RED]
    );
}

#[test]
fn zoom_magnifies_the_view() {
    let t = T::new();
    let src = t.tex(64, 64, |x, _| if x < 32 { RED } else { BLUE });
    let out = t.tex(64, 64, |_, _| 0);
    let o = RenderOverlays { zoom: Some(ViewRect::new(32.0, 0.0, 32.0, 32.0)), ..RenderOverlays::empty() };
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), RectI::new(0, 0, 64, 64), &o);
    assert_eq!(t.px(&out, 5, 5), BLUE); // the right half fills the output
    t.render(&out, FrameAction::PresentRetained, None, RectI::new(0, 0, 64, 64), &RenderOverlays::empty());
    assert_eq!(t.px(&out, 5, 5), RED); // the retained frame is unscaled
}

#[test]
fn zoom_ink_zooms_with_content() {
    let t = T::new();
    let src = t.tex(64, 64, |_, _| RED);
    let out = t.tex(64, 64, |_, _| 0);
    let o = RenderOverlays {
        ink: Arc::from([stroke(Vec2::new(40.0, 8.0), Vec2::new(56.0, 8.0))]),
        show_ink: true,
        style: InkStyle::new([0.0, 1.0, 0.0, 1.0], 4.0),
        zoom: Some(ViewRect::new(32.0, 0.0, 32.0, 32.0)),
        ..RenderOverlays::empty()
    };
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), RectI::new(0, 0, 64, 64), &o);
    assert_eq!(t.px(&out, 32, 16), GREEN); // (48, 8) in content → (32, 16) on screen
}

#[test]
fn spotlight_dims_around_the_pointer_only() {
    let t = T::new();
    let src = t.tex(64, 64, |_, _| WHITE);
    let out = t.tex(64, 64, |_, _| 0);
    let o = RenderOverlays {
        spotlight: Some(SpotlightFx { center: Vec2::new(32.0, 32.0), radius: 12.0, dim: 0.6 }),
        ..RenderOverlays::empty()
    };
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), RectI::new(0, 0, 64, 64), &o);
    assert_eq!(t.px(&out, 32, 32), WHITE);
    let corner = t.px(&out, 2, 2);
    assert!((corner & 0xFF) < 0x80, "corner {corner:08X} should be dimmed");
}

#[rstest]
#[case(FrameAction::PresentLiveAndRetain)]
#[case(FrameAction::PresentRetained)] // Frozen
fn redaction_blurs_inside_the_box_only_never_into_the_retained_frame(#[case] action: FrameAction) {
    let t = T::new();
    // Fine red/blue stripes, like small text: blurring mixes them.
    let src = t.tex(128, 96, |x, _| if x % 4 < 2 { RED } else { BLUE });
    let out = t.tex(128, 96, |_, _| 0);
    let crop = RectI::new(0, 0, 128, 96);
    let o = RenderOverlays { redactions: vec![RedactBox::new(32.0, 16.0, 64.0, 48.0)], ..RenderOverlays::empty() };
    if action == FrameAction::PresentRetained {
        t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), crop, &RenderOverlays::empty());
    }
    t.render(&out, action, Some(&src), crop, &o);
    for x in (40..90).step_by(3) {
        let (r, _, b) = rgb(t.px(&out, x, 40));
        assert!((0x51..0xB0).contains(&r) && (0x51..0xB0).contains(&b), "inside ({x},40) is {r:X},{b:X}: not blurred");
    }
    assert_eq!(t.px(&out, 8, 40), RED); // outside: untouched
    assert_eq!(t.px(&out, 34, 8), BLUE); // just above the box: untouched
    t.render(&out, FrameAction::PresentRetained, None, crop, &RenderOverlays::empty());
    assert_eq!(t.px(&out, 40, 40), RED); // the retained frame stays clean
}

#[test]
fn redaction_follows_the_zoom() {
    let t = T::new();
    let src = t.tex(64, 64, |x, _| if x % 4 < 2 { RED } else { BLUE });
    let out = t.tex(64, 64, |_, _| 0);
    let o = RenderOverlays {
        zoom: Some(ViewRect::new(32.0, 0.0, 32.0, 32.0)),
        redactions: vec![RedactBox::new(32.0, 0.0, 16.0, 16.0)], // the zoomed view's top-left quarter
        ..RenderOverlays::empty()
    };
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), RectI::new(0, 0, 64, 64), &o);
    let (r, _, b) = rgb(t.px(&out, 15, 15));
    assert!((0x41..0xC0).contains(&r) && (0x41..0xC0).contains(&b), "zoomed box {r:X},{b:X}");
    let outside = t.px(&out, 50, 50);
    assert!(outside == RED || outside == BLUE, "outside {outside:08X}");
}

#[test]
fn copy_retained_from_takes_the_others_last_live_frame() {
    let t = T::new();
    let to = Compositor::new(t.gpu.clone()).unwrap();
    let red = t.tex(50, 50, |_, _| RED);
    let out = t.tex(50, 50, |_, _| 0);
    assert_eq!(to.copy_retained_from(&t.c).unwrap(), None); // nothing retained yet
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&red), RectI::new(0, 0, 40, 30), &RenderOverlays::empty());
    assert_eq!(to.copy_retained_from(&t.c).unwrap(), Some(SizeI::new(40, 30)));
    let out2 = t.tex(40, 30, |_, _| GREEN);
    {
        let ctx = t.gpu.context();
        to.render(&ctx, &out2, FrameAction::PresentRetained, None, RectI::new(0, 0, 40, 30), &RenderOverlays::empty()).unwrap();
    }
    assert_eq!(t.px(&out2, 20, 15), RED);
}

fn hidden(rect: RectI) -> RenderOverlays {
    RenderOverlays {
        hidden: vec![HiddenZone { rect, label: "ms-teams".into() }],
        hidden_color: [0.0, 1.0, 0.0, 1.0],
        ..RenderOverlays::empty()
    }
}

#[test]
fn hidden_zone_is_burned_into_the_retained_frame() {
    let t = T::new();
    let src = t.tex(100, 100, |_, _| RED);
    let out = t.tex(100, 100, |_, _| 0);
    let crop = RectI::new(0, 0, 100, 100);
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), crop, &hidden(RectI::new(10, 10, 30, 30)));
    assert_eq!(t.px(&out, 20, 20), GREEN);
    assert_eq!(t.px(&out, 60, 60), RED);
    // Frozen: the retained frame shows the zone without being told again.
    t.render(&out, FrameAction::PresentRetained, None, crop, &RenderOverlays::empty());
    assert_eq!(t.px(&out, 20, 20), GREEN);
    assert_eq!(t.px(&out, 60, 60), RED);
}

#[test]
fn hidden_zone_ignored_outside_live_retain() {
    let t = T::new();
    let src = t.tex(100, 100, |_, _| RED);
    let out = t.tex(100, 100, |_, _| 0);
    let crop = RectI::new(0, 0, 100, 100);
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), crop, &RenderOverlays::empty());
    t.render(&out, FrameAction::PresentRetained, None, crop, &hidden(RectI::new(10, 10, 30, 30)));
    assert_eq!(t.px(&out, 20, 20), RED);
}

#[test]
fn hidden_zone_is_zoomed_with_the_content() {
    let t = T::new();
    let src = t.tex(100, 100, |_, _| RED);
    let out = t.tex(100, 100, |_, _| 0);
    let o = RenderOverlays { zoom: Some(ViewRect::new(0.0, 0.0, 50.0, 50.0)), ..hidden(RectI::new(0, 0, 20, 20)) };
    t.render(&out, FrameAction::PresentLiveAndRetain, Some(&src), RectI::new(0, 0, 100, 100), &o);
    assert_eq!(t.px(&out, 30, 30), GREEN); // 15,15 in content space
    assert_eq!(t.px(&out, 60, 60), RED);
}

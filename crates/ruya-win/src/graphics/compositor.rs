//! Renders one output frame: crop copy / retained frame / placeholder, then ink and cursor effects
//! (C#: `Compositor`). Overlays are drawn on the target only, never into the retained texture,
//! except hidden apps' gray zones: those are burned into it, so no later picture can show them.

use std::sync::{Arc, Mutex, MutexGuard};

use ruya_core::effects::{HiddenZone, RedactBox, ViewRect};
use ruya_core::geometry::{RectI, SizeI, Vec2};
use ruya_core::ink::{InkStroke, InkTool};
use ruya_core::presentation::{FrameAction, RenderOverlays, SpotlightFx};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_USAGE_DEFAULT, ID3D11Texture2D,
};
use windows::core::{Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

use super::gpu::{BitmapUse, Contexts, Gpu, bitmap, texture_desc, texture_size};
use super::placeholder::{Placeholder, SolidPlaceholder};

const CURSOR_RADIUS: f32 = 18.0;
/// #FFD60A
const HIGHLIGHT: [f32; 4] = [1.0, 0xD6 as f32 / 255.0, 0x0A as f32 / 255.0, 1.0];

/// Strong enough that body text and headings can't be read back.
pub const REDACT_BLUR: f32 = 16.0;

struct State {
    retained: Option<(ID3D11Texture2D, SizeI)>,
    placeholder: Box<dyn Placeholder>,
}

pub struct Compositor {
    gpu: Arc<Gpu>,
    round: ID2D1StrokeStyle,
    state: Mutex<State>,
}

// The D2D/D3D objects inside are only used under the device context lock.
unsafe impl Send for Compositor {}
unsafe impl Sync for Compositor {}

impl Compositor {
    pub fn new(gpu: Arc<Gpu>) -> Result<Self> {
        let props = D2D1_STROKE_STYLE_PROPERTIES1 {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            ..Default::default()
        };
        let round: ID2D1StrokeStyle = unsafe { gpu.d2d_factory.CreateStrokeStyle(&props, None)? }.cast()?;
        Ok(Self { gpu, round, state: Mutex::new(State { retained: None, placeholder: Box::new(SolidPlaceholder::BLACK) }) })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Replaces the placeholder (the old one is dropped under the context lock). Any thread.
    pub fn set_placeholder(&self, placeholder: Box<dyn Placeholder>) {
        let _ctx = self.gpu.context();
        let old = std::mem::replace(&mut self.state().placeholder, placeholder);
        drop(old);
    }

    /// The retained frame's size, if any.
    pub fn retained_size(&self) -> Option<SizeI> {
        self.state().retained.as_ref().map(|r| r.1)
    }

    /// Copies another compositor's retained frame (the last frame it presented live) into this one
    /// and returns its size; `None`, and nothing copied, when it has none. Any thread.
    pub fn copy_retained_from(&self, other: &Compositor) -> Result<Option<SizeI>> {
        if std::ptr::eq(self, other) {
            return Ok(self.retained_size());
        }
        let ctx = self.gpu.context();
        let theirs = other.state();
        let Some((source, size)) = theirs.retained.as_ref() else { return Ok(None) };
        let mut mine = self.state();
        let dest = ensure_retained(&self.gpu, &mut mine, *size)?;
        unsafe { ctx.CopyResource(&dest, source) };
        Ok(Some(*size))
    }

    /// Grays zones into the retained frame as it is (hidden apps changed with no new frame to
    /// gray). On failure the retained frame is dropped: it must not be shown ungrayed. Any thread
    /// holding `ctx`.
    pub fn gray_retained(&self, ctx: &Contexts, zones: &[HiddenZone], fill: [f32; 4]) {
        let mut st = self.state();
        let Some((retained, _)) = st.retained.clone() else { return };
        if let Err(e) = gray_zones(&ctx.d2d, &retained, zones, fill) {
            tracing::warn!("hidden apps not grayed: {e}; the last frame is dropped");
            st.retained = None;
        }
    }

    /// Renders into `target` (a render-target texture). `ctx` is the locked device contexts.
    pub fn render(
        &self,
        ctx: &Contexts,
        target: &ID3D11Texture2D,
        action: FrameAction,
        live: Option<&ID3D11Texture2D>,
        crop: RectI,
        overlays: &RenderOverlays,
    ) -> Result<()> {
        if action == FrameAction::Skip {
            return Ok(());
        }
        let (tw, th) = texture_size(target);
        let target_size = SizeI::new(tw as i32, th as i32);
        let mut st = self.state();
        let mut placeholder = action == FrameAction::PresentPlaceholder;
        match (action, live) {
            (FrameAction::PresentLiveAndRetain, Some(live)) => {
                let retained = ensure_retained(&self.gpu, &mut st, crop.size())?;
                let (lw, lh) = texture_size(live);
                let src = crop.intersect(&RectI::new(0, 0, lw as i32, lh as i32));
                if src.size().is_empty() {
                    placeholder = true;
                } else {
                    let b = D3D11_BOX {
                        left: src.x as u32,
                        top: src.y as u32,
                        front: 0,
                        right: src.right() as u32,
                        bottom: src.bottom() as u32,
                        back: 1,
                    };
                    unsafe { ctx.CopySubresourceRegion(&retained, 0, 0, 0, 0, live, 0, Some(&b)) };
                    if !overlays.hidden.is_empty()
                        && let Err(e) = gray_zones(&ctx.d2d, &retained, &overlays.hidden, overlays.hidden_color)
                    {
                        // Never keep (or show) a frame whose hidden apps weren't grayed.
                        tracing::warn!("hidden apps not grayed: {e}; the frame is dropped");
                        st.retained = None;
                        placeholder = true;
                    }
                }
            }
            (FrameAction::PresentLiveAndRetain, None) => placeholder = true,
            _ if st.retained.is_none() => placeholder = true,
            _ => {}
        }
        let zoom = overlays.zoom.filter(|_| !placeholder);
        if !placeholder && zoom.is_none() {
            let (retained, size) = st.retained.as_ref().expect("checked above");
            let w = target_size.width.min(size.width) as u32;
            let h = target_size.height.min(size.height) as u32;
            let b = D3D11_BOX { left: 0, top: 0, front: 0, right: w, bottom: h, back: 1 };
            unsafe { ctx.CopySubresourceRegion(target, 0, 0, 0, 0, retained, 0, Some(&b)) };
        }
        let ink = overlays.show_ink && !overlays.ink.is_empty();
        let fx = overlays.show_cursor_fx && (overlays.cursor.is_some() || !overlays.ripples.is_empty());
        let spot = overlays.spotlight.filter(|_| !placeholder);
        let redact = !placeholder && !overlays.redactions.is_empty();
        if placeholder || ink || fx || zoom.is_some() || spot.is_some() || redact {
            let draw = Draw { gpu: &self.gpu, round: &self.round, dc: &ctx.d2d, size: target_size, st: &mut st };
            draw.run(target, placeholder, ink, fx, zoom, spot, redact, overlays)?;
        }
        Ok(())
    }
}

fn ensure_retained(gpu: &Gpu, st: &mut State, size: SizeI) -> Result<ID3D11Texture2D> {
    if let Some((t, s)) = &st.retained
        && *s == size
    {
        return Ok(t.clone());
    }
    st.retained = None;
    // A render target too: hidden zones are drawn into it.
    let bind = (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32;
    let desc = texture_desc(size.width.max(1) as u32, size.height.max(1) as u32, D3D11_USAGE_DEFAULT, bind, 0);
    let t = gpu.create_texture(&desc, None)?;
    st.retained = Some((t.clone(), size));
    Ok(t)
}

/// Zones at least this big show the app's name.
const LABEL_MIN: SizeI = SizeI::new(120, 40);

/// Fills hidden apps' zones into the retained frame, each with its app's name when there is room.
fn gray_zones(dc: &ID2D1DeviceContext, retained: &ID3D11Texture2D, zones: &[HiddenZone], fill: [f32; 4]) -> Result<()> {
    let target = bitmap(dc, retained, BitmapUse::Target)?;
    unsafe {
        dc.SetTarget(&target);
        dc.BeginDraw();
        dc.SetTransform(&IDENTITY);
    }
    let result = (|| {
        let brush = unsafe { dc.CreateSolidColorBrush(&color([fill[0], fill[1], fill[2], 1.0]), None)? };
        for z in zones {
            let r = rect(z.rect.x as f32, z.rect.y as f32, z.rect.width as f32, z.rect.height as f32);
            unsafe { dc.FillRectangle(&r, &brush) };
            if z.rect.width >= LABEL_MIN.width && z.rect.height >= LABEL_MIN.height {
                let em = (z.rect.height as f32 * 0.12).clamp(12.0, 28.0);
                if let Err(e) = super::placeholders::draw_label(dc, r, &z.label, em) {
                    tracing::debug!("hidden app label: {e}"); // the gray is what matters
                }
            }
        }
        Ok(())
    })();
    let end = unsafe { dc.EndDraw(None, None) };
    unsafe { dc.SetTarget(None::<&ID2D1Image>) };
    result.and(end)
}

/// Content space → screen space for a zoom view.
pub fn view_transform(v: ViewRect, size: SizeI) -> Matrix3x2 {
    let sx = size.width as f32 / v.width;
    let sy = size.height as f32 / v.height;
    Matrix3x2 { M11: sx, M12: 0.0, M21: 0.0, M22: sy, M31: -v.x * sx, M32: -v.y * sy }
}

pub(crate) fn apply(m: &Matrix3x2, p: Vec2) -> Vector2 {
    Vector2 { X: p.x * m.M11 + p.y * m.M21 + m.M31, Y: p.x * m.M12 + p.y * m.M22 + m.M32 }
}

pub(crate) fn v2(p: Vec2) -> Vector2 {
    Vector2 { X: p.x, Y: p.y }
}

pub(crate) fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

pub(crate) fn color(c: [f32; 4]) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a: c[3] }
}

fn ellipse(c: Vector2, r: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE { point: c, radiusX: r, radiusY: r }
}

pub(crate) const IDENTITY: Matrix3x2 = Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 };

/// Draws the `v` part of `source` over the whole target (a zoom view). Needs the context lock.
pub(crate) fn draw_view(dc: &ID2D1DeviceContext, source: &ID3D11Texture2D, v: ViewRect, size: SizeI) -> Result<()> {
    let bmp = bitmap(dc, source, BitmapUse::Opaque)?;
    let dest = rect(0.0, 0.0, size.width as f32, size.height as f32);
    let src = rect(v.x, v.y, v.width, v.height);
    unsafe { dc.DrawBitmap(&bmp, Some(&dest), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, Some(&src), None) };
    Ok(())
}

/// Clear inside the circle, a soft edge, then the dim colour everywhere beyond. Needs the context
/// lock and a target set on `dc`.
pub(crate) fn draw_spotlight(dc: &ID2D1DeviceContext, size: SizeI, s: SpotlightFx) -> Result<()> {
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.0, color: color([0.0, 0.0, 0.0, 0.0]) },
        D2D1_GRADIENT_STOP { position: 0.8, color: color([0.0, 0.0, 0.0, 0.0]) },
        D2D1_GRADIENT_STOP { position: 1.0, color: color([0.0, 0.0, 0.0, s.dim]) },
    ];
    unsafe {
        let collection = dc.CreateGradientStopCollection(
            &stops,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_BUFFER_PRECISION_8BPC_UNORM,
            D2D1_EXTEND_MODE_CLAMP,
            D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT,
        )?;
        let r = s.radius * 1.25;
        let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
            center: v2(s.center),
            gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
            radiusX: r,
            radiusY: r,
        };
        let brush = dc.CreateRadialGradientBrush(&props, None, &collection)?;
        dc.FillRectangle(&rect(0.0, 0.0, size.width as f32, size.height as f32), &brush);
    }
    Ok(())
}

/// One D2D pass over the target.
struct Draw<'a> {
    gpu: &'a Gpu,
    round: &'a ID2D1StrokeStyle,
    dc: &'a ID2D1DeviceContext,
    size: SizeI,
    st: &'a mut State,
}

impl Draw<'_> {
    #[allow(clippy::too_many_arguments)]
    fn run(
        mut self,
        target: &ID3D11Texture2D,
        placeholder: bool,
        ink: bool,
        fx: bool,
        zoom: Option<ViewRect>,
        spot: Option<SpotlightFx>,
        redact: bool,
        o: &RenderOverlays,
    ) -> Result<()> {
        let dc = self.dc;
        let target_bitmap = bitmap(dc, target, BitmapUse::Target)?;
        unsafe {
            dc.SetTarget(&target_bitmap);
            dc.BeginDraw();
        }
        let result = (|| {
            let view = zoom.map_or(IDENTITY, |z| view_transform(z, self.size));
            if placeholder {
                self.placeholder()?;
            }
            if let Some(z) = zoom {
                let (retained, _) = self.st.retained.as_ref().expect("zoom only draws a retained frame");
                draw_view(dc, retained, z, self.size)?;
            }
            if redact {
                self.redactions(&view, &o.redactions)?;
            }
            if ink {
                unsafe { dc.SetTransform(&view) }; // ink is in content space: it zooms with the content
                let r = self.ink(o);
                unsafe { dc.SetTransform(&IDENTITY) };
                r?;
            }
            if let Some(s) = spot {
                self.spotlight(SpotlightFx { center: from_v2(apply(&view, s.center)), ..s })?;
            }
            if fx {
                self.cursor_fx(o, &view)?;
            }
            Ok(())
        })();
        let end = unsafe { dc.EndDraw(None, None) };
        unsafe { dc.SetTarget(None::<&ID2D1Image>) };
        result.and(end)
    }

    fn placeholder(&mut self) -> Result<()> {
        let st = &mut *self.st;
        if !st.placeholder.wants_last_frame() || st.retained.is_none() {
            return st.placeholder.draw(self.dc, self.size, None);
        }
        // The retained texture only ever holds a frame the audience saw live, so blurring it reveals nothing new.
        let last = bitmap(self.dc, &st.retained.as_ref().expect("checked").0, BitmapUse::Opaque)?;
        st.placeholder.draw(self.dc, self.size, Some(&last))
    }

    /// Blurs the redacted boxes of the frame being shown, in content space (the zoom applies), from
    /// the retained texture, which holds exactly the frame on screen.
    fn redactions(&self, view: &Matrix3x2, boxes: &[RedactBox]) -> Result<()> {
        let dc = self.dc;
        let source = bitmap(dc, &self.st.retained.as_ref().expect("redactions draw a retained frame").0, BitmapUse::Opaque)?;
        unsafe {
            // The Border effect (clamp is its default edge mode) keeps boxes at the frame's edge from fading.
            let edges = dc.CreateEffect(&CLSID_D2D1Border)?;
            edges.SetInput(0, &source, true);
            let blur = dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
            blur.SetInput(0, &edges.GetOutput()?, true);
            blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &REDACT_BLUR.to_le_bytes())?;
            let image = blur.GetOutput()?;
            dc.SetTransform(view);
            for b in boxes {
                dc.PushAxisAlignedClip(&rect(b.x, b.y, b.width, b.height), D2D1_ANTIALIAS_MODE_ALIASED);
                dc.DrawImage(&image, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                dc.PopAxisAlignedClip();
            }
            dc.SetTransform(&IDENTITY);
        }
        Ok(())
    }

    fn spotlight(&self, s: SpotlightFx) -> Result<()> {
        draw_spotlight(self.dc, self.size, s)
    }

    fn ink(&self, o: &RenderOverlays) -> Result<()> {
        let dc = self.dc;
        let brush = unsafe { dc.CreateSolidColorBrush(&color(o.style.color_rgba), None)? };
        for stroke in o.ink.iter() {
            let pts = &stroke.points;
            if pts.is_empty() {
                continue;
            }
            let width = stroke.pen.map_or(o.style.width, |p| p.width) * o.fx_scale;
            unsafe { brush.SetColor(&color(stroke.pen.map_or(o.style.color_rgba, |p| p.color_rgba))) };
            match stroke.tool() {
                InkTool::Line if pts.len() >= 2 => unsafe { dc.DrawLine(v2(pts[0]), v2(pts[1]), &brush, width, self.round) },
                InkTool::Rectangle if pts.len() >= 2 => unsafe { dc.DrawRectangle(&bounds(pts[0], pts[1]), &brush, width, self.round) },
                InkTool::Ellipse if pts.len() >= 2 => {
                    let b = bounds(pts[0], pts[1]);
                    let (rx, ry) = ((b.right - b.left) / 2.0, (b.bottom - b.top) / 2.0);
                    let e = D2D1_ELLIPSE { point: Vector2 { X: b.left + rx, Y: b.top + ry }, radiusX: rx, radiusY: ry };
                    unsafe { dc.DrawEllipse(&e, &brush, width, None::<&ID2D1StrokeStyle>) };
                }
                InkTool::Pen => self.freehand(stroke, &brush, width)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn freehand(&self, stroke: &InkStroke, brush: &ID2D1SolidColorBrush, width: f32) -> Result<()> {
        let pts = &stroke.points;
        if pts.len() == 1 {
            unsafe { self.dc.FillEllipse(&ellipse(v2(pts[0]), width / 2.0), brush) };
            return Ok(());
        }
        unsafe {
            let geo = self.gpu.d2d_factory.CreatePathGeometry()?;
            let sink = geo.Open()?;
            sink.BeginFigure(v2(pts[0]), D2D1_FIGURE_BEGIN_HOLLOW);
            for p in &pts[1..] {
                sink.AddLine(v2(*p));
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            self.dc.DrawGeometry(&geo, brush, width, self.round);
        }
        Ok(())
    }

    /// Positions follow the zoom; sizes stay the same on screen.
    fn cursor_fx(&self, o: &RenderOverlays, view: &Matrix3x2) -> Result<()> {
        let dc = self.dc;
        unsafe {
            let brush = dc.CreateSolidColorBrush(&color(HIGHLIGHT), None)?;
            if let Some(c) = o.cursor {
                brush.SetOpacity(0.3);
                dc.FillEllipse(&ellipse(apply(view, c), CURSOR_RADIUS * o.fx_scale), &brush);
            }
            for r in &o.ripples {
                brush.SetOpacity(r.opacity);
                dc.DrawEllipse(&ellipse(apply(view, r.center), r.radius * o.fx_scale), &brush, 2.0 * o.fx_scale, None::<&ID2D1StrokeStyle>);
            }
        }
        Ok(())
    }
}

fn from_v2(v: Vector2) -> Vec2 {
    Vec2::new(v.X, v.Y)
}

fn bounds(a: Vec2, b: Vec2) -> D2D_RECT_F {
    D2D_RECT_F { left: a.x.min(b.x), top: a.y.min(b.y), right: a.x.max(b.x), bottom: a.y.max(b.y) }
}

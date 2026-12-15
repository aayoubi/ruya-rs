//! The presenter's view of the annotation ink and redaction boxes, exactly over the shared area
//! (C#: `InkOverlayWindow`). Click-through, except in draw or redact mode, when an alpha-1 fill
//! catches the mouse: a drag draws (the modifier held at the press picks the shape) or adds a
//! redaction box. Never activates, so the keyboard stays with the presented app.
//!
//! Output space is the shared area, 1:1 in physical pixels, origin at its top-left.

use std::cell::{OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use ruya_core::effects::{RedactBox, Redactions};
use ruya_core::geometry::{PointI, RectI, Vec2};
use ruya_core::ink::{InkGesture, InkModel, InkPen, InkStroke, InkTool};
use ruya_core::window::WindowId;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;
use windows_numerics::Vector2 as D2D_POINT_2F;

use super::frame::{color, cursor, key_down, rect_f};
use super::layered::LayeredWindow;
use super::pen_cursor::pen_cursor;
use crate::input::mask_alt_menu;
use crate::windowing::enumerator;

/// What the ink overlay shows and edits.
#[derive(Clone)]
pub struct InkSpec {
    /// The shared area on screen (physical px).
    pub region: RectI,
    pub follow: Option<WindowId>,
    /// Draw mode: a drag draws.
    pub drawing: bool,
    /// Redact mode: a drag adds a redaction box.
    pub redacting: bool,
    pub ink: Arc<InkModel>,
    pub redactions: Arc<Redactions>,
    /// The ink colour and width for new strokes (the shape comes from the modifiers).
    pub pen_rgba: [f32; 4],
    pub pen_width: f32,
    /// Tiled windows in front of this one (screen px): left out, so strokes there go to them.
    pub occluders: Vec<RectI>,
}

impl PartialEq for InkSpec {
    fn eq(&self, o: &Self) -> bool {
        self.region == o.region
            && self.follow == o.follow
            && self.drawing == o.drawing
            && self.redacting == o.redacting
            && Arc::ptr_eq(&self.ink, &o.ink)
            && Arc::ptr_eq(&self.redactions, &o.redactions)
            && self.pen_rgba == o.pen_rgba
            && self.pen_width == o.pen_width
            && self.occluders == o.occluders
    }
}

impl std::fmt::Debug for InkSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InkSpec").field("region", &self.region).field("drawing", &self.drawing).field("redacting", &self.redacting).finish()
    }
}

/// How often it looks for ink changed elsewhere (undo, redo, clear, the redaction store).
const POLL_MS: u32 = 50;
const TIMER: usize = 1;

const REDACT_FILL: (u32, f32) = (0x101018, 0x50 as f32 / 255.0);
const REDACT_EDGE: (u32, f32) = (0xFFFFFF, 0xE0 as f32 / 255.0);

fn rgb(c: [f32; 4]) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    b(c[0]) << 16 | b(c[1]) << 8 | b(c[2])
}

struct State {
    spec: Option<InkSpec>,
    /// A stroke (or redaction box) in progress.
    stroking: Option<bool>,
    /// What was last drawn: (ink revision, redaction boxes).
    drawn: Option<(u64, Vec<RedactBox>)>,
}

pub(crate) struct Ink {
    win: OnceCell<LayeredWindow>,
    state: RefCell<State>,
    text: OnceCell<Option<(IDWriteFactory, IDWriteTextFormat)>>,
    follow_applied: std::cell::Cell<Option<WindowId>>,
}

impl Ink {
    pub(crate) fn new() -> windows::core::Result<Rc<Ink>> {
        let ink = Rc::new(Ink {
            win: OnceCell::new(),
            state: RefCell::new(State { spec: None, stroking: None, drawn: None }),
            text: OnceCell::new(),
            follow_applied: std::cell::Cell::new(None),
        });
        let weak: Weak<Ink> = Rc::downgrade(&ink);
        let win = LayeredWindow::new(
            "Ruya ink",
            false,
            Box::new(move |hwnd, msg, wp, lp| weak.upgrade().and_then(|i| i.on_message(hwnd, msg, wp, lp))),
        )?;
        win.set_click_through(true);
        let _ = ink.win.set(win);
        Ok(ink)
    }

    /// Whether a press at `p` (screen px) would land on this overlay: in draw or redact mode, over
    /// its area, and not where a tiled window in front leaves a hole.
    pub(crate) fn catches(&self, p: PointI) -> bool {
        let st = self.state.borrow();
        st.spec.as_ref().is_some_and(|s| (s.drawing || s.redacting) && s.region.contains(p) && !s.occluders.iter().any(|o| o.contains(p)))
    }

    pub(crate) fn holes(&self) -> Vec<RectI> {
        self.win().holes()
    }

    fn win(&self) -> &LayeredWindow {
        self.win.get().expect("set in new")
    }

    pub(crate) fn hwnd(&self) -> HWND {
        self.win().hwnd()
    }

    pub(crate) fn set(&self, spec: Option<InkSpec>) {
        let catching = spec.as_ref().is_some_and(|s| s.drawing || s.redacting);
        let follow = spec.as_ref().and_then(|s| s.follow);
        let changed_models = {
            let st = self.state.borrow();
            match (&st.spec, &spec) {
                (Some(a), Some(b)) => !Arc::ptr_eq(&a.ink, &b.ink) || !Arc::ptr_eq(&a.redactions, &b.redactions),
                _ => true,
            }
        };
        if changed_models || !catching {
            self.end_stroke(); // a stroke never stays open on a model that left, or after draw mode
        }
        let on = spec.is_some();
        self.win().set_occluders(spec.as_ref().map(|s| s.occluders.clone()).unwrap_or_default());
        {
            let mut st = self.state.borrow_mut();
            st.spec = spec;
            st.drawn = None;
        }
        self.win().set_click_through(!catching);
        unsafe {
            if on {
                SetTimer(Some(self.hwnd()), TIMER, POLL_MS, None);
            } else {
                let _ = KillTimer(Some(self.hwnd()), TIMER);
            }
        }
        if self.follow_applied.get() != follow {
            self.follow_applied.set(follow);
            self.win().follow(follow.map(enumerator::hwnd));
        }
        self.paint();
    }

    /// Redraws when something changed since the last drawing (or always, after `set`).
    fn paint(&self) {
        let st = self.state.borrow();
        let Some(spec) = st.spec.clone() else {
            drop(st);
            self.win().hide();
            return;
        };
        let now = (spec.ink.revision(), spec.redactions.snapshot());
        if st.drawn.as_ref() == Some(&now) {
            return;
        }
        drop(st);
        let strokes = spec.ink.snapshot();
        let boxes = now.1.clone();
        self.state.borrow_mut().drawn = Some(now);
        let catching = spec.drawing || spec.redacting;
        if strokes.is_empty() && boxes.is_empty() && !catching {
            self.win().hide(); // nothing to show: no window over the app at all
            return;
        }
        let scale = self.win().scale();
        let text = self.text.get_or_init(|| unsafe {
            let f: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let format = f
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    10.0,
                    w!("en-us"),
                )
                .ok()?;
            Some((f, format))
        });
        let region = spec.region;
        let result = self.win().show(region, |rt| unsafe {
            if catching {
                // Alpha 1: catches the mouse without showing (the window is excluded from capture).
                if let Ok(b) = rt.CreateSolidColorBrush(&color(0, 1.0 / 255.0), None) {
                    rt.FillRectangle(&rect_f(0.0, 0.0, region.width as f32, region.height as f32), &b);
                }
            }
            for s in &strokes {
                draw_stroke(rt, s, spec.pen_rgba, spec.pen_width);
            }
            // The audience sees these blurred; the presenter sees what's hidden, outlined and labelled.
            let (Ok(fill), Ok(edge)) = (
                rt.CreateSolidColorBrush(&color(REDACT_FILL.0, REDACT_FILL.1), None),
                rt.CreateSolidColorBrush(&color(REDACT_EDGE.0, REDACT_EDGE.1), None),
            ) else {
                return;
            };
            for b in &boxes {
                let r = rect_f(b.x, b.y, b.width, b.height);
                rt.FillRectangle(&r, &fill);
                rt.DrawRectangle(&rect_f(b.x + 0.5, b.y + 0.5, b.width - 1.0, b.height - 1.0), &edge, 1.0, None);
                if let Some((_, format)) = text.as_ref() {
                    let label: Vec<u16> = "Redacted".encode_utf16().collect();
                    rt.SetTransform(&windows_numerics::Matrix3x2 {
                        M11: scale,
                        M12: 0.0,
                        M21: 0.0,
                        M22: scale,
                        M31: b.x + 4.0 * scale,
                        M32: b.y + 2.0 * scale,
                    });
                    rt.DrawText(
                        &label,
                        format,
                        &rect_f(0.0, 0.0, (b.width / scale - 4.0).max(0.0), 20.0),
                        &edge,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                    rt.SetTransform(&windows_numerics::Matrix3x2::identity());
                }
            }
        });
        if let Err(e) = result {
            tracing::warn!("ink not drawn: {e}");
        }
    }

    fn output_point(spec: &InkSpec, p: PointI) -> Option<Vec2> {
        spec.region.contains(p).then(|| Vec2::new((p.x - spec.region.x) as f32, (p.y - spec.region.y) as f32))
    }

    /// Starts a stroke (or redaction box) at a screen point; `(ctrl, shift, alt)` pick the shape.
    /// Returns whether one started.
    fn begin_stroke(&self, at: PointI, (ctrl, shift, alt): (bool, bool, bool)) -> bool {
        let Some(spec) = self.state.borrow().spec.clone() else { return false };
        if !(spec.drawing || spec.redacting) {
            return false;
        }
        let Some(p) = Self::output_point(&spec, at) else { return false };
        if spec.redacting {
            spec.redactions.begin(p);
        } else {
            let tool = InkGesture::tool_for(ctrl, shift, alt);
            spec.ink.begin(p, Some(InkPen { tool, color_rgba: spec.pen_rgba, width: spec.pen_width }));
        }
        self.state.borrow_mut().stroking = Some(spec.redacting);
        self.paint();
        true
    }

    fn continue_stroke(&self, at: PointI) {
        let st = self.state.borrow();
        let (Some(redacting), Some(spec)) = (st.stroking, st.spec.clone()) else { return };
        drop(st);
        // Points outside the shared area are dropped.
        let Some(p) = Self::output_point(&spec, at) else { return };
        if redacting {
            spec.redactions.update(p);
        } else {
            spec.ink.add(p);
        }
        self.paint();
    }

    fn end_stroke(&self) {
        let st = self.state.borrow();
        let (Some(redacting), Some(spec)) = (st.stroking, st.spec.clone()) else { return };
        drop(st);
        self.state.borrow_mut().stroking = None;
        if redacting {
            spec.redactions.end();
        } else {
            spec.ink.end();
        }
        unsafe {
            let _ = ReleaseCapture();
        }
        self.paint();
    }

    fn on_message(&self, _hwnd: HWND, msg: u32, wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_SETCURSOR => {
                let st = self.state.borrow();
                let spec = st.spec.as_ref()?;
                let c = if spec.redacting {
                    unsafe { LoadCursorW(None, IDC_CROSS).ok() }
                } else if spec.drawing {
                    pen_cursor(rgb(spec.pen_rgba), self.win().scale())
                } else {
                    None
                };
                let c = c?;
                unsafe {
                    SetCursor(Some(c));
                }
                Some(LRESULT(1))
            }
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_LBUTTONDOWN => {
                // The overlay never has the keyboard: ask for the physical key state.
                let alt = key_down(VK_MENU.0);
                let drawing = self.state.borrow().spec.as_ref().is_some_and(|s| s.drawing);
                if alt && drawing {
                    mask_alt_menu(); // releasing Alt must not open the app's menu bar
                }
                if self.begin_stroke(cursor(), (key_down(VK_CONTROL.0), key_down(VK_SHIFT.0), alt)) {
                    unsafe {
                        SetCapture(self.hwnd());
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                self.continue_stroke(cursor());
                Some(LRESULT(0))
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED => {
                self.end_stroke();
                Some(LRESULT(0))
            }
            WM_TIMER if wp.0 == TIMER => {
                self.paint();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

/// The presenter's copy of a stroke, matching what the compositor draws for the audience.
unsafe fn draw_stroke(rt: &ID2D1RenderTarget, s: &InkStroke, default_rgba: [f32; 4], default_width: f32) {
    let pts = &s.points;
    if pts.is_empty() {
        return;
    }
    let (rgba, width) = s.pen.map_or((default_rgba, default_width), |p| (p.color_rgba, p.width));
    unsafe {
        let Ok(brush) = rt.CreateSolidColorBrush(&color(rgb(rgba), rgba[3]), None) else { return };
        let Ok(factory) = rt.GetFactory() else { return };
        let props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            ..Default::default()
        };
        let style = factory.CreateStrokeStyle(&props, None).ok();
        let pt = |v: Vec2| D2D_POINT_2F { X: v.x, Y: v.y };
        match s.tool() {
            InkTool::Pen => {
                if pts.len() == 1 {
                    let c = pt(pts[0]);
                    let dot = D2D1_ELLIPSE { point: c, radiusX: width / 2.0, radiusY: width / 2.0 };
                    rt.FillEllipse(&dot, &brush);
                    return;
                }
                let Ok(path) = factory.CreatePathGeometry() else { return };
                let Ok(sink) = path.Open() else { return };
                sink.BeginFigure(pt(pts[0]), D2D1_FIGURE_BEGIN_HOLLOW);
                let rest: Vec<D2D_POINT_2F> = pts[1..].iter().map(|v| pt(*v)).collect();
                sink.AddLines(&rest);
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                if sink.Close().is_ok() {
                    rt.DrawGeometry(&path, &brush, width, style.as_ref());
                }
            }
            tool => {
                if pts.len() < 2 {
                    return;
                }
                let (a, b) = (pts[0], pts[1]);
                match tool {
                    InkTool::Line => rt.DrawLine(pt(a), pt(b), &brush, width, style.as_ref()),
                    InkTool::Ellipse => {
                        let e = D2D1_ELLIPSE {
                            point: D2D_POINT_2F { X: (a.x + b.x) / 2.0, Y: (a.y + b.y) / 2.0 },
                            radiusX: (a.x - b.x).abs() / 2.0,
                            radiusY: (a.y - b.y).abs() / 2.0,
                        };
                        rt.DrawEllipse(&e, &brush, width, style.as_ref());
                    }
                    _ => {
                        let r = rect_f(a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs());
                        rt.DrawRectangle(&r, &brush, width, style.as_ref());
                    }
                }
            }
        }
    }
}

impl Ink {
    /// A stroke without the mouse (tests): pressed at the first point with the modifiers, dragged
    /// through the rest, released.
    pub(crate) fn simulate(&self, points: &[PointI], modifiers: (bool, bool, bool)) {
        let Some((first, rest)) = points.split_first() else { return };
        if self.begin_stroke(*first, modifiers) {
            for p in rest {
                self.continue_stroke(*p);
            }
            self.end_stroke();
        }
    }
}

//! The frame around the shared area (E1–E7; C#: `FrameOverlayWindow`): presenter-only, coloured by
//! state, dashed while drawing or redacting. A grab band straddling the edge moves and resizes the
//! shared area (edges snap to windows and screens in a region share; Shift-drag fits it to the
//! window under the pointer on release). The interior is transparent, so clicks reach the app.
//! Arrow keys nudge once the frame has been clicked (Shift resizes, Ctrl moves 1 px).

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};

use ruya_core::geometry::{FrameHit, FrameHitTest, NudgeDirection, PointI, RectI, RegionMath, SnapMath};
use ruya_core::window::WindowId;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_DOWN, VK_LEFT, VK_RIGHT, VK_SHIFT, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use super::layered::LayeredWindow;
use crate::windowing::{enumerator, monitors};

/// The grab band's width, straddling the edge (physical px).
pub const BAND: i32 = 12;
/// The visible border, just outside the shared area (physical px).
pub const BORDER: i32 = 3;
const GUTTER: i32 = BAND / 2 + BORDER;
pub const SNAP_DISTANCE: i32 = 12;

/// What the frame shows. Colours are `0xRRGGBB`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FrameSpec {
    /// The shared area on screen (physical px).
    pub region: RectI,
    pub color: u32,
    /// Draw or redact mode is on.
    pub dashed: bool,
    /// Dragging and nudging change the shared area (single region or window shares).
    pub editable: bool,
    /// A region share: edges snap and Shift-drag fits to a window.
    pub region_share: bool,
    /// The shared window it rides on, or topmost for a region.
    pub follow: Option<WindowId>,
    /// A warning chip inside the top-left corner ("the output window overlaps this region").
    pub note: Option<String>,
    /// While zoomed: the part the audience sees, outlined dashed.
    pub zoom: Option<RectI>,
    /// Tiled windows in front of this one (screen px): left out, so clicks there reach them.
    pub occluders: Vec<RectI>,
}

fn inflate(r: RectI, by: i32) -> RectI {
    RectI::new(r.x - by, r.y - by, r.width + 2 * by, r.height + 2 * by)
}

pub(super) fn cursor() -> PointI {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    PointI::new(p.x, p.y)
}

pub(super) fn key_down(vk: u16) -> bool {
    unsafe { GetKeyState(vk as i32) < 0 }
}

pub(super) fn color(rgb: u32, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: ((rgb >> 16) & 0xFF) as f32 / 255.0, g: ((rgb >> 8) & 0xFF) as f32 / 255.0, b: (rgb & 0xFF) as f32 / 255.0, a: alpha }
}

pub(super) fn rect_f(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

struct Drag {
    hit: FrameHit,
    start: PointI,
    region: RectI,
    snap: Vec<RectI>,
    /// Shift-drag: the window-fitted area shown, applied on release.
    preview: Option<RectI>,
}

struct State {
    spec: Option<FrameSpec>,
    /// Where the frame is drawn: the spec's region, or a Shift-drag preview.
    shown: RectI,
    drag: Option<Drag>,
}

pub(crate) struct Frame {
    win: OnceCell<LayeredWindow>,
    state: RefCell<State>,
    requested: Box<dyn Fn(RectI)>,
    text: OnceCell<Option<(IDWriteFactory, IDWriteTextFormat)>>,
    follow_applied: Cell<Option<WindowId>>,
}

impl Frame {
    /// `requested`: the presenter moved or resized the frame; share this area.
    pub(crate) fn new(requested: Box<dyn Fn(RectI)>) -> windows::core::Result<Rc<Frame>> {
        let frame = Rc::new(Frame {
            win: OnceCell::new(),
            state: RefCell::new(State { spec: None, shown: RectI::default(), drag: None }),
            requested,
            text: OnceCell::new(),
            follow_applied: Cell::new(None),
        });
        let weak: Weak<Frame> = Rc::downgrade(&frame);
        // Activatable: a click on the frame takes the keyboard, for arrow-key nudging.
        let win = LayeredWindow::new(
            "Ruya frame",
            true,
            Box::new(move |hwnd, msg, wp, lp| weak.upgrade().and_then(|f| f.on_message(hwnd, msg, wp, lp))),
        )?;
        let _ = frame.win.set(win);
        Ok(frame)
    }

    /// The parts left out for tiled windows in front (window coordinates; tests).
    pub(crate) fn holes(&self) -> Vec<RectI> {
        self.win().holes()
    }

    fn win(&self) -> &LayeredWindow {
        self.win.get().expect("set in new")
    }

    pub(crate) fn hwnd(&self) -> HWND {
        self.win().hwnd()
    }

    /// Shows the frame as `spec` says, or hides it.
    pub(crate) fn set(&self, spec: Option<FrameSpec>) {
        let Some(spec) = spec else {
            self.state.borrow_mut().spec = None;
            self.win().hide();
            return;
        };
        if self.follow_applied.get() != spec.follow {
            self.follow_applied.set(spec.follow);
            self.win().follow(spec.follow.map(enumerator::hwnd));
        }
        self.win().set_occluders(spec.occluders.clone());
        {
            let mut st = self.state.borrow_mut();
            let preview = st.drag.as_ref().and_then(|d| d.preview);
            st.shown = preview.unwrap_or(spec.region);
            st.spec = Some(spec);
        }
        self.paint();
    }

    fn paint(&self) {
        let st = self.state.borrow();
        let Some(spec) = st.spec.as_ref() else { return };
        let region = st.shown;
        let placed = inflate(region, GUTTER);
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
                    12.0,
                    w!("en-us"),
                )
                .ok()?;
            Some((f, format))
        });
        let result = self.win().show(placed, |rt| unsafe {
            let (m, w, h) = (GUTTER as f32, region.width as f32, region.height as f32);
            if spec.editable {
                // The grab band: alpha 1, so it catches the mouse without showing.
                rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
                if let Ok(band) = rt.CreateSolidColorBrush(&color(0, 1.0 / 255.0), None) {
                    let half = BAND as f32 / 2.0;
                    let (x0, y0, x1, y1) = (m - half, m - half, m + w + half, m + h + half);
                    rt.FillRectangle(&rect_f(x0, y0, x1 - x0, BAND as f32), &band);
                    rt.FillRectangle(&rect_f(x0, y1 - BAND as f32, x1 - x0, BAND as f32), &band);
                    rt.FillRectangle(&rect_f(x0, y0, BAND as f32, y1 - y0), &band);
                    rt.FillRectangle(&rect_f(x1 - BAND as f32, y0, BAND as f32, y1 - y0), &band);
                }
                rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            let Ok(brush) = rt.CreateSolidColorBrush(&color(spec.color, 1.0), None) else { return };
            let bw = BORDER as f32;
            let dashed = if spec.dashed {
                let factory = rt.GetFactory().ok();
                factory.and_then(|f| {
                    let props = D2D1_STROKE_STYLE_PROPERTIES { dashStyle: D2D1_DASH_STYLE_CUSTOM, ..Default::default() };
                    f.CreateStrokeStyle(&props, Some(&[2.0, 2.0])).ok()
                })
            } else {
                None
            };
            rt.DrawRectangle(&rect_f(m - bw / 2.0, m - bw / 2.0, w + bw, h + bw), &brush, bw, dashed.as_ref());
            if let Some(z) = spec.zoom {
                let factory = rt.GetFactory().ok();
                let style = factory.and_then(|f| {
                    let props = D2D1_STROKE_STYLE_PROPERTIES { dashStyle: D2D1_DASH_STYLE_CUSTOM, ..Default::default() };
                    f.CreateStrokeStyle(&props, Some(&[4.0, 3.0])).ok()
                });
                let (zx, zy) = ((z.x - placed.x) as f32, (z.y - placed.y) as f32);
                rt.DrawRectangle(&rect_f(zx + 1.0, zy + 1.0, z.width as f32 - 2.0, z.height as f32 - 2.0), &brush, 2.0, style.as_ref());
            }
            if let (Some(note), Some((dw, format))) = (spec.note.as_deref(), text.as_ref()) {
                let wide: Vec<u16> = note.encode_utf16().collect();
                if let Ok(layout) = dw.CreateTextLayout(&wide, format, 1000.0, 100.0) {
                    let mut metrics = DWRITE_TEXT_METRICS::default();
                    let _ = layout.GetMetrics(&mut metrics);
                    let (px, py) = (6.0 * scale, 2.0 * scale);
                    let chip = D2D1_ROUNDED_RECT {
                        rect: rect_f(m + 8.0 * scale, m + 8.0 * scale, metrics.width * scale + 2.0 * px, metrics.height * scale + 2.0 * py),
                        radiusX: 4.0 * scale,
                        radiusY: 4.0 * scale,
                    };
                    if let (Ok(bg), Ok(fg)) =
                        (rt.CreateSolidColorBrush(&color(0x1C1C1E, 0.88), None), rt.CreateSolidColorBrush(&color(0xFFFFFF, 1.0), None))
                    {
                        rt.FillRoundedRectangle(&chip, &bg);
                        rt.SetTransform(&windows_numerics::Matrix3x2 {
                            M11: scale,
                            M12: 0.0,
                            M21: 0.0,
                            M22: scale,
                            M31: chip.rect.left + px,
                            M32: chip.rect.top + py,
                        });
                        rt.DrawTextLayout(windows_numerics::Vector2 { X: 0.0, Y: 0.0 }, &layout, &fg, D2D1_DRAW_TEXT_OPTIONS_NONE);
                        rt.SetTransform(&windows_numerics::Matrix3x2::identity());
                    }
                }
            }
        });
        if let Err(e) = result {
            tracing::warn!("frame not drawn: {e}");
        }
    }

    fn on_message(&self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let _ = (wp, lp);
        match msg {
            WM_SETCURSOR => {
                let st = self.state.borrow();
                let editable = st.spec.as_ref().is_some_and(|s| s.editable);
                let hit = if editable { FrameHitTest::hit_test(st.shown, cursor(), BAND) } else { FrameHit::None };
                let id = match hit {
                    FrameHit::Move => IDC_SIZEALL,
                    FrameHit::Left | FrameHit::Right => IDC_SIZEWE,
                    FrameHit::Top | FrameHit::Bottom => IDC_SIZENS,
                    FrameHit::TopLeft | FrameHit::BottomRight => IDC_SIZENWSE,
                    FrameHit::TopRight | FrameHit::BottomLeft => IDC_SIZENESW,
                    _ => IDC_ARROW,
                };
                unsafe {
                    if let Ok(c) = LoadCursorW(None, id) {
                        SetCursor(Some(c));
                    }
                }
                Some(LRESULT(1))
            }
            WM_LBUTTONDOWN => {
                if self.begin_drag(cursor(), hwnd) {
                    unsafe {
                        SetCapture(hwnd);
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                self.drag_to(cursor(), key_down(VK_SHIFT.0), hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                self.end_drag();
                Some(LRESULT(0))
            }
            WM_CAPTURECHANGED => {
                self.end_drag();
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let d = match wp.0 as u16 {
                    v if v == VK_LEFT.0 => NudgeDirection::Left,
                    v if v == VK_RIGHT.0 => NudgeDirection::Right,
                    v if v == VK_UP.0 => NudgeDirection::Up,
                    v if v == VK_DOWN.0 => NudgeDirection::Down,
                    _ => return None,
                };
                let st = self.state.borrow();
                let spec = st.spec.as_ref().filter(|s| s.editable)?;
                let step = if key_down(VK_CONTROL.0) { 1 } else { 10 };
                let bounds = monitors::from_rect(spec.region).bounds;
                let next = RegionMath::nudge(spec.region, d, key_down(VK_SHIFT.0), step, bounds);
                drop(st);
                (self.requested)(next);
                Some(LRESULT(0))
            }
            WM_MOUSEACTIVATE => Some(LRESULT(MA_ACTIVATE as isize)),
            _ => None,
        }
    }

    /// A press at `p`: on the grab band of an editable frame it starts a drag.
    fn begin_drag(&self, p: PointI, hwnd: HWND) -> bool {
        let mut st = self.state.borrow_mut();
        let Some(spec) = st.spec.clone() else { return false };
        let hit = FrameHitTest::hit_test(st.shown, p, BAND);
        if hit == FrameHit::None || !spec.editable {
            return false;
        }
        let snap = if spec.region_share { snap_targets(hwnd) } else { Vec::new() };
        st.drag = Some(Drag { hit, start: p, region: spec.region, snap, preview: None });
        true
    }

    /// A drag without the mouse (tests): pressed at `from` (unless a simulated drag is still
    /// held), moved to `to` with Shift held or not, then released when `release`.
    pub(crate) fn simulate_drag(&self, from: PointI, to: PointI, shift: bool, release: bool) {
        let hwnd = self.hwnd();
        if self.state.borrow().drag.is_none() && !self.begin_drag(from, hwnd) {
            return;
        }
        self.drag_to(to, shift, hwnd);
        if release {
            self.end_drag();
        }
    }

    fn drag_to(&self, p: PointI, shift: bool, hwnd: HWND) {
        let mut guard = self.state.borrow_mut();
        let st = &mut *guard;
        let region_share = st.spec.as_ref().is_some_and(|s| s.region_share);
        let current = st.spec.as_ref().map(|s| s.region);
        let Some(drag) = st.drag.as_mut() else { return };
        if shift && region_share {
            let own: HashSet<WindowId> = [enumerator::id(hwnd)].into_iter().collect();
            if let Some(w) = enumerator::window_at(p, &own, true) {
                let screens: Vec<RectI> = monitors::monitors().iter().map(|m| m.bounds).collect();
                let fit = RegionMath::clamp_to_monitor(w.bounds, &screens);
                if drag.preview != Some(fit) {
                    drag.preview = Some(fit);
                    st.shown = fit;
                    drop(guard);
                    self.paint(); // shown only: the audience sees the result on release
                }
                return;
            }
        }
        let mut repaint = false;
        if drag.preview.take().is_some() {
            st.shown = current.unwrap_or(drag.region);
            repaint = true;
        }
        let dragged = FrameHitTest::apply_drag(drag.region, drag.hit, PointI::new(p.x - drag.start.x, p.y - drag.start.y));
        let next = SnapMath::snap(dragged, drag.hit, &drag.snap, SNAP_DISTANCE);
        drop(guard);
        if repaint {
            self.paint();
        }
        (self.requested)(next);
    }

    fn end_drag(&self) {
        let drag = self.state.borrow_mut().drag.take();
        if let Some(fit) = drag.and_then(|d| d.preview) {
            (self.requested)(fit);
        }
    }
}

/// Edges a region's frame snaps to: visible windows (not Ruya's) and screens.
fn snap_targets(_own: HWND) -> Vec<RectI> {
    let mut targets: Vec<RectI> = enumerator::bounds(true).into_iter().map(|(_, r)| r).collect();
    for m in monitors::monitors() {
        targets.push(m.bounds);
        targets.push(m.work_area);
    }
    targets
}

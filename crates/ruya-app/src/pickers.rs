//! The region and window pickers (A1, A2; spike S6): one transparent, topmost window per monitor
//! (never one spanning monitors with different DPIs). They dim the screen, show a hint pill and
//! take the keyboard for Esc and Enter. Geometry is physical pixels from `GetCursorPos`; it is
//! converted to the window's DIPs only to draw. The panel hides while a picker is open (F9).

use std::collections::HashSet;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;
use ruya_core::geometry::{CropInsets, PointI, RectI, RegionMath};
use ruya_core::window::WindowId;
use ruya_win::windowing::{enumerator, exclusion, monitors};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, HWND_TOPMOST, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos};

use crate::model::ruya;
use crate::panel::PanelMode;

/// A drag shorter than this (physical px) is a click, not a selection.
const MIN_SIZE: i32 = 16;
const DIM: f32 = 0.4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Region,
    Window,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Picked {
    Region(RectI),
    Window(WindowId, CropInsets),
}

fn cursor() -> PointI {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    PointI::new(p.x, p.y)
}

fn span(a: PointI, b: PointI) -> RectI {
    RectI::from_edges(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
}

fn window_under(p: PointI, own: &HashSet<WindowId>) -> Option<(WindowId, RectI)> {
    enumerator::window_at(p, own, true).map(|w| (w.hwnd, w.bounds))
}

/// One pick, shared by the windows on every monitor.
struct Pick {
    kind: Kind,
    drag_from: Option<PointI>,
    selection: RectI,
    hover: Option<(WindowId, RectI)>,
    picked: Option<(WindowId, RectI)>,
    windows: Vec<AnyWindowHandle>,
    own: HashSet<WindowId>,
    done: bool,
}

impl Pick {
    /// The undimmed hole and its outline.
    fn hole(&self) -> Option<RectI> {
        match self.kind {
            Kind::Region => (self.selection.width > 0).then_some(self.selection),
            Kind::Window => match self.picked {
                Some(_) if self.selection.width > 0 => Some(self.selection),
                Some((_, w)) => Some(w),
                None => self.hover.map(|(_, r)| r),
            },
        }
    }

    fn hint(&self) -> String {
        match (self.kind, self.picked) {
            (Kind::Region, _) => "Drag to select the region to mirror  ·  Esc to cancel".into(),
            (Kind::Window, None) => "Click the window to mirror  ·  Esc to cancel".into(),
            (Kind::Window, Some((h, _))) => {
                let t = enumerator::title_of(enumerator::hwnd(h));
                let t: String = if t.chars().count() > 40 { t.chars().take(39).chain(['…']).collect() } else { t };
                format!("Mirroring “{t}”. Drag to crop, or press Enter for the whole window  ·  Esc to cancel")
            }
        }
    }

    fn finish(&mut self, result: Option<Picked>, cx: &mut App) {
        if self.done {
            return;
        }
        self.done = true;
        tracing::info!(?result, "picker");
        // Deferred: this runs inside one of these windows' updates, and a window can't be removed
        // from within its own update.
        let windows = std::mem::take(&mut self.windows);
        cx.defer(move |cx| {
            for w in windows {
                let _ = w.update(cx, |_, window, _| window.remove_window());
            }
            let r = ruya(cx);
            r.update(cx, |r, cx| {
                r.picking = false;
                r.sync_draw_hotkeys();
                let back = r.mode_before_pick.take().unwrap_or(PanelMode::Full);
                r.set_panel_mode(back, cx);
                match result {
                    Some(Picked::Region(region)) => r.share_region(region, cx),
                    Some(Picked::Window(w, insets)) => r.share_window(w, insets, cx),
                    None => {}
                }
            });
        });
    }

    fn accept(&mut self, cx: &mut App) {
        let s = self.selection;
        match (self.kind, self.picked) {
            (Kind::Region, _) => {
                // On one monitor: the one holding most of it (C#: RegionMath.ClampToMonitor).
                let bounds: Vec<RectI> = monitors::monitors().iter().map(|m| m.bounds).collect();
                self.finish(Some(Picked::Region(RegionMath::clamp_to_monitor(s, &bounds))), cx);
            }
            (Kind::Window, Some((h, w))) => {
                let crop = if s.width > 0 { s } else { w };
                let local = crop.offset(PointI::new(-w.x, -w.y));
                self.finish(Some(Picked::Window(h, CropInsets::from_rect(w.size(), local))), cx);
            }
            _ => {}
        }
    }
}

struct PickerView {
    pick: Entity<Pick>,
    monitor: RectI,
    focus: FocusHandle,
    _observe: Subscription,
}

impl PickerView {
    fn dip(&self, x: i32, y: i32, scale: f32) -> (f32, f32) {
        ((x - self.monitor.x) as f32 / scale, (y - self.monitor.y) as f32 / scale)
    }

    fn on_down(&mut self, cx: &mut Context<Self>) {
        let p = cursor();
        self.pick.update(cx, |s, cx| {
            if s.kind == Kind::Window && s.picked.is_none() {
                s.picked = s.hover;
            } else {
                s.drag_from = Some(p);
            }
            s.selection = RectI::default();
            cx.notify();
        });
    }

    fn on_move(&mut self, cx: &mut Context<Self>) {
        let p = cursor();
        self.pick.update(cx, |s, cx| {
            match (s.drag_from, s.kind, s.picked) {
                (Some(from), Kind::Region, _) => s.selection = span(from, p),
                (Some(from), Kind::Window, Some((_, w))) => s.selection = span(from, p).intersect(&w),
                (None, Kind::Window, None) => s.hover = window_under(p, &s.own),
                _ => return,
            }
            cx.notify();
        });
    }

    fn on_up(&mut self, cx: &mut Context<Self>) {
        self.pick.update(cx, |s, cx| {
            if s.drag_from.take().is_some() {
                if s.selection.width >= MIN_SIZE && s.selection.height >= MIN_SIZE {
                    s.accept(cx);
                } else {
                    s.selection = RectI::default(); // a click: the whole window stays picked
                    cx.notify();
                }
            }
        });
    }
}

impl Render for PickerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        clear_root_background(window, cx);
        let scale = window.scale_factor();
        let s = self.pick.read(cx);
        let (mw, mh) = (self.monitor.width as f32 / scale, self.monitor.height as f32 / scale);
        let dim = hsla(0., 0., 0., DIM);
        let accent = cx.theme().primary;
        let mut root = div()
            .id("picker")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .cursor(if s.kind == Kind::Window && s.picked.is_none() { CursorStyle::PointingHand } else { CursorStyle::Crosshair })
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.on_down(cx)))
            .on_mouse_move(cx.listener(|this, _, _, cx| this.on_move(cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.on_up(cx)))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| match ev.keystroke.key.as_str() {
                "escape" => this.pick.update(cx, |s, cx| s.finish(None, cx)),
                "enter" => this.pick.update(cx, |s, cx| {
                    if s.picked.is_some() || s.selection.width > 0 {
                        s.accept(cx)
                    }
                }),
                _ => {}
            }));
        // Dim everything except the hole: four bands around it, then its outline.
        let block = |l: f32, t: f32, w: f32, h: f32| div().absolute().left(px(l)).top(px(t)).w(px(w.max(0.))).h(px(h.max(0.))).bg(dim);
        match s.hole().map(|h| h.intersect(&self.monitor)).filter(|h| h.width > 0 && h.height > 0) {
            None => root = root.child(block(0., 0., mw, mh)),
            Some(h) => {
                let (l, t) = self.dip(h.x, h.y, scale);
                let (r, b) = self.dip(h.right(), h.bottom(), scale);
                root = root
                    .child(block(0., 0., mw, t))
                    .child(block(0., b, mw, mh - b))
                    .child(block(0., t, l, b - t))
                    .child(block(r, t, mw - r, b - t))
                    .child(div().absolute().left(px(l)).top(px(t)).w(px(r - l)).h(px(b - t)).border_2().border_color(accent));
            }
        }
        root.child(
            div()
                .absolute()
                .left(px(24.))
                .top(px(24.))
                .px(px(16.))
                .py(px(7.))
                .rounded(px(18.))
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .text_color(cx.theme().foreground)
                .child(s.hint()),
        )
    }
}

/// gpui-kit's Root paints the theme background over the whole window; a transparent window needs
/// it cleared.
fn clear_root_background(window: &mut Window, cx: &mut App) {
    if let Some(Some(root)) = window.root::<gpui_kit::base::Root>() {
        root.update(cx, |r, _| {
            if r.style().background.is_none() {
                r.style().background = Some(transparent_black().into());
            }
        });
    }
}

/// Opens a picker on every monitor; the panel hides until it closes. Ignored while one is open.
pub fn open(kind: Kind, cx: &mut App) {
    let r = ruya(cx);
    if r.read(cx).picking {
        return;
    }
    r.update(cx, |r, cx| {
        r.picking = true;
        r.sync_draw_hotkeys(); // the picker's keys must not be drawing keys
        r.mode_before_pick = Some(r.panel_mode);
        r.set_panel_mode(PanelMode::Hidden, cx);
    });
    let own: HashSet<WindowId> = ruya_win::windowing::info::own_windows().into_iter().map(enumerator::id).collect();
    let pick = cx.new(|_| Pick {
        kind,
        drag_from: None,
        selection: RectI::default(),
        hover: None,
        picked: None,
        windows: Vec::new(),
        own,
        done: false,
    });
    let here = cursor();
    for m in monitors::monitors() {
        let m = m.bounds;
        let pick2 = pick.clone();
        let options = WindowOptions {
            kind: WindowKind::PopUp,
            focus: true,
            show: true,
            titlebar: None,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(200.), px(200.))))),
            ..Default::default()
        };
        let opened = gpui_kit::open_window(options, cx, move |window, cx| {
            if let Some(hwnd) = crate::hwnd::hwnd_of(window) {
                exclusion::try_exclude(hwnd);
                let focus = m.contains(here);
                crate::hwnd::outside_app(cx, move || unsafe {
                    // Physical pixels, exactly the monitor.
                    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), m.x, m.y, m.width, m.height, SWP_SHOWWINDOW);
                    if focus {
                        // The presenter just asked for it: Esc and Enter need the keyboard.
                        let _ = SetForegroundWindow(hwnd);
                    }
                });
            }
            let handle = window.window_handle();
            pick2.update(cx, |s, _| s.windows.push(handle));
            cx.new(|cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                let observe = cx.observe(&pick2, |_, _, cx| cx.notify());
                PickerView { pick: pick2, monitor: m, focus, _observe: observe }
            })
        });
        opened.detach();
    }
    // The window under the cursor is highlighted at once, without waiting for a move.
    pick.update(cx, |s, cx| {
        if s.kind == Kind::Window {
            s.hover = window_under(here, &s.own);
            cx.notify();
        }
    });
}

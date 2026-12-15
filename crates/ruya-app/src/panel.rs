//! The control panel (F1–F3): never takes focus, topmost, excluded from capture. Shows what is
//! shared, the presentation state, the audience preview, and the ways to start or switch a share.

use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ruya_core::presentation::PresentationState;
use ruya_core::scenes::{SwitchItem, app_name, screen_choices};
use ruya_session::Backend as _;
use ruya_win::windowing::{exclusion, info, presenter};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::args::Args;
use crate::hwnd::outside_app;
use crate::model::{Ruya, ruya};
use crate::pickers::{self, Kind};

/// Panel width, DIPs.
const WIDTH: f32 = 340.0;
/// The audience preview's box, DIPs (16:9).
const PREVIEW: (f32, f32) = (WIDTH - 24.0, (WIDTH - 24.0) * 9.0 / 16.0);
/// Gap between the panel and the work area's edges, in DIPs.
const MARGIN: f32 = 16.0;

static PANEL: AtomicIsize = AtomicIsize::new(0);

pub fn hwnd() -> Option<HWND> {
    let h = PANEL.load(Ordering::SeqCst);
    (h != 0).then_some(HWND(h as *mut _))
}

struct Panel {
    ruya: Entity<Ruya>,
    preview: Option<Arc<RenderImage>>,
    preview_seq: usize,
    height: f32,
    _observe: Subscription,
}

fn state_name(s: PresentationState) -> &'static str {
    match s {
        PresentationState::Live => "Live",
        PresentationState::Frozen => "Frozen",
        PresentationState::Covered => "Covered",
    }
}

impl Panel {
    /// The height the content needs, DIPs.
    fn wanted_height(r: &Ruya) -> f32 {
        let mut h = 12.0 + 28.0 + 8.0 + 30.0 + 12.0; // padding, header, gap, share row, padding
        if r.is_sharing() {
            h += 8.0 + 30.0 + 8.0 + 30.0; // states, output row
            if r.session.preview_enabled() {
                h += 8.0 + PREVIEW.1;
            }
        }
        if !r.quick.items().is_empty() {
            // Chips wrap: about three to a row.
            h += 8.0 + 26.0 * r.quick.items().len().div_ceil(3) as f32;
        }
        if r.notice.is_some() {
            h += 8.0 + 36.0;
        }
        h
    }

    /// Keeps the panel's bottom edge where it is while its height changes.
    fn fit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let want = Self::wanted_height(self.ruya.read(cx));
        if (want - self.height).abs() < 0.5 {
            return;
        }
        self.height = want;
        let Some(h) = hwnd() else { return };
        let scale = window.scale_factor();
        let (w, hh) = ((WIDTH * scale).round() as i32, (want * scale).round() as i32);
        outside_app(cx, move || {
            let r = info::rect(h);
            unsafe {
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), r.left, r.bottom - hh, w, hh, SWP_NOACTIVATE);
            }
        });
    }

    fn sync_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let r = self.ruya.read(cx);
        let seq = r.preview_seq;
        if seq == self.preview_seq {
            return;
        }
        self.preview_seq = seq;
        let next = r.preview.as_ref().map(|f| {
            let buf = image::RgbaImage::from_raw(f.width, f.height, f.bgra.clone()).expect("preview buffer size"); // BGRA, as GPUI expects
            Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
        });
        if let Some(old) = std::mem::replace(&mut self.preview, next) {
            cx.drop_image(old, Some(window)); // GPUI would free it anyway; this frees it sooner
        }
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_preview(window, cx);
        let theme = cx.theme().clone();
        let r = self.ruya.read(cx);
        let sharing = r.is_sharing();
        let state = r.state();
        let line = r.sharing_line();
        let notice = r.notice.clone();
        let show_preview = sharing && r.session.preview_enabled();
        let output_shown = r.session.output_shown();
        let monitors: Vec<_> = r.session.backend().monitors().iter().map(|m| m.bounds).collect();
        let shared_region = match r.session.target() {
            Some(ruya_session::CaptureTarget::Region(t)) => Some(t.region),
            _ => None,
        };
        let screens = screen_choices(&monitors, shared_region);
        let model = self.ruya.clone();

        let header = h_flex()
            .h(px(28.))
            .gap_2()
            .child(div().size(px(10.)).rounded_full().bg(match (sharing, state) {
                (false, _) => theme.muted_foreground,
                (true, PresentationState::Live) => theme.success,
                (true, PresentationState::Frozen) => theme.info,
                (true, PresentationState::Covered) => theme.warning,
            }))
            .child(
                v_flex()
                    .flex_1()
                    .overflow_hidden()
                    .child(Label::new(if sharing { "Sharing" } else { "Ruya" }).text_xs().text_color(theme.muted_foreground))
                    .child(Label::new(line.unwrap_or_else(|| "Nothing shared".into())).text_sm().truncate()),
            )
            .child(Button::new("hide").ghost().xsmall().label("✕").tooltip("Hide the panel (Win+Alt+Q)").on_click(|_, _, cx| hide(cx)));

        let m = model.clone();
        let state_button = move |id: &'static str, s: PresentationState, tip: &'static str| {
            let m = m.clone();
            Button::new(id)
                .small()
                .flex_1()
                .label(state_name(s))
                .selected(state == s)
                .tooltip(tip)
                .on_click(move |_, _, cx| m.update(cx, |r, cx| r.set_state(s, cx)))
        };
        let states = h_flex()
            .gap_1()
            .child(state_button("live", PresentationState::Live, "The audience sees what you share"))
            .child(state_button("frozen", PresentationState::Frozen, "Hold the last picture (Win+Alt+S)"))
            .child(state_button("covered", PresentationState::Covered, "Show the placeholder (Win+Alt+C)"));

        let verb = if sharing { "Switch to" } else { "Share" };
        let mut share_row = h_flex()
            .gap_1()
            .child(
                Button::new("region")
                    .small()
                    .label("Region…")
                    .tooltip(format!("{verb} a region you drag"))
                    .on_click(|_, _, cx| pickers::open(Kind::Region, cx)),
            )
            .child(
                Button::new("window")
                    .small()
                    .label("Window…")
                    .tooltip(format!("{verb} a window you click"))
                    .on_click(|_, _, cx| pickers::open(Kind::Window, cx)),
            )
            .child(
                Button::new("list")
                    .small()
                    .label("List ▾")
                    .tooltip(format!("{verb} a window or screen from a list; tick them for quick switching"))
                    .on_click(|_, _, cx| crate::list::toggle(cx)),
            );
        for (i, s) in screens.iter().enumerate() {
            let (m, bounds) = (model.clone(), s.bounds);
            share_row = share_row.child(
                Button::new(("screen", i))
                    .small()
                    .label(s.name.clone())
                    .selected(s.is_shared)
                    .tooltip(format!("{verb} {} ({})", s.name, s.detail))
                    .on_click(move |_, _, cx| m.update(cx, |r, cx| r.share_screen(bounds, cx))),
            );
        }

        let chips: Vec<(SwitchItem, String, bool)> =
            r.quick.items().iter().map(|item| (*item, chip_label(r, item), is_shared(r, item))).collect();
        let quick_row = h_flex().flex_wrap().gap_1().children(chips.iter().cloned().enumerate().map(|(i, (item, label, shared))| {
            let m = model.clone();
            Button::new(("chip", i))
                .xsmall()
                .outline()
                .label(label)
                .selected(shared)
                .tooltip("Quick switch")
                .on_click(move |_, _, cx| m.update(cx, |r, cx| r.switch_to(item, cx)))
        }));
        let (m1, m2) = (model.clone(), model.clone());
        let output_row = h_flex()
            .gap_1()
            .child(
                Button::new("show-output")
                    .small()
                    .label(if output_shown { "Hide output" } else { "Show output" })
                    .selected(output_shown)
                    .tooltip("Bring the Sharing Region window on screen, or park it off-screen again")
                    .on_click(move |_, _, cx| m1.update(cx, |r, cx| r.toggle_output_shown(cx))),
            )
            .child(div().flex_1())
            .child(Button::new("stop").small().danger().label("Stop sharing").on_click(move |_, _, cx| m2.update(cx, |r, cx| r.stop(cx))));

        let preview = div()
            .w(px(PREVIEW.0))
            .h(px(PREVIEW.1))
            .rounded(px(4.))
            .overflow_hidden()
            .bg(gpui_kit::black())
            .children(self.preview.clone().map(|i| img(ImageSource::Render(i)).size_full().object_fit(ObjectFit::Contain)));

        v_flex()
            .size_full()
            .p(px(12.))
            .gap(px(8.))
            .bg(theme.background)
            .text_color(theme.foreground)
            .border_1()
            .border_color(theme.border)
            .child(header)
            .when(sharing, |d| d.child(states))
            .when(show_preview, |d| d.child(preview))
            .child(share_row)
            .when(!chips.is_empty(), |d| d.child(quick_row))
            .when(sharing, |d| d.child(output_row))
            .children(notice.map(|n| {
                div().px_2().py_1().rounded(px(4.)).bg(theme.warning.opacity(0.15)).text_color(theme.warning_foreground).text_xs().child(n)
            }))
    }
}

fn chip_label(r: &Ruya, item: &SwitchItem) -> String {
    match item {
        SwitchItem::Window(w) => {
            let d = r.session.backend().describe(*w);
            let t = if d.title.is_empty() { app_name(&d.exe).to_string() } else { d.title };
            if t.chars().count() > 18 { t.chars().take(17).chain(['…']).collect() } else { t }
        }
        SwitchItem::Screen(b) => {
            let monitors: Vec<_> = r.session.backend().monitors().iter().map(|m| m.bounds).collect();
            screen_choices(&monitors, None).into_iter().find(|s| s.bounds == *b).map_or("Screen".into(), |s| s.name)
        }
    }
}

fn is_shared(r: &Ruya, item: &SwitchItem) -> bool {
    match (item, r.session.target()) {
        (SwitchItem::Window(w), Some(t)) => t.hwnd() == Some(*w),
        (SwitchItem::Screen(b), Some(ruya_session::CaptureTarget::Region(t))) => t.region == *b,
        _ => false,
    }
}

pub fn open(args: Args, cx: &mut App) {
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        focus: false,
        show: true,
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(WIDTH), px(120.))))),
        ..Default::default()
    };
    let demo = args.demo;
    let model = ruya(cx);
    let opened = gpui_kit::open_window(options, cx, move |window, cx| {
        if let Some(h) = crate::hwnd::hwnd_of(window) {
            PANEL.store(h.0 as isize, Ordering::SeqCst);
            outside_app(cx, move || {
                if let Err(e) = presenter::make_non_activating(h) {
                    tracing::error!("panel stays activating: {e}");
                }
            });
            if !demo && let Err(e) = exclusion::exclude(h) {
                tracing::error!("panel not excluded from capture: {e}");
            }
            let scale = window.scale_factor();
            outside_app(cx, move || place_bottom_right(h, scale));
            tracing::info!(panel = %info::describe(h), "panel open");
        }
        cx.new(|cx| {
            cx.observe_window_appearance(window, |_, window, cx| {
                gpui_kit::component::theme::Theme::sync_system_appearance(Some(window), cx);
            })
            .detach();
            let observe = cx.observe_in(&model, window, |this: &mut Panel, _, window, cx| {
                this.fit(window, cx);
                cx.notify();
            });
            let mut p = Panel { ruya: model.clone(), preview: None, preview_seq: 0, height: 120.0, _observe: observe };
            p.fit(window, cx);
            p
        })
    });
    cx.spawn(async move |_| {
        if let Err(e) = opened.await {
            tracing::error!("panel window failed: {e:#}");
        }
    })
    .detach();
    ruya(cx).update(cx, |r, _| r.set_panel_visible(true));
    if args.self_test {
        crate::selftest::start(demo, cx);
    }
}

/// First-run place (C#: `PanelPlacement`): bottom-right of the primary work area.
pub fn place_bottom_right(h: HWND, scale: f32) {
    let mut wa = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let r = info::rect(h);
        let (w, hh) = (r.right - r.left, r.bottom - r.top);
        let m = (MARGIN * scale) as i32;
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), wa.right - w - m, wa.bottom - hh - m, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

pub fn is_visible() -> bool {
    hwnd().is_some_and(|h| unsafe { IsWindowVisible(h).as_bool() })
}

pub fn show(cx: &mut App) {
    let Some(h) = hwnd() else { return };
    outside_app(cx, move || unsafe {
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    });
    ruya(cx).update(cx, |r, _| r.set_panel_visible(true));
}

pub fn hide(cx: &mut App) {
    let Some(h) = hwnd() else { return };
    outside_app(cx, move || unsafe {
        let _ = ShowWindow(h, SW_HIDE);
    });
    ruya(cx).update(cx, |r, _| r.set_panel_visible(false));
}

/// Win+Alt+Q and a tray click (F6): shows the panel, or hides it.
pub fn toggle(cx: &mut App) {
    if is_visible() { hide(cx) } else { show(cx) }
}

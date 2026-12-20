//! A toast by the pointer when Live / Frozen / Covered changes while the panel is hidden or the
//! strip (a hotkey, the tray menu): the presenter sees what the audience now gets. Never active,
//! excluded from capture, gone after a moment.

use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::time::Duration;

use gpui_kit::*;
use ruya_core::presentation::PresentationState;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hwnd::outside_app;
use crate::icons;
use crate::look::Look;

/// The toast's size, DIPs.
const SIZE: (f32, f32) = (164.0, 40.0);
/// How long it shows.
const SHOW_FOR: Duration = Duration::from_millis(1400);

static TOAST: AtomicIsize = AtomicIsize::new(0);
static SEQ: AtomicU64 = AtomicU64::new(0);

pub fn hwnd() -> Option<HWND> {
    let h = TOAST.load(Ordering::SeqCst);
    (h != 0).then_some(HWND(h as *mut _))
}

/// The toast's words for a state.
pub fn text(state: PresentationState) -> &'static str {
    match state {
        PresentationState::Live => "Live",
        PresentationState::Frozen => "Frozen",
        PresentationState::Covered => "Covered",
    }
}

struct Toast {
    state: PresentationState,
}

impl Render for Toast {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = Look::of(cx);
        let icon = match self.state {
            PresentationState::Live => icons::LIVE,
            PresentationState::Frozen => icons::FROZEN,
            PresentationState::Covered => icons::COVERED,
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .bg(l.header)
            .text_color(l.header_text)
            .text_size(px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(div().text_color(l.wordmark).child(icons::sized(icon, 15.)))
            .child(format!("Audience: {}", text(self.state)))
    }
}

/// Shows the toast for `state` by the pointer, replacing one still showing.
pub fn show(state: PresentationState, cx: &mut App) {
    show_for(state, SHOW_FOR, cx);
}

/// The toast for `how_long` (`--render-ui` keeps it up while it takes its picture).
pub fn show_for(state: PresentationState, how_long: Duration, cx: &mut App) {
    close();
    let seq = SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        focus: false,
        show: true,
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(-32000.), px(-32000.)), size(px(SIZE.0), px(SIZE.1))))),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        if let Some(h) = crate::hwnd::hwnd_of(window) {
            TOAST.store(h.0 as isize, Ordering::SeqCst);
            ruya_win::windowing::exclusion::try_exclude(h);
            let edge = Look::of(cx).header;
            let scale = window.scale_factor();
            outside_app(cx, move || {
                let _ = ruya_win::windowing::presenter::make_non_activating(h);
                crate::hwnd::corners(h, true, Some(edge));
                unsafe {
                    let _ = SetWindowTextW(h, windows::core::w!("Ruya: audience state"));
                }
                place(h, (SIZE.0 * scale) as i32, (SIZE.1 * scale) as i32);
            });
        }
        cx.spawn(async move |cx| {
            cx.background_executor().timer(how_long).await;
            if SEQ.load(Ordering::SeqCst) == seq {
                cx.update(|_| close());
            }
        })
        .detach();
        cx.new(|_| Toast { state })
    })
    .detach();
}

/// Closes the toast, if one shows.
pub fn close() {
    let h = TOAST.swap(0, Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), WM_CLOSE, Default::default(), Default::default());
        }
    }
}

/// Below and right of the pointer, kept inside its monitor's work area.
fn place(h: HWND, w: i32, hgt: i32) {
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let mon = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let wa: RECT = mi.rcWork;
        let x = (p.x + 18).min(wa.right - w).max(wa.left);
        let y = if p.y + 24 + hgt <= wa.bottom { p.y + 24 } else { p.y - 12 - hgt }.max(wa.top);
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), x, y, w, hgt, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

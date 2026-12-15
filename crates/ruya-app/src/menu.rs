//! The tray icon's menu (F7; spike S7): a GPUI popup themed like the panel, opened at the click
//! with the foreground rights the shell gives the icon's owner. Closes on Esc, on a pick, and when
//! it loses activation, like a native menu.

use std::sync::atomic::{AtomicIsize, Ordering};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::*;
use ruya_core::presentation::PresentationState;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hwnd::outside_app;
use crate::model::{Ruya, ruya};
use crate::pickers::{self, Kind};

const WIDTH: f32 = 220.0;
pub const ROW: f32 = 30.0;
pub const PAD: f32 = 4.0;

static MENU: AtomicIsize = AtomicIsize::new(0);

pub fn hwnd() -> Option<HWND> {
    let h = MENU.load(Ordering::SeqCst);
    (h != 0).then_some(HWND(h as *mut _))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    Panel,
    ShareRegion,
    ShareWindow,
    State(PresentationState),
    Stop,
    Settings,
    Quit,
}

fn items(r: &Ruya, panel_visible: bool) -> Vec<(Item, String)> {
    let mut v = vec![(Item::Panel, if panel_visible { "Hide panel" } else { "Show panel" }.to_string())];
    let verb = if r.is_sharing() { "Switch to" } else { "Share" };
    v.push((Item::ShareRegion, format!("{verb} a region…")));
    v.push((Item::ShareWindow, format!("{verb} a window…")));
    if r.is_sharing() {
        let state = r.state();
        for (s, name) in [(PresentationState::Live, "Live"), (PresentationState::Frozen, "Frozen"), (PresentationState::Covered, "Covered")]
        {
            v.push((Item::State(s), format!("{} {name}", if s == state { "●" } else { "  " })));
        }
        v.push((Item::Stop, "Stop sharing".into()));
    }
    v.push((Item::Settings, "Settings…".into()));
    v.push((Item::Quit, "Quit Ruya".into()));
    v
}

fn pick(item: Item, cx: &mut App) {
    tracing::info!(?item, "tray menu");
    match item {
        Item::Panel => crate::panel::toggle(cx),
        Item::ShareRegion => pickers::open(Kind::Region, cx),
        Item::ShareWindow => pickers::open(Kind::Window, cx),
        Item::State(s) => ruya(cx).update(cx, |r, cx| r.set_state(s, cx)),
        Item::Stop => ruya(cx).update(cx, |r, cx| r.stop(cx)),
        Item::Settings => crate::settings::open(None, cx),
        Item::Quit => crate::quit(cx),
    }
}

struct Menu {
    items: Vec<(Item, String)>,
    focus: FocusHandle,
    _deactivated: Subscription,
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, ev: &KeyDownEvent, window, _| {
                if ev.keystroke.key == "escape" {
                    window.remove_window();
                }
            }))
            .size_full()
            .p(px(PAD))
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .border_1()
            .border_color(cx.theme().border)
            .children(self.items.iter().enumerate().map(|(i, (item, label))| {
                let item = *item;
                Button::new(("item", i)).ghost().h(px(ROW)).w_full().justify_start().label(label.clone()).on_click(move |_, window, cx| {
                    window.remove_window();
                    // After this window's update: a pick may open windows or quit.
                    cx.defer(move |cx| pick(item, cx));
                })
            }))
    }
}

/// Opens the menu with its bottom-left corner at `(x, y)` (physical px), like a native tray menu.
pub fn open(x: i32, y: i32, cx: &mut App) {
    let old = MENU.swap(0, Ordering::SeqCst);
    if old != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(old as *mut _)), WM_CLOSE, Default::default(), Default::default());
        }
    }
    let list = items(ruya(cx).read(cx), crate::panel::is_visible());
    let height = PAD * 2.0 + ROW * list.len() as f32 + 2.0;
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        focus: true,
        show: true,
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(WIDTH), px(height))))),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        if let Some(h) = crate::hwnd::hwnd_of(window) {
            MENU.store(h.0 as isize, Ordering::SeqCst);
            ruya_win::windowing::exclusion::try_exclude(h);
            let scale = window.scale_factor();
            outside_app(cx, move || {
                place(h, x, y, (WIDTH * scale) as i32, (height * scale) as i32);
                // Foreground rights come from the shell's click on the icon. Never
                // `window.activate_window()`: it injects an Alt press (docs/spikes.md, S7).
                unsafe {
                    let _ = SetForegroundWindow(h);
                }
            });
        }
        cx.new(|cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let sub = cx.observe_window_activation(window, |_, window, _| {
                if !window.is_window_active() {
                    window.remove_window();
                }
            });
            Menu { items: list, focus, _deactivated: sub }
        })
    })
    .detach();
}

/// Bottom-left at the anchor, kept inside the anchor's work area.
fn place(h: HWND, x: i32, y: i32, w: i32, hgt: i32) {
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let wa: RECT = mi.rcWork;
        let nx = x.min(wa.right - w).max(wa.left);
        let ny = if y - hgt >= wa.top { y - hgt } else { y.min(wa.bottom - hgt) };
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), nx, ny, w, hgt, SWP_NOACTIVATE);
    }
}

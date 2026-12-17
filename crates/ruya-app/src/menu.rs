//! The tray icon's menu (F7; spike S7): a GPUI popup themed like the panel, opened at the click
//! with the foreground rights the shell gives the icon's owner. Closes on Esc, on a pick, and when
//! it loses activation, like a native menu.

use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ruya_core::presentation::PresentationState;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hwnd::outside_app;
use crate::model::{Ruya, ruya};
use crate::pickers::{self, Kind};

const WIDTH: f32 = 224.0;
const ROW: f32 = 32.0;
const PAD: f32 = 4.0;
/// A separator: a 1 px line with 4 px above and below.
const GAP: f32 = 9.0;
/// Segoe Fluent Icons (Windows 11), as C#'s `Ruya.IconFont`.
pub const ICON_FONT: &str = "Segoe Fluent Icons";

static MENU: AtomicIsize = AtomicIsize::new(0);
/// The open menu's rows: label and vertical centre (logical px from the top).
static ROWS: Mutex<Vec<(String, f32)>> = Mutex::new(Vec::new());

pub fn hwnd() -> Option<HWND> {
    let h = MENU.load(Ordering::SeqCst);
    (h != 0).then_some(HWND(h as *mut _))
}

/// The open menu's rows, top to bottom, with their vertical centres in logical px.
pub fn rows() -> Vec<(String, f32)> {
    ROWS.lock().unwrap_or_else(|e| e.into_inner()).clone()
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

/// A row, or the line between groups.
#[derive(Clone, Debug, PartialEq)]
enum Entry {
    Row { item: Item, label: String, icon: Option<&'static str>, checked: bool },
    Separator,
}

fn row(item: Item, label: impl Into<String>, icon: Option<&'static str>) -> Entry {
    Entry::Row { item, label: label.into(), icon, checked: false }
}

/// The groups of C#'s tray menu (`TrayIconHost`), with Segoe Fluent Icons code points from its
/// `Icons`: the panel | share | states (while sharing) | stop, settings, quit.
fn entries(r: &Ruya, panel_visible: bool) -> Vec<Entry> {
    let sharing = r.is_sharing();
    let verb = if sharing { "Switch to" } else { "Mirror" };
    let mut v = vec![
        row(Item::Panel, if panel_visible { "Hide panel" } else { "Show panel" }, None),
        Entry::Separator,
        row(Item::ShareRegion, format!("{verb} a region…"), Some("\u{E7A8}")),
        row(Item::ShareWindow, format!("{verb} a window…"), Some("\u{E737}")),
    ];
    if sharing {
        v.push(Entry::Separator);
        let state = r.state();
        for (s, name, icon) in [
            (PresentationState::Live, "Live", "\u{E768}"),
            (PresentationState::Frozen, "Frozen", "\u{E769}"),
            (PresentationState::Covered, "Covered", "\u{ED1A}"),
        ] {
            v.push(Entry::Row { item: Item::State(s), label: name.into(), icon: Some(icon), checked: s == state });
        }
    }
    v.push(Entry::Separator);
    if sharing {
        v.push(row(Item::Stop, "Stop mirroring", Some("\u{E71A}")));
    }
    v.push(row(Item::Settings, "Settings…", Some("\u{E713}")));
    v.push(row(Item::Quit, "Quit Ruya", None));
    v
}

fn height_of(e: &Entry) -> f32 {
    match e {
        Entry::Row { .. } => ROW,
        Entry::Separator => GAP,
    }
}

/// Each row's label and vertical centre.
fn centres(list: &[Entry]) -> Vec<(String, f32)> {
    let mut y = PAD + 1.0; // the DWM border
    let mut out = Vec::new();
    for e in list {
        if let Entry::Row { label, .. } = e {
            out.push((label.clone(), y + ROW / 2.0));
        }
        y += height_of(e);
    }
    out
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
    entries: Vec<Entry>,
    /// The keyboard's row (index into `entries`), as ↑/↓ move it; the mouse's hover is separate.
    selected: Option<usize>,
    focus: FocusHandle,
    _deactivated: Option<Subscription>,
}

impl Menu {
    fn rows(&self) -> Vec<usize> {
        self.entries.iter().enumerate().filter(|(_, e)| matches!(e, Entry::Row { .. })).map(|(i, _)| i).collect()
    }

    fn step(&mut self, down: bool) {
        let rows = self.rows();
        let at = self.selected.and_then(|s| rows.iter().position(|&r| r == s));
        let next = match (at, down) {
            (None, true) => 0,
            (None, false) => rows.len() - 1,
            (Some(i), true) => (i + 1) % rows.len(),
            (Some(i), false) => (i + rows.len() - 1) % rows.len(),
        };
        self.selected = rows.get(next).copied();
    }
}

fn choose(item: Item, window: &mut Window, cx: &mut App) {
    window.remove_window();
    // After this window's update: a pick may open windows or quit.
    cx.defer(move |cx| pick(item, cx));
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (hover, accent, muted, edge) = (theme.list_hover, theme.primary, theme.muted_foreground, theme.border);
        v_flex()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| match ev.keystroke.key.as_str() {
                "escape" => window.remove_window(),
                "down" | "up" => {
                    this.step(ev.keystroke.key == "down");
                    cx.notify();
                }
                "enter" | "space" => {
                    if let Some(Entry::Row { item, .. }) = this.selected.and_then(|i| this.entries.get(i)) {
                        choose(*item, window, cx);
                    }
                }
                _ => {}
            }))
            .size_full()
            .p(px(PAD))
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_sm()
            .children(self.entries.iter().enumerate().map(|(i, e)| match e {
                Entry::Separator => div().h(px(GAP)).py(px(4.)).px(px(6.)).child(div().h(px(1.)).w_full().bg(edge)).into_any_element(),
                Entry::Row { item, label, icon, checked } => {
                    let item = *item;
                    let lit = self.selected == Some(i);
                    h_flex()
                        .id(("item", i))
                        .h(px(ROW))
                        .w_full()
                        .px(px(10.))
                        .gap(px(10.))
                        .items_center()
                        .rounded(px(6.))
                        .when(lit, |d| d.bg(hover))
                        .hover(move |d| d.bg(hover))
                        .child(
                            div()
                                .w(px(16.))
                                .flex_none()
                                .font_family(ICON_FONT)
                                .text_size(px(13.))
                                .text_color(if *checked { accent } else { muted })
                                .children(icon.map(|g| g.to_string())),
                        )
                        .child(div().flex_1().when(*checked, |d| d.font_weight(FontWeight::SEMIBOLD)).child(label.clone()))
                        .on_click(move |_, window, cx| choose(item, window, cx))
                        .into_any_element()
                }
            }))
    }
}

/// Opens the menu with its bottom-left corner at `(x, y)` (physical px), like a native tray menu.
pub fn open(x: i32, y: i32, cx: &mut App) {
    open_at(x, y, true, cx);
}

/// `active`: take the foreground and close when it goes, as a real menu does. The self-test opens
/// it inactive, so the user's foreground is never taken.
pub fn open_at(x: i32, y: i32, active: bool, cx: &mut App) {
    let old = MENU.swap(0, Ordering::SeqCst);
    if old != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(old as *mut _)), WM_CLOSE, Default::default(), Default::default());
        }
    }
    let list = entries(ruya(cx).read(cx), crate::panel::is_visible());
    *ROWS.lock().unwrap_or_else(|e| e.into_inner()) = centres(&list);
    let height = PAD * 2.0 + list.iter().map(height_of).sum::<f32>() + 2.0;
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        focus: active,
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
            let edge = cx.theme().border;
            let scale = window.scale_factor();
            outside_app(cx, move || {
                round(h, edge);
                // A title for tools and screen readers; GPUI would draw a caption for its own.
                unsafe {
                    let _ = SetWindowTextW(h, windows::core::w!("Ruya menu"));
                }
                place(h, x, y, (WIDTH * scale) as i32, (height * scale) as i32);
                // Foreground rights come from the shell's click on the icon. Never
                // `window.activate_window()`: it injects an Alt press (docs/spikes.md, S7).
                if active {
                    unsafe {
                        let _ = SetForegroundWindow(h);
                    }
                }
            });
        }
        cx.new(|cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let sub = active.then(|| {
                cx.observe_window_activation(window, |_, window, _| {
                    if !window.is_window_active() {
                        window.remove_window();
                    }
                })
            });
            Menu { entries: list, selected: None, focus, _deactivated: sub }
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

/// Windows 11's own menu look: rounded corners with the menu shadow, and a 1 px border in Ruya's
/// edge colour (C#: `CornerRadius="8"`, `EdgeBrush`).
fn round(h: HWND, edge: Hsla) {
    let c = edge.to_rgb();
    let colorref = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    let border = colorref(c.r) | (colorref(c.g) << 8) | (colorref(c.b) << 16);
    unsafe {
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as *const _, size_of_val(&corner) as u32);
        let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, &border as *const _ as *const _, 4);
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, GAP, Item, PAD, ROW, centres, row};

    #[test]
    fn row_centres_skip_separators() {
        let list = vec![row(Item::Panel, "a", None), Entry::Separator, row(Item::Quit, "b", None)];
        let c = centres(&list);
        assert_eq!(c[0], ("a".into(), PAD + 1.0 + ROW / 2.0));
        assert_eq!(c[1], ("b".into(), PAD + 1.0 + ROW + GAP + ROW / 2.0));
    }
}

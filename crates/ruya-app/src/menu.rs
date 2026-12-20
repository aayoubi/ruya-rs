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
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hwnd::outside_app;
use crate::icons;
use crate::model::{Ruya, ruya};
use crate::pickers::{self, Kind};
use ruya_core::geometry::RectI;
use ruya_core::scenes::screen_choices;
use ruya_session::Backend as _;
use ruya_win::platform::PlatformCommand;
use ruya_win::windowing::enumerator;

const WIDTH: f32 = 224.0;
const ROW: f32 = 32.0;
const PAD: f32 = 4.0;
/// A separator: a 1 px line with 4 px above and below.
const GAP: f32 = 9.0;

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

/// Which menu: the tray icon's, the strip's right-click (C#: "Hide Ruya"), or the screens to
/// mirror (the panel's Mirror screen with several monitors).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Tray,
    Strip,
    Screens,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    HideRuya,
    Screen(RectI),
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

/// The rows of a menu.
fn entries(source: Source, r: &Ruya, panel_visible: bool) -> Vec<Entry> {
    match source {
        Source::Tray => tray_entries(r, panel_visible),
        Source::Strip => vec![row(Item::HideRuya, "Hide Ruya", Some(icons::CLOSE))],
        Source::Screens => {
            let monitors: Vec<_> = r.session.backend().monitors().iter().map(|m| m.bounds).collect();
            let region = match r.session.target() {
                Some(ruya_session::CaptureTarget::Region(t)) => Some(t.region),
                _ => None,
            };
            screen_choices(&monitors, region)
                .into_iter()
                .map(|s| Entry::Row {
                    item: Item::Screen(s.bounds),
                    label: format!("{} · {}", s.name, s.detail),
                    icon: Some(icons::MONITOR),
                    checked: s.is_shared,
                })
                .collect()
        }
    }
}

/// The groups of C#'s tray menu (`TrayIconHost`), with Segoe Fluent Icons code points from its
/// `Icons`: the panel | share | states (while sharing) | stop, settings, quit.
fn tray_entries(r: &Ruya, panel_visible: bool) -> Vec<Entry> {
    let sharing = r.is_sharing();
    let verb = if sharing { "Switch to" } else { "Mirror" };
    let mut v = vec![
        row(Item::Panel, if panel_visible { "Hide panel" } else { "Show panel" }, None),
        Entry::Separator,
        row(Item::ShareRegion, format!("{verb} a region…"), Some(icons::REGION)),
        row(Item::ShareWindow, format!("{verb} a window…"), Some(icons::WINDOW)),
    ];
    if sharing {
        v.push(Entry::Separator);
        let state = r.state();
        for (s, name, icon) in [
            (PresentationState::Live, "Live", icons::LIVE),
            (PresentationState::Frozen, "Frozen", icons::FROZEN),
            (PresentationState::Covered, "Covered", icons::COVERED),
        ] {
            v.push(Entry::Row { item: Item::State(s), label: name.into(), icon: Some(icon), checked: s == state });
        }
    }
    v.push(Entry::Separator);
    if sharing {
        v.push(row(Item::Stop, "Stop mirroring", Some(icons::STOP)));
    }
    v.push(row(Item::Settings, "Settings…", Some(icons::SETTINGS)));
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
        Item::HideRuya => crate::panel::hide(cx),
        Item::Screen(bounds) => ruya(cx).update(cx, |r, cx| r.share_screen(bounds, cx)),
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
    stop_watching(cx);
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
                "escape" => {
                    window.remove_window();
                    stop_watching(cx);
                }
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
                            div().w(px(16.)).flex_none().text_color(if *checked { accent } else { muted }).children(icon.map(icons::icon)),
                        )
                        .child(div().flex_1().when(*checked, |d| d.font_weight(FontWeight::SEMIBOLD)).child(label.clone()))
                        .on_click(move |_, window, cx| choose(item, window, cx))
                        .into_any_element()
                }
            }))
    }
}

/// Opens the tray menu with its bottom-left corner at `(x, y)` (physical px), like a native tray menu.
pub fn open(x: i32, y: i32, cx: &mut App) {
    open_at(x, y, true, cx);
}

/// The tray menu. `active`: take the foreground and close when it goes, as a real menu does. The
/// self-test opens it inactive, so the user's foreground is never taken.
pub fn open_at(x: i32, y: i32, active: bool, cx: &mut App) {
    open_menu(Source::Tray, x, y, active, cx);
}

/// A menu at the pointer that never takes the foreground (the presenter's app keeps it): it
/// closes on a pick, Esc, or a click outside it and the panel.
pub fn open_here(source: Source, cx: &mut App) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    open_menu(source, p.x, p.y, false, cx);
}

/// Closes the menu, if one is open.
pub fn close(cx: &mut App) {
    let old = MENU.swap(0, Ordering::SeqCst);
    if old != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(old as *mut _)), WM_CLOSE, Default::default(), Default::default());
        }
        stop_watching(cx);
    }
}

fn stop_watching(cx: &mut App) {
    ruya(cx).read(cx).send(PlatformCommand::WatchOutsideClicks(Vec::new()));
}

fn open_menu(source: Source, x: i32, y: i32, active: bool, cx: &mut App) {
    close(cx);
    let list = entries(source, ruya(cx).read(cx), crate::panel::is_visible());
    let width = if source == Source::Screens { WIDTH + 80.0 } else { WIDTH };
    *ROWS.lock().unwrap_or_else(|e| e.into_inner()) = centres(&list);
    let height = PAD * 2.0 + list.iter().map(height_of).sum::<f32>() + 2.0;
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        focus: active,
        show: true,
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(width), px(height))))),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        if let Some(h) = crate::hwnd::hwnd_of(window) {
            MENU.store(h.0 as isize, Ordering::SeqCst);
            ruya_win::windowing::exclusion::try_exclude(h);
            if !active {
                // No deactivation to close it: a click outside it (and the panel) does.
                let mut watched = vec![enumerator::id(h)];
                watched.extend(crate::panel::hwnd().map(enumerator::id));
                ruya(cx).read(cx).send(PlatformCommand::WatchOutsideClicks(watched));
            }
            let edge = cx.theme().border;
            let scale = window.scale_factor();
            outside_app(cx, move || {
                // Windows 11's menu look: rounded corners and shadow, a 1 px edge (C#: `CornerRadius="8"`, `EdgeBrush`).
                crate::hwnd::corners(h, true, Some(edge));
                // A title for tools and screen readers; GPUI would draw a caption for its own.
                unsafe {
                    let _ = SetWindowTextW(h, windows::core::w!("Ruya menu"));
                }
                place(h, x, y, (width * scale) as i32, (height * scale) as i32);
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

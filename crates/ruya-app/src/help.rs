//! The shortcut cheatsheet (F4): every shortcut, with the presenter's own hotkeys, in a popup beside
//! the panel. Like the window list it never takes the keyboard, is kept from the audience, and
//! closes on a click outside it and the panel.

use std::sync::atomic::{AtomicIsize, Ordering};

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::*;
use ruya_core::input::{ShortcutGroup, shortcut_sheet};
use ruya_win::platform::PlatformCommand;
use ruya_win::windowing::{enumerator, exclusion, presenter};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hwnd::outside_app;
use crate::model::{Ruya, ruya};

const WIDTH: f32 = 400.0;
const KEYS_W: f32 = 150.0;
const ROW: f32 = 22.0;
const TITLE: f32 = 26.0;
const GROUP: f32 = 24.0;

static HELP: AtomicIsize = AtomicIsize::new(0);

pub fn hwnd() -> Option<HWND> {
    let h = HELP.load(Ordering::SeqCst);
    (h != 0).then_some(HWND(h as *mut _))
}

struct Help {
    ruya: Entity<Ruya>,
    _observe: Subscription,
}

fn height_of(groups: &[ShortcutGroup]) -> f32 {
    20.0 + TITLE + groups.iter().map(|g| GROUP + ROW * g.rows.len() as f32).sum::<f32>() + 2.0
}

impl Render for Help {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let groups = shortcut_sheet(&self.ruya.read(cx).settings.hotkeys);
        v_flex()
            .size_full()
            .px(px(14.))
            .py(px(10.))
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .child(div().h(px(TITLE)).child(Label::new("Shortcuts").text_sm().font_semibold()))
            .children(groups.into_iter().map(|g| {
                v_flex()
                    .child(
                        div()
                            .h(px(GROUP))
                            .pt(px(8.))
                            .child(Label::new(g.title.to_uppercase()).text_xs().font_semibold().text_color(theme.muted_foreground)),
                    )
                    .children(g.rows.into_iter().map(|row| {
                        h_flex()
                            .h(px(ROW))
                            .child(
                                // A keycap as wide as its text.
                                h_flex().w(px(KEYS_W)).flex_none().child(
                                    div()
                                        .flex_none()
                                        .px(px(5.))
                                        .rounded(px(3.))
                                        .border_1()
                                        .border_color(theme.border)
                                        .bg(theme.secondary)
                                        .text_xs()
                                        .whitespace_nowrap()
                                        .child(row.keys),
                                ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(Label::new(row.does).text_xs().text_color(theme.muted_foreground).truncate()),
                            )
                    }))
            }))
    }
}

pub fn is_open() -> bool {
    hwnd().is_some()
}

pub fn toggle(cx: &mut App) {
    if is_open() { close(cx) } else { open(cx) }
}

pub fn close(cx: &mut App) {
    let Some(h) = hwnd() else { return };
    HELP.store(0, Ordering::SeqCst);
    if !crate::list::is_open() {
        ruya(cx).read(cx).send(PlatformCommand::WatchOutsideClicks(Vec::new()));
    }
    outside_app(cx, move || unsafe {
        let _ = PostMessageW(Some(h), WM_CLOSE, Default::default(), Default::default());
    });
}

pub fn open(cx: &mut App) {
    let Some(panel) = crate::panel::hwnd() else { return };
    crate::list::close(cx); // one popup at a time
    let model = ruya(cx);
    let height = height_of(&shortcut_sheet(&model.read(cx).settings.hotkeys));
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        focus: false,
        show: false,
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(WIDTH), px(height))))),
        ..Default::default()
    };
    let m = model.clone();
    gpui_kit::open_window(options, cx, move |window, cx| {
        if let Some(h) = crate::hwnd::hwnd_of(window) {
            HELP.store(h.0 as isize, Ordering::SeqCst);
            exclusion::try_exclude(h);
            m.read(cx).send(PlatformCommand::WatchOutsideClicks(vec![enumerator::id(h), enumerator::id(panel)]));
            let scale = window.scale_factor();
            outside_app(cx, move || {
                if let Err(e) = presenter::make_non_activating(h) {
                    tracing::error!("cheatsheet stays activating: {e}");
                }
                place_left_of_panel(h, panel, (WIDTH * scale) as i32, (height * scale) as i32, (4.0 * scale) as i32);
            });
        }
        cx.new(|cx| {
            let observe = cx.observe(&m, |_, _, cx| cx.notify());
            Help { ruya: m.clone(), _observe: observe }
        })
    })
    .detach();
}

/// Beside the panel on its left (C#: `PlacementMode.Left`), bottoms aligned, kept on its monitor.
fn place_left_of_panel(h: HWND, panel: HWND, w: i32, hgt: i32, gap: i32) {
    let p = enumerator::frame_bounds(panel);
    let wa = unsafe {
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST), &mut mi);
        mi.rcWork
    };
    let x = if p.x - gap - w >= wa.left { p.x - gap - w } else { p.right() + gap };
    let y = (p.bottom() - hgt).clamp(wa.top, (wa.bottom - hgt).max(wa.top));
    crate::hwnd::place_visible(h, (x, y, w, hgt), crate::hwnd::invisible_border(panel));
}

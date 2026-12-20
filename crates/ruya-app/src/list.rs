//! The window list (A6; spike S4): every shareable window and screen. A click on a row shares it,
//! and ＋ ticks it for quick switching. The popup never takes the keyboard, so the presenter keeps
//! typing in their app. It stays open while rows are ticked, and closes on a click outside it and
//! the panel, which the platform thread reports. Its foot offers "Mirror selected" while idle and
//! "Tile" for 2–4 ticked windows (M8).

use std::sync::atomic::{AtomicIsize, Ordering};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use ruya_core::scenes::{SwitchItem, TileButton, TilePicks, screen_choices, window_choices};
use ruya_core::settings::TileLayoutMode;
use ruya_session::Backend as _;
use ruya_win::platform::PlatformCommand;
use ruya_win::windowing::{enumerator, exclusion, presenter};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hwnd::outside_app;
use crate::icons;
use crate::model::{Ruya, ruya};

const WIDTH: f32 = 360.0;
const ROW: f32 = 30.0;
const MAX_ROWS: usize = 14;
/// The foot (Share selected / Tile, then the layout), always there so the list doesn't jump
/// while ticking.
const FOOT: f32 = 68.0;

static LIST: AtomicIsize = AtomicIsize::new(0);

pub fn hwnd() -> Option<HWND> {
    let h = LIST.load(Ordering::SeqCst);
    (h != 0).then_some(HWND(h as *mut _))
}

struct List {
    ruya: Entity<Ruya>,
    _observe: Subscription,
}

#[derive(Clone)]
struct Row {
    item: SwitchItem,
    title: String,
    detail: String,
    shared: bool,
}

fn rows(r: &Ruya) -> Vec<Row> {
    let b = r.session.backend();
    let shared = r.session.target().and_then(|t| t.hwnd());
    let monitors: Vec<_> = b.monitors().iter().map(|m| m.bounds).collect();
    let region = match r.session.target() {
        Some(ruya_session::CaptureTarget::Region(t)) => Some(t.region),
        _ => None,
    };
    let windows = window_choices(&r.recent.order(b.candidates()), shared).into_iter().map(|w| Row {
        item: SwitchItem::Window(w.hwnd),
        title: w.title,
        detail: w.app,
        shared: w.is_shared,
    });
    let screens = screen_choices(&monitors, region).into_iter().map(|s| Row {
        item: SwitchItem::Screen(s.bounds),
        title: s.name,
        detail: s.detail,
        shared: s.is_shared,
    });
    windows.chain(screens).collect()
}

impl Render for List {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let r = self.ruya.read(cx);
        let list = rows(r);
        let ticked: Vec<bool> = list.iter().map(|row| r.quick.contains(&row.item)).collect();
        let model = self.ruya.clone();
        let foot = foot(r, &model, theme.muted_foreground);
        v_flex()
            .size_full()
            .p(px(6.))
            .gap(px(2.))
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .child(Label::new("Click to mirror · ＋ adds to quick switch").text_xs().text_color(theme.muted_foreground).px_2().py_1())
            .child(v_flex().id("rows").flex_1().overflow_y_scroll().children(list.into_iter().zip(ticked).enumerate().map(
                |(i, (row, ticked))| {
                    let (m1, m2, item) = (model.clone(), model.clone(), row.item);
                    h_flex()
                        .h(px(ROW))
                        .gap_1()
                        .child(
                            Button::new(("tick", i))
                                .xsmall()
                                .ghost()
                                .child(icons::icon(if ticked { icons::CHECK } else { icons::ADD }))
                                .selected(ticked)
                                .tooltip(if ticked { "Remove from quick switch" } else { "Add to quick switch" })
                                .on_click(move |_, _, cx| m1.update(cx, |r, cx| r.toggle_quick(item, cx))),
                        )
                        .child(
                            Button::new(("row", i))
                                .ghost()
                                .small()
                                .flex_1()
                                .justify_start()
                                .selected(row.shared)
                                .min_w_0()
                                .overflow_hidden()
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap_2()
                                        .child(match item {
                                            SwitchItem::Window(w) => crate::app_icons::element(Some(w), icons::WINDOW, 16., cx),
                                            SwitchItem::Screen(_) => icons::sized(icons::MONITOR, 14.).into_any_element(),
                                        })
                                        .child(div().flex_1().min_w_0().overflow_hidden().child(Label::new(row.title).text_sm().truncate()))
                                        .child(
                                            div().flex_none().child(Label::new(row.detail).text_xs().text_color(theme.muted_foreground)),
                                        ),
                                )
                                .on_click(move |_, _, cx| {
                                    m2.update(cx, |r, cx| match item {
                                        SwitchItem::Window(w) => r.share_listed_window(w, cx),
                                        SwitchItem::Screen(b) => r.share_screen(b, cx),
                                    });
                                    cx.defer(close);
                                }),
                        )
                },
            )))
            .child(foot)
    }
}

/// "Share selected (n)" (idle only: the first ticked item; the chips switch from there) and
/// "Tile (n)" (the ticked windows side by side; screens don't tile).
fn foot(r: &Ruya, model: &Entity<Ruya>, muted: Hsla) -> impl IntoElement {
    let picks = r.quick.items().len();
    let windows = TilePicks::windows(r.quick.items()).len();
    let tile = TilePicks::button(windows);
    let share_selected = !r.is_sharing() && picks > 0;
    let mut row = h_flex().flex_none().gap_2().px_1().pt_1();
    if share_selected {
        let m = model.clone();
        row = row.child(
            Button::new("share-selected")
                .primary()
                .small()
                .flex_1()
                .label(format!("Mirror selected ({picks})"))
                .tooltip("Shares the first one you ticked; switch to the others from the panel with one click")
                .on_click(move |_, _, cx| {
                    m.update(cx, |r, cx| r.share_selected(cx));
                    cx.defer(close);
                }),
        );
    }
    if tile != TileButton::Hidden {
        let m = model.clone();
        row = row.child(
            Button::new("tile")
                .outline()
                .small()
                .flex_1()
                .child(icons::labelled(icons::TILES, format!("Tile ({windows})")))
                .disabled(tile == TileButton::TooMany)
                .tooltip(if tile == TileButton::TooMany {
                    "Tile up to 4 windows: untick some"
                } else {
                    "Mirror the ticked windows side by side in one picture"
                })
                .on_click(move |_, _, cx| {
                    m.update(cx, |r, cx| r.tile_ticked(cx));
                    cx.defer(close);
                }),
        );
    }
    if !share_selected && tile == TileButton::Hidden {
        row = row.child(Label::new("Tick 2–4 windows to mirror them side by side").text_xs().text_color(muted).px_1());
    }
    // The tiled picture's layout; picking one keeps the list open (it can be flipped while sharing).
    let mode = r.settings.tile_layout_mode;
    let layout = h_flex()
        .h(px(28.))
        .gap_2()
        .px_1()
        .child(Label::new("Layout").text_xs().text_color(muted))
        .child({
            let m = model.clone();
            Button::new("layout-grid")
                .xsmall()
                .outline()
                .flex_1()
                .child(icons::labelled(icons::TILES, "Grid"))
                .selected(mode == TileLayoutMode::Grid)
                .tooltip("The windows side by side, in equal cells")
                .on_click(move |_, _, cx| m.update(cx, |r, cx| r.set_tile_layout(TileLayoutMode::Grid, cx)))
        })
        .child({
            let m = model.clone();
            Button::new("layout-arranged")
                .xsmall()
                .outline()
                .flex_1()
                .child(icons::labelled(icons::ARRANGED, "As arranged"))
                .selected(mode == TileLayoutMode::Arranged)
                .tooltip("The windows where they sit on your screen, overlaps included; nothing else shows")
                .on_click(move |_, _, cx| m.update(cx, |r, cx| r.set_tile_layout(TileLayoutMode::Arranged, cx)))
        });
    v_flex().flex_none().h(px(FOOT)).child(row.h(px(36.))).child(layout)
}

pub fn is_open() -> bool {
    hwnd().is_some()
}

pub fn toggle(cx: &mut App) {
    if is_open() { close(cx) } else { open(cx) }
}

pub fn close(cx: &mut App) {
    let Some(h) = hwnd() else { return };
    LIST.store(0, Ordering::SeqCst);
    if !crate::help::is_open() {
        ruya(cx).read(cx).send(PlatformCommand::WatchOutsideClicks(Vec::new()));
    }
    outside_app(cx, move || unsafe {
        let _ = PostMessageW(Some(h), WM_CLOSE, Default::default(), Default::default());
    });
}

pub fn open(cx: &mut App) {
    let Some(panel) = crate::panel::hwnd() else { return };
    crate::help::close(cx); // one popup at a time
    let model = ruya(cx);
    let count = rows(model.read(cx)).len().clamp(1, MAX_ROWS);
    let height = 12.0 + 24.0 + ROW * count as f32 + FOOT + 2.0;
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        focus: false,
        show: false, // placed first, then shown
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(WIDTH), px(height))))),
        ..Default::default()
    };
    let m = model.clone();
    gpui_kit::open_window(options, cx, move |window, cx| {
        if let Some(h) = crate::hwnd::hwnd_of(window) {
            LIST.store(h.0 as isize, Ordering::SeqCst);
            exclusion::try_exclude(h);
            m.read(cx).send(PlatformCommand::WatchOutsideClicks(vec![enumerator::id(h), enumerator::id(panel)]));
            let scale = window.scale_factor();
            outside_app(cx, move || {
                if let Err(e) = presenter::make_non_activating(h) {
                    tracing::error!("window list stays activating: {e}");
                }
                place_beside_panel(h, panel, (WIDTH * scale) as i32, (height * scale) as i32, (8.0 * scale) as i32);
            });
        }
        cx.new(|cx| {
            let observe = cx.observe(&m, |_, _, cx| cx.notify());
            List { ruya: m.clone(), _observe: observe }
        })
    })
    .detach();
}

/// Above the panel, right edges aligned; to its left when there is no room above.
fn place_beside_panel(h: HWND, panel: HWND, w: i32, hgt: i32, gap: i32) {
    let p = enumerator::frame_bounds(panel);
    let wa = unsafe {
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST), &mut mi);
        mi.rcWork
    };
    let (x, y) = if p.y - gap - hgt >= wa.top { (p.right() - w, p.y - gap - hgt) } else { (p.x - gap - w, (p.bottom() - hgt).max(wa.top)) };
    crate::hwnd::place_visible(h, (x, y, w, hgt), crate::hwnd::invisible_border(panel));
}

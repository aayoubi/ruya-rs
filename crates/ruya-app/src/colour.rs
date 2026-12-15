//! The ink colour picker the panel's swatch opens (D2; C#: `ColorPickerPanel`, `ColorSwatchButton`):
//! a saturation/value square, a hue bar, a hex box and the presets. Dragging previews in the
//! picker; releasing, a preset, or Enter in the hex box commits. Kept from the audience; closes on
//! a click outside it and the panel, or Esc. While it is open the draw-mode letters are released,
//! so the hex box gets them.

use std::sync::atomic::{AtomicIsize, Ordering};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use ruya_core::ink::{Hsv, InkPalette};
use ruya_win::platform::PlatformCommand;
use ruya_win::windowing::{enumerator, exclusion, presenter};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hwnd::outside_app;
use crate::model::{Ruya, ruya};

const PAD: f32 = 12.0;
const SQUARE_W: f32 = 200.0;
const SQUARE_H: f32 = 140.0;
const HUE_H: f32 = 12.0;
const GAP: f32 = 10.0;
const MARKER: f32 = 12.0;
const ROW: f32 = 26.0;
const SWATCH: f32 = 18.0;
const WIDTH: f32 = SQUARE_W + 2.0 * PAD;
const HEIGHT: f32 = PAD + SQUARE_H + GAP + HUE_H + GAP + ROW + GAP + SWATCH + PAD + 2.0;

static PICKER: AtomicIsize = AtomicIsize::new(0);
/// The window that had the keyboard before the picker took it.
static FOCUS_BEFORE: AtomicIsize = AtomicIsize::new(0);

pub fn hwnd() -> Option<HWND> {
    let h = PICKER.load(Ordering::SeqCst);
    (h != 0).then_some(HWND(h as *mut _))
}

pub fn is_open() -> bool {
    hwnd().is_some()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dragging {
    Square,
    Hue,
}

struct Picker {
    ruya: Entity<Ruya>,
    hsv: Hsv,
    dragging: Option<Dragging>,
    hex: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

fn hsla_of(hsv: &Hsv) -> Hsla {
    let (r, g, b) = hsv.to_rgb();
    Rgba { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: 1.0 }.into()
}

impl Picker {
    /// A point in the window (DIPs) to the colour it picks, for the part being dragged.
    fn drag_to(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let (x, y) = (f32::from(p.x) - PAD, f32::from(p.y) - PAD);
        match self.dragging {
            Some(Dragging::Square) => {
                self.hsv.s = (x / SQUARE_W).clamp(0.0, 1.0) as f64;
                self.hsv.v = (1.0 - y / SQUARE_H).clamp(0.0, 1.0) as f64;
            }
            Some(Dragging::Hue) => self.hsv.h = ((x / SQUARE_W).clamp(0.0, 1.0) * 360.0) as f64 % 360.0,
            None => return,
        }
        cx.notify();
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hex = self.hsv.to_hex();
        self.hex.update(cx, |s, cx| s.set_value(hex.clone(), window, cx));
        self.ruya.update(cx, |r, cx| r.set_ink_color(&hex, cx));
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let current = hsla_of(&self.hsv);
        let pure_hue = hsla_of(&Hsv { h: self.hsv.h, s: 1.0, v: 1.0 });
        let marker = div()
            .absolute()
            .left(px(self.hsv.s as f32 * SQUARE_W - MARKER / 2.0))
            .top(px((1.0 - self.hsv.v as f32) * SQUARE_H - MARKER / 2.0))
            .size(px(MARKER))
            .rounded_full()
            .border_2()
            .border_color(white());
        let square = div()
            .id("sv")
            .relative()
            .w(px(SQUARE_W))
            .h(px(SQUARE_H))
            .rounded(px(4.))
            .overflow_hidden()
            .bg(pure_hue)
            .cursor_crosshair()
            .child(div().absolute().size_full().bg(linear_gradient(
                90.,
                linear_color_stop(white(), 0.),
                linear_color_stop(white().opacity(0.), 1.),
            )))
            .child(div().absolute().size_full().bg(linear_gradient(
                180.,
                linear_color_stop(black().opacity(0.), 0.),
                linear_color_stop(black(), 1.),
            )))
            .child(marker)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, e: &MouseDownEvent, _, cx| {
                    p.dragging = Some(Dragging::Square);
                    p.drag_to(e.position, cx);
                }),
            );
        // Six gradient segments make the rainbow.
        let stops = [0.0, 60.0, 120.0, 180.0, 240.0, 300.0, 360.0];
        let hue_bar = h_flex()
            .id("hue")
            .relative()
            .w(px(SQUARE_W))
            .h(px(HUE_H))
            .rounded(px(HUE_H / 2.0))
            .overflow_hidden()
            .cursor_pointer()
            .children(stops.windows(2).map(|w| {
                let (a, b) = (hsla_of(&Hsv { h: w[0], s: 1.0, v: 1.0 }), hsla_of(&Hsv { h: w[1] % 360.0, s: 1.0, v: 1.0 }));
                div().h_full().flex_1().bg(linear_gradient(90., linear_color_stop(a, 0.), linear_color_stop(b, 1.)))
            }))
            .child(
                div()
                    .absolute()
                    .left(px(self.hsv.h as f32 / 360.0 * SQUARE_W - 3.0))
                    .top(px(0.))
                    .w(px(6.))
                    .h_full()
                    .rounded(px(3.))
                    .border_2()
                    .border_color(white()),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, e: &MouseDownEvent, _, cx| {
                    p.dragging = Some(Dragging::Hue);
                    p.drag_to(e.position, cx);
                }),
            );
        let ink = self.ruya.read(cx).settings.ink_color.clone();
        let presets = h_flex().gap(px(2.)).children(InkPalette::COLOURS.iter().enumerate().map(|(i, c)| {
            let hex = c.hex;
            div()
                .id(("preset", i))
                .size(px(SWATCH))
                .rounded_full()
                .border_1()
                .border_color(if c.hex.eq_ignore_ascii_case(&ink) { theme.foreground } else { theme.border })
                .bg(crate::panel::hex_color(hex))
                .cursor_pointer()
                .on_click(cx.listener(move |p, _, window, cx| {
                    if let Some(hsv) = Hsv::parse_hex(hex) {
                        p.hsv = hsv;
                    }
                    p.commit(window, cx);
                    close(cx); // a preset: one click, done
                }))
        }));
        let row =
            h_flex().h(px(ROW)).gap_2().child(div().size(px(22.)).rounded_full().border_1().border_color(theme.border).bg(current)).child(
                div().w(px(110.)).on_mouse_down(MouseButton::Left, |_, _, cx| take_keyboard(cx)).child(Input::new(&self.hex).small()),
            );
        v_flex()
            .id("picker")
            .size_full()
            .p(px(PAD))
            .gap(px(GAP))
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .child(square)
            .child(hue_bar)
            .child(row)
            .child(presets)
            .on_mouse_move(cx.listener(|p, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    p.drag_to(e.position, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|p, _, window, cx| {
                    if p.dragging.take().is_some() {
                        p.commit(window, cx);
                    }
                }),
            )
            .on_key_down(|e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    close(cx);
                }
            })
    }
}

/// Picks a colour as a preset click does: applied, and the picker closes.
pub fn choose(hex: &str, cx: &mut App) {
    let hex = hex.to_string();
    ruya(cx).update(cx, |r, cx| r.set_ink_color(&hex, cx));
    close(cx);
}

pub fn toggle(cx: &mut App) {
    if is_open() { close(cx) } else { open(cx) }
}

pub fn close(cx: &mut App) {
    let Some(h) = hwnd() else { return };
    PICKER.store(0, Ordering::SeqCst);
    let r = ruya(cx);
    r.update(cx, |r, _| {
        r.colour_picker_open = false;
        r.sync_draw_hotkeys();
        r.send(PlatformCommand::WatchOutsideClicks(Vec::new()));
    });
    let before = FOCUS_BEFORE.swap(0, Ordering::SeqCst);
    outside_app(cx, move || unsafe {
        let _ = PostMessageW(Some(h), WM_CLOSE, Default::default(), Default::default());
        // The keyboard goes back to the app it came from.
        let before = HWND(before as *mut _);
        if !before.is_invalid() && IsWindow(Some(before)).as_bool() {
            let _ = SetForegroundWindow(before);
        }
    });
}

/// The hex box was clicked: the picker takes the keyboard (the presenter just clicked, so Windows
/// allows it) and gives it back on close.
fn take_keyboard(cx: &mut App) {
    let Some(h) = hwnd() else { return };
    outside_app(cx, move || unsafe {
        let front = GetForegroundWindow();
        if front != h {
            FOCUS_BEFORE.store(front.0 as isize, Ordering::SeqCst);
            let _ = SetForegroundWindow(h);
        }
    });
}

pub fn open(cx: &mut App) {
    let Some(panel) = crate::panel::hwnd() else { return };
    crate::list::close(cx);
    crate::help::close(cx);
    let model = ruya(cx);
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        focus: false,
        show: false,
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(WIDTH), px(HEIGHT))))),
        ..Default::default()
    };
    let m = model.clone();
    gpui_kit::open_window(options, cx, move |window, cx| {
        if let Some(h) = crate::hwnd::hwnd_of(window) {
            PICKER.store(h.0 as isize, Ordering::SeqCst);
            exclusion::try_exclude(h);
            m.update(cx, |r, _| {
                r.colour_picker_open = true;
                r.sync_draw_hotkeys(); // the hex box takes letters and Ctrl+Z
                r.send(PlatformCommand::WatchOutsideClicks(vec![enumerator::id(h), enumerator::id(panel)]));
            });
            let scale = window.scale_factor();
            outside_app(cx, move || {
                // The keyboard stays with the presented app until the hex box is clicked.
                if let Err(e) = presenter::make_non_activating(h) {
                    tracing::error!("colour picker stays activating: {e}");
                }
                place_above_panel(h, panel, (WIDTH * scale) as i32, (HEIGHT * scale) as i32, (4.0 * scale) as i32);
            });
        }
        let hex_now = m.read(cx).settings.ink_color.clone();
        let hsv = Hsv::parse_hex(&hex_now).unwrap_or(Hsv { h: 0.0, s: 1.0, v: 1.0 });
        let hex = cx.new(|cx| InputState::new(window, cx).default_value(hsv.to_hex()));
        cx.new(|cx| {
            let typed = cx.subscribe_in(&hex, window, |p: &mut Picker, input, e: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = e {
                    let text = input.read(cx).value().to_string();
                    match Hsv::parse_hex(text.trim()) {
                        Some(hsv) => {
                            p.hsv = hsv;
                            p.commit(window, cx);
                        }
                        None => {
                            let back = p.hsv.to_hex(); // anything else is put back
                            input.update(cx, |s, cx| s.set_value(back, window, cx));
                        }
                    }
                }
            });
            let observe = cx.observe(&m, |_, _, cx| cx.notify());
            Picker { ruya: m.clone(), hsv, dragging: None, hex, _subscriptions: vec![typed, observe] }
        })
    })
    .detach();
}

/// Above the panel, right edges aligned, kept on its monitor (left of it when there is no room).
fn place_above_panel(h: HWND, panel: HWND, w: i32, hgt: i32, gap: i32) {
    let p = enumerator::frame_bounds(panel);
    let wa = unsafe {
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST), &mut mi);
        mi.rcWork
    };
    let (x, y) = if p.y - gap - hgt >= wa.top {
        ((p.right() - w).clamp(wa.left, wa.right - w), p.y - gap - hgt)
    } else {
        let x = if p.x - gap - w >= wa.left { p.x - gap - w } else { p.right() + gap };
        (x, p.y.clamp(wa.top, (wa.bottom - hgt).max(wa.top)))
    };
    crate::hwnd::place_visible(h, (x, y, w, hgt), crate::hwnd::invisible_border(panel));
    unsafe {
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
    }
}

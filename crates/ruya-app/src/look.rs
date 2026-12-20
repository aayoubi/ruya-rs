//! The panel's own controls (C#: `Theme/Controls.xaml`, the UI polish spec): the header pill, primary
//! and card buttons, pills, round tools, chips, state segments, cards and the state badge, in the
//! Ruya colour tokens. gpui-kit's buttons are kept for the other windows.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::icons;

fn hex(rgb: u32) -> Hsla {
    gpui_kit::rgb(rgb).into()
}

/// The colour tokens (C#: `Tokens.Light.xaml`, `Tokens.Dark.xaml`).
#[derive(Clone, Copy)]
pub struct Look {
    pub surface: Hsla,
    pub card: Hsla,
    pub edge: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    /// The header pill, the badge and Stop: graphite in both themes.
    pub header: Hsla,
    /// Their outline: in dark, graphite on the near-black surface needs one to stand out.
    pub header_edge: Hsla,
    pub header_text: Hsla,
    pub header_icon: Hsla,
    pub hover: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub wordmark: Hsla,
    pub logo: Hsla,
    pub stop_icon: Hsla,
}

impl Look {
    pub fn of(cx: &App) -> Look {
        let dark = cx.theme().is_dark();
        let pick = |d: u32, l: u32| hex(if dark { d } else { l });
        Look {
            surface: pick(0x18161C, 0xF8F6FB),
            card: pick(0x221F28, 0xFFFFFF),
            edge: pick(0x332E3B, 0xE6E0EE),
            text: pick(0xF3F0F7, 0x1F1B26),
            muted: pick(0xAEA7B8, 0x6E6878),
            header: hex(0x27232E),
            header_edge: if dark { hex(0x4A4256) } else { hex(0x27232E) },
            header_text: hex(0xF3F0F7),
            header_icon: hex(0xD9D2E6),
            hover: if dark { hex(0xDCC8FF).opacity(0.07) } else { hex(0x5A3CA0).opacity(0.07) },
            accent: pick(0xC4B5FD, 0x6D4AD8),
            on_accent: pick(0x221640, 0xFFFFFF),
            wordmark: hex(0xD4C8FF),
            logo: hex(0xC4B5FD),
            stop_icon: hex(0xFF6B7A),
        }
    }
}

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A clickable box with an optional tooltip: the base of every control here. Screen readers get
/// a button named `name`, described by the tooltip when it says more.
fn pressable(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    tip: Option<SharedString>,
    on_click: Option<OnClick>,
) -> Stateful<Div> {
    let name = name.into();
    let description = tip.clone().filter(|t| *t != name);
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
        .when_some(description, |d, t| d.aria_description(t))
        .flex()
        .items_center()
        .flex_shrink_0()
        .when_some(tip, |d, tip| d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
        .when_some(on_click, |d, f| d.on_click(move |e, w, cx| f(e, w, cx)))
}

/// A lit toggle, for screen readers.
fn toggled(d: Stateful<Div>, on: bool) -> Stateful<Div> {
    d.aria_toggled(if on { Toggled::True } else { Toggled::False })
}

fn boxed(f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Option<OnClick> {
    Some(Box::new(f))
}

/// An icon and a label, left to right.
fn content(icon: &'static str, label: impl Into<SharedString>, size: f32) -> Div {
    div().flex().items_center().gap(px(8.)).min_w_0().child(icons::sized(icon, size)).child(div().truncate().child(label.into()))
}

/// The dot logo: a lavender disc with a faint ring.
pub fn logo(l: &Look, size: f32) -> Div {
    div().size(px(size)).rounded_full().bg(l.logo).border(px(3.)).border_color(l.logo.opacity(0.25))
}

/// The header pill (C#: `Ruya.HeaderPill`): graphite, the dot logo and the RUYA wordmark, then
/// `extra` (the DEMO badge) and `tools` on the right. Drag it by everything but the tools.
pub fn header_pill(l: &Look, extra: Option<AnyElement>, tools: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(36.))
        .pl(px(10.))
        .pr(px(4.))
        .rounded(px(10.))
        .bg(l.header)
        .border_1()
        .border_color(l.header_edge)
        .text_color(l.header_text)
        .child(
            div()
                .id("handle")
                .flex()
                .items_center()
                .flex_1()
                .h_full()
                .min_w_0()
                .gap(px(8.))
                .window_control_area(WindowControlArea::Drag)
                .child(logo(l, 16.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::EXTRA_BOLD).text_color(l.wordmark).child("RUYA"))
                .children(extra),
        )
        .children(tools)
}

/// A header icon (? ⚙ ✕) on the graphite pill.
pub fn header_tool(
    l: &Look,
    id: &'static str,
    icon: &'static str,
    tip: impl Into<SharedString>,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let tip = tip.into();
    pressable(id, tip.clone(), Some(tip), boxed(f))
        .size(px(28.))
        .justify_center()
        .rounded(px(8.))
        .text_color(l.header_icon)
        .hover(|s| s.bg(gpui_kit::white().opacity(0.1)))
        .child(icons::sized(icon, 12.))
        .into_any_element()
}

/// A small ✕-style icon button on an ordinary surface (not the header pill).
pub fn header_tool_plain(
    l: &Look,
    id: &'static str,
    icon: &'static str,
    tip: impl Into<SharedString>,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let tip = tip.into();
    let hover = l.hover;
    pressable(id, tip.clone(), Some(tip), boxed(f))
        .size(px(24.))
        .justify_center()
        .rounded(px(6.))
        .text_color(l.muted)
        .hover(move |s| s.bg(hover))
        .child(icons::sized(icon, 10.))
}

/// The idle panel's main action (C#: `Ruya.PrimaryButton`): filled lavender, full width.
pub fn primary(
    l: &Look,
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    tip: impl Into<SharedString>,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let accent = l.accent;
    pressable(id, label, Some(tip.into()), boxed(f))
        .h(px(40.))
        .px(px(14.))
        .rounded(px(10.))
        .bg(accent)
        .text_color(l.on_accent)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(13.))
        .hover(move |s| s.bg(accent.opacity(0.9)))
        .active(move |s| s.bg(accent.opacity(0.8)))
        .child(content(icon, label, 14.))
}

/// A secondary action on a card (C#: `Ruya.CardButton`): card colour, an edge that darkens on hover.
pub fn card_button(
    l: &Look,
    id: &'static str,
    icon: &'static str,
    label: Option<&'static str>,
    tip: impl Into<SharedString>,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (muted, hover) = (l.muted, l.hover);
    let tip: SharedString = tip.into();
    let b = pressable(id, label.map_or(tip.clone(), SharedString::from), Some(tip), boxed(f))
        .h(px(40.))
        .rounded(px(10.))
        .bg(l.card)
        .border_1()
        .border_color(l.edge)
        .text_color(l.text)
        .text_size(px(13.))
        .hover(move |s| s.border_color(muted))
        .active(move |s| s.bg(hover));
    match label {
        Some(label) => b.px(px(14.)).child(content(icon, label, 14.)),
        None => b.w(px(40.)).justify_center().child(icons::sized(icon, 12.)),
    }
}

/// A quiet action (C#: `Ruya.PillButton`): no fill until hovered; lit is filled lavender.
pub fn pill(
    l: &Look,
    id: impl Into<ElementId>,
    icon: Option<&'static str>,
    label: impl Into<SharedString>,
    lit: bool,
    tip: impl Into<SharedString>,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hover = l.hover;
    let label: SharedString = label.into();
    let b = pressable(id, label.clone(), Some(tip.into()), boxed(f));
    toggled(b, lit)
        .h(px(30.))
        .px(px(11.))
        .gap(px(7.))
        .rounded(px(15.))
        .text_size(px(12.))
        .map(|d| if lit { d.bg(l.accent).text_color(l.on_accent) } else { d.text_color(l.text).hover(move |s| s.bg(hover)) })
        .children(icon.map(|i| icons::sized(i, 12.)))
        .child(label)
}

/// A pill filled lavender: the one thing to do (not a toggle).
pub fn accent_pill(
    l: &Look,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    tip: impl Into<SharedString>,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (accent, label) = (l.accent, label.into());
    pressable(id, label.clone(), Some(tip.into()), boxed(f))
        .h(px(30.))
        .px(px(11.))
        .rounded(px(15.))
        .text_size(px(12.))
        .bg(accent)
        .text_color(l.on_accent)
        .hover(move |s| s.bg(accent.opacity(0.9)))
        .child(label)
}

/// Stop (C#: `StopButton`): a graphite pill with a red stop icon.
pub fn stop(l: &Look, tip: impl Into<SharedString>, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    let header = l.header;
    pressable("stop", "Stop", Some(tip.into()), boxed(f))
        .h(px(30.))
        .px(px(12.))
        .gap(px(7.))
        .rounded(px(15.))
        .bg(header)
        .border_1()
        .border_color(l.header_edge)
        .text_color(l.header_text)
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(move |s| s.bg(header.opacity(0.85)))
        .child(div().text_color(l.stop_icon).child(icons::sized(icons::STOP, 11.)))
        .child("Stop")
}

/// A round tool's state: off, on (lit), or disabled (it keeps its tooltip, which says why).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToolState {
    Off,
    On,
    Disabled,
}

impl From<bool> for ToolState {
    fn from(on: bool) -> Self {
        if on { ToolState::On } else { ToolState::Off }
    }
}

/// A round tool (C#: `Ruya.ToolButton`): no fill until hovered; on is filled lavender.
pub fn tool(
    l: &Look,
    id: &'static str,
    icon: &'static str,
    name: impl Into<SharedString>,
    state: impl Into<ToolState>,
    tip: impl Into<SharedString>,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (hover, state) = (l.hover, state.into());
    let click = (state != ToolState::Disabled).then(|| Box::new(f) as OnClick);
    toggled(pressable(id, name, Some(tip.into()), click), state == ToolState::On)
        .size(px(TOOL))
        .justify_center()
        .rounded_full()
        .map(|d| match state {
            ToolState::On => d.bg(l.accent).text_color(l.on_accent),
            ToolState::Off => d.text_color(l.text).hover(move |s| s.bg(hover)),
            ToolState::Disabled => d.text_color(l.muted.opacity(0.6)),
        })
        .child(icons::sized(icon, 14.))
}

/// A round tool's size, DIPs.
pub const TOOL: f32 = 30.0;

/// A chip (C#: `Ruya.Chip`): a 12 px-radius pill with an edge; lit is filled lavender.
pub fn chip(
    l: &Look,
    id: impl Into<ElementId>,
    icon: Option<AnyElement>,
    label: impl Into<SharedString>,
    lit: bool,
    tip: impl Into<SharedString>,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let muted = l.muted;
    let label: SharedString = label.into();
    toggled(pressable(id, label.clone(), Some(tip.into()), boxed(f)), lit)
        .h(px(26.))
        .px(px(10.))
        .gap(px(6.))
        .rounded(px(13.))
        .border_1()
        .text_size(px(12.))
        .map(|d| {
            if lit {
                d.bg(l.accent).border_color(l.accent).text_color(l.on_accent)
            } else {
                d.bg(l.card).border_color(l.edge).text_color(l.text).hover(move |s| s.border_color(muted))
            }
        })
        .children(icon)
        .child(div().max_w(px(150.)).truncate().child(label))
}

/// One of Live / Frozen / Covered (C#: `Ruya.StateSegment`): bordered; the current one filled lavender.
pub fn segment(
    l: &Look,
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    lit: bool,
    tip: impl Into<SharedString>,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hover = l.hover;
    toggled(pressable(id, label, Some(tip.into()), boxed(f)), lit)
        .flex_1()
        .h(px(32.))
        .justify_center()
        .gap(px(7.))
        .rounded(px(9.))
        .border_1()
        .text_size(px(12.))
        .map(|d| {
            if lit {
                d.bg(l.accent).border_color(l.accent).text_color(l.on_accent).font_weight(FontWeight::SEMIBOLD)
            } else {
                d.border_color(l.edge).text_color(l.text).hover(move |s| s.bg(hover))
            }
        })
        .child(icons::sized(icon, 12.))
        .child(label)
}

/// A card (C#: `Ruya.CardBorder`).
pub fn card(l: &Look) -> Div {
    div().rounded(px(10.)).bg(l.card).border_1().border_color(l.edge)
}

/// A section's muted caption (C#: `Ruya.Label`).
pub fn caption(l: &Look, text: impl Into<SharedString>) -> Div {
    div().text_size(px(11.)).text_color(l.muted).pl(px(2.)).child(text.into())
}

/// The state badge (C#: `Ruya.Badge`): graphite, lavender text; Live has a dot.
pub fn badge(l: &Look, text: impl Into<SharedString>, dot: bool) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(5.))
        .h(px(20.))
        .pl(px(if dot { 7. } else { 8. }))
        .pr(px(8.))
        .rounded(px(10.))
        .bg(l.header)
        .border_1()
        .border_color(l.header_edge)
        .text_color(l.wordmark)
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .when(dot, |d| d.child(div().size(px(7.)).rounded_full().bg(l.wordmark)))
        .child(text.into())
}

/// Windows' "Animation effects" (Settings → Accessibility → Visual effects) is on.
pub fn animations_on() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut on = windows::core::BOOL(1);
    unsafe {
        let _ =
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    on.as_bool()
}

/// Fades the element in when it first appears (a card arriving on the panel), unless Windows'
/// animation effects are off. Opacity only: a moving margin would resize the panel every frame.
/// A new `id` animates again.
pub fn arrive(el: Div, id: impl Into<ElementId>) -> AnyElement {
    if !animations_on() {
        return el.into_any_element();
    }
    el.with_animation(id, Animation::new(std::time::Duration::from_millis(180)).with_easing(ease_in_out), |el, t| el.opacity(t))
        .into_any_element()
}

/// A thin horizontal rule.
pub fn rule(l: &Look) -> Div {
    div().h(px(1.)).w_full().bg(l.edge)
}

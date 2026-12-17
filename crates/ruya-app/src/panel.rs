//! The control panel (F1–F3): never takes focus, topmost, excluded from capture. Shows what is
//! shared, the presentation state, the audience preview, and the ways to start or switch a share.

use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ruya_core::geometry::{Display, PanelPlacement, PointI, RectI, SizeI, StripPlacement};
use ruya_core::presentation::{PresentationState, StateToggle};
use ruya_core::scenes::{SwitchItem, app_name, screen_choices};
use ruya_session::Backend as _;
use ruya_win::windowing::{exclusion, info, presenter};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::args::Args;
use crate::hwnd::outside_app;
use crate::icons;
use crate::model::{Ruya, ruya};
use crate::pickers::{self, Kind};

/// Panel width, DIPs.
const WIDTH: f32 = 340.0;
/// Padding and the gap between rows, DIPs.
const PAD: f32 = 12.0;
const GAP: f32 = 8.0;
/// The audience preview's box, DIPs (16:9).
const PREVIEW: (f32, f32) = (WIDTH - 24.0, (WIDTH - 24.0) * 9.0 / 16.0);
/// The strip (F5), DIPs: padding, the state dot, Add an app, Cover, a rule, Open, padding.
pub const STRIP: (f32, f32) = (44.0, STRIP_PAD * 2.0 + STRIP_DOT + 3.0 * STRIP_BUTTON + STRIP_RULE);
pub const STRIP_PAD: f32 = 6.0;
pub const STRIP_DOT: f32 = 26.0;
pub const STRIP_BUTTON: f32 = 34.0;
const STRIP_RULE: f32 = 9.0;

/// How the control panel is showing (C#: `PanelMode`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PanelMode {
    #[default]
    Hidden,
    Full,
    /// Slim, on the right screen edge; only while sharing.
    Strip,
}

impl PanelMode {
    /// Win+Alt+Q and a tray click (C#: `PanelToggle.Next`): a full panel tucks away (to the strip
    /// while sharing); a hidden panel or the strip opens in full.
    pub fn next(self, sharing: bool) -> PanelMode {
        match self {
            PanelMode::Full if sharing => PanelMode::Strip,
            PanelMode::Full => PanelMode::Hidden,
            _ => PanelMode::Full,
        }
    }
}

static PANEL: AtomicIsize = AtomicIsize::new(0);

pub fn hwnd() -> Option<HWND> {
    let h = PANEL.load(Ordering::SeqCst);
    (h != 0).then_some(HWND(h as *mut _))
}

struct Panel {
    ruya: Entity<Ruya>,
    demo: bool,
    preview: Option<Arc<RenderImage>>,
    preview_seq: usize,
    scale: f32,
    /// The full panel's content height, DIPs, as last laid out; none before the first layout
    /// (the panel is first placed at its real size, so a first-run panel sits exactly bottom-right).
    content_height: Option<f32>,
    /// What was last asked of the window: its mode and visible rectangle (physical). Placements
    /// are queued (see `outside_app`), so the window itself may not be there yet.
    placed: Option<(PanelMode, RectI)>,
    /// Where the full panel was before it became the strip.
    full_rect: Option<RectI>,
    _observe: Subscription,
}

/// The monitors as placement sees them, and the primary work area.
fn displays(r: &Ruya) -> (Vec<Display>, RectI) {
    let monitors = r.session.backend().monitors();
    let displays: Vec<Display> = monitors.iter().map(|m| Display::new(m.bounds, m.work_area)).collect();
    let primary = monitors
        .iter()
        .find(|m| m.bounds.contains(PointI::new(0, 0)))
        .or(monitors.first())
        .map_or(RectI::new(0, 0, 1920, 1040), |m| m.work_area);
    (displays, primary)
}

/// The visible rectangle: GPUI's popups keep an invisible resize border around it, which the
/// window rectangle includes (7 px a side at 100 %).
fn rect_of(h: HWND) -> RectI {
    ruya_win::windowing::enumerator::frame_bounds(h)
}

/// Puts the visible rectangle of `h` at `at` with `size`, whatever invisible border it has.
fn set_visible_rect(h: HWND, at: PointI, size: SizeI) {
    crate::hwnd::place_visible(h, (at.x, at.y, size.width, size.height), crate::hwnd::invisible_border(h));
}

fn state_icon(s: PresentationState) -> &'static str {
    match s {
        PresentationState::Live => icons::LIVE,
        PresentationState::Frozen => icons::FROZEN,
        PresentationState::Covered => icons::COVERED,
    }
}

fn state_name(s: PresentationState) -> &'static str {
    match s {
        PresentationState::Live => "Live",
        PresentationState::Frozen => "Frozen",
        PresentationState::Covered => "Covered",
    }
}

impl Panel {
    /// Puts the window where its mode and content want it (C#: `Place`): the full panel at its
    /// spot, pulled onto a monitor; the strip flush to the right edge. Only when something changed.
    fn fit(&mut self, cx: &mut Context<Self>) {
        let Some(h) = hwnd() else { return };
        let r = self.ruya.read(cx);
        let mode = r.panel_mode;
        let (w, hh) = match mode {
            PanelMode::Strip => STRIP,
            PanelMode::Full => match self.content_height {
                Some(h) => (WIDTH, h),
                None => return,
            },
            PanelMode::Hidden => (WIDTH, self.content_height.unwrap_or(0.0)),
        };
        let size = SizeI::new((w * self.scale).ceil() as i32, (hh * self.scale).ceil() as i32);
        if self.placed.is_some_and(|(m, rect)| m == mode && (mode == PanelMode::Hidden || rect.size() == size)) {
            return;
        }
        let previous = self.placed;
        let (displays, primary) = displays(r);
        let at = match mode {
            PanelMode::Hidden => {
                self.placed = Some((mode, previous.map_or(RectI::default(), |(_, r)| r)));
                outside_app(cx, move || unsafe {
                    let _ = ShowWindow(h, SW_HIDE);
                });
                return;
            }
            PanelMode::Full => {
                match previous {
                    // A height change: a panel on the bottom margin grows upward.
                    Some((PanelMode::Full, was)) => PanelPlacement::resize(was, size, &displays, primary),
                    Some((PanelMode::Strip, _)) => {
                        PanelPlacement::choose(self.full_rect.map(|r| r.top_left()).or(r.settings.panel_position), size, &displays, primary)
                    }
                    _ => PanelPlacement::choose(r.settings.panel_position, size, &displays, primary),
                }
            }
            PanelMode::Strip => {
                if let Some((PanelMode::Full, was)) = previous {
                    self.full_rect = Some(was);
                }
                let anchor = self.full_rect.or(previous.map(|(_, r)| r)).unwrap_or_else(|| rect_of(h));
                StripPlacement::choose(anchor, r.settings.strip_top, size, &displays, primary)
            }
        };
        self.placed = Some((mode, RectI::new(at.x, at.y, size.width, size.height)));
        outside_app(cx, move || set_visible_rect(h, at, size));
    }

    /// The presenter dropped the panel or the strip somewhere: remember it, and settle it there.
    fn moved(&mut self, cx: &mut Context<Self>) {
        let Some(h) = hwnd() else { return };
        let now = rect_of(h);
        let mode = self.ruya.read(cx).panel_mode;
        self.ruya.update(cx, |r, _| {
            match mode {
                PanelMode::Full => r.settings.panel_position = Some(now.top_left()),
                PanelMode::Strip => r.settings.strip_top = Some(now.y),
                PanelMode::Hidden => return,
            }
            r.save();
        });
        if mode == PanelMode::Full {
            self.full_rect = None;
        }
        // Placed again from where it was dropped: pulled into the work area, or snapped back to the edge.
        self.placed = Some((PanelMode::Hidden, now));
        self.fit(cx);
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
        self.scale = window.scale_factor();
        self.fit(cx);
        if self.ruya.read(cx).panel_mode == PanelMode::Strip {
            return self.render_strip(cx).into_any_element();
        }
        self.sync_preview(window, cx);
        let theme = cx.theme().clone();
        let r = self.ruya.read(cx);
        let keys = r.settings.hotkeys.clone();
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
            .child(state_dot(sharing.then_some(state), cx))
            .child(
                // The drag handle (no buttons inside: they would drag too).
                v_flex()
                    .id("handle")
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .window_control_area(WindowControlArea::Drag)
                    .child(Label::new(if sharing { "Mirroring" } else { "Ruya" }).text_xs().text_color(theme.muted_foreground))
                    .child(Label::new(line.unwrap_or_else(|| "Nothing shared".into())).text_sm().truncate()),
            )
            .when(self.demo, |d| {
                // --demo: the audience sees this panel.
                d.child(div().px(px(7.)).py(px(1.)).border_1().border_color(theme.foreground).rounded(px(4.)).text_xs().child("DEMO"))
            })
            .child(
                Button::new("help")
                    .ghost()
                    .xsmall()
                    .child(icons::sized(icons::HELP, 12.0))
                    .tooltip("Shortcuts")
                    .on_click(|_, _, cx| crate::help::toggle(cx)),
            )
            .child(
                Button::new("settings")
                    .ghost()
                    .xsmall()
                    .child(icons::sized(icons::SETTINGS, 12.0))
                    .tooltip("Settings")
                    .on_click(|_, _, cx| crate::settings::open(None, cx)),
            )
            .child(
                Button::new("hide")
                    .ghost()
                    .xsmall()
                    .child(icons::sized(icons::CLOSE, 11.0))
                    .tooltip(if sharing {
                        format!("Shrink to the strip ({})", keys.show_panel)
                    } else {
                        format!("Hide Ruya ({})", keys.show_panel)
                    })
                    .on_click(|_, _, cx| close_clicked(cx)),
            );

        let m = model.clone();
        let state_button = move |id: &'static str, s: PresentationState, tip: String| {
            let m = m.clone();
            Button::new(id)
                .small()
                .flex_1()
                .child(icons::labelled(state_icon(s), state_name(s)))
                .selected(state == s)
                .tooltip(tip)
                .on_click(move |_, _, cx| m.update(cx, |r, cx| r.set_state(s, cx)))
        };
        let states = h_flex()
            .gap_1()
            .child(state_button("live", PresentationState::Live, "The audience sees what you share".into()))
            .child(state_button("frozen", PresentationState::Frozen, format!("Hold the last picture ({})", keys.toggle_freeze)))
            .child(state_button("covered", PresentationState::Covered, format!("Show the placeholder ({})", keys.toggle_cover)));

        // The presenter tools, ordered like their default hotkeys (C#: the tool card).
        let (zoom_on, draw_on, spotlight_on, redact_on) =
            (r.session.zoom_on(), r.session.draw_on(), r.session.spotlight_on(), r.session.redact_on());
        let ink_hex = r.settings.ink_color.clone();
        let can_fit = matches!(r.session.target(), Some(ruya_session::CaptureTarget::Region(_)));
        // Icon buttons, named in their tooltips (C#: `Tool`).
        let tool = |id: &'static str, icon: &'static str, name: &str, on: bool, tip: String| {
            let m = model.clone();
            Button::new(id)
                .small()
                .ghost()
                .child(icons::icon(icon))
                .selected(on)
                .tooltip(format!("{name}: {tip}"))
                .on_click(move |_, _, cx| m.update(cx, |r, cx| r.tool(id, cx)))
        };
        let swatch = Button::new("ink-swatch")
            .xsmall()
            .ghost()
            .child(div().size(px(14.)).rounded_full().border_1().border_color(theme.border).bg(hex_color(&ink_hex)))
            .tooltip("Ink colour")
            .selected(crate::colour::is_open())
            .on_click(|_, _, cx| crate::colour::toggle(cx));
        // Follow app ⚓ (A10): a region inside one window follows that window; a window share goes
        // back to a fixed region (C#: RefreshFollow).
        let follow = follow_button(r, &model);
        let tools = h_flex()
            .flex_wrap()
            .gap_1()
            .child(tool("zoom", icons::ZOOM, "Zoom", zoom_on, format!("magnify around the pointer ({})", keys.zoom)))
            .child(tool("draw", icons::DRAW, "Draw", draw_on, format!("then drag; Ctrl, Shift, Alt for shapes ({})", keys.draw)))
            .child(swatch)
            .child(tool(
                "spotlight",
                icons::SPOTLIGHT,
                "Spotlight",
                spotlight_on,
                format!("dim everything but the pointer ({})", keys.spotlight),
            ))
            .child(tool("redact", icons::REDACT, "Redact", redact_on, format!("then drag over what must be blurred ({})", keys.redact)))
            .child(div().w(px(1.)).h(px(18.)).bg(theme.border))
            .when(can_fit, |d| {
                d.child(tool(
                    "fitToWindow",
                    icons::FIT,
                    "Fit",
                    false,
                    format!("fit the region to the window under it ({})", keys.fit_to_window),
                ))
            })
            .children(follow);
        let verb = if sharing { "Switch to" } else { "Mirror" };
        let mut share_row = h_flex()
            .flex_wrap()
            .gap_1()
            .child(
                Button::new("region")
                    .small()
                    .child(icons::labelled(icons::REGION, "Region…"))
                    .tooltip(format!("{verb} a region you drag"))
                    .on_click(|_, _, cx| pickers::open(Kind::Region, cx)),
            )
            .child(
                Button::new("window")
                    .small()
                    .child(icons::labelled(icons::WINDOW, "Window…"))
                    .tooltip(format!("{verb} a window you click"))
                    .on_click(|_, _, cx| pickers::open(Kind::Window, cx)),
            )
            .child(
                Button::new("list")
                    .small()
                    .child(icons::labelled(icons::WINDOWS, "List"))
                    .tooltip(format!("{verb} a window or screen from a list; tick them for quick switching"))
                    .on_click(|_, _, cx| crate::list::toggle(cx)),
            );
        for (i, s) in screens.iter().enumerate() {
            let (m, bounds) = (model.clone(), s.bounds);
            share_row = share_row.child(
                Button::new(("screen", i))
                    .small()
                    .child(icons::labelled(icons::MONITOR, s.name.clone()))
                    .selected(s.is_shared)
                    .tooltip(format!("{verb} {} ({})", s.name, s.detail))
                    .on_click(move |_, _, cx| m.update(cx, |r, cx| r.share_screen(bounds, cx))),
            );
        }

        let chips: Vec<(SwitchItem, String, bool)> =
            r.quick.items().iter().map(|item| (*item, chip_label(r, item), is_shared(r, item))).collect();
        // The tiled set as the first chip: lit while tiled; click to tile them again, right-click
        // to forget them (ignored while tiled: untick a window in the list to change it).
        let tiled_chip = r.tiles.can_tile().then(|| {
            let tiled = r.is_tiled_share();
            let names: Vec<String> = r.tiles.windows().iter().map(|w| chip_label(r, &SwitchItem::Window(*w))).collect();
            let tip = if tiled {
                format!("{}\nShared side by side now · untick a window in the list to remove it", names.join("\n"))
            } else {
                format!("{}\nClick to share them side by side · right-click to remove", names.join("\n"))
            };
            let windows = r.tiles.windows().to_vec();
            let (m1, m2) = (model.clone(), model.clone());
            div()
                .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                    cx.stop_propagation();
                    m2.update(cx, |r, cx| r.forget_tiles(cx));
                })
                .child(
                    Button::new("tiled-chip")
                        .xsmall()
                        .outline()
                        .child(icons::labelled(icons::TILES, format!("Tiled ({})", windows.len())))
                        .selected(tiled)
                        .tooltip(tip)
                        .on_click(move |_, _, cx| m1.update(cx, |r, cx| r.tile(windows.clone(), cx))),
                )
        });
        let has_chips = tiled_chip.is_some() || !chips.is_empty();
        // Follow me ⇄ (C#: beside the chips, while a window is ticked): lit while on.
        let follow_me = r.quick.items().iter().any(|i| matches!(i, SwitchItem::Window(_))).then(|| {
            let m = model.clone();
            Button::new("follow-me")
                .xsmall()
                .ghost()
                .child(icons::icon(icons::FOLLOW_ME))
                .selected(r.settings.follow_me)
                .tooltip("Follow me: switch to a ticked window when you click or Alt+Tab into it")
                .on_click(move |_, _, cx| m.update(cx, |r, cx| r.toggle_follow_me(cx)))
        });
        let quick_row = h_flex().flex_wrap().gap_1().children(follow_me).children(tiled_chip).children(
            chips.iter().cloned().enumerate().map(|(i, (item, label, shared))| {
                let m = model.clone();
                Button::new(("chip", i))
                    .xsmall()
                    .outline()
                    .label(label)
                    .selected(shared)
                    .tooltip("Quick switch")
                    .on_click(move |_, _, cx| m.update(cx, |r, cx| r.switch_to(item, cx)))
            }),
        );
        let scenes: Vec<String> = r.settings.scenes.iter().enumerate().map(|(i, sc)| format!("{} {}", i + 1, sc.name)).collect();
        let active_scene = r.active_scene();
        let can_save = sharing && !r.is_tiled_share();
        let show_scenes = sharing || !scenes.is_empty();
        let scene_row = h_flex()
            .flex_wrap()
            .gap_1()
            .children(scenes.iter().cloned().enumerate().map(|(i, label)| {
                let m = model.clone();
                Button::new(("scene", i))
                    .xsmall()
                    .label(label)
                    .selected(active_scene == Some(i))
                    .tooltip(format!("Share this scene (Alt+Shift+{})", i + 1))
                    .on_click(move |_, _, cx| m.update(cx, |r, cx| r.activate_scene(i, cx)))
            }))
            .when(can_save, |d| {
                let m = model.clone();
                d.child(
                    Button::new("save-scene")
                        .xsmall()
                        .ghost()
                        .child(icons::labelled(icons::ADD, "Save scene"))
                        .tooltip("Remember what you are sharing now")
                        .on_click(move |_, _, cx| m.update(cx, |r, cx| r.save_scene(cx))),
                )
            });
        let (m1, m2, m3) = (model.clone(), model.clone(), model.clone());
        let output_row = h_flex()
            .gap_1()
            .child(
                Button::new("clear-ink")
                    .small()
                    .child(icons::labelled(icons::CLEAR_INK, "Clear ink"))
                    .tooltip(format!("Remove all drawings ({})", keys.clear_ink))
                    .on_click(move |_, _, cx| m3.update(cx, |r, cx| r.tool("clearInk", cx))),
            )
            .child(
                Button::new("show-output")
                    .small()
                    .child(icons::labelled(icons::SHOW_OUTPUT, if output_shown { "Hide output" } else { "Show output" }))
                    .selected(output_shown)
                    .tooltip("Bring the 🟢 Ruya Sharing Window on screen, or park it off-screen again")
                    .on_click(move |_, _, cx| m1.update(cx, |r, cx| r.toggle_output_shown(cx))),
            )
            .child(div().flex_1())
            .child(
                Button::new("stop")
                    .small()
                    .danger()
                    .child(icons::labelled(icons::STOP, "Stop"))
                    .tooltip("Stop mirroring")
                    .on_click(move |_, _, cx| m2.update(cx, |r, cx| r.stop(cx))),
            );

        let preview = div()
            .w(px(PREVIEW.0))
            .h(px(PREVIEW.1))
            .rounded(px(4.))
            .overflow_hidden()
            .bg(gpui_kit::black())
            .children(self.preview.clone().map(|i| img(ImageSource::Render(i)).size_full().object_fit(ObjectFit::Contain)));

        // The content keeps its natural height; the zero-height canvas after it reports where it
        // ends, and the window is sized to that.
        let this = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, _, cx| {
                let height = f32::from(bounds.origin.y) - GAP + PAD + 1.0; // less the gap before it, plus padding and border
                if let Some(p) = this.upgrade() {
                    p.update(cx, |p, cx| {
                        if p.content_height.is_none_or(|h| (h - height).abs() > 0.5) {
                            p.content_height = Some(height);
                            p.fit(cx);
                        }
                    });
                }
            },
            |_, _, _, _| {},
        )
        .w_full()
        .h(px(0.));
        let content = v_flex()
            .w_full()
            .p(px(PAD))
            .gap(px(GAP))
            .child(header)
            .when(sharing, |d| d.child(states).child(tools))
            .when(show_preview, |d| d.child(preview))
            .child(share_row)
            .when(show_scenes, |d| d.child(scene_row))
            .when(has_chips, |d| d.child(quick_row))
            .when(sharing, |d| d.child(output_row))
            .children(notice.map(|n| {
                div().px_2().py_1().rounded(px(4.)).bg(theme.warning.opacity(0.15)).text_color(theme.warning_foreground).text_xs().child(n)
            }))
            .child(measure);
        div()
            .size_full()
            .overflow_hidden()
            .bg(theme.background)
            .text_color(theme.foreground)
            .border_1()
            .border_color(theme.border)
            .child(content)
            .into_any_element()
    }
}

impl Panel {
    /// The strip (F5; C#: `PanelStrip`): Live a filled dot, Frozen a ring, Covered a muted dot.
    fn render_strip(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let r = self.ruya.read(cx);
        let state = r.state();
        let keys = r.settings.hotkeys.clone();
        let dot = state_dot(Some(state), cx);
        let m = self.ruya.clone();
        v_flex()
            .size_full()
            .items_center()
            .py(px(STRIP_PAD))
            .bg(theme.background)
            .text_color(theme.foreground)
            .border_l_1()
            .border_t_1()
            .border_b_1()
            .border_color(theme.border)
            .rounded_l(px(14.))
            .child(
                // Drag it along the edge by the dot.
                div()
                    .id("strip-handle")
                    .w_full()
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .window_control_area(WindowControlArea::Drag)
                    .child(dot),
            )
            .child(
                Button::new("strip-add")
                    .ghost()
                    .small()
                    .child(icons::icon(icons::WINDOWS))
                    .tooltip("Add an app to the share")
                    .on_click(|_, _, cx| crate::list::toggle(cx)),
            )
            .child(
                Button::new("strip-cover")
                    .ghost()
                    .small()
                    .h(px(STRIP_BUTTON))
                    .child(icons::icon(icons::COVERED))
                    .selected(state == PresentationState::Covered)
                    .tooltip(format!("Hide from the audience ({}) · click again to unhide", keys.toggle_cover))
                    .on_click(move |_, _, cx| m.update(cx, |r, cx| r.toggle(StateToggle::Cover, cx))),
            )
            .child(div().w(px(28.)).h(px(1.)).my(px((STRIP_RULE - 1.0) / 2.0)).bg(theme.border))
            .child(
                Button::new("strip-open")
                    .ghost()
                    .small()
                    .child(icons::icon(icons::CHEVRON_LEFT))
                    .tooltip(format!("Open Ruya ({})", keys.show_panel))
                    .on_click(|_, _, cx| show(cx)),
            )
    }
}

/// Live: a filled accent dot; Frozen: an accent ring; Covered: a muted dot; idle: a muted ring.
fn state_dot(state: Option<PresentationState>, cx: &App) -> Div {
    let theme = cx.theme();
    let (accent, muted) = (theme.primary, theme.muted_foreground);
    let dot = div().size(px(10.)).rounded_full().border_2();
    match state {
        Some(PresentationState::Live) => dot.border_color(accent).bg(accent),
        Some(PresentationState::Frozen) => dot.border_color(accent),
        Some(PresentationState::Covered) => dot.border_color(muted).bg(muted),
        None => dot.border_color(muted),
    }
}

fn follow_button(r: &Ruya, model: &Entity<Ruya>) -> Option<Button> {
    use ruya_session::CaptureTarget;
    let (enabled, lit, tip) = match r.session.target()? {
        CaptureTarget::Region(t) => match r.follow_candidate(t.region) {
            Some(app) => (
                true,
                false,
                format!(
                    "Follow {app}: share the {app} window, cropped to this area.\nIt moves with the window, and nothing on top of it reaches the audience.\nIts menus and popups won't show."
                ),
            ),
            None => (false, false, "Follow app: move the region inside a single window first".to_string()),
        },
        CaptureTarget::Window(w) => {
            let app = app_name(&r.session.backend().describe(w.hwnd).exe).to_string();
            (true, true, format!("Following {app}. Click to share this area as a fixed region again (menus and popups show)."))
        }
        CaptureTarget::Tiled(_) => {
            (false, false, "Follow app is off while windows are tiled: each tile already follows its window".to_string())
        }
    };
    let m = model.clone();
    Some(
        Button::new("follow-app")
            .xsmall()
            .child(icons::icon(icons::FOLLOW))
            .selected(lit)
            .disabled(!enabled)
            .tooltip(tip)
            .on_click(move |_, _, cx| m.update(cx, |r, cx| r.toggle_follow_app(cx))),
    )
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
        show: false, // placed first, then shown
        titlebar: None,
        is_movable: true,
        is_resizable: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(WIDTH), px(120.))))),
        ..Default::default()
    };
    let demo = args.demo;
    let model = ruya(cx);
    let opened = gpui_kit::open_window(options, cx, move |window, cx| {
        let (moved_tx, moved_rx) = async_channel::unbounded::<()>();
        if let Some(h) = crate::hwnd::hwnd_of(window) {
            PANEL.store(h.0 as isize, Ordering::SeqCst);
            outside_app(cx, move || {
                if let Err(e) = presenter::make_non_activating(h) {
                    tracing::error!("panel stays activating: {e}");
                }
                crate::hwnd::on_move_end(h, moved_tx);
            });
            if !exclusion::disabled()
                && let Err(e) = exclusion::exclude(h)
            {
                tracing::error!("panel not excluded from capture: {e}");
            }
            tracing::info!(panel = %info::describe(h), "panel open");
        }
        let panel = cx.new(|cx| {
            cx.observe_window_appearance(window, |_, window, cx| {
                crate::theme::apply(Some(window), cx);
            })
            .detach();
            // Placed from here too: GPUI doesn't render a hidden window, so `render` can't show it.
            let observe = cx.observe(&model, |p: &mut Panel, _, cx| {
                p.fit(cx);
                cx.notify();
            });
            Panel {
                ruya: model.clone(),
                demo,
                preview: None,
                preview_seq: 0,
                scale: window.scale_factor(),
                content_height: None,
                placed: None,
                full_rect: None,
                _observe: observe,
            }
        });
        let p = panel.clone();
        cx.spawn(async move |cx| {
            while moved_rx.recv().await.is_ok() {
                cx.update(|cx| p.update(cx, |p, cx| p.moved(cx)));
            }
        })
        .detach();
        panel
    });
    cx.spawn(async move |_| {
        if let Err(e) = opened.await {
            tracing::error!("panel window failed: {e:#}");
        }
    })
    .detach();
    show(cx);
    if args.self_test {
        crate::selftest::start(demo, args.input, cx);
    } else if let Some(dir) = args.render_ui.clone() {
        crate::render::start(dir, cx);
    }
}

pub fn is_visible() -> bool {
    hwnd().is_some_and(|h| unsafe { IsWindowVisible(h).as_bool() })
}

pub fn set_mode(mode: PanelMode, cx: &mut App) {
    ruya(cx).update(cx, |r, cx| r.set_panel_mode(mode, cx));
}

pub fn show(cx: &mut App) {
    set_mode(PanelMode::Full, cx);
}

pub fn hide(cx: &mut App) {
    set_mode(PanelMode::Hidden, cx);
}

/// Win+Alt+Q and a tray click (F6).
pub fn toggle(cx: &mut App) {
    let r = ruya(cx).read(cx);
    let next = r.panel_mode.next(r.is_sharing());
    set_mode(next, cx);
}

/// ✕: while sharing the panel shrinks to the strip, so it is one click away; idle, it hides.
fn close_clicked(cx: &mut App) {
    let sharing = ruya(cx).read(cx).is_sharing();
    set_mode(if sharing { PanelMode::Strip } else { PanelMode::Hidden }, cx);
}

/// A `#RRGGBB` colour (red when it doesn't parse, as the ink default).
pub(crate) fn hex_color(hex: &str) -> Hsla {
    let [r, g, b, a] = ruya_session::colors::to_rgba(hex, [1.0, 0.23, 0.19, 1.0]);
    Rgba { r, g, b, a }.into()
}

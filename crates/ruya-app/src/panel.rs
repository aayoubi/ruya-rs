//! The control panel (F1–F3): never takes focus, topmost, excluded from capture. Shows what is
//! shared, the presentation state, the audience preview, and the ways to start or switch a share.

use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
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
use crate::look::{self, Look};
use crate::model::{Ruya, ruya};
use crate::pickers::{self, Kind};

/// Panel width while sharing, and idle (C#: the idle buttons are narrower than the sharing card), DIPs.
const WIDTH: f32 = 340.0;
const IDLE_WIDTH: f32 = 260.0;
/// Padding (C#: 10, 10, 10, 12) and the gap between sections, DIPs.
const PAD: f32 = 10.0;
const PAD_BOTTOM: f32 = 12.0;
const GAP: f32 = 8.0;
/// A card's padding, DIPs.
const CARD_PAD: f32 = 8.0;
/// The audience preview's box, DIPs (16:9), filling the now-sharing card.
const PREVIEW_WIDTH: f32 = WIDTH - 2.0 * PAD - 2.0 * CARD_PAD - 2.0;
const PREVIEW: (f32, f32) = (PREVIEW_WIDTH, PREVIEW_WIDTH * 9.0 / 16.0);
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
    /// Scene thumbnails by file name (None: no file), reloaded when the model writes one.
    thumbs: std::collections::HashMap<String, Option<Arc<RenderImage>>>,
    thumbs_seq: usize,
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
        let width = if r.is_sharing() { WIDTH } else { IDLE_WIDTH };
        let (w, hh) = match mode {
            PanelMode::Strip => STRIP,
            PanelMode::Full => match self.content_height {
                Some(h) => (width, h),
                None => return,
            },
            PanelMode::Hidden => (width, self.content_height.unwrap_or(0.0)),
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
        // The full panel has Windows 11's rounded corners and shadow; the strip is square, flush
        // with the screen edge, and draws its own rounding on the left.
        let round = mode == PanelMode::Full;
        let changed_shape = previous.is_none_or(|(m, _)| (m == PanelMode::Full) != round);
        let edge = Look::of(cx).edge;
        outside_app(cx, move || {
            if changed_shape {
                crate::hwnd::corners(h, round, Some(edge));
            }
            set_visible_rect(h, at, size)
        });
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

    /// Loads the scenes' thumbnails (small files, read once each; again after one is written).
    fn sync_thumbs(&mut self, cx: &mut Context<Self>) {
        let r = self.ruya.read(cx);
        if r.thumbs_seq != self.thumbs_seq {
            self.thumbs_seq = r.thumbs_seq;
            self.thumbs.clear();
        }
        let paths: Vec<_> = r.settings.scenes.iter().filter_map(|sc| r.thumbnail_path(sc)).collect();
        for path in paths {
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            self.thumbs.entry(name).or_insert_with(|| crate::thumbnails::load(&path));
        }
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
        self.sync_thumbs(cx);
        let l = Look::of(cx);
        let r = self.ruya.read(cx);
        let keys = r.settings.hotkeys.clone();
        let sharing = r.is_sharing();

        // Header: the graphite pill with the dot logo and wordmark, then ? (⚙ while sharing: idle has
        // Settings at the foot) and ✕.
        let mut header_tools = Vec::new();
        if sharing {
            let compact = r.settings.compact_panel;
            let m = self.ruya.clone();
            header_tools.push(look::header_tool(
                &l,
                "compact",
                if compact { icons::CHEVRON_DOWN } else { icons::CHEVRON_UP },
                if compact { "Full panel: the preview and the tools" } else { "Compact panel: hide the preview and the tools" },
                move |_, _, cx| m.update(cx, |r, cx| r.toggle_compact(cx)),
            ));
        }
        header_tools.push(look::header_tool(&l, "help", icons::HELP, "Shortcuts", |_, _, cx| crate::help::toggle(cx)));
        if sharing {
            header_tools.push(look::header_tool(&l, "settings", icons::SETTINGS, "Settings", |_, _, cx| crate::settings::open(None, cx)));
        }
        let hide_tip =
            if sharing { format!("Shrink to the strip ({})", keys.show_panel) } else { format!("Hide Ruya ({})", keys.show_panel) };
        header_tools.push(look::header_tool(&l, "hide", icons::CLOSE, hide_tip, |_, _, cx| close_clicked(cx)));
        // --demo: the audience sees this panel.
        let demo = self.demo.then(|| {
            div()
                .px(px(6.))
                .rounded(px(4.))
                .border_1()
                .border_color(l.wordmark)
                .text_color(l.wordmark)
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .child("DEMO")
                .into_any_element()
        });
        let header = look::header_pill(&l, demo, header_tools);

        let notice = r.notice.clone().map(|n| {
            let id = SharedString::from(format!("notice-{}", n.text));
            look::arrive(self.notice(&l, n), id)
        });
        let share_tip = (sharing && r.share_tip).then(|| look::arrive(self.share_tip(&l), "share-tip"));
        let tour = r.tour_step.filter(|_| !sharing).map(|i| look::arrive(self.tour(&l, i), ("tour", i)));
        let now_sharing = sharing.then(|| self.now_sharing(&l, cx));
        let quick = self.quick_switch(&l, cx);
        let controls = if sharing { self.sharing_controls(&l, cx) } else { self.idle_actions(&l, cx) };
        let scenes = self.scenes(&l, cx);
        let content = v_flex()
            .w_full()
            .pt(px(PAD))
            .px(px(PAD))
            .pb(px(PAD_BOTTOM))
            .gap(px(GAP))
            .child(header)
            .children(tour)
            .children(share_tip)
            .children(now_sharing)
            .children(quick)
            .child(controls)
            .children(scenes)
            .children(notice)
            .child(self.measure(cx));
        div().size_full().overflow_hidden().bg(l.surface).text_color(l.text).text_size(px(13.)).child(content).into_any_element()
    }
}

impl Panel {
    /// The zero-height canvas after the content reports where it ends; the window is sized to that.
    fn measure(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity().downgrade();
        canvas(
            move |bounds, _, cx| {
                let height = f32::from(bounds.origin.y) - GAP + PAD_BOTTOM; // less the gap before it, plus padding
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
        .h(px(0.))
    }

    /// The reminder after a share starts: the meeting app must share Ruya's window (a new one
    /// each time mirroring starts). Show output brings it on screen to pick; ✕ dismisses.
    fn tour(&self, l: &Look, step: usize) -> Div {
        let (title, text) = ruya_core::tips::TOUR[step];
        let last = step + 1 == ruya_core::tips::TOUR.len();
        let (m1, m2) = (self.ruya.clone(), self.ruya.clone());
        let dots = h_flex().gap(px(4.)).children(
            (0..ruya_core::tips::TOUR.len())
                .map(|i| div().size(px(6.)).rounded_full().bg(if i == step { l.accent } else { l.accent.opacity(0.3) })),
        );
        v_flex()
            .gap(px(6.))
            .p(px(10.))
            .rounded(px(10.))
            .bg(l.accent.opacity(0.12))
            .border_1()
            .border_color(l.accent.opacity(0.45))
            .child(
                h_flex()
                    .items_center()
                    .child(look::caption(l, format!("Welcome · {} of {}", step + 1, ruya_core::tips::TOUR.len())).flex_1())
                    .child(dots),
            )
            .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .child(div().text_size(px(12.)).text_color(l.muted).child(text))
            .child(
                h_flex()
                    .gap(px(4.))
                    .child(
                        look::accent_pill(l, "tour-next", if last { "Done" } else { "Next" }, "The next tip", move |_, _, cx| {
                            m1.update(cx, |r, cx| r.tour_next(cx))
                        })
                        .h(px(26.)),
                    )
                    .when(!last, |d| {
                        d.child(
                            look::pill(
                                l,
                                "tour-skip",
                                None,
                                "Skip",
                                false,
                                "Skip the tour (Settings › General shows it again)",
                                move |_, _, cx| m2.update(cx, |r, cx| r.end_tour(cx)),
                            )
                            .h(px(26.)),
                        )
                    }),
            )
    }

    fn share_tip(&self, l: &Look) -> Div {
        let (m1, m2) = (self.ruya.clone(), self.ruya.clone());
        div()
            .flex()
            .gap(px(10.))
            .p(px(10.))
            .rounded(px(10.))
            .bg(l.accent.opacity(0.12))
            .border_1()
            .border_color(l.accent.opacity(0.45))
            .child(div().pt(px(1.)).text_color(l.accent).child(icons::sized(icons::SHOW_OUTPUT, 15.)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child("Now share Ruya's window"))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(l.muted)
                            .child("In Teams, choose Share, then the window “🟢\u{a0}Ruya\u{a0}Sharing\u{a0}Window”."),
                    )
                    .child(
                        h_flex()
                            .gap(px(4.))
                            .child(
                                look::accent_pill(
                                    l,
                                    "tip-show-output",
                                    "Show it",
                                    "Bring the window on screen, to find it easily",
                                    move |_, _, cx| {
                                        m1.update(cx, |r, cx| {
                                            if !r.session.output_shown() {
                                                r.toggle_output_shown(cx);
                                            }
                                        })
                                    },
                                )
                                .h(px(26.)),
                            )
                            .child(
                                look::pill(
                                    l,
                                    "tip-done",
                                    None,
                                    "Got it",
                                    false,
                                    "Hide this tip until the next share (Settings › General turns it off)",
                                    move |_, _, cx| m2.update(cx, |r, cx| r.dismiss_share_tip(cx)),
                                )
                                .h(px(26.)),
                            ),
                    ),
            )
    }

    /// A notice, with what it offers to do and ✕.
    fn notice(&self, l: &Look, n: crate::model::Notice) -> Div {
        let (m1, m2) = (self.ruya.clone(), self.ruya.clone());
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(10.))
            .pr(px(4.))
            .py(px(4.))
            .rounded(px(8.))
            .bg(l.stop_icon.opacity(0.13))
            .border_1()
            .border_color(l.stop_icon.opacity(0.35))
            .child(div().flex_1().min_w_0().text_size(px(12.)).child(n.text))
            .children(n.action.map(|a| {
                look::pill(l, "notice-action", None, a.label(), false, a.label(), move |_, _, cx| {
                    m1.update(cx, |r, cx| r.act_on_notice(cx))
                })
                .h(px(26.))
            }))
            .child(look::header_tool_plain(l, "notice-close", icons::CLOSE, "Dismiss", move |_, _, cx| {
                m2.update(cx, |r, cx| r.dismiss_notice(cx))
            }))
    }

    /// Idle (C#: `_idle`): Mirror region (the primary action), Mirror window with ▾ for the list,
    /// Mirror screen, and Settings as a quiet footer.
    fn idle_actions(&self, l: &Look, cx: &App) -> Div {
        let r = self.ruya.read(cx);
        let monitors: Vec<_> = r.session.backend().monitors().iter().map(|m| m.bounds).collect();
        let screens = screen_choices(&monitors, None);
        let only = (screens.len() == 1).then(|| screens[0].bounds);
        let m = self.ruya.clone();
        v_flex()
            .gap(px(6.))
            .child(look::primary(l, "region", icons::REGION, "Mirror region", "Mirror a region you drag", |_, _, cx| {
                pickers::open(Kind::Region, cx)
            }))
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(
                        look::card_button(l, "window", icons::WINDOW, Some("Mirror window"), "Mirror a window you click", |_, _, cx| {
                            pickers::open(Kind::Window, cx)
                        })
                        .flex_1(),
                    )
                    .child(look::card_button(l, "list", icons::CHEVRON_DOWN, None, "Pick a window or screen from a list", |_, _, cx| {
                        crate::list::toggle(cx)
                    })),
            )
            .child(look::card_button(
                l,
                "screen",
                icons::MONITOR,
                Some("Mirror screen"),
                if only.is_some() { "Mirror the whole screen" } else { "Mirror a whole screen: pick which" },
                move |_, _, cx| match only {
                    Some(bounds) => m.update(cx, |r, cx| r.share_screen(bounds, cx)),
                    None => crate::menu::open_here(crate::menu::Source::Screens, cx),
                },
            ))
            .child(look::rule(l).my(px(2.)))
            .child(look::pill(l, "settings", Some(icons::SETTINGS), "Settings", false, "Settings", |_, _, cx| {
                crate::settings::open(None, cx)
            }))
    }

    /// What the audience sees (C#: the now-sharing card): the preview, then the share's kind, its
    /// name and the state badge.
    fn now_sharing(&self, l: &Look, cx: &App) -> Div {
        let r = self.ruya.read(cx);
        let monitors: Vec<_> = r.session.backend().monitors().iter().map(|m| m.bounds).collect();
        let window = r.session.target().and_then(|t| match t {
            ruya_session::CaptureTarget::Window(w) => Some(w.hwnd),
            _ => None,
        });
        let glyph = match r.session.target() {
            Some(ruya_session::CaptureTarget::Window(_)) => icons::WINDOW,
            Some(ruya_session::CaptureTarget::Region(t)) if monitors.contains(&t.region) => icons::MONITOR,
            Some(ruya_session::CaptureTarget::Tiled(_)) => icons::TILES,
            _ => icons::REGION,
        };
        let elapsed = ruya_core::tips::format_elapsed(r.sharing_since.map_or(0, |t| t.elapsed().as_secs()));
        let (badge, dot) = match r.state() {
            PresentationState::Live => ("LIVE", true),
            PresentationState::Frozen => ("FROZEN", false),
            PresentationState::Covered => ("COVERED", false),
        };
        let output_shown = r.session.output_shown();
        let m = self.ruya.clone();
        let preview = (r.session.preview_enabled() && !r.settings.compact_panel).then(|| {
            let edge = l.accent;
            div()
                .id("preview")
                .role(Role::Button)
                .aria_label("What the audience sees")
                .w(px(PREVIEW.0))
                .h(px(PREVIEW.1))
                .rounded(px(8.))
                .overflow_hidden()
                .bg(l.surface)
                .border_1()
                .border_color(l.card)
                .hover(move |s| s.border_color(edge))
                .tooltip(move |window, cx| {
                    let tip = if output_shown {
                        "What the audience sees · click to park the window off-screen again"
                    } else {
                        "What the audience sees · click to bring the shared window on screen"
                    };
                    gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
                })
                .on_click(move |_, _, cx| m.update(cx, |r, cx| r.toggle_output_shown(cx)))
                .children(self.preview.clone().map(|i| img(ImageSource::Render(i)).size_full().object_fit(ObjectFit::Contain)))
        });
        let can_save = !r.is_tiled_share();
        let m = self.ruya.clone();
        let save = can_save.then(|| {
            look::pill(
                l,
                "save-scene",
                Some(icons::ADD),
                "Save scene",
                false,
                "Remember what you are sharing now, as a scene",
                move |_, _, cx| m.update(cx, |r, cx| r.save_scene(cx)),
            )
            .h(px(22.))
            .px(px(8.))
            .text_size(px(11.))
        });
        let caption = h_flex().items_center().child(look::caption(l, "Mirroring").flex_1()).children(save);
        look::card(l).p(px(CARD_PAD)).flex().flex_col().gap(px(6.)).child(caption).children(preview).child(
            h_flex()
                .gap(px(8.))
                .items_center()
                .child(div().text_color(l.muted).child(crate::app_icons::element(window, glyph, 16., cx)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(r.sharing_line().unwrap_or_default()),
                )
                .child(look::badge(l, format!("{badge} · {elapsed}"), dot)),
        )
    }

    /// Quick switch (C#: `_quickSection`): the tiled set, then the ticked windows and screens; Follow
    /// me ⇄ on the caption row while a window is ticked.
    fn quick_switch(&self, l: &Look, cx: &App) -> Option<Div> {
        let r = self.ruya.read(cx);
        let model = self.ruya.clone();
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
            look::chip(
                l,
                "tiled-chip",
                Some(icons::sized(icons::TILES, 11.).into_any_element()),
                format!("Tiled ({})", windows.len()),
                tiled,
                tip,
                move |_, _, cx| m1.update(cx, |r, cx| r.tile(windows.clone(), cx)),
            )
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                cx.stop_propagation();
                m2.update(cx, |r, cx| r.forget_tiles(cx));
            })
        });
        if tiled_chip.is_none() && chips.is_empty() {
            return None;
        }
        let follow_me = r.quick.items().iter().any(|i| matches!(i, SwitchItem::Window(_))).then(|| {
            let m = model.clone();
            look::tool(
                l,
                "follow-me",
                icons::FOLLOW_ME,
                "Follow me",
                r.settings.follow_me,
                "Follow me: switch to a ticked window when you click or Alt+Tab into it",
                move |_, _, cx| m.update(cx, |r, cx| r.toggle_follow_me(cx)),
            )
            .size(px(24.))
        });
        let row = h_flex().flex_wrap().gap(px(5.)).children(tiled_chip).children(chips.into_iter().enumerate().map(
            |(i, (item, label, shared))| {
                let m = model.clone();
                let icon = match item {
                    SwitchItem::Window(w) => crate::app_icons::element(Some(w), icons::WINDOW, 14., cx),
                    SwitchItem::Screen(_) => icons::sized(icons::MONITOR, 11.).into_any_element(),
                };
                let m2 = model.clone();
                let ghost = Ghost::new(l, label.clone());
                let accent = l.accent;
                look::chip(l, ("chip", i), Some(icon), label, shared, "Quick switch · drag to reorder", move |_, _, cx| {
                    m.update(cx, |r, cx| r.switch_to(item, cx))
                })
                .on_drag(ChipDrag(i), move |_, _, _, cx| cx.new(|_| ghost.clone()))
                .drag_over::<ChipDrag>(move |s, _, _, _| s.border_color(accent))
                .on_drop(move |d: &ChipDrag, _, cx| m2.update(cx, |r, cx| r.move_chip(d.0, i, cx)))
            },
        ));
        Some(
            v_flex()
                .gap(px(4.))
                .child(h_flex().h(px(24.)).items_center().child(look::caption(l, "Quick switch").flex_1()).children(follow_me))
                .child(row),
        )
    }

    /// While sharing (C#: `_sharing`): Live / Frozen / Covered, the tool card, the actions and the
    /// state hotkeys.
    fn sharing_controls(&self, l: &Look, cx: &App) -> Div {
        let r = self.ruya.read(cx);
        let keys = r.settings.hotkeys.clone();
        let state = r.state();
        let model = self.ruya.clone();

        // The lit Frozen or Covered turns itself off, as its hotkey does; Live always goes live.
        let segment = |id: &'static str, s: PresentationState, tip: String| {
            let m = model.clone();
            look::segment(l, id, state_icon(s), state_name(s), state == s, tip, move |_, _, cx| {
                m.update(cx, |r, cx| match s {
                    PresentationState::Live => r.set_state(s, cx),
                    PresentationState::Frozen => r.toggle(StateToggle::Freeze, cx),
                    PresentationState::Covered => r.toggle(StateToggle::Cover, cx),
                })
            })
        };
        let states = h_flex()
            .gap(px(4.))
            .child(segment("live", PresentationState::Live, "The audience sees what you share".into()))
            .child(segment("frozen", PresentationState::Frozen, format!("Hold the last picture ({})", keys.toggle_freeze)))
            .child(segment("covered", PresentationState::Covered, format!("Show the placeholder ({})", keys.toggle_cover)));

        // The tools, ordered like their default hotkeys (C#: the tool card), then switching.
        let tool = |id: &'static str, icon: &'static str, name: &str, on: bool, tip: String| {
            let m = model.clone();
            look::tool(l, id, icon, name.to_string(), on, format!("{name}: {tip}"), move |_, _, cx| m.update(cx, |r, cx| r.tool(id, cx)))
        };
        let ink = hex_color(&r.settings.ink_color);
        let hover = l.hover;
        let swatch = div()
            .id("ink-swatch")
            .role(Role::Button)
            .aria_label("Ink colour")
            .size(px(look::TOOL))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded_full()
            .when(crate::colour::is_open(), |d| d.bg(hover))
            .hover(move |s| s.bg(hover))
            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Ink colour").build(window, cx))
            .on_click(|_, _, cx| crate::colour::toggle(cx))
            .child(div().size(px(14.)).rounded_full().border_1().border_color(l.edge).bg(ink));
        let can_fit = matches!(r.session.target(), Some(ruya_session::CaptureTarget::Region(_)));
        let rule = || div().w(px(1.)).h(px(18.)).mx(px(4.)).bg(l.edge);
        let verb = "Switch to";
        let tools = look::card(l)
            .p(px(4.))
            .flex()
            .flex_wrap()
            .items_center()
            .child(tool("zoom", icons::ZOOM, "Zoom", r.session.zoom_on(), format!("magnify around the pointer ({})", keys.zoom)))
            .child(tool(
                "draw",
                icons::DRAW,
                "Draw",
                r.session.draw_on(),
                format!("then drag; Ctrl, Shift, Alt for shapes ({})", keys.draw),
            ))
            .child(swatch)
            .child(tool(
                "spotlight",
                icons::SPOTLIGHT,
                "Spotlight",
                r.session.spotlight_on(),
                format!("dim everything but the pointer ({})", keys.spotlight),
            ))
            .child(tool(
                "redact",
                icons::REDACT,
                "Redact",
                r.session.redact_on(),
                format!("then drag over what must be blurred ({})", keys.redact),
            ))
            .child(rule())
            .when(can_fit, |d| {
                d.child(tool(
                    "fitToWindow",
                    icons::FIT,
                    "Fit",
                    false,
                    format!("fit the region to the window under it ({})", keys.fit_to_window),
                ))
            })
            // Follow app (A10): a region inside one window follows that window; a window share goes
            // back to a fixed region (C#: RefreshFollow).
            .children(follow_button(l, r, &model))
            .child(rule())
            .child(look::tool(l, "region", icons::REGION, "Switch to a region", false, format!("{verb} a region you drag"), |_, _, cx| {
                pickers::open(Kind::Region, cx)
            }))
            .child(look::tool(l, "window", icons::WINDOW, "Switch to a window", false, format!("{verb} a window you click"), |_, _, cx| {
                pickers::open(Kind::Window, cx)
            }))
            .child(look::tool(
                l,
                "list",
                icons::WINDOWS,
                "Window list",
                crate::list::is_open(),
                format!("{verb} a window or screen from a list; tick them for quick switching"),
                |_, _, cx| crate::list::toggle(cx),
            ));

        let output_shown = r.session.output_shown();
        let (m1, m2, m3) = (model.clone(), model.clone(), model.clone());
        let actions = h_flex()
            .gap(px(2.))
            .child(look::pill(l, "clear-ink", Some(icons::CLEAR_INK), "Clear ink", false, format!("Remove all drawings ({})", keys.clear_ink), move |_, _, cx| {
                m3.update(cx, |r, cx| r.tool("clearInk", cx))
            }))
            .child(look::pill(
                l,
                "show-output",
                Some(icons::SHOW_OUTPUT),
                if output_shown { "Hide output" } else { "Show output" },
                output_shown,
                "The window your meeting app shares. It is kept off-screen, where the meeting app still captures it.\nShow it to pick it in the meeting app or to see what the audience gets.",
                move |_, _, cx| m1.update(cx, |r, cx| r.toggle_output_shown(cx)),
            ))
            .child(div().flex_1())
            .child(look::stop(l, "Stop mirroring", move |_, _, cx| m2.update(cx, |r, cx| r.stop(cx))));
        // The state hotkeys, for the first few shares (then the tooltips have them).
        let hint = r.show_hint.then(|| {
            div()
                .text_size(px(11.))
                .text_color(l.muted)
                .pl(px(2.))
                .child(format!("{} freeze · {} hide", keys.toggle_freeze, keys.toggle_cover))
        });
        v_flex().gap(px(GAP)).child(states).when(!r.settings.compact_panel, |d| d.child(tools)).child(actions).children(hint)
    }

    /// Scenes (C#: `_scenesSection`): one chip each, once there are some (Save scene is on the
    /// Mirroring card).
    fn scenes(&self, l: &Look, cx: &App) -> Option<Div> {
        let r = self.ruya.read(cx);
        let names: Vec<String> = r.settings.scenes.iter().enumerate().map(|(i, sc)| format!("{} {}", i + 1, sc.name)).collect();
        if names.is_empty() {
            return None;
        }
        let active = r.active_scene();
        let model = self.ruya.clone();
        let thumbs: Vec<Option<Arc<RenderImage>>> = r
            .settings
            .scenes
            .iter()
            .map(|sc| {
                let name = r.thumbnail_path(sc)?.file_name()?.to_string_lossy().to_string();
                self.thumbs.get(&name).cloned().flatten()
            })
            .collect();
        let row = h_flex().flex_wrap().gap(px(5.)).children(names.into_iter().zip(thumbs).enumerate().map(|(i, (label, thumb))| {
            let (m, m2) = (model.clone(), model.clone());
            let ghost = Ghost::new(l, label.clone());
            let accent = l.accent;
            let icon = thumb.map(|t| {
                div()
                    .w(px(28.))
                    .h(px(16.))
                    .rounded(px(3.))
                    .overflow_hidden()
                    .child(img(ImageSource::Render(t)).size_full().object_fit(ObjectFit::Cover))
                    .into_any_element()
            });
            look::chip(
                l,
                ("scene", i),
                icon,
                label,
                active == Some(i),
                format!("Share this scene (Alt+Shift+{}) · drag to reorder", i + 1),
                move |_, _, cx| m.update(cx, |r, cx| r.activate_scene(i, cx)),
            )
            .pl(px(6.))
            .on_drag(SceneDrag(i), move |_, _, _, cx| cx.new(|_| ghost.clone()))
            .drag_over::<SceneDrag>(move |s, _, _, _| s.border_color(accent))
            .on_drop(move |d: &SceneDrag, _, cx| m2.update(cx, |r, cx| r.move_scene(d.0, i, cx)))
        }));
        Some(v_flex().gap(px(4.)).child(look::caption(l, "Scenes")).child(row))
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
            .id("strip")
            .size_full()
            .items_center()
            .py(px(STRIP_PAD))
            // C#: the strip's menu, "Hide Ruya" (the tray icon brings it back).
            .on_mouse_down(MouseButton::Right, |_, _, cx| crate::menu::open_here(crate::menu::Source::Strip, cx))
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
/// A quick-switch chip being dragged, by its index.
struct ChipDrag(usize);
/// A scene chip being dragged, by its index.
struct SceneDrag(usize);

/// What follows the pointer while a chip is dragged.
#[derive(Clone)]
struct Ghost {
    label: SharedString,
    bg: Hsla,
    edge: Hsla,
    text: Hsla,
}

impl Ghost {
    fn new(l: &Look, label: impl Into<SharedString>) -> Self {
        Self { label: label.into(), bg: l.card, edge: l.accent, text: l.text }
    }
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(px(26.))
            .px(px(10.))
            .flex()
            .items_center()
            .rounded(px(13.))
            .border_1()
            .border_color(self.edge)
            .bg(self.bg)
            .text_color(self.text)
            .text_size(px(12.))
            .opacity(0.9)
            .child(self.label.clone())
    }
}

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

fn follow_button(l: &Look, r: &Ruya, model: &Entity<Ruya>) -> Option<Stateful<Div>> {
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
    let state = if !enabled { look::ToolState::Disabled } else { lit.into() };
    Some(look::tool(l, "follow-app", icons::FOLLOW, "Follow app", state, tip, move |_, _, cx| {
        m.update(cx, |r, cx| r.toggle_follow_app(cx))
    }))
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
                thumbs: Default::default(),
                thumbs_seq: usize::MAX,
                _observe: observe,
            }
        });
        // The badge's clock: once a second while the full panel shows a share.
        let p = panel.clone();
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                cx.update(|cx| {
                    p.update(cx, |p, cx| {
                        let r = p.ruya.read(cx);
                        if r.is_sharing() && r.panel_mode == PanelMode::Full {
                            cx.notify();
                        }
                    })
                });
            }
        })
        .detach();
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

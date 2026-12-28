//! Settings (G1–G5; C#: `SettingsWindow`): a normal window with a section sidebar on Mica. It
//! edits a [`SettingsDraft`]; Save stays disabled while a hotkey box or the Covered file has a
//! problem, and applies the result to the running session at once. Opened from the panel it stays
//! above the panel (which is topmost).

use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::theme::Theme;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ruya_core::ink::InkPalette;
use ruya_core::input::owned_hotkeys;
use ruya_core::scenes::{SceneKind, app_name};
use ruya_core::settings::PlaceholderKind;
use ruya_core::settings::draft::{
    COVER_KINDS, DIM_RANGE, HOTKEY_ROWS, RADIUS_RANGE, SECTIONS, SettingsDraft, Validation, ZOOM_RANGE, chord_from_key,
};
use ruya_win::shell::file_dialog;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowPos};

use crate::hwnd::outside_app;
use crate::icons;
use crate::model::{Ruya, ruya};
use crate::panel::hex_color;

const WIDTH: f32 = 780.0;
const HEIGHT: f32 = 580.0;
const MONO: &str = "Cascadia Mono";

static SETTINGS: AtomicIsize = AtomicIsize::new(0);

thread_local! {
    static VIEW: RefCell<Option<(AnyWindowHandle, WeakEntity<SettingsView>)>> = const { RefCell::new(None) };
}

pub fn hwnd() -> Option<HWND> {
    let h = SETTINGS.load(Ordering::SeqCst);
    (h != 0).then_some(HWND(h as *mut _))
}

/// Opens Settings on `section` (an index into [`SECTIONS`]; None: Shortcuts, as in C#), or brings
/// the open one forward.
pub fn open(section: Option<usize>, cx: &mut App) {
    open_with(section, true, cx);
}

/// `activate: false` (the self-test) shows it without taking the foreground.
pub fn open_with(section: Option<usize>, activate: bool, cx: &mut App) {
    if let Some(h) = hwnd() {
        if let Some(i) = section {
            with_view(cx, |v, cx| {
                v.section = i;
                cx.notify();
            });
        }
        if activate {
            outside_app(cx, move || unsafe {
                let _ = SetForegroundWindow(h);
            });
        }
        return;
    }
    let topmost = crate::panel::is_visible();
    let model = ruya(cx);
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions { title: Some("Ruya settings".into()), appears_transparent: false, traffic_light_position: None }),
        window_background: WindowBackgroundAppearance::MicaBackdrop,
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(WIDTH), px(HEIGHT)), cx))),
        is_resizable: false,
        focus: activate,
        show: true,
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        if let Some(h) = crate::hwnd::hwnd_of(window) {
            SETTINGS.store(h.0 as isize, Ordering::SeqCst);
            if topmost {
                outside_app(cx, move || unsafe {
                    let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                });
            }
        }
        window.set_window_title("Ruya settings");
        let view = cx.new(|cx| SettingsView::new(model, section.unwrap_or(1), window, cx));
        let handle = window.window_handle();
        let weak = view.downgrade();
        VIEW.with(|v| *v.borrow_mut() = Some((handle, weak)));
        view
    })
    .detach();
}

/// Runs `f` on the open Settings with its window (self-test).
pub fn with_window<R>(cx: &mut App, f: impl FnOnce(&mut SettingsView, &mut Window, &mut Context<SettingsView>) -> R) -> Option<R> {
    let (handle, view) = VIEW.with(|v| v.borrow().clone())?;
    let view = view.upgrade()?;
    handle.update(cx, |_, window, cx| view.update(cx, |v, cx| f(v, window, cx))).ok()
}

/// Runs `f` on the open Settings (self-test and `open`).
pub fn with_view<R>(cx: &mut App, f: impl FnOnce(&mut SettingsView, &mut Context<SettingsView>) -> R) -> Option<R> {
    let view = VIEW.with(|v| v.borrow().as_ref().map(|(_, w)| w.clone()))?;
    view.update(cx, f).ok()
}

/// "#rrggbb" or "rrggbb" as "#RRGGBB"; None for anything else.
fn normal_hex(text: &str) -> Option<String> {
    let t = text.trim().trim_start_matches('#');
    (t.len() == 6 && t.bytes().all(|b| b.is_ascii_hexdigit())).then(|| format!("#{}", t.to_ascii_uppercase()))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Colour {
    Ink,
    Live,
    Frozen,
    Covered,
}

pub struct SettingsView {
    ruya: Entity<Ruya>,
    draft: SettingsDraft,
    validation: Validation,
    pub section: usize,
    hotkey_focus: Vec<FocusHandle>,
    message: Entity<InputState>,
    path: Entity<InputState>,
    colours: Vec<(Colour, Entity<InputState>)>,
    scene_names: Vec<Entity<InputState>>,
    /// Apps with a window open when Settings opened (the Hidden apps page offers them).
    running_apps: Vec<(String, ruya_core::window::WindowId)>,
    ink_width: Entity<SliderState>,
    radius: Entity<SliderState>,
    dim: Entity<SliderState>,
    zoom: Entity<SliderState>,
    _subscriptions: Vec<Subscription>,
    scene_subscriptions: Vec<Subscription>,
}

impl Drop for SettingsView {
    fn drop(&mut self) {
        SETTINGS.store(0, Ordering::SeqCst);
    }
}

impl SettingsView {
    fn new(ruya: Entity<Ruya>, section: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let draft = SettingsDraft::new(&ruya.read(cx).settings);
        let text = |value: &str, window: &mut Window, cx: &mut Context<Self>| {
            let value = value.to_string();
            cx.new(|cx| InputState::new(window, cx).default_value(value))
        };
        let message = text(&draft.message, window, cx);
        let path = text(&draft.path, window, cx);
        let colours: Vec<(Colour, Entity<InputState>)> = [
            (Colour::Ink, draft.ink_color.clone()),
            (Colour::Live, draft.live.clone()),
            (Colour::Frozen, draft.frozen.clone()),
            (Colour::Covered, draft.covered.clone()),
        ]
        .into_iter()
        .map(|(c, v)| (c, text(&v, window, cx)))
        .collect();
        let slider = |min: f32, max: f32, step: f32, value: f32, cx: &mut Context<Self>| {
            cx.new(|_| SliderState::new().min(min).max(max).step(step).default_value(value.clamp(min, max)))
        };
        let ink_width = slider(
            ruya_core::settings::AppSettings::MIN_INK_WIDTH,
            ruya_core::settings::AppSettings::MAX_INK_WIDTH,
            1.0,
            draft.ink_width,
            cx,
        );
        let radius = slider(RADIUS_RANGE.0, RADIUS_RANGE.1, 10.0, draft.radius, cx);
        let dim = slider(DIM_RANGE.0, DIM_RANGE.1, 5.0, draft.dim, cx);
        let zoom = slider(ZOOM_RANGE.0, ZOOM_RANGE.1, 0.5, draft.zoom, cx);

        let mut subs = vec![
            cx.subscribe(&message, |this: &mut Self, input, e: &InputEvent, cx| {
                if let InputEvent::Change = e {
                    this.draft.message = input.read(cx).value().to_string();
                }
            }),
            cx.subscribe(&path, |this: &mut Self, input, e: &InputEvent, cx| {
                if let InputEvent::Change = e {
                    this.draft.path = input.read(cx).value().trim().trim_matches('"').to_string();
                    this.revalidate(cx);
                    cx.notify();
                }
            }),
        ];
        for (which, input) in &colours {
            let which = *which;
            subs.push(cx.subscribe_in(input, window, move |this: &mut Self, input, e: &InputEvent, window, cx| match e {
                InputEvent::Change => {
                    if let Some(hex) = normal_hex(&input.read(cx).value()) {
                        *this.colour_mut(which) = hex;
                        cx.notify();
                    }
                }
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    let now = this.colour_mut(which).clone();
                    input.update(cx, |s, cx| s.set_value(now, window, cx)); // anything invalid is put back
                }
                _ => {}
            }));
        }
        let on_slider = |field: fn(&mut SettingsDraft) -> &mut f32| {
            move |this: &mut Self, _: Entity<SliderState>, e: &SliderEvent, cx: &mut Context<Self>| {
                let (SliderEvent::Change(v) | SliderEvent::Release(v)) = e;
                *field(&mut this.draft) = v.start();
                cx.notify();
            }
        };
        subs.push(cx.subscribe(&ink_width, on_slider(|d| &mut d.ink_width)));
        subs.push(cx.subscribe(&radius, on_slider(|d| &mut d.radius)));
        subs.push(cx.subscribe(&dim, on_slider(|d| &mut d.dim)));
        subs.push(cx.subscribe(&zoom, on_slider(|d| &mut d.zoom)));

        let hotkey_focus = HOTKEY_ROWS.iter().map(|_| cx.focus_handle()).collect();
        let mut view = Self {
            ruya,
            validation: Validation { hotkey_errors: Vec::new(), file_ok: true, can_save: true },
            draft,
            section: section.min(SECTIONS.len() - 1),
            hotkey_focus,
            message,
            path,
            colours,
            scene_names: Vec::new(),
            running_apps: running_apps(),
            ink_width,
            radius,
            dim,
            zoom,
            _subscriptions: subs,
            scene_subscriptions: Vec::new(),
        };
        view.rebuild_scenes(window, cx);
        view.revalidate(cx);
        view
    }

    fn colour_mut(&mut self, which: Colour) -> &mut String {
        match which {
            Colour::Ink => &mut self.draft.ink_color,
            Colour::Live => &mut self.draft.live,
            Colour::Frozen => &mut self.draft.frozen,
            Colour::Covered => &mut self.draft.covered,
        }
    }

    fn revalidate(&mut self, cx: &App) {
        let r = self.ruya.read(cx);
        let owns = owned_hotkeys(&r.settings.hotkeys, r.is_sharing());
        self.validation =
            self.draft.validate(owns, |_, chord| ruya_win::input::is_taken(chord), |p| !p.is_empty() && std::path::Path::new(p).is_file());
    }

    pub fn can_save(&self) -> bool {
        self.validation.can_save
    }

    /// Edits the draft as the controls would (self-test), then checks it again.
    pub fn edit(&mut self, f: impl FnOnce(&mut SettingsDraft), cx: &mut Context<Self>) {
        f(&mut self.draft);
        self.revalidate(cx);
        cx.notify();
    }

    /// Save, as the button does (it is disabled while `can_save` is false).
    pub fn press_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save(window, cx);
    }

    pub fn hotkey(&self, id: &str) -> String {
        self.draft.hotkey(id).to_string()
    }

    pub fn hotkey_errors(&self) -> Vec<(String, String)> {
        self.validation.hotkey_errors.iter().filter(|(_, e)| !e.is_empty()).cloned().collect()
    }

    fn rebuild_scenes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scene_names.clear();
        self.scene_subscriptions.clear();
        for (i, scene) in self.draft.scenes.iter().enumerate() {
            let name = scene.name.clone();
            let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
            self.scene_subscriptions.push(cx.subscribe(&input, move |this: &mut Self, input, e: &InputEvent, cx| {
                if let InputEvent::Change = e {
                    let name = input.read(cx).value().to_string();
                    this.draft.rename_scene(i, name);
                }
            }));
            self.scene_names.push(input);
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.revalidate(cx);
        if !self.validation.can_save {
            cx.notify();
            return;
        }
        let settings = self.draft.build();
        self.ruya.update(cx, |r, cx| r.save_settings(settings, cx));
        VIEW.with(|v| v.borrow_mut().take());
        window.remove_window();
    }

    pub fn cancel(&mut self, window: &mut Window) {
        VIEW.with(|v| v.borrow_mut().take());
        window.remove_window();
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let video = self.draft.kind == PlaceholderKind::Video;
        let (title, filter) = if video {
            ("Choose a video", ("Video", "*.mp4;*.wmv;*.mov"))
        } else {
            ("Choose a picture", ("Image", "*.png;*.jpg;*.jpeg;*.bmp"))
        };
        let rx = file_dialog::open_file_async(hwnd(), title, filter, &self.draft.path);
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Some(p)) = rx.recv().await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.path.update(cx, |s, cx| s.set_value(p.clone(), window, cx));
                    this.draft.path = p;
                    this.revalidate(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ---- pages ----

    fn general(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let preview =
            Switch::new("audience-preview").checked(self.draft.audience_preview).on_click(cx.listener(|this, on: &bool, _, cx| {
                this.draft.audience_preview = *on;
                cx.notify();
            }));
        let follow = Switch::new("follow-me").checked(self.draft.follow_me).on_click(cx.listener(|this, on: &bool, _, cx| {
            this.draft.follow_me = *on;
            cx.notify();
        }));
        let remind = Switch::new("share-reminder").checked(self.draft.share_reminder).on_click(cx.listener(|this, on: &bool, _, cx| {
            this.draft.share_reminder = *on;
            cx.notify();
        }));
        let compact = Switch::new("compact-panel").checked(self.draft.compact_panel).on_click(cx.listener(|this, on: &bool, _, cx| {
            this.draft.compact_panel = *on;
            cx.notify();
        }));
        let tour = Button::new("show-tour").small().label("Show").on_click(|_, _, cx| {
            crate::model::ruya(cx).update(cx, |r, cx| r.restart_tour(cx));
            crate::panel::show(cx);
        });
        let teams = Switch::new("teams-suggestion").checked(self.draft.teams_suggestion).on_click(cx.listener(|this, on: &bool, _, cx| {
            this.draft.teams_suggestion = *on;
            cx.notify();
        }));
        page(
            t,
            "General",
            "How the panel behaves while you share.",
            vec![
                card(
                    t,
                    vec![
                        toggle_row(
                            t,
                            icons::PREVIEW,
                            "Audience preview",
                            "A live picture of what the audience sees, in the panel while sharing",
                            preview,
                        ),
                        toggle_row(
                            t,
                            icons::FOLLOW_ME,
                            "Follow me",
                            "While sharing, switch to a quick-switch window when you click or Alt+Tab into it",
                            follow,
                        ),
                        toggle_row(
                            t,
                            icons::CHEVRON_UP,
                            "Compact panel while sharing",
                            "No preview and no tool card: the states, the chips and Stop (the ˄ in the panel's header switches)",
                            compact,
                        ),
                        toggle_row(t, icons::HELP, "Welcome tour", "Three tips on the panel, for when you're not sharing", tour),
                    ],
                ),
                header("Reminders"),
                card(
                    t,
                    vec![
                        toggle_row(
                            t,
                            icons::BELL,
                            "Remind me to share Ruya's window",
                            "When mirroring starts: a notification and a tip on the panel to share “🟢\u{a0}Ruya\u{a0}Sharing\u{a0}Window” in Teams",
                            remind,
                        ),
                        toggle_row(
                            t,
                            icons::PEOPLE,
                            "Suggest Ruya when Teams starts",
                            "A notification to mirror what you'll present, when Teams opens and you aren't mirroring",
                            teams,
                        ),
                    ],
                ),
            ],
        )
    }

    fn shortcuts(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let rows = HOTKEY_ROWS
            .iter()
            .enumerate()
            .map(|(i, (id, label, hint))| row(t, label, Some(hint), self.hotkey_box(i, id, t, window, cx)))
            .collect();
        page(
            t,
            "Shortcuts",
            "Click a box and press the new key combination. Show / hide Ruya works any time; the rest while you share.",
            vec![card(t, rows), card(t, vec![irow(t, icons::SCENES, "Switch scene", Some("Scenes 1 to 9"), chip(t, "Alt+Shift+1 … 9"))])],
        )
    }

    fn hotkey_box(&self, i: usize, id: &'static str, t: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let focus = self.hotkey_focus[i].clone();
        let focused = focus.is_focused(window);
        let error = self.validation.hotkey_error(id).to_string();
        let edge = if focused {
            t.ring
        } else if error.is_empty() {
            t.border
        } else {
            t.danger
        };
        let f = focus.clone();
        h_flex()
            .gap_2()
            .child(
                div()
                    .id(("hotkey", i))
                    .track_focus(&focus)
                    .w(px(190.))
                    .h(px(28.))
                    .px_2()
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(edge)
                    .bg(t.popover)
                    .font_family(MONO)
                    .text_sm()
                    .cursor_text()
                    .child(self.draft.hotkey(id).to_string())
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&f, cx))
                    .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                        let k = &e.keystroke;
                        let m = &k.modifiers;
                        if let Some(text) = chord_from_key(&k.key, m.control, m.alt, m.shift, m.platform) {
                            this.draft.set_hotkey(id, text);
                            this.revalidate(cx);
                            cx.stop_propagation();
                            cx.notify();
                        }
                    })),
            )
            .child(div().text_xs().text_color(t.danger).child(error))
            .into_any_element()
    }

    fn drawing(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let draw = self.ruya.read(cx).settings.hotkeys.draw.clone();
        let width = self.draft.ink_width;
        let shapes = h_flex().gap_1().child(chip(t, "Ctrl rectangle")).child(chip(t, "Shift line")).child(chip(t, "Alt circle"));
        let presets = h_flex().gap_1().children(InkPalette::COLOURS.iter().map(|c| {
            let hex = c.hex;
            div()
                .id(SharedString::from(format!("preset-{hex}")))
                .size(px(16.))
                .rounded_full()
                .border_1()
                .border_color(t.border)
                .bg(hex_color(hex))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| this.set_colour(Colour::Ink, hex, window, cx)))
        }));
        let preview = div()
            .w(px(56.))
            .h(px(24.))
            .flex()
            .items_center()
            .child(div().w_full().h(px(width)).rounded_full().bg(hex_color(&self.draft.ink_color)));
        page(
            t,
            "Drawing",
            &format!("{draw} turns drawing on and off; then drag over the shared area."),
            vec![
                card(
                    t,
                    vec![
                        irow(t, icons::DRAW, "Shapes", Some("Hold while you start dragging"), shapes),
                        irow(t, icons::PALETTE, "Colour", None, h_flex().gap_3().child(self.colour_box(Colour::Ink, t)).child(presets)),
                        row(
                            t,
                            "Width",
                            None,
                            h_flex()
                                .gap_3()
                                .child(div().w(px(170.)).child(Slider::new(&self.ink_width)))
                                .child(muted(t, format!("{width:.0} px")).w(px(48.)))
                                .child(preview),
                        ),
                    ],
                ),
                note(t, "With no key held you draw freehand. The app underneath gets no clicks while drawing is on."),
            ],
        )
    }

    fn set_colour(&mut self, which: Colour, hex: &str, window: &mut Window, cx: &mut Context<Self>) {
        *self.colour_mut(which) = hex.to_string();
        if let Some((_, input)) = self.colours.iter().find(|(c, _)| *c == which) {
            let hex = hex.to_string();
            input.update(cx, |s, cx| s.set_value(hex, window, cx));
        }
        cx.notify();
    }

    fn colour_box(&self, which: Colour, t: &Theme) -> AnyElement {
        let value = match which {
            Colour::Ink => &self.draft.ink_color,
            Colour::Live => &self.draft.live,
            Colour::Frozen => &self.draft.frozen,
            Colour::Covered => &self.draft.covered,
        };
        let input = &self.colours.iter().find(|(c, _)| *c == which).expect("every colour has a box").1;
        h_flex()
            .gap_2()
            .child(div().size(px(22.)).rounded(px(6.)).border_1().border_color(t.border).bg(hex_color(value)))
            .child(div().w(px(100.)).font_family(MONO).child(Input::new(input).small()))
            .into_any_element()
    }

    fn effects(&self, t: &Theme) -> AnyElement {
        let slider = |s: &Entity<SliderState>, value: String| {
            h_flex().gap_3().child(div().w(px(220.)).child(Slider::new(s))).child(muted(t, value).w(px(54.)))
        };
        page(
            t,
            "Spotlight & zoom",
            "Only the audience sees these. Turn them on from the panel or with their shortcuts.",
            vec![
                card(
                    t,
                    vec![
                        header("Spotlight"),
                        irow(
                            t,
                            icons::SPOTLIGHT,
                            "Size",
                            Some("Radius of the bright circle"),
                            slider(&self.radius, format!("{:.0} px", self.draft.radius)),
                        ),
                        irow(
                            t,
                            icons::BRIGHTNESS,
                            "Dimming",
                            Some("How dark the rest gets"),
                            slider(&self.dim, format!("{:.0} %", self.draft.dim)),
                        ),
                    ],
                ),
                card(
                    t,
                    vec![
                        header("Zoom"),
                        irow(
                            t,
                            icons::ZOOM,
                            "Magnification",
                            Some("Follows your pointer"),
                            slider(&self.zoom, format!("{}×", self.draft.zoom)),
                        ),
                    ],
                ),
                note(t, "While zoomed, a dashed outline on your frame shows what the audience sees."),
            ],
        )
    }

    fn covered(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let start = |id: &'static str, label: &'static str, covered: bool, cx: &mut Context<Self>| {
            Button::new(id).small().w(px(90.)).label(label).selected(self.draft.start_covered == covered).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.draft.start_covered = covered;
                    cx.notify();
                },
            ))
        };
        let kinds = h_flex().flex_wrap().gap_2().children(COVER_KINDS.iter().map(|&(kind, label, hint)| {
            Button::new(SharedString::from(format!("cover-{label}")))
                .small()
                .w(px(150.))
                .label(label)
                .tooltip(hint)
                .selected(self.draft.kind == kind)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.draft.kind = kind;
                    this.revalidate(cx);
                    cx.notify();
                }))
        }));
        let needs_file = self.draft.needs_file();
        let file = h_flex()
            .gap_2()
            .child(
                div()
                    .w(px(260.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if self.validation.file_ok { transparent_black() } else { t.danger })
                    .child(Input::new(&self.path).small().disabled(!needs_file)),
            )
            .child(
                Button::new("browse")
                    .small()
                    .label("Browse…")
                    .disabled(!needs_file)
                    .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
            );
        page(
            t,
            "Covered",
            "What the audience sees while you hide the shared area.",
            vec![
                card(
                    t,
                    vec![irow(
                        t,
                        icons::COVERED,
                        "Start sharing as",
                        Some("Covered: get ready, redact, then uncover"),
                        h_flex().gap_1().child(start("start-live", "Live", false, cx)).child(start("start-covered", "Covered", true, cx)),
                    )],
                ),
                card(
                    t,
                    vec![
                        v_flex().gap_2().mb(px(10.)).child("Background").child(kinds).into_any_element(),
                        irow(
                            t,
                            icons::MESSAGE,
                            "Message",
                            Some("Shown on everything but Black, White, Image and Video"),
                            div().w(px(300.)).child(Input::new(&self.message).small().disabled(!self.draft.kind.shows_message())),
                        ),
                        irow(t, icons::PHOTO, "File", Some("For Image and Video"), file),
                    ],
                ),
                note(t, "Blurred uses only what the audience already saw live, so nothing new is revealed."),
            ],
        )
    }

    fn frame(&self, t: &Theme) -> AnyElement {
        page(
            t,
            "Frame colours",
            "The border around the shared area shows its state. Only you see it.",
            vec![
                card(
                    t,
                    vec![
                        irow(t, icons::LIVE, "Live", None, self.colour_box(Colour::Live, t)),
                        irow(t, icons::FROZEN, "Frozen", None, self.colour_box(Colour::Frozen, t)),
                        irow(t, icons::COVERED, "Covered", None, self.colour_box(Colour::Covered, t)),
                    ],
                ),
                note(t, "Drag the frame's edge to move or resize it; Shift-drag fits it to the window under the pointer."),
            ],
        )
    }

    fn scenes(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let n = self.draft.scenes.len();
        let rows: Vec<AnyElement> = if n == 0 {
            vec![muted(t, "No scenes yet.").into_any_element()]
        } else {
            self.draft
                .scenes
                .iter()
                .enumerate()
                .map(|(i, sc)| {
                    let what = match (sc.kind, sc.region) {
                        (SceneKind::Region, Some(r)) => format!("Region {}×{} at {}, {}", r.width, r.height, r.x, r.y),
                        _ => format!("Window · {}", sc.exe.clone().unwrap_or_default()),
                    };
                    let small = |id: &'static str,
                                 icon: &'static str,
                                 tip: &'static str,
                                 enabled: bool,
                                 delta: Option<isize>,
                                 cx: &mut Context<Self>| {
                        Button::new((id, i))
                            .ghost()
                            .xsmall()
                            .child(crate::icons::sized(icon, 11.0))
                            .tooltip(tip)
                            .disabled(!enabled)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                match delta {
                                    Some(d) => this.draft.move_scene(i, d),
                                    None => this.draft.delete_scene(i),
                                }
                                this.rebuild_scenes(window, cx);
                                cx.notify();
                            }))
                    };
                    h_flex()
                        .gap_2()
                        .mb(px(8.))
                        .child(div().w(px(22.)).font_semibold().text_color(t.muted_foreground).child(format!("{}", i + 1)))
                        .child(div().w(px(200.)).child(Input::new(&self.scene_names[i]).small()))
                        .child(muted(t, what).flex_1().min_w_0().truncate())
                        .child(small("up", crate::icons::CHEVRON_UP, "Move up", i > 0, Some(-1), cx))
                        .child(small("down", crate::icons::CHEVRON_DOWN, "Move down", i + 1 < n, Some(1), cx))
                        .child(small("remove", crate::icons::CLOSE, "Remove", true, None, cx))
                        .into_any_element()
                })
                .collect()
        };
        page(
            t,
            "Scenes",
            "Saved things to share. Switch with the panel's chips or Alt+Shift+number.",
            vec![card(t, rows), note(t, "Save a scene from the panel while sharing (＋ Save scene).")],
        )
    }
}

impl SettingsView {
    fn hidden_apps(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let window_of = |exe: &str| self.running_apps.iter().find(|(e, _)| e == exe).map(|(_, w)| *w);
        let app_row = |t: &Theme, exe: &str, button: Button, cx: &mut Context<Self>| {
            h_flex()
                .gap_2()
                .mb(px(8.))
                .child(div().w(px(20.)).mr(px(10.)).flex_none().text_color(t.muted_foreground).child(crate::app_icons::element(
                    window_of(exe),
                    icons::WINDOW,
                    16.0,
                    cx,
                )))
                .child(div().w(px(180.)).truncate().child(app_name(exe).to_string()))
                .child(muted(t, exe.to_string()).flex_1().min_w_0().truncate())
                .child(button)
                .into_any_element()
        };
        let hidden: Vec<AnyElement> = if self.draft.hidden_apps.is_empty() {
            vec![muted(t, "No hidden apps yet.").mb(px(8.)).into_any_element()]
        } else {
            self.draft
                .hidden_apps
                .iter()
                .enumerate()
                .map(|(i, exe)| {
                    let stop =
                        Button::new(("remove-hidden", i)).small().label("Stop hiding").on_click(cx.listener(move |this, _, _, cx| {
                            this.draft.remove_hidden_app(i);
                            cx.notify();
                        }));
                    app_row(t, exe, stop, cx)
                })
                .collect()
        };
        let running: Vec<AnyElement> = {
            let rows: Vec<AnyElement> = self
                .running_apps
                .iter()
                .filter(|(exe, _)| !self.draft.hidden_apps.contains(exe))
                .enumerate()
                .map(|(i, (exe, _))| {
                    let add = exe.clone();
                    let hide = Button::new(("hide-app", i)).small().label("Hide").on_click(cx.listener(move |this, _, _, cx| {
                        this.draft.add_hidden_app(&add);
                        cx.notify();
                    }));
                    app_row(t, exe, hide, cx)
                })
                .collect();
            if rows.is_empty() { vec![muted(t, "No other apps have a window open.").mb(px(8.)).into_any_element()] } else { rows }
        };
        let notifications =
            Switch::new("hide-notifications").checked(self.draft.hide_notifications).on_click(cx.listener(|this, on: &bool, _, cx| {
                this.draft.hide_notifications = *on;
                cx.notify();
            }));
        page(
            t,
            "Hidden apps",
            "Shown as a gray area in screen and region shares, so chats and emails never pop up in front of the audience.",
            vec![
                card(t, hidden),
                header("Running apps"),
                card(t, running),
                card(
                    t,
                    vec![toggle_row(
                        t,
                        icons::BELL,
                        "Hide Windows notifications",
                        "Notification pop-ups drawn by Windows (new Outlook, Teams with Windows notifications), and the notification centre",
                        notifications,
                    )],
                ),
                note(t, "A window you share on its own, or in tiles, is never grayed."),
            ],
        )
    }
}

/// Apps with a window open, by exe name (lower-case) with one of their windows (for the icon),
/// sorted by name. Ruya's own exe is left out, whichever Ruya runs it (this one, or the C# app).
fn running_apps() -> Vec<(String, ruya_core::window::WindowId)> {
    let mut apps: Vec<(String, ruya_core::window::WindowId)> = ruya_win::windowing::enumerator::candidates(true, false)
        .into_iter()
        .map(|c| (c.exe.to_lowercase(), c.hwnd))
        .filter(|(e, _)| !e.is_empty() && e != "ruya.exe")
        .collect();
    apps.sort_by_key(|(e, _)| app_name(e).to_lowercase());
    apps.dedup_by(|a, b| a.0 == b.0);
    apps
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let sidebar = v_flex()
            .w(px(200.))
            .h_full()
            .flex_none()
            .pt(px(18.))
            .px(px(12.))
            .gap_1()
            .border_r_1()
            .border_color(t.border)
            .child(
                h_flex()
                    .gap_2()
                    .pl(px(10.))
                    .child(div().size(px(14.)).rounded_full().bg(t.primary))
                    .child(div().text_lg().font_semibold().text_color(t.primary).child("Ruya")),
            )
            .child(muted(&t, "Settings").pl(px(12.)).mb(px(14.)))
            .children(SECTIONS.iter().enumerate().map(|(i, name)| {
                let selected = i == self.section;
                let hover = t.list_hover;
                div()
                    .id(("section", i))
                    .role(Role::Tab)
                    .aria_label(name.to_string())
                    .aria_selected(selected)
                    .relative()
                    .w_full()
                    .h(px(34.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(selected, |d| {
                        d.bg(t.accent).font_semibold().child(
                            // Windows 11's mark on the selected page: a short lavender bar on the left edge.
                            div().absolute().left_0().top(px(9.)).w(px(3.)).h(px(16.)).rounded(px(2.)).bg(t.primary),
                        )
                    })
                    .when(!selected, |d| d.hover(move |d| d.bg(hover)))
                    .child(
                        div().text_color(if selected { t.primary } else { t.muted_foreground }).child(icons::sized(section_icon(i), 14.)),
                    )
                    .child(name.to_string())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.section = i;
                        cx.notify();
                    }))
            }));
        let page = match self.section {
            0 => self.general(&t, cx),
            1 => self.shortcuts(&t, window, cx),
            2 => self.drawing(&t, cx),
            3 => self.effects(&t),
            4 => self.covered(&t, cx),
            5 => self.frame(&t),
            6 => self.scenes(&t, cx),
            _ => self.hidden_apps(&t, cx),
        };
        let footer = h_flex()
            .justify_end()
            .gap_2()
            .px(px(24.))
            .pt(px(12.))
            .pb(px(18.))
            .child(
                Button::new("save")
                    .primary()
                    .w(px(90.))
                    .label("Save")
                    .disabled(!self.validation.can_save)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
            .child(Button::new("cancel").w(px(90.)).label("Cancel").on_click(cx.listener(|this, _, window, _| this.cancel(window))));
        h_flex()
            .size_full()
            .text_color(t.foreground)
            .text_sm()
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, _| {
                if e.keystroke.key == "escape" && !e.keystroke.modifiers.modified() {
                    this.cancel(window);
                }
            }))
            .child(sidebar)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(t.background)
                    .child(div().id("page").flex_1().min_h_0().w_full().overflow_y_scroll().px(px(24.)).pt(px(20.)).child(page))
                    .child(footer),
            )
    }
}

// ---- building blocks (C#: Page, Card, Row, Note, Chip) ----

fn page(t: &Theme, title: &str, subtitle: &str, cards: Vec<AnyElement>) -> AnyElement {
    v_flex()
        .pb(px(12.))
        .child(div().text_2xl().font_semibold().child(title.to_string()))
        .child(muted(t, subtitle.to_string()).mt(px(4.)).mb(px(16.)))
        .children(cards)
        .into_any_element()
}

fn card(t: &Theme, rows: Vec<AnyElement>) -> AnyElement {
    v_flex()
        .bg(t.popover)
        .border_1()
        .border_color(t.border)
        .rounded(px(10.))
        .px(px(16.))
        .pt(px(14.))
        .pb(px(8.))
        .mb(px(12.))
        .children(rows)
        .into_any_element()
}

fn header(text: &str) -> AnyElement {
    div().font_semibold().mb(px(10.)).child(text.to_string()).into_any_element()
}

fn note(t: &Theme, text: &str) -> AnyElement {
    muted(t, text.to_string()).pl(px(4.)).mb(px(12.)).into_any_element()
}

/// Label (and an optional hint) on the left, the control on the right.
fn row(t: &Theme, label: &str, hint: Option<&str>, control: impl IntoElement) -> AnyElement {
    h_flex()
        .items_center()
        .mb(px(10.))
        .child(
            v_flex()
                .w(px(170.))
                .flex_none()
                .pr(px(8.))
                .child(label.to_string())
                .when_some(hint, |d, h| d.child(muted(t, h.to_string()).text_xs())),
        )
        .child(div().flex_1().min_w_0().child(control))
        .into_any_element()
}

/// A row with its icon (C#: each setting is a card row with an icon, title and description).
fn irow(t: &Theme, icon: &'static str, label: &str, hint: Option<&str>, control: impl IntoElement) -> AnyElement {
    h_flex()
        .items_center()
        .mb(px(10.))
        .child(row_icon(t, icon))
        .child(
            v_flex()
                .w(px(150.))
                .flex_none()
                .pr(px(8.))
                .child(label.to_string())
                .when_some(hint, |d, h| d.child(muted(t, h.to_string()).text_xs())),
        )
        .child(div().flex_1().min_w_0().child(control))
        .into_any_element()
}

/// An on/off setting: icon, title and description across the row, the switch at its right end.
fn toggle_row(t: &Theme, icon: &'static str, label: &str, hint: &str, switch: impl IntoElement) -> AnyElement {
    h_flex()
        .items_center()
        .gap(px(12.))
        .mb(px(10.))
        .child(row_icon(t, icon))
        .child(v_flex().flex_1().min_w_0().child(label.to_string()).child(muted(t, hint.to_string()).text_xs()))
        .child(div().flex_none().child(switch))
        .into_any_element()
}

fn row_icon(t: &Theme, icon: &'static str) -> Div {
    div().w(px(20.)).mr(px(10.)).flex_none().text_color(t.muted_foreground).child(icons::sized(icon, 15.))
}

/// The sidebar's icon for each page of [`SECTIONS`].
fn section_icon(i: usize) -> &'static str {
    [icons::SETTINGS, icons::KEYBOARD, icons::DRAW, icons::SPOTLIGHT, icons::COVERED, icons::PALETTE, icons::SCENES, icons::HIDE]
        .get(i)
        .copied()
        .unwrap_or(icons::SETTINGS)
}

fn chip(t: &Theme, text: &str) -> Div {
    div()
        .rounded(px(12.))
        .px(px(10.))
        .py(px(3.))
        .border_1()
        .border_color(t.border)
        .bg(t.background)
        .font_family(MONO)
        .text_xs()
        .child(text.to_string())
}

fn muted(t: &Theme, text: impl Into<SharedString>) -> Div {
    div().text_color(t.muted_foreground).child(text.into())
}

#[cfg(test)]
mod tests {
    use super::normal_hex;

    #[test]
    fn hex_boxes_take_six_digits_with_or_without_the_hash() {
        assert_eq!(normal_hex("#ff3b30").as_deref(), Some("#FF3B30"));
        assert_eq!(normal_hex(" 0a84ff ").as_deref(), Some("#0A84FF"));
        assert_eq!(normal_hex("#fff"), None);
        assert_eq!(normal_hex("#GG0000"), None);
    }
}

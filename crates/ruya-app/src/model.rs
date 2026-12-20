//! The app's state (C#: the `App` class's wiring): the sharing session, settings, the quick-switch
//! list, the platform thread (hotkeys, Follow me) and the presenter's notices. One entity, on the
//! UI thread, reachable as a global; the panel and the tray observe it.

use std::time::{Duration, Instant};

use gpui_kit::*;
use ruya_core::geometry::{CropInsets, RectI, WindowFit};
use ruya_core::ink::{InkPalette, InkTool};
use ruya_core::input::{DrawKeys, HotkeyChord};
use ruya_core::presentation::{PresentationState, StateToggle};
use ruya_core::scenes::{
    FrontAppAdd, FrontAppResult, NowSharing, QuickSwitch, SceneList, SharedKind, SwitchItem, TileButton, TilePicks, TileSet, app_name,
    window_choices,
};
use ruya_core::settings::{AppSettings, SettingsStore, TileLayoutMode};
use ruya_core::tips::{self, AppStartWatch, NoticeAction};
use ruya_core::window::WindowId;
use ruya_session::win::WinBackend;
use ruya_session::{Backend, CaptureTarget, FollowMeController, Session, SessionEvent, scene_resolver, starter};
use ruya_win::graphics::Gpu;
use ruya_win::input::HotkeyRegistration;
use ruya_win::output::PreviewFrame;
use ruya_win::overlay::{FrameSpec, InkSpec, OverlayCommand, OverlayEvent, Overlays};
use ruya_win::platform::{Platform, PlatformCommand, PlatformEvent};

use crate::panel::PanelMode;

/// How long a notice stays on the panel; one with a button stays longer.
const NOTICE_FOR: Duration = Duration::from_secs(8);
const NOTICE_WITH_ACTION_FOR: Duration = Duration::from_secs(20);
/// How often Ruya looks for Teams starting.
const TEAMS_LOOK_EVERY: Duration = Duration::from_secs(5);

/// What the presenter should know, and what they can do about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub text: String,
    pub action: Option<NoticeAction>,
}

pub struct Ruya {
    pub session: Session<WinBackend>,
    pub settings: AppSettings,
    store: Option<SettingsStore>,
    pub quick: QuickSwitch,
    /// Windows brought to the front lately: the window list leads with them.
    pub recent: ruya_core::scenes::RecentWindows,
    /// The windows to tile, in tick order; kept while Ruya runs and shown as the "Tiled" chip.
    pub tiles: TileSet,
    platform: Option<Platform>,
    /// The presenter-only overlays (the frame), on their own thread.
    overlays: Option<Overlays>,
    /// The frame as last sent, so only changes are sent.
    frame_sent: Vec<Option<FrameSpec>>,
    ink_sent: Vec<Option<InkSpec>>,
    /// Draw-mode keys (undo, redo, colour letters) are registered.
    draw_hotkeys: bool,
    /// The ink colour picker is open (its hex box takes the draw-mode letters).
    pub colour_picker_open: bool,
    follow: FollowMeController,
    follow_switch: async_channel::Receiver<SwitchItem>,
    /// What the presenter should know (a refusal, a closed window); cleared after a while.
    pub notice: Option<Notice>,
    notice_seq: u64,
    /// The reminder to share "🟢 Ruya Sharing Window" in the meeting app shows on the panel (from
    /// a share's start until dismissed or stopped).
    pub share_tip: bool,
    /// The hotkey hint shows on the panel during this share (the first few shares only).
    pub show_hint: bool,
    /// The presentation state as last seen while sharing: a change with the panel out of the way
    /// shows a toast.
    last_state: Option<PresentationState>,
    /// The self-test or `--render-ui`: no tray notifications (they would land on the desktop).
    unattended: bool,
    /// When the current share started (the panel's badge shows how long).
    pub sharing_since: Option<Instant>,
    /// The first-run tour's step on the idle panel, until it is finished or skipped.
    pub tour_step: Option<usize>,
    /// Bumped when a scene's thumbnail is written, so the panel reloads its pictures.
    pub thumbs_seq: usize,
    /// A picker is open: the panel is out of the way and the hotkeys that open things are inert.
    pub picking: bool,
    /// How the panel showed before the picker opened; it returns to that after (C#: `PanelShowGate`).
    pub mode_before_pick: Option<PanelMode>,
    /// How the control panel is showing.
    pub panel_mode: PanelMode,
    /// The latest audience preview (a background thread delivers it), and a count of them.
    pub preview: Option<PreviewFrame>,
    pub preview_seq: usize,
    sharing_hotkeys: bool,
}

/// The app's one [`Ruya`].
pub struct RuyaGlobal(pub Entity<Ruya>);

impl Global for RuyaGlobal {}

pub fn ruya(cx: &App) -> Entity<Ruya> {
    cx.global::<RuyaGlobal>().0.clone()
}

impl Ruya {
    /// Builds the app state and starts listening to the session, the platform and the preview.
    /// `throwaway`: settings start as defaults and are kept in a temporary file, never the
    /// presenter's (the self-test shares and moves things, which would be saved).
    pub fn init(throwaway: bool, cx: &mut App) -> Entity<Ruya> {
        let (settings, store) = if throwaway { throwaway_settings() } else { load_settings() };
        tracing::info!("settings loaded");
        let (preview_tx, preview_rx) = async_channel::bounded::<PreviewFrame>(1);
        let gpu = match Gpu::new() {
            Ok(g) => std::sync::Arc::new(g),
            Err(e) => {
                tracing::error!("no Direct3D device: {e}");
                panic!("Ruya needs Direct3D 11: {e}");
            }
        };
        let backend = WinBackend::new(gpu).with_preview(std::sync::Arc::new(move |f| {
            let _ = preview_tx.force_send(f); // only the newest picture matters
        }));
        let mut session = Session::new(backend, settings.clone());
        session.set_preview_enabled(!settings.hide_audience_preview);
        let (wake_tx, wake_rx) = async_channel::unbounded::<()>();
        session.set_waker(move || {
            let _ = wake_tx.try_send(());
        });
        tracing::info!("session ready");
        let (platform, platform_rx) = match Platform::start() {
            Ok((p, rx)) => (Some(p), Some(rx)),
            Err(e) => {
                tracing::error!("platform thread not started (no hotkeys, no Follow me): {e}");
                (None, None)
            }
        };
        let (overlays, overlay_rx) = match Overlays::start() {
            Ok((o, rx)) => (Some(o), Some(rx)),
            Err(e) => {
                tracing::error!("overlays not started (no frame): {e}");
                (None, None)
            }
        };
        // Follow me asks for a switch; the model makes it after the event that asked has been handled.
        let (follow_tx, follow_rx) = async_channel::unbounded::<SwitchItem>();
        let follow = FollowMeController::new(
            Box::new(move |item| {
                let _ = follow_tx.try_send(item);
                Ok(())
            }),
            None,
        );
        let entity = cx.new(|_| Ruya {
            session,
            settings,
            store,
            quick: QuickSwitch::new(),
            recent: Default::default(),
            tiles: TileSet::new(),
            platform,
            overlays,
            frame_sent: Vec::new(),
            ink_sent: Vec::new(),
            draw_hotkeys: false,
            colour_picker_open: false,
            follow,
            follow_switch: follow_rx,
            notice: None,
            notice_seq: 0,
            share_tip: false,
            show_hint: false,
            last_state: None,
            unattended: throwaway,
            sharing_since: None,
            tour_step: None,
            thumbs_seq: 0,
            picking: false,
            mode_before_pick: None,
            panel_mode: PanelMode::Hidden,
            preview: None,
            preview_seq: 0,
            sharing_hotkeys: false,
        });
        cx.set_global(RuyaGlobal(entity.clone()));
        entity.update(cx, |r, _| r.tour_step = (!r.settings.tour_done).then_some(0));

        let e = entity.clone();
        cx.spawn(async move |cx| {
            while wake_rx.recv().await.is_ok() {
                cx.update(|cx| e.update(cx, |r, cx| r.pump(cx)));
            }
        })
        .detach();
        let e = entity.clone();
        cx.spawn(async move |cx| {
            while let Ok(f) = preview_rx.recv().await {
                cx.update(|cx| {
                    e.update(cx, |r, cx| {
                        if r.session.is_active() {
                            r.preview = Some(f);
                            r.preview_seq += 1;
                            cx.notify();
                        }
                    })
                });
            }
        })
        .detach();
        if let Some(rx) = platform_rx {
            let e = entity.clone();
            cx.spawn(async move |cx| {
                while let Ok(ev) = rx.recv().await {
                    cx.update(|cx| e.update(cx, |r, cx| r.on_platform(ev, cx)));
                }
            })
            .detach();
        }
        if let Some(rx) = overlay_rx {
            let e = entity.clone();
            cx.spawn(async move |cx| {
                while let Ok(ev) = rx.recv().await {
                    cx.update(|cx| e.update(cx, |r, cx| r.on_overlay(ev, cx)));
                }
            })
            .detach();
        }
        // Tiled windows can change places in the z-order without any event (C#: the stacking
        // controller's 250 ms timer): the overlays' occluders are refreshed while tiled.
        let e = entity.clone();
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                cx.update(|cx| {
                    e.update(cx, |r, cx| {
                        if r.session.is_tiled() {
                            r.session.refresh_stacking();
                            r.pump(cx); // the picture's notices and the overlays' holes
                        }
                    })
                });
            }
        })
        .detach();
        // The suggestion to mirror with Ruya when Teams starts (polled: a process snapshot is cheap).
        if !throwaway {
            let e = entity.clone();
            cx.spawn(async move |cx| {
                let mut watch = AppStartWatch::default();
                loop {
                    let running =
                        cx.background_executor().spawn(async { ruya_win::windowing::processes::any_running(tips::is_teams) }).await;
                    if watch.observe(running) {
                        cx.update(|cx| e.update(cx, |r, _| r.teams_started()));
                    }
                    cx.background_executor().timer(TEAMS_LOOK_EVERY).await;
                }
            })
            .detach();
        }
        let e = entity.clone();
        let follow_rx = entity.read(cx).follow_switch.clone();
        cx.spawn(async move |cx| {
            while let Ok(item) = follow_rx.recv().await {
                cx.update(|cx| e.update(cx, |r, cx| r.switch_to(item, cx)));
            }
        })
        .detach();
        entity.update(cx, |r, _| r.register("showPanel", &r.settings.hotkeys.show_panel.clone()));
        tracing::info!("app state ready");
        entity
    }

    // ---- what the panel shows ----

    /// The "Sharing …" line (A14), or `None` when idle.
    pub fn sharing_line(&self) -> Option<String> {
        let b = self.session.backend();
        match self.session.target()? {
            CaptureTarget::Window(w) => {
                let d = b.describe(w.hwnd);
                Some(NowSharing::for_window(&d.title, app_name(&d.exe), w.insets != CropInsets::NONE))
            }
            CaptureTarget::Region(r) => {
                let monitors: Vec<RectI> = b.monitors().iter().map(|m| m.bounds).collect();
                Some(NowSharing::for_region(r.region, &monitors))
            }
            CaptureTarget::Tiled(t) => {
                let how = if self.session.is_arranged() { "Arranged" } else { "Tiled" };
                Some(format!("{how} · {} windows", t.windows().len()))
            }
        }
    }

    pub fn state(&self) -> PresentationState {
        self.session.state()
    }

    pub fn is_sharing(&self) -> bool {
        self.session.is_active()
    }

    pub fn is_tiled_share(&self) -> bool {
        self.session.is_tiled()
    }

    // ---- notices ----

    pub fn notify(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        tracing::info!(notice = %text);
        if self.panel_mode != PanelMode::Full
            && let Some(t) = crate::tray()
        {
            t.notify("Ruya", &text); // the panel isn't there to show it
        }
        let action = NoticeAction::for_notice(&text);
        let stay = if action.is_some() { NOTICE_WITH_ACTION_FOR } else { NOTICE_FOR };
        self.notice = Some(Notice { text, action });
        self.notice_seq += 1;
        let seq = self.notice_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(stay).await;
            let _ = this.update(cx, |r, cx| {
                if r.notice_seq == seq {
                    r.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The notice's button: does what it offers, and the notice goes.
    pub fn act_on_notice(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.notice.take().and_then(|n| n.action) else { return };
        tracing::info!(?action, "notice action");
        match action {
            NoticeAction::MirrorAnother => cx.defer(crate::list::open),
            NoticeAction::OpenSettings(page) => cx.defer(move |cx| crate::settings::open(Some(page), cx)),
            NoticeAction::HideOutput => {
                if self.session.output_shown() {
                    self.toggle_output_shown(cx);
                }
            }
        }
        cx.notify();
    }

    pub fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        cx.notify();
    }

    pub fn dismiss_share_tip(&mut self, cx: &mut Context<Self>) {
        self.share_tip = false;
        cx.notify();
    }

    /// A quiet tray notification, unless unattended. Clicking it opens the panel.
    fn tray_tip(&self, title: &str, text: &str) {
        if !self.unattended
            && let Some(t) = crate::tray()
        {
            t.tip(title, text);
        }
    }

    /// Teams just started: suggest mirroring with Ruya, unless sharing or turned off.
    fn teams_started(&mut self) {
        tracing::info!(sharing = self.is_sharing(), off = self.settings.hide_teams_suggestion, "Teams started");
        if !self.is_sharing() && !self.settings.hide_teams_suggestion {
            self.tray_tip(
                "Presenting in Teams?",
                "Mirror what you'll present with Ruya, then share the window “🟢 Ruya Sharing Window” in Teams. Click to open Ruya.",
            );
        }
    }

    /// A share started: remind the presenter to share Ruya's window (a new output window must be
    /// picked again in the meeting app), and show the hotkey hint for the first few shares.
    fn on_started(&mut self) {
        self.sharing_since = Some(Instant::now());
        if !self.settings.hide_share_reminder {
            self.share_tip = true;
            self.tray_tip(
                "Now share Ruya's window",
                "Ruya is mirroring. In Teams, choose Share, then the window “🟢 Ruya Sharing Window”.",
            );
        }
        self.show_hint = self.settings.sharing_hints_shown < tips::HINT_SHARES;
        if self.show_hint {
            self.settings.sharing_hints_shown += 1;
            self.save();
        }
    }

    // ---- the session ----

    /// Handles what the session queued and what it reports.
    pub fn pump(&mut self, cx: &mut Context<Self>) {
        self.session.process_inputs();
        let events = self.session.take_events();
        if !events.is_empty() {
            tracing::debug!(?events, active = self.session.is_active(), "session events");
        }
        for e in &events {
            self.follow.on_session_event(e);
            match e {
                SessionEvent::Notice(n) => self.notify(n.clone(), cx),
                SessionEvent::Started => {
                    self.send(PlatformCommand::ForgetInput);
                    self.sync_sharing_hotkeys();
                    self.on_started();
                }
                SessionEvent::TargetSwitched => self.send(PlatformCommand::ForgetInput),
                SessionEvent::Stopped => {
                    self.sharing_since = None;
                    self.share_tip = false;
                    self.show_hint = false;
                    self.preview = None;
                    self.preview_seq += 1;
                    self.sync_sharing_hotkeys();
                    if self.panel_mode == PanelMode::Strip {
                        self.set_panel_mode(PanelMode::Full, cx); // stopping reopens the full panel
                    }
                }
                _ => {}
            }
        }
        if !events.is_empty() {
            if !self.sync_tiles_with_session() {
                let backend = self.session.backend();
                self.tiles.prune(|h| backend.is_window(h)); // a closed window leaves the Tiled chip
            }
            crate::tray::sync(self);
            cx.notify();
        }
        self.sync_frame();
        self.sync_draw_hotkeys();
        self.toast_state_change(cx);
    }

    /// Live / Frozen / Covered changed (a hotkey, the tray menu, the strip) while the panel is
    /// out of the way: a toast by the pointer says so.
    fn toast_state_change(&mut self, cx: &mut Context<Self>) {
        let now = self.is_sharing().then(|| self.session.state());
        let before = std::mem::replace(&mut self.last_state, now);
        if let (Some(before), Some(now)) = (before, now)
            && before != now
            && self.panel_mode != PanelMode::Full
        {
            cx.defer(move |cx| crate::osd::show(now, cx));
        }
    }

    /// The frame around each shared area, as the session stands now (C#: `FrameOverlayWindow`):
    /// one for a single share, one per tile while tiled (none for a closed tiled window). Tiled
    /// frames leave out the tiled windows in front.
    fn frame_specs(&self, occluders: &[Vec<RectI>]) -> Vec<Option<FrameSpec>> {
        let s = &self.session;
        let Some(target) = s.target().filter(|_| s.is_active()) else { return Vec::new() };
        let colors = &self.settings.colors;
        let hex = match s.state() {
            PresentationState::Live => &colors.live,
            PresentationState::Frozen => &colors.frozen,
            PresentationState::Covered => &colors.covered,
        };
        let [r, g, b, _] = ruya_session::colors::to_rgba(hex, [1.0, 0.0, 0.0, 1.0]);
        let rgb = ((r * 255.0) as u32) << 16 | ((g * 255.0) as u32) << 8 | (b * 255.0) as u32;
        let dashed = s.draw_on() || s.redact_on();
        let tiled = s.is_tiled();
        s.tile_rects()
            .into_iter()
            .enumerate()
            .map(|(i, (hwnd, rect, closed))| {
                let region = rect.filter(|_| !closed)?;
                Some(FrameSpec {
                    region,
                    color: rgb,
                    dashed,
                    editable: true,
                    region_share: !tiled && matches!(target, CaptureTarget::Region(_)),
                    follow: hwnd,
                    note: (!tiled && s.output_overlaps_region()).then(|| "⚠ Output window overlaps this region".to_string()),
                    zoom: if s.zoom_on() { s.tile_zoom_rect(i) } else { None },
                    occluders: occluders.get(i).cloned().unwrap_or_default(),
                })
            })
            .collect()
    }

    /// The presenter's ink and redaction boxes over each shared area (C#: `InkOverlayWindow`).
    fn ink_specs(&self, occluders: &[Vec<RectI>]) -> Vec<Option<InkSpec>> {
        let s = &self.session;
        if !s.is_active() {
            return Vec::new();
        }
        let pen = s.pen_for(InkTool::Pen);
        s.tile_rects()
            .into_iter()
            .enumerate()
            .map(|(i, (hwnd, rect, closed))| {
                Some(InkSpec {
                    region: rect.filter(|_| !closed)?,
                    follow: hwnd,
                    drawing: s.draw_on(),
                    redacting: s.redact_on(),
                    ink: s.tile_ink(i)?.clone(),
                    redactions: s.tile_redactions(i)?.clone(),
                    pen_rgba: pen.color_rgba,
                    pen_width: pen.width,
                    occluders: occluders.get(i).cloned().unwrap_or_default(),
                })
            })
            .collect()
    }

    /// Brings the presenter overlays in step with the session (sent only when they change).
    pub fn sync_frame(&mut self) {
        let occluders = self.session.tile_occluders();
        let frames = self.frame_specs(&occluders);
        if frames != self.frame_sent {
            self.frame_sent = frames.clone();
            if let Some(o) = &self.overlays {
                o.send(OverlayCommand::Frames(frames));
            }
        }
        let inks = self.ink_specs(&occluders);
        if inks != self.ink_sent {
            self.ink_sent = inks.clone();
            if let Some(o) = &self.overlays {
                o.send(OverlayCommand::Inks(inks));
            }
        }
    }

    /// The ink overlay's window, for tests.
    pub fn ink_hwnd(&self) -> Option<windows::Win32::Foundation::HWND> {
        self.overlays.as_ref().map(|o| o.ink_hwnd())
    }

    /// A presenter tool from the panel or a hotkey (C# panel buttons).
    pub fn tool(&mut self, id: &str, cx: &mut Context<Self>) {
        self.on_hotkey(id, cx);
    }

    fn on_overlay(&mut self, ev: OverlayEvent, cx: &mut Context<Self>) {
        match ev {
            OverlayEvent::FrameRequested(tile, r) => {
                if self.session.is_active() {
                    self.session.update_tile_screen_rect(tile, r);
                    self.pump(cx);
                }
            }
        }
    }

    /// Tile `i`'s frame and ink overlay windows, if it has them (tests).
    pub fn tile_overlays(&self, i: usize) -> ruya_win::overlay::TileOverlays {
        self.overlays.as_ref().map(|o| o.inspect(i)).unwrap_or_default()
    }

    /// The frame's window, for tests.
    pub fn frame_hwnd(&self) -> Option<windows::Win32::Foundation::HWND> {
        self.overlays.as_ref().map(|o| o.frame_hwnd())
    }

    pub fn send(&self, c: PlatformCommand) {
        if let Some(p) = &self.platform {
            p.send(c);
        }
    }

    /// Shares `target`, or switches to it while sharing (keeping the output window).
    pub fn share(&mut self, target: CaptureTarget, cx: &mut Context<Self>) -> bool {
        let mut notes = Vec::new();
        let ok = starter::try_switch(&mut self.session, target, &mut |m| notes.push(m));
        tracing::info!(ok, active = self.session.is_active(), ?notes, "share");
        for n in notes {
            self.notify(n, cx);
        }
        if ok && let Some(CaptureTarget::Region(r)) = self.session.target() {
            let region = r.region;
            self.settings.last_region = Some(region);
            self.save();
        }
        self.pump(cx);
        ok
    }

    pub fn share_window(&mut self, w: WindowId, insets: CropInsets, cx: &mut Context<Self>) {
        self.share(CaptureTarget::window(w, insets), cx);
    }

    pub fn share_region(&mut self, region: RectI, cx: &mut Context<Self>) {
        let monitors = self.session.backend().monitors();
        let target = CaptureTarget::region(region, ruya_session::Monitor::for_rect(&monitors, region));
        self.share(target, cx);
    }

    /// Runs a starter call, shows what it reports, and handles what the session queued.
    fn start_with(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut dyn FnMut(String)) -> bool) -> bool {
        let mut notes = Vec::new();
        let ok = f(self, &mut |m| notes.push(m));
        for n in notes {
            self.notify(n, cx);
        }
        self.pump(cx);
        ok
    }

    /// A window picked in the window list.
    pub fn share_listed_window(&mut self, w: WindowId, cx: &mut Context<Self>) {
        self.start_with(cx, |r, n| starter::try_share_listed_window(&mut r.session, w, n));
    }

    /// A screen button or a screen in the window list.
    pub fn share_screen(&mut self, bounds: RectI, cx: &mut Context<Self>) {
        self.start_with(cx, |r, n| starter::try_share_screen(&mut r.session, bounds, n));
    }

    /// A quick-switch chip or Follow me.
    pub fn switch_to(&mut self, item: SwitchItem, cx: &mut Context<Self>) {
        let mut notes = Vec::new();
        starter::try_switch_to(&mut self.session, &mut self.quick, item, &mut |m| notes.push(m));
        for n in notes {
            self.notify(n, cx);
        }
        self.pump(cx);
    }

    pub fn set_state(&mut self, s: PresentationState, cx: &mut Context<Self>) {
        self.session.set_state(s);
        self.pump(cx);
    }

    pub fn toggle(&mut self, t: StateToggle, cx: &mut Context<Self>) {
        if self.session.is_active() {
            self.session.toggle(t);
            self.pump(cx);
        }
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.session.stop();
        self.pump(cx);
    }

    pub fn toggle_output_shown(&mut self, cx: &mut Context<Self>) {
        self.session.toggle_output_shown();
        self.pump(cx);
    }

    /// Shows the panel in full, as the strip, or not at all. The strip is only for sharing; the
    /// audience preview runs only while the full panel shows.
    pub fn set_panel_mode(&mut self, mode: PanelMode, cx: &mut Context<Self>) {
        let mode = if mode == PanelMode::Strip && !self.is_sharing() { PanelMode::Hidden } else { mode };
        if mode == self.panel_mode {
            return;
        }
        self.panel_mode = mode;
        let full = mode == PanelMode::Full;
        self.session.set_preview_enabled(full && !self.settings.hide_audience_preview);
        if !full {
            self.preview = None;
            self.preview_seq += 1;
            cx.defer(|cx| {
                crate::list::close(cx);
                crate::help::close(cx);
                crate::colour::close(cx);
            });
        }
        cx.notify();
    }

    /// Region shares take the bounds of the presented window (C#: `FitToWindow`).
    pub fn fit_to_window(&mut self, cx: &mut Context<Self>) {
        let Some(CaptureTarget::Region(r)) = self.session.target().cloned() else {
            self.notify("Fit to window works while sharing a region.", cx);
            return;
        };
        let windows = ruya_win::windowing::enumerator::bounds(true);
        let front = ruya_win::windowing::info::foreground();
        let front = (!front.is_invalid()).then(|| ruya_win::windowing::enumerator::id(front));
        match WindowFit::pick(front, &windows, r.region) {
            Some(fit) => {
                self.session.update_target_screen_rect(fit);
                self.pump(cx);
            }
            None => self.notify("No window to fit: none is under the shared region.", cx),
        }
    }

    // ---- the tour, the compact panel, reordering ----

    /// The tour's Next; past the last step it is done for good.
    pub fn tour_next(&mut self, cx: &mut Context<Self>) {
        match self.tour_step {
            Some(i) if i + 1 < tips::TOUR.len() => self.tour_step = Some(i + 1),
            Some(_) => self.end_tour(cx),
            None => {}
        }
        cx.notify();
    }

    /// The tour's Skip (and its Done).
    pub fn end_tour(&mut self, cx: &mut Context<Self>) {
        self.tour_step = None;
        if !self.settings.tour_done {
            self.settings.tour_done = true;
            self.save();
        }
        cx.notify();
    }

    /// Settings' "Show the tour again".
    pub fn restart_tour(&mut self, cx: &mut Context<Self>) {
        self.tour_step = Some(0);
        cx.notify();
    }

    /// The compact panel while sharing: no preview and no tool card (the hotkeys still work).
    pub fn toggle_compact(&mut self, cx: &mut Context<Self>) {
        self.settings.compact_panel = !self.settings.compact_panel;
        self.save();
        cx.notify();
    }

    /// A quick-switch chip dragged onto another's place.
    pub fn move_chip(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        self.quick.move_item(from, to);
        cx.notify();
    }

    /// A scene chip dragged onto another's place: numbers and Alt+Shift hotkeys follow.
    pub fn move_scene(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let moved = SceneList::moved(&self.settings.scenes, from, to);
        if moved != self.settings.scenes {
            self.settings.scenes = moved;
            self.save();
            self.refresh_scene_hotkeys();
            cx.notify();
        }
    }

    /// Where scene thumbnails are kept: beside the settings file (the self-test's throwaway
    /// folder in tests). None when settings are not kept.
    pub fn thumbnails_dir(&self) -> Option<std::path::PathBuf> {
        Some(self.settings_path()?.parent()?.join("scene-thumbnails"))
    }

    /// The scene's thumbnail file (it may not exist: saved with the preview off, or by C#).
    pub fn thumbnail_path(&self, scene: &ruya_core::scenes::Scene) -> Option<std::path::PathBuf> {
        Some(self.thumbnails_dir()?.join(format!("{}.png", scene.thumbnail_key())))
    }

    /// Writes the audience preview as the scene's thumbnail, and drops thumbnails of scenes that
    /// are gone. Small (at most 160×90) PNGs.
    fn save_thumbnail(&mut self, scene: &ruya_core::scenes::Scene) {
        let (Some(dir), Some(path), Some(f)) = (self.thumbnails_dir(), self.thumbnail_path(scene), self.preview.as_ref()) else { return };
        if let Err(e) = crate::thumbnails::write(&path, f) {
            tracing::warn!("scene thumbnail not saved: {e}");
            return;
        }
        let keep: Vec<String> = self.settings.scenes.iter().map(|s| format!("{}.png", s.thumbnail_key())).collect();
        crate::thumbnails::prune(&dir, &keep);
        self.thumbs_seq += 1;
    }

    /// Shares a saved scene (`Alt+Shift+1…9`).
    pub fn activate_scene(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(scene) = self.settings.scenes.get(index).cloned() else { return };
        match scene_resolver::resolve(self.session.backend(), &scene) {
            Ok(t) => {
                self.share(t, cx);
            }
            Err(e) => self.notify(e, cx),
        }
    }

    /// The saved scene that matches what is shared now, if any (its chip shows selected).
    pub fn active_scene(&self) -> Option<usize> {
        let now = scene_resolver::from_target(self.session.backend(), self.session.target()?)?;
        self.settings.scenes.iter().position(|s| s.same_target(&now))
    }

    /// Remembers what is shared now as a scene, replacing one with the same target (C#: `SaveScene`).
    pub fn save_scene(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.session.target().cloned() else { return };
        if matches!(target, CaptureTarget::Tiled(_)) {
            self.notify("Scenes can't hold tiled windows: share one window or a region to save a scene.", cx);
            return;
        }
        let Some(scene) = scene_resolver::from_target(self.session.backend(), &target) else { return };
        let after = SceneList::add(&self.settings.scenes, scene.clone());
        if !after.iter().any(|s| s.same_target(&scene)) {
            self.notify(format!("You already have {} scenes. Remove one in Settings first.", SceneList::MAX), cx);
            return;
        }
        self.settings.scenes = after;
        self.save();
        self.save_thumbnail(&scene);
        self.refresh_scene_hotkeys();
        cx.notify();
    }

    /// Ticks or unticks a window or screen for quick switching (A6). While tiled, ticks and the
    /// tiled set change together: the layout reflows (one left: it is shared alone).
    pub fn toggle_quick(&mut self, item: SwitchItem, cx: &mut Context<Self>) {
        let on = self.quick.toggle(item);
        if let SwitchItem::Window(hwnd) = item
            && self.sync_tiles_with_session()
        {
            let backend = self.session.backend();
            let alive = |h: WindowId| backend.is_window(h);
            let Some(tiled) = TilePicks::after_tick(self.tiles.windows(), hwnd, on, Some(&alive)) else {
                self.quick.toggle(item); // a fifth: undone
                self.notify("Tile up to 4 windows.", cx);
                return;
            };
            let before = self.tiles.windows().to_vec();
            if tiled != before {
                self.tiles.try_set(&tiled);
                self.tile(tiled, cx);
                if self.session_shares(hwnd) != on {
                    // The session didn't take it (the window closed, or the switch failed): undo the tick.
                    self.quick.toggle(item);
                    self.tiles.try_set(&before);
                    self.sync_tiles_with_session();
                }
            }
        }
        cx.notify();
    }

    /// Shares these windows side by side (one: alone), from the Tile button, the Tiled chip or a
    /// tick while tiled.
    pub fn tile(&mut self, hwnds: Vec<WindowId>, cx: &mut Context<Self>) {
        let mut notes = Vec::new();
        starter::try_tile(&mut self.session, &mut self.quick, &hwnds, &mut |m| notes.push(m));
        for n in notes {
            self.notify(n, cx);
        }
        self.pump(cx);
    }

    /// The list's Tile button: the ticked windows side by side.
    pub fn tile_ticked(&mut self, cx: &mut Context<Self>) {
        let windows = TilePicks::windows(self.quick.items());
        if TilePicks::button(windows.len()) != TileButton::Enabled {
            return;
        }
        self.tiles.try_set(&windows);
        self.tile(windows, cx);
    }

    /// The list's "Mirror selected": the first ticked item; the chips switch from there.
    pub fn share_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(first) = self.quick.items().first().copied() {
            self.switch_to(first, cx);
        }
    }

    /// Follow app ⚓ (A10): a region inside one window becomes a share of that window cropped
    /// alike; a window share goes back to a fixed region over the same area. The output stays.
    pub fn toggle_follow_app(&mut self, cx: &mut Context<Self>) {
        let windows = ruya_win::windowing::enumerator::bounds(true);
        let mut notes = Vec::new();
        starter::try_toggle_follow(&mut self.session, &windows, &mut |m| notes.push(m));
        for n in notes {
            self.notify(n, cx);
        }
        self.pump(cx);
    }

    /// The app a shared region would follow (the front-most window holding it), by name.
    pub fn follow_candidate(&self, region: RectI) -> Option<String> {
        let windows = ruya_win::windowing::enumerator::bounds(true);
        let (hwnd, _) = ruya_core::geometry::FollowApp::suggest(&windows, region)?;
        Some(app_name(&self.session.backend().describe(hwnd).exe).to_string())
    }

    /// The add-front-app hotkey: the foreground window is the presented app (the panel never takes focus).
    fn add_front_app_hotkey(&mut self, cx: &mut Context<Self>) {
        let front = ruya_win::windowing::enumerator::id(ruya_win::windowing::info::foreground());
        let shareable = window_choices(&self.session.backend().candidates(), None).iter().any(|c| c.hwnd == front);
        self.add_front_app(front, shareable, cx);
    }

    /// Tiles `front` with what is shared, ticking the windows as the list would (ticks and the
    /// tiled set stay identical while tiled), or says why it can't (A9; C#: `AddFrontApp`).
    pub fn add_front_app(&mut self, front: WindowId, shareable: bool, cx: &mut Context<Self>) {
        let (kind, shared): (SharedKind, Vec<WindowId>) = match self.session.target() {
            Some(CaptureTarget::Window(w)) => (SharedKind::Window, vec![w.hwnd]),
            Some(CaptureTarget::Tiled(t)) => (SharedKind::Tiled, t.windows().iter().map(|w| w.hwnd).collect()),
            _ => (SharedKind::RegionOrScreen, Vec::new()),
        };
        match FrontAppAdd::decide(kind, &shared, front, shareable) {
            FrontAppResult::Refuse(why) => self.notify(why, cx),
            FrontAppResult::TileWindows(windows) => {
                let ticked: Vec<SwitchItem> = windows.iter().map(|w| SwitchItem::Window(*w)).filter(|i| !self.quick.contains(i)).collect();
                for item in &ticked {
                    self.quick.toggle(*item);
                }
                let before = self.tiles.windows().to_vec();
                self.tiles.try_set(&windows);
                self.tile(windows, cx);
                if !self.session_shares(front) {
                    // The session didn't take it (the window closed, or the switch failed): undo, as an untaken tick is.
                    for item in &ticked {
                        self.quick.toggle(*item);
                    }
                    self.tiles.try_set(&before);
                    self.sync_tiles_with_session();
                }
                cx.notify();
            }
        }
    }

    /// Grid / As arranged: saves the layout setting; a tiled share follows (the output stays).
    /// The panel's Follow me button (C#: `FollowMeToggled`): flips and saves the setting.
    pub fn toggle_follow_me(&mut self, cx: &mut Context<Self>) {
        self.settings.follow_me = !self.settings.follow_me;
        self.save();
        self.session.apply_settings(self.settings.clone());
        cx.notify();
    }

    pub fn set_tile_layout(&mut self, mode: TileLayoutMode, cx: &mut Context<Self>) {
        if self.settings.tile_layout_mode == mode {
            return;
        }
        self.settings.tile_layout_mode = mode;
        self.save();
        self.session.apply_settings(self.settings.clone());
        self.pump(cx);
        cx.notify();
    }

    /// The Tiled chip's right-click: forget the set (not while it is what the audience sees).
    pub fn forget_tiles(&mut self, cx: &mut Context<Self>) {
        if !self.session.is_tiled() {
            self.tiles.clear();
            cx.notify();
        }
    }

    /// While tiled, the tiled set is what the session shares: the set is put back in step with it,
    /// so ticks always work on the live tiling. False when not tiled.
    fn sync_tiles_with_session(&mut self) -> bool {
        let Some(CaptureTarget::Tiled(t)) = self.session.target() else { return false };
        let live: Vec<WindowId> = t.windows().iter().map(|w| w.hwnd).collect();
        if live != self.tiles.windows() {
            self.tiles.try_set(&live);
        }
        true
    }

    /// Whether the session shares this window, alone or as one of its tiles.
    pub fn session_shares(&self, hwnd: WindowId) -> bool {
        match self.session.target() {
            Some(CaptureTarget::Tiled(t)) => t.windows().iter().any(|w| w.hwnd == hwnd),
            Some(CaptureTarget::Window(w)) => w.hwnd == hwnd,
            _ => false,
        }
    }

    // ---- settings ----

    pub fn settings_path(&self) -> Option<std::path::PathBuf> {
        self.store.as_ref().map(|s| s.path().to_path_buf())
    }

    pub fn save(&self) {
        if let Some(store) = &self.store
            && let Err(e) = store.save(&self.settings)
        {
            tracing::error!("settings not saved: {e}");
        }
    }

    /// Settings' Save (G1): applies the edited settings and moves the hotkeys to their new chords.
    pub fn save_settings(&mut self, settings: AppSettings, cx: &mut Context<Self>) {
        let sharing = self.sharing_hotkeys;
        if sharing {
            self.set_sharing_hotkeys(false);
        }
        self.send(PlatformCommand::UnregisterHotkey("showPanel".into()));
        // What the panel changed while Settings was open is not Settings' to undo.
        let settings = AppSettings {
            tour_done: self.settings.tour_done || settings.tour_done,
            sharing_hints_shown: self.settings.sharing_hints_shown.max(settings.sharing_hints_shown),
            ..settings
        };
        self.apply_settings(settings, cx);
        self.register("showPanel", &self.settings.hotkeys.show_panel.clone());
        if sharing && self.session.is_active() {
            self.set_sharing_hotkeys(true);
        }
        tracing::info!("settings saved");
    }

    pub fn apply_settings(&mut self, settings: AppSettings, cx: &mut Context<Self>) {
        self.settings = settings.clone();
        self.session.apply_settings(settings);
        self.save();
        self.pump(cx);
        cx.notify();
    }

    // ---- hotkeys and the platform thread ----

    fn register(&mut self, id: &str, text: &str) {
        match HotkeyChord::parse(text) {
            Some(chord) => self.send(PlatformCommand::RegisterHotkey { id: id.into(), chord }),
            None => tracing::warn!("hotkey {id} {text:?} is not valid"),
        }
    }

    /// `Alt+Shift+1…9` follow the saved scenes while sharing.
    fn refresh_scene_hotkeys(&mut self) {
        if !self.sharing_hotkeys {
            return;
        }
        for i in 0..SceneList::MAX {
            self.send(PlatformCommand::UnregisterHotkey(format!("scene{i}")));
        }
        for i in 0..self.settings.scenes.len().min(SceneList::MAX) {
            self.register(&format!("scene{i}"), &format!("Alt+Shift+{}", i + 1));
        }
    }

    /// The state hotkeys belong to Ruya only while sharing.
    fn sync_sharing_hotkeys(&mut self) {
        let want = self.session.is_active();
        if want != self.sharing_hotkeys {
            self.set_sharing_hotkeys(want);
        }
    }

    fn set_sharing_hotkeys(&mut self, want: bool) {
        self.sharing_hotkeys = want;
        let h = self.settings.hotkeys.clone();
        let mut chords: Vec<(String, String)> = [
            ("toggleFreeze", h.toggle_freeze),
            ("toggleCover", h.toggle_cover),
            ("clearInk", h.clear_ink),
            ("zoom", h.zoom),
            ("draw", h.draw),
            ("spotlight", h.spotlight),
            ("redact", h.redact),
            ("fitToWindow", h.fit_to_window),
            ("addFrontApp", h.add_front_app),
        ]
        .into_iter()
        .map(|(id, text)| (id.to_string(), text))
        .collect();
        for i in 0..SceneList::MAX {
            if !want || i < self.settings.scenes.len() {
                chords.push((format!("scene{i}"), format!("Alt+Shift+{}", i + 1)));
            }
        }
        for (id, text) in chords {
            if want {
                self.register(&id, &text);
            } else {
                self.send(PlatformCommand::UnregisterHotkey(id));
            }
        }
    }

    /// Undo, redo and the colour letters belong to Ruya only while draw mode is on and no picker is
    /// open (C#: `SyncDrawHotkeys`); off, they reach the presented app again.
    pub fn sync_draw_hotkeys(&mut self) {
        let want = DrawKeys::held(self.session.draw_on(), self.picking, self.colour_picker_open);
        if want == self.draw_hotkeys {
            return;
        }
        self.draw_hotkeys = want;
        for (id, chord) in DrawKeys::chords() {
            if want {
                self.register(&id, &chord);
            } else {
                self.send(PlatformCommand::UnregisterHotkey(id));
            }
        }
    }

    /// Sets the ink colour for new strokes (a colour letter in draw mode, or the panel's swatch).
    pub fn set_ink_color(&mut self, hex: &str, cx: &mut Context<Self>) {
        if self.settings.ink_color != hex {
            let mut s = self.settings.clone();
            s.ink_color = hex.to_string();
            self.apply_settings(s, cx);
        }
    }

    fn on_platform(&mut self, ev: PlatformEvent, cx: &mut Context<Self>) {
        match ev {
            PlatformEvent::HotkeyPressed(id) => self.on_hotkey(&id, cx),
            PlatformEvent::HotkeyRegistered { id, result } => {
                let text = self.chord_text(&id);
                match result {
                    HotkeyRegistration::Ok => {}
                    HotkeyRegistration::Conflict if self.draw_hotkeys && DrawKeys::chords().iter().any(|(i, _)| *i == id) => {
                        self.notify(format!("Ruya couldn't take {text} while drawing: another app uses it."), cx)
                    }
                    HotkeyRegistration::Conflict => self.notify(format!("Hotkey {text} is in use by another app."), cx),
                    HotkeyRegistration::Invalid => self.notify(format!("Hotkey \"{text}\" is not valid. Change it in Settings."), cx),
                }
            }
            PlatformEvent::Foreground { window, ms_since_input } => {
                self.recent.touch(window);
                if self.picking {
                    return; // closing a picker re-activates the window behind it
                }
                let items = self.quick.items().to_vec();
                if let Err(e) = self.follow.on_activated_after(window, ms_since_input, self.session.view(), &items, self.settings.follow_me)
                {
                    self.notify(e, cx);
                }
                if self.session.is_tiled() {
                    self.session.refresh_stacking(); // a tiled window brought forward
                    self.pump(cx);
                }
            }
            PlatformEvent::OutsideClick(_) => cx.defer(|cx| {
                crate::menu::close(cx);
                crate::list::close(cx);
                crate::help::close(cx);
                crate::colour::close(cx);
            }),
            PlatformEvent::Tracked { .. } => {}
            PlatformEvent::MouseDown(at) => {
                if self.session.is_active() {
                    self.session.add_click(at); // a ripple for the audience, inside the shared area
                }
            }
        }
    }

    fn chord_text(&self, id: &str) -> String {
        let h = &self.settings.hotkeys;
        match id {
            "toggleFreeze" => h.toggle_freeze.clone(),
            "toggleCover" => h.toggle_cover.clone(),
            "clearInk" => h.clear_ink.clone(),
            "zoom" => h.zoom.clone(),
            "draw" => h.draw.clone(),
            "spotlight" => h.spotlight.clone(),
            "redact" => h.redact.clone(),
            "fitToWindow" => h.fit_to_window.clone(),
            "showPanel" => h.show_panel.clone(),
            other if DrawKeys::chords().iter().any(|(i, _)| i == other) => {
                DrawKeys::chords().into_iter().find(|(i, _)| i == other).map(|(_, c)| c).unwrap_or_default()
            }
            other => other
                .strip_prefix("scene")
                .and_then(|n| n.parse::<usize>().ok())
                .map_or(other.to_string(), |n| format!("Alt+Shift+{}", n + 1)),
        }
    }

    fn on_hotkey(&mut self, id: &str, cx: &mut Context<Self>) {
        tracing::debug!(id, "hotkey");
        match id {
            "toggleFreeze" => self.toggle(StateToggle::Freeze, cx),
            "toggleCover" => self.toggle(StateToggle::Cover, cx),
            "clearInk" => self.session.clear_ink(),
            "zoom" => self.session.toggle_zoom(),
            "draw" => self.session.toggle_draw(),
            "spotlight" => self.session.toggle_spotlight(),
            "redact" => self.session.toggle_redact(),
            "fitToWindow" => self.fit_to_window(cx),
            "addFrontApp" => self.add_front_app_hotkey(cx),
            "inkUndo" => {
                self.session.undo_ink();
            }
            "inkRedo" | "inkRedoShift" => {
                self.session.redo_ink();
            }
            "showPanel" => {
                if self.picking {
                    self.mode_before_pick = Some(PanelMode::Full); // shown once the picker closes
                } else {
                    cx.defer(crate::panel::toggle);
                }
            }
            other => {
                if let Some(i) = other.strip_prefix("scene").and_then(|n| n.parse::<usize>().ok()) {
                    self.activate_scene(i, cx);
                } else if let Some(hex) = DrawKeys::colour_key(other).and_then(InkPalette::hex_for) {
                    self.set_ink_color(hex, cx);
                }
            }
        }
        self.pump(cx);
        cx.notify();
    }
}

fn throwaway_settings() -> (AppSettings, Option<SettingsStore>) {
    let path = std::env::temp_dir().join(format!("ruya-selftest-{}", std::process::id())).join("settings.json");
    tracing::info!(path = %path.display(), "throwaway settings");
    (AppSettings::default(), Some(SettingsStore::new(path)))
}

fn load_settings() -> (AppSettings, Option<SettingsStore>) {
    let Some(app_data) = std::env::var_os("APPDATA").map(std::path::PathBuf::from) else {
        tracing::warn!("no %APPDATA%: settings are not kept");
        return (AppSettings::default(), None);
    };
    let path = SettingsStore::default_path(&app_data);
    if let Err(e) = SettingsStore::adopt_legacy(&SettingsStore::legacy_path(&app_data), &path) {
        tracing::warn!("old Guckloch settings not adopted: {e}");
    }
    let store = SettingsStore::new(path);
    match store.load() {
        Ok(s) => (s, Some(store)),
        Err(e) => {
            tracing::error!("settings not loaded ({e}); using defaults");
            (AppSettings::default(), Some(store))
        }
    }
}

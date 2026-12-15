//! One sharing session: capture → render loop → output window (C#: `PresentationSession`).
//!
//! Lives on one thread (the UI thread). What happens elsewhere (a capture ending, the shared
//! window moving) is queued and handled in [`Session::process_inputs`]; the session tells its
//! owner through the waker that there is something to process. What changed is reported as
//! [`SessionEvent`]s, collected until [`Session::take_events`].
//!
//! Tiled shares (2–4 windows side by side) arrive with M8: starting one is refused for now.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, Weak};

use ruya_core::effects::{Redactions, WindowRedactions, ZoomFollower};
use ruya_core::geometry::{CropInsets, OutputPlacement, PointI, RectI, RegionMath, Vec2};
use ruya_core::ink::{InkHistory, InkModel, InkPen, InkTool, RippleModel};
use ruya_core::presentation::{PresentationState, RenderOverlays, StateToggle};
use ruya_core::settings::AppSettings;
use ruya_core::window::WindowId;

use crate::backend::{Backend, CaptureSource, Crop, OutputHost, OverlaySource, Pipeline, Redraw, Signal, SignalSink};
use crate::target::{CaptureTarget, Monitor, RegionTarget};
use crate::tile::{SessionShared, Tile, TileShared, closed_notice, initial_size, ink_style};

/// What changed, in order.
#[derive(Clone, PartialEq, Debug)]
pub enum SessionEvent {
    Started,
    Stopped,
    /// The target changed while sharing; the output window stayed the same.
    TargetSwitched,
    /// Single ↔ tiled, or a share started or stopped.
    TilesChanged,
    StateChanged(PresentationState),
    /// A message for the presenter.
    Notice(String),
    /// The shared area moved or resized on screen.
    TargetScreenRectChanged(RectI),
    /// False while the shared window is minimised or closed (overlays hide).
    TargetVisibleChanged(bool),
    /// The output window overlaps the shared region (a mirror effect).
    OverlapChanged(bool),
    OutputShownChanged,
    /// Spotlight, zoom, draw or redact mode switched on or off.
    EffectsChanged,
}

/// What Follow me reads of the session.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SessionView {
    pub active: bool,
    pub state: PresentationState,
    pub tiled: bool,
    /// The shared window, or [`WindowId::NONE`].
    pub shared: WindowId,
}

pub const TILED_LATER: &str = "Sharing several windows side by side is not available yet.";

const MINIMIZED_NOTICE: &str = "The shared window is minimized; the audience sees the last frame until you restore it.";
const OVERLAP_NOTICE: &str =
    "The output window overlaps the shared region. Move it to another monitor, or behind another window, to avoid a mirror effect.";

struct Input {
    tag: u64,
    signal: Signal,
}

type Inbox = Arc<Mutex<VecDeque<Input>>>;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Session<B: Backend> {
    backend: B,
    settings: Arc<AppSettings>,
    shared: Arc<SessionShared>,
    output: Option<B::Output>,
    output_gen: u64,
    tile: Option<Tile<B>>,
    /// Stand-ins while idle, so the per-target members always answer.
    idle: Arc<TileShared>,
    window_redactions: Arc<WindowRedactions>,
    history: InkHistory,
    state: PresentationState,
    before_cover: Option<PresentationState>,
    zoom_on: bool,
    draw_on: bool,
    redact_on: bool,
    output_shown: bool,
    overlaps: bool,
    preview_enabled: bool,
    events: Vec<SessionEvent>,
    inbox: Inbox,
    wake: Arc<Mutex<Option<Redraw>>>,
    next_gen: u64,
}

impl<B: Backend> Session<B> {
    pub fn new(backend: B, settings: AppSettings) -> Self {
        let settings = Arc::new(settings);
        let shared = Arc::new(SessionShared::new(settings.clone(), backend.cursor()));
        let idle = Arc::new(TileShared::new(shared.clone(), Arc::new(Redactions::new())));
        idle.zoom.set_target_level(settings.zoom.level);
        let mut history = InkHistory::new();
        history.keep(std::slice::from_ref(&idle.ink));
        Self {
            backend,
            settings,
            shared,
            output: None,
            output_gen: 0,
            tile: None,
            idle,
            window_redactions: Arc::new(WindowRedactions::new()),
            history,
            state: PresentationState::Live,
            before_cover: None,
            zoom_on: false,
            draw_on: false,
            redact_on: false,
            output_shown: false,
            overlaps: false,
            preview_enabled: false,
            events: Vec::new(),
            inbox: Arc::default(),
            wake: Arc::default(),
            next_gen: 0,
        }
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    /// Called from any thread when signals wait for [`Self::process_inputs`].
    pub fn set_waker(&self, wake: impl Fn() + Send + Sync + 'static) {
        *lock(&self.wake) = Some(Arc::new(wake));
    }

    /// The events since the last call, in order.
    pub fn take_events(&mut self) -> Vec<SessionEvent> {
        std::mem::take(&mut self.events)
    }

    fn emit(&mut self, e: SessionEvent) {
        self.events.push(e);
    }

    fn sink(&mut self) -> (u64, SignalSink) {
        self.next_gen += 1;
        let tag = self.next_gen;
        let (inbox, wake) = (self.inbox.clone(), self.wake.clone());
        let sink: SignalSink = Arc::new(move |signal| {
            lock(&inbox).push_back(Input { tag, signal });
            let w = lock(&wake).clone();
            if let Some(w) = w {
                w();
            }
        });
        (tag, sink)
    }

    // ---- what is shared ----

    pub fn is_active(&self) -> bool {
        self.tile.is_some()
    }

    pub fn is_tiled(&self) -> bool {
        false
    }

    pub fn target(&self) -> Option<&CaptureTarget> {
        self.tile.as_ref().map(|t| &t.target)
    }

    /// The shared area on screen (the region, or the cropped part of the window).
    pub fn target_screen_rect(&self) -> Option<RectI> {
        self.tile.as_ref().and_then(|t| t.shared.rect())
    }

    pub fn view(&self) -> SessionView {
        SessionView {
            active: self.is_active(),
            state: self.state,
            tiled: self.is_tiled(),
            shared: self.target().and_then(CaptureTarget::hwnd).unwrap_or(WindowId::NONE),
        }
    }

    /// The window the meeting app shares, or [`WindowId::NONE`] when idle.
    pub fn output_id(&self) -> WindowId {
        self.output.as_ref().map_or(WindowId::NONE, |o| o.id())
    }

    pub fn output_screen_bounds(&self) -> Option<RectI> {
        self.output.as_ref().map(|o| o.screen_bounds())
    }

    /// False while the output window is parked off-screen (the default for every share).
    pub fn output_shown(&self) -> bool {
        self.output_shown
    }

    pub fn output_overlaps_region(&self) -> bool {
        self.overlaps
    }

    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }

    fn start_state(&self) -> PresentationState {
        if self.settings.start_covered { PresentationState::Covered } else { PresentationState::Live }
    }

    fn current(&self) -> &Arc<TileShared> {
        self.tile.as_ref().map_or(&self.idle, |t| &t.shared)
    }

    pub fn ink(&self) -> &Arc<InkModel> {
        &self.current().ink
    }

    pub fn ripples(&self) -> &Arc<RippleModel> {
        &self.current().ripples
    }

    /// Areas blurred for the audience. Kept across switches; Stop clears them.
    pub fn redactions(&self) -> &Arc<Redactions> {
        &self.current().redactions
    }

    pub fn zoom(&self) -> &Arc<ZoomFollower> {
        &self.current().zoom
    }

    /// The zoomed part of the shared area on screen; `None` when not zoomed.
    pub fn zoom_screen_rect(&self) -> Option<RectI> {
        self.tile.as_ref().and_then(|t| t.shared.zoom_rect())
    }

    // ---- start, switch, stop ----

    /// Starts sharing `target`, stopping any share first. On failure the session is left idle.
    pub fn start(&mut self, target: CaptureTarget) -> Result<(), String> {
        self.stop();
        if matches!(target, CaptureTarget::Tiled(_)) {
            return Err(TILED_LATER.into());
        }
        let size = initial_size(&self.backend, &target);
        let bounds: Vec<RectI> = self.backend.monitors().iter().map(|m| m.bounds).collect();
        let (tag, closed) = self.sink();
        let output = self.backend.create_output(size, OutputPlacement::offscreen(&bounds), closed)?; // parked from the first frame
        output.set_preview_enabled(self.preview_enabled);
        let tile = self.build_tile(&output, target)?; // the output closes with it on failure
        self.output = Some(output);
        self.output_gen = tag;
        self.tile = Some(tile);
        self.keep_history();
        let s = self.start_state();
        self.set_state(s); // the loop already started in this state: no live frame slips out first
        self.emit(SessionEvent::TilesChanged);
        self.emit(SessionEvent::Started);
        Ok(())
    }

    fn build_tile(&mut self, output: &B::Output, target: CaptureTarget) -> Result<Tile<B>, String> {
        let shared = Arc::new(TileShared::new(self.shared.clone(), Arc::new(Redactions::new())));
        shared.zoom.set_enabled(self.zoom_on);
        shared.zoom.set_target_level(self.settings.zoom.level);
        let overlays: OverlaySource = {
            let s = shared.clone();
            Arc::new(move || s.build_overlays())
        };
        let mut pipeline = self.backend.create_pipeline(output, overlays, self.start_state())?;
        if let Some(n) = pipeline.set_placeholder(&self.settings.placeholder) {
            self.emit(SessionEvent::Notice(n));
        }
        let redraw = pipeline.redraw_handle();
        shared.ink.on_changed(move || redraw());
        let mut tile = Tile { shared, pipeline, target: target.clone(), watch: None, title: String::new(), source_gen: 0, watch_gen: 0 };
        self.retarget(&mut tile, &target)?;
        self.hook_redactions(&tile);
        Ok(tile)
    }

    /// Redraws when the boxes change, and remembers a window's boxes for the session.
    fn hook_redactions(&self, tile: &Tile<B>) {
        let redraw = tile.pipeline.redraw_handle();
        let window = tile.target.hwnd();
        let store = Arc::downgrade(&self.window_redactions);
        let boxes: Weak<Redactions> = Arc::downgrade(&tile.shared.redactions);
        tile.shared.redactions.on_changed(move || {
            redraw();
            if let (Some(w), Some(store), Some(boxes)) = (window, store.upgrade(), boxes.upgrade()) {
                store.remember(w, &boxes);
            }
        });
    }

    /// Points the tile's pipeline at `target` (C#: `StartTarget`). On failure the tile keeps its
    /// previous source and watch.
    fn retarget(&mut self, tile: &mut Tile<B>, target: &CaptureTarget) -> Result<(), String> {
        let old_watch = tile.watch.take();
        let old_watch_gen = tile.watch_gen;
        let attached = match target {
            CaptureTarget::Region(r) => {
                let (tag, closed) = self.sink();
                tile.pipeline.attach(CaptureSource::Monitor(r.monitor), region_crop(r), closed).map(|()| tag)
            }
            CaptureTarget::Window(w) => {
                tile.title = self.backend.title_of(w.hwnd);
                let (wtag, events) = self.sink();
                tile.watch = Some(self.backend.watch(w.hwnd, events));
                tile.watch_gen = wtag;
                let (tag, closed) = self.sink();
                tile.pipeline.attach(CaptureSource::Window(w.hwnd), Crop::Insets(w.insets), closed).map(|()| tag)
            }
            CaptureTarget::Tiled(_) => Err(TILED_LATER.to_string()),
        };
        match attached {
            Ok(tag) => {
                tile.source_gen = tag;
                drop(old_watch);
            }
            Err(e) => {
                tile.watch = old_watch;
                tile.watch_gen = old_watch_gen;
                return Err(e);
            }
        }
        let rect = match target {
            CaptureTarget::Region(r) => r.region,
            CaptureTarget::Window(w) => tile.window_screen_rect(&self.backend, w.hwnd, w.insets),
            CaptureTarget::Tiled(_) => unreachable!(),
        };
        tile.shared.set_rect(Some(rect));
        self.emit(SessionEvent::TargetScreenRectChanged(rect));
        Ok(())
    }

    /// Shares something else while keeping the output window, which the meeting app is sharing.
    /// The state is kept; ink is cleared; redactions stay. Starts a session when idle. On failure
    /// the current share keeps running.
    pub fn switch_target(&mut self, target: CaptureTarget) -> Result<(), String> {
        let Some(mut tile) = self.tile.take() else { return self.start(target) };
        if matches!(target, CaptureTarget::Tiled(_)) {
            self.tile = Some(tile);
            return Err(TILED_LATER.into());
        }
        // A window coming back gets its stored boxes too, before its first frame.
        if let CaptureTarget::Window(w) = &target {
            self.window_redactions.merge(w.hwnd, &tile.shared.redactions);
        }
        let switched = self.retarget(&mut tile, &target);
        if switched.is_ok() {
            tile.target = target;
            self.hook_redactions(&tile);
            tile.shared.set_closed(false);
            tile.shared.ink.clear();
            self.emit(SessionEvent::TargetVisibleChanged(true)); // the old target may have been minimised or closed
        }
        self.tile = Some(tile);
        switched?;
        self.update_overlap();
        self.history.reset(); // the ink was cleared for the new target: nothing to take back
        self.emit(SessionEvent::TargetSwitched);
        Ok(())
    }

    pub fn stop(&mut self) {
        if self.tile.is_none() && self.output.is_none() {
            return;
        }
        let had_tile = self.tile.is_some();
        if let Some(t) = self.tile.take() {
            if let Some(w) = t.target.hwnd() {
                self.window_redactions.remember(w, &t.shared.redactions);
            }
            drop(t); // its loop stops before the output window goes
        }
        self.keep_history();
        self.output = None;
        self.overlaps = false;
        if self.output_shown {
            self.output_shown = false;
            self.emit(SessionEvent::OutputShownChanged);
        }
        self.idle.ink.clear();
        self.history.reset();
        self.state = PresentationState::Live;
        self.shared.set_state(PresentationState::Live);
        self.before_cover = None;
        self.set_effects(false, false, false, false);
        self.idle.redactions.clear();
        self.window_redactions.clear();
        if had_tile {
            self.emit(SessionEvent::TilesChanged);
        }
        self.emit(SessionEvent::Stopped);
    }

    // ---- signals ----

    /// Handles what happened on other threads since the last call.
    pub fn process_inputs(&mut self) {
        loop {
            let next = lock(&self.inbox).pop_front();
            let Some(i) = next else { break };
            self.handle(i);
        }
    }

    fn handle(&mut self, i: Input) {
        if i.signal == Signal::OutputClosed {
            if i.tag == self.output_gen && self.output.is_some() {
                self.stop();
            }
            return;
        }
        let Some(tile) = &self.tile else { return };
        let (source, watch) = (tile.source_gen == i.tag, tile.watch_gen == i.tag && tile.watch.is_some());
        let target = tile.target.clone();
        match (i.signal, &target) {
            (Signal::SourceClosed, CaptureTarget::Window(_)) if source => self.on_target_closed(),
            (Signal::SourceClosed, CaptureTarget::Region(_)) if source => {
                self.set_state(PresentationState::Covered);
                self.emit(SessionEvent::Notice("The shared monitor was disconnected.".into()));
            }
            (Signal::WindowDestroyed, _) if watch => self.on_target_closed(),
            (Signal::WindowBounds(b), CaptureTarget::Window(w)) if watch => {
                let rect = w.insets.resolve(b.size()).map_or(b, |r| r.offset(b.top_left()));
                if let Some(t) = &self.tile {
                    t.shared.set_rect(Some(rect));
                }
                self.emit(SessionEvent::TargetScreenRectChanged(rect));
                self.update_overlap();
            }
            (Signal::WindowMinimized(m), _) if watch => {
                self.emit(SessionEvent::TargetVisibleChanged(!m));
                if m {
                    self.emit(SessionEvent::Notice(MINIMIZED_NOTICE.into()));
                }
            }
            _ => {}
        }
    }

    /// A single share goes Covered when its window closes (the capture and the watch both say so: once).
    fn on_target_closed(&mut self) {
        let Some(tile) = &self.tile else { return };
        let Some(w) = tile.target.hwnd() else { return };
        if tile.shared.closed() {
            return;
        }
        tile.shared.set_closed(true);
        let title = self.backend.title_of(w);
        let title = if title.is_empty() { tile.title.clone() } else { title };
        self.set_state(PresentationState::Covered);
        self.emit(SessionEvent::Notice(closed_notice(&title, false)));
        self.emit(SessionEvent::TargetVisibleChanged(false));
    }

    // ---- state ----

    pub fn state(&self) -> PresentationState {
        self.state
    }

    /// The state before the output was last covered, by any route (hotkey, panel, tray).
    pub fn state_before_cover(&self) -> Option<PresentationState> {
        self.before_cover
    }

    pub fn set_state(&mut self, s: PresentationState) {
        let changed = self.state != s;
        if changed && s == PresentationState::Covered {
            self.before_cover = Some(self.state);
        }
        self.state = s;
        self.shared.set_state(s);
        if let Some(t) = &mut self.tile {
            t.pipeline.set_state(s);
        }
        if changed {
            self.emit(SessionEvent::StateChanged(s));
        }
    }

    /// Applies a toggle hotkey.
    pub fn toggle(&mut self, toggle: StateToggle) {
        let next = toggle.next(self.state, self.before_cover);
        self.set_state(next);
    }

    // ---- effects ----

    pub fn zoom_on(&self) -> bool {
        self.zoom_on
    }

    pub fn spotlight_on(&self) -> bool {
        self.shared.spotlight()
    }

    /// Draw mode: dragging over the shared area draws instead of reaching the app.
    pub fn draw_on(&self) -> bool {
        self.draw_on
    }

    /// Redact mode: dragging over the shared area adds a blurred box.
    pub fn redact_on(&self) -> bool {
        self.redact_on
    }

    pub fn toggle_zoom(&mut self) {
        self.set_effects(!self.zoom_on, self.spotlight_on(), self.draw_on, self.redact_on);
    }

    pub fn toggle_spotlight(&mut self) {
        self.set_effects(self.zoom_on, !self.spotlight_on(), self.draw_on, self.redact_on);
    }

    /// Draw mode on or off (and redact mode off: both catch the mouse); only while sharing.
    pub fn toggle_draw(&mut self) {
        if self.is_active() || self.draw_on {
            self.set_effects(self.zoom_on, self.spotlight_on(), !self.draw_on, false);
        }
    }

    /// Redact mode on or off (and draw mode off); only while sharing.
    pub fn toggle_redact(&mut self) {
        if self.is_active() || self.redact_on {
            self.set_effects(self.zoom_on, self.spotlight_on(), false, !self.redact_on);
        }
    }

    fn set_effects(&mut self, zoom: bool, spotlight: bool, draw: bool, redact: bool) {
        if (zoom, spotlight, draw, redact) == (self.zoom_on, self.spotlight_on(), self.draw_on, self.redact_on) {
            return;
        }
        self.zoom_on = zoom;
        self.idle.zoom.set_enabled(zoom);
        if let Some(t) = &self.tile {
            t.shared.zoom.set_enabled(zoom);
        }
        self.shared.set_spotlight(spotlight);
        self.draw_on = draw;
        self.redact_on = redact;
        if let Some(t) = &self.tile {
            t.request_redraw();
        }
        self.emit(SessionEvent::EffectsChanged);
    }

    // ---- ink ----

    fn keep_history(&mut self) {
        let mut models = vec![self.idle.ink.clone()];
        if let Some(t) = &self.tile {
            models.insert(0, t.shared.ink.clone());
        }
        self.history.keep(&models);
    }

    /// Takes back the last stroke or Clear ink; false when there is nothing to undo.
    pub fn undo_ink(&mut self) -> bool {
        self.history.undo()
    }

    pub fn redo_ink(&mut self) -> bool {
        self.history.redo()
    }

    /// Removes all annotation ink (undoable).
    pub fn clear_ink(&mut self) {
        let ink = self.ink().clone();
        self.history.batch(|| ink.clear());
    }

    /// A pen for the next stroke: the shape in the ink colour and width from the settings.
    pub fn pen_for(&self, tool: InkTool) -> InkPen {
        let style = ink_style(&self.settings);
        InkPen { tool, color_rgba: style.color_rgba, width: style.width }
    }

    // ---- settings, pointer, preview ----

    /// Applies edited settings to the running session (placeholder, ink style, zoom level).
    pub fn apply_settings(&mut self, settings: AppSettings) {
        let placeholder_changed = settings.placeholder != self.settings.placeholder;
        self.settings = Arc::new(settings);
        self.shared.set_settings(self.settings.clone());
        let level = self.settings.zoom.level;
        self.idle.zoom.set_target_level(level);
        let mut notice = None;
        if let Some(t) = &mut self.tile {
            t.shared.zoom.set_target_level(level);
            if placeholder_changed {
                notice = t.pipeline.set_placeholder(&self.settings.placeholder);
            }
            t.request_redraw();
        }
        if let Some(n) = notice {
            self.emit(SessionEvent::Notice(n));
        }
    }

    /// Screen (physical px) → output space, or `None` outside the shared area.
    pub fn screen_to_output(&self, p: PointI) -> Option<Vec2> {
        self.tile.as_ref().and_then(|t| t.shared.screen_to_output(p))
    }

    /// A click anywhere on screen; inside the shared area it becomes a ripple.
    pub fn add_click(&self, p: PointI) {
        let Some(t) = &self.tile else { return };
        if let Some(at) = t.shared.screen_to_output(p) {
            t.shared.ripples.add(at, t.shared.now());
            t.request_redraw();
        }
    }

    /// The overlays for the next frame (what the render thread asks for).
    pub fn build_overlays(&self) -> RenderOverlays {
        self.tile.as_ref().map_or_else(RenderOverlays::empty, |t| t.shared.build_overlays())
    }

    /// The panel wants its audience preview. Turning it on asks for one fresh render: on a still
    /// screen nothing else would draw.
    pub fn set_preview_enabled(&mut self, on: bool) {
        let turned_on = on && !self.preview_enabled;
        self.preview_enabled = on;
        if let Some(o) = &self.output {
            o.set_preview_enabled(on);
        }
        if turned_on && let Some(t) = &self.tile {
            t.request_redraw();
        }
    }

    pub fn preview_enabled(&self) -> bool {
        self.preview_enabled
    }

    // ---- the shared area and the output window ----

    /// The presenter moved or resized the frame. A region stays on one monitor (the capture
    /// switches monitors if needed); a window is re-cropped.
    pub fn update_target_screen_rect(&mut self, requested: RectI) {
        let Some(mut tile) = self.tile.take() else { return };
        match tile.target.clone() {
            CaptureTarget::Region(t) => {
                let monitors = self.backend.monitors();
                let bounds: Vec<RectI> = monitors.iter().map(|m| m.bounds).collect();
                let region = RegionMath::clamp_to_monitor(requested, &bounds);
                let next = RegionTarget { region, monitor: Monitor::for_rect(&monitors, region) };
                let moved = if next.monitor.handle != t.monitor.handle {
                    let (tag, closed) = self.sink();
                    tile.pipeline.attach(CaptureSource::Monitor(next.monitor), region_crop(&next), closed).map(|()| tile.source_gen = tag)
                } else {
                    tile.pipeline.set_crop(region_crop(&next));
                    Ok(())
                };
                if moved.is_ok() {
                    tile.target = CaptureTarget::Region(next);
                    tile.shared.set_rect(Some(region));
                    self.emit(SessionEvent::TargetScreenRectChanged(region));
                }
            }
            CaptureTarget::Window(w) => {
                if let Some(watch) = &tile.watch {
                    use crate::backend::WindowWatch;
                    let b = watch.bounds();
                    let local = requested.offset(PointI::new(-b.x, -b.y)).intersect(&RectI::new(0, 0, b.width, b.height));
                    if local.width >= RegionMath::MIN_SIZE && local.height >= RegionMath::MIN_SIZE {
                        self.tile = Some(tile);
                        self.set_crop(w.hwnd, CropInsets::from_rect(b.size(), local));
                        self.update_overlap();
                        return;
                    }
                }
            }
            CaptureTarget::Tiled(_) => {}
        }
        self.tile = Some(tile);
        self.update_overlap();
    }

    fn set_crop(&mut self, hwnd: WindowId, insets: CropInsets) {
        let Some(mut tile) = self.tile.take() else { return };
        if tile.target == CaptureTarget::window(hwnd, insets) {
            self.tile = Some(tile);
            return;
        }
        tile.pipeline.set_crop(Crop::Insets(insets));
        tile.target = CaptureTarget::window(hwnd, insets);
        let rect = tile.window_screen_rect(&self.backend, hwnd, insets);
        tile.shared.set_rect(Some(rect));
        self.tile = Some(tile);
        self.emit(SessionEvent::TargetScreenRectChanged(rect));
    }

    /// Brings the output window onto a screen, or parks it off-screen again.
    pub fn toggle_output_shown(&mut self) {
        if self.output.is_none() {
            return;
        }
        self.output_shown = !self.output_shown;
        match self.target_screen_rect() {
            Some(rect) if self.output_shown => {
                let warn = matches!(self.target(), Some(CaptureTarget::Region(_)));
                self.place_output(rect, warn, true);
            }
            _ => self.park_output(),
        }
        self.emit(SessionEvent::OutputShownChanged);
    }

    /// The monitors changed: a monitor added to the right would otherwise show the parked window.
    pub fn on_display_changed(&mut self) {
        if !self.output_shown {
            self.park_output();
        }
    }

    fn park_output(&mut self) {
        let Some(o) = &self.output else { return };
        let bounds: Vec<RectI> = self.backend.monitors().iter().map(|m| m.bounds).collect();
        o.move_to(OutputPlacement::offscreen(&bounds), false);
        self.update_overlap();
    }

    /// Moves the output window where it will not be captured into itself.
    fn place_output(&mut self, region: RectI, warn_on_overlap: bool, to_front: bool) {
        let Some(o) = &self.output else { return };
        let work_areas: Vec<RectI> = self.backend.monitors().iter().map(|m| m.work_area).collect();
        let placement = OutputPlacement::choose(region, &work_areas, o.outer_size());
        o.move_to(placement.position, to_front);
        if !warn_on_overlap {
            return;
        }
        self.overlaps = placement.overlaps_region;
        self.emit(SessionEvent::OverlapChanged(placement.overlaps_region));
        if placement.overlaps_region {
            self.emit(SessionEvent::Notice(OVERLAP_NOTICE.into()));
        }
    }

    fn update_overlap(&mut self) {
        let (Some(o), Some(CaptureTarget::Region(t))) = (&self.output, self.target()) else { return };
        let overlap = o.screen_bounds().intersects(&t.region);
        if overlap != self.overlaps {
            self.overlaps = overlap;
            self.emit(SessionEvent::OverlapChanged(overlap));
        }
    }
}

impl<B: Backend> Drop for Session<B> {
    fn drop(&mut self) {
        self.stop();
    }
}

fn region_crop(t: &RegionTarget) -> Crop {
    Crop::Fixed(t.region.offset(PointI::new(-t.monitor.bounds.x, -t.monitor.bounds.y)))
}

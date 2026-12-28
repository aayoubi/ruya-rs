//! One sharing session: capture → render loop → output window (C#: `PresentationSession`).
//!
//! Lives on one thread (the UI thread). What happens elsewhere (a capture ending, the shared
//! window moving) is queued and handled in [`Session::process_inputs`]; the session tells its
//! owner through the waker that there is something to process. What changed is reported as
//! [`SessionEvent`]s, collected until [`Session::take_events`].
//!
//! A single share has one tile drawing into the output window. A tiled share (2–4 windows) has a
//! tile per window, each drawing into its own target, and a tiler scaling them into the output.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, Weak};

use ruya_core::effects::{HiddenApps, Hiding, Redactions, WindowRedactions, ZoomFollower};
use ruya_core::geometry::{
    ArrangedLayout, ArrangedRects, Arrangement, CropInsets, OutputPlacement, PointI, RectI, RegionMath, TileLayout, TileStacking, Vec2,
};
use ruya_core::ink::{InkHistory, InkModel, InkPen, InkTool, RippleModel};
use ruya_core::presentation::{PresentationState, RenderOverlays, StateToggle};
use ruya_core::settings::{AppSettings, TileLayoutMode};
use ruya_core::window::WindowId;

use crate::backend::{Backend, CaptureSource, Crop, OutputHost, OverlaySource, Pipeline, Redraw, Signal, SignalSink, TiledFxSource, Tiler};
use crate::target::{CaptureTarget, Monitor, RegionTarget, TiledTarget, WindowTarget};
use crate::tile::{SessionShared, Tile, TileShared, closed_notice, effective_state, initial_size, ink_style};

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

pub const ARRANGED_FALLBACK: &str = "As arranged needs all windows on the same monitor";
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
    /// The shared targets: one for a single share, 2–4 while tiled (in cell order).
    tiles: Vec<Tile<B>>,
    /// Scales the tiles into the output while tiled.
    tiler: Option<B::Tiler>,
    /// What a tiled share shares, with each window's current crop.
    tiled_target: Option<CaptureTarget>,
    /// As arranged: each window's last on-screen place, for the whole share (a minimised window
    /// keeps its place).
    arranged_rects: ArrangedRects,
    /// The picture as last computed (`None`: the grid), published to the tiler once Live.
    arrangement: Option<Arrangement>,
    /// The windows aren't on one monitor: the grid shows (told once per time it happens).
    arranged_fallback: bool,
    /// A layout change waiting for Live (the audience's picture doesn't change outside Live).
    arrangement_pending: bool,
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
        let shared = Arc::new(SessionShared::new(settings.clone(), backend.cursor(), backend.z_ranks()));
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
            tiles: Vec::new(),
            tiler: None,
            tiled_target: None,
            arranged_rects: ArrangedRects::new(),
            arrangement: None,
            arranged_fallback: false,
            arrangement_pending: false,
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
        !self.tiles.is_empty()
    }

    /// True while 2–4 windows are shared side by side.
    pub fn is_tiled(&self) -> bool {
        self.tiler.is_some()
    }

    /// True while a tiled share shows its windows as arranged on the desktop (the layout setting
    /// says so and they share a monitor).
    pub fn is_arranged(&self) -> bool {
        self.shared.arranged()
    }

    /// The picture the audience gets while arranged (canvas, where each window sits, which is in front).
    pub fn arrangement(&self) -> Option<Arrangement> {
        self.shared.arrangement()
    }

    /// Recomputes the As arranged picture (C#: `TileStackingController.Refresh`). The session
    /// calls it when windows move or close; the app also calls it on foreground changes and on a
    /// timer, for z-order changes nothing reports.
    pub fn refresh_stacking(&mut self) {
        let (next, fallback) = match self.compute_arrangement() {
            Ok(a) => (a, false),
            Err(()) => (None, true),
        };
        if fallback && !self.arranged_fallback {
            self.emit(SessionEvent::Notice(ARRANGED_FALLBACK.into()));
        }
        self.arranged_fallback = fallback;
        if next != self.arrangement {
            self.arrangement = next;
            self.apply_arrangement();
        }
    }

    /// The arranged picture, `Ok(None)` for the grid, `Err` when the windows are on different monitors.
    fn compute_arrangement(&mut self) -> Result<Option<Arrangement>, ()> {
        if self.tiler.is_none() || self.settings.tile_layout_mode != TileLayoutMode::Arranged {
            return Ok(None);
        }
        let monitors: Vec<RectI> = self.backend.monitors().iter().map(|m| m.bounds).collect();
        let mut shown = Vec::new();
        let mut rects = Vec::new();
        for (i, t) in self.tiles.iter().enumerate() {
            let (Some(r), Some(w)) = (t.shared.rect(), t.target.hwnd()) else { continue };
            if t.shared.closed() {
                continue; // a closed window leaves the picture
            }
            if let Some(place) = self.arranged_rects.update(w, r, &monitors) {
                shown.push(i);
                rects.push(place);
            }
        }
        if shown.is_empty() {
            return Ok(None);
        }
        let Some(m) = ArrangedLayout::common_monitor(&rects, &monitors) else { return Err(()) };
        let windows: Vec<WindowId> = self.tiles.iter().map(|t| t.target.hwnd().unwrap_or(WindowId::NONE)).collect();
        let all = (self.backend.z_ranks())(&windows);
        let ranks: Vec<i32> = shown.iter().map(|&i| all[i]).collect();
        let Some(a) = ArrangedLayout::arrange(&rects, &ranks, monitors[m]) else { return Ok(None) };
        // Back to the session's tile indices; a tile left out gets an empty place and is never drawn.
        let mut placed = vec![RectI::default(); self.tiles.len()];
        for (k, &i) in shown.iter().enumerate() {
            placed[i] = a.placed[k];
        }
        Ok(Some(Arrangement { placed, back_to_front: a.back_to_front.iter().map(|&k| shown[k]).collect(), ..a }))
    }

    /// Publishes the picture to the tiler and gives each tile its place (or its grid cell again).
    /// While tiled and not Live it waits for Live: like the tiler's held layout, the tiles'
    /// effects (ink width, zoom) must not change then.
    fn apply_arrangement(&mut self) {
        if self.tiler.is_some() && self.state != PresentationState::Live {
            self.arrangement_pending = true;
            return;
        }
        self.arrangement_pending = false;
        let was = self.shared.arranged();
        let a = self.arrangement.clone().filter(|_| self.tiler.is_some());
        match &a {
            // The place is 1:1 with the window's crop, so effects drawn in the tile keep their size.
            Some(a) => {
                for (t, p) in self.tiles.iter().zip(&a.placed) {
                    t.shared.set_cell(Some(*p));
                }
            }
            None if self.tiler.is_some() && self.tiles.len() >= 2 => {
                let cells = TileLayout::cells(self.tiles.len(), TileLayout::CANVAS, TileLayout::GAP);
                for (t, c) in self.tiles.iter().zip(cells) {
                    t.shared.set_cell(Some(c));
                }
            }
            None => {}
        }
        let now = a.is_some();
        self.shared.set_arrangement(a);
        self.redraw_all();
        if was != now && self.tiler.is_some() {
            self.emit(SessionEvent::TilesChanged); // the panel's line says Arranged or Tiled
        }
    }

    fn primary(&self) -> Option<&Tile<B>> {
        self.tiles.first()
    }

    /// What is shared: the single target, or the tiled one with each window's current crop.
    pub fn target(&self) -> Option<&CaptureTarget> {
        if self.tiler.is_some() { self.tiled_target.as_ref() } else { self.primary().map(|t| &t.target) }
    }

    /// The shared area on screen (the region, or the cropped part of the window; the first tile's
    /// while tiled).
    pub fn target_screen_rect(&self) -> Option<RectI> {
        self.primary().and_then(|t| t.shared.rect())
    }

    /// Each tile's window, area on screen and whether it was closed, in cell order.
    pub fn tile_rects(&self) -> Vec<(Option<WindowId>, Option<RectI>, bool)> {
        self.tiles.iter().map(|t| (t.target.hwnd(), t.shared.rect(), t.shared.closed())).collect()
    }

    /// For each tile, the tiled windows in front of it on screen (C#: `ShareTile.Occluders`): its
    /// presenter overlays leave those parts out. Empty lists for a single share.
    pub fn tile_occluders(&self) -> Vec<Vec<RectI>> {
        if !self.is_tiled() {
            return vec![Vec::new(); self.tiles.len()];
        }
        let windows: Vec<WindowId> = self.tiles.iter().map(|t| t.target.hwnd().unwrap_or(WindowId::NONE)).collect();
        let ranks = (self.backend.z_ranks())(&windows);
        let on_screen: Vec<Option<RectI>> = self.tiles.iter().map(|t| if t.shared.closed() { None } else { t.shared.rect() }).collect();
        (0..self.tiles.len()).map(|i| TileStacking::in_front(&on_screen, &ranks, i)).collect()
    }

    /// The part of tile `i` the audience sees while zoomed (screen px).
    pub fn tile_zoom_rect(&self, i: usize) -> Option<RectI> {
        let t = self.tiles.get(i)?;
        if self.shared.arranged() {
            // The whole picture zooms: each frame outlines its part of the view.
            let (z, r) = (self.shared.arranged_zoom_rect()?, t.shared.rect()?);
            let part = z.intersect(&r);
            return (!part.size().is_empty()).then_some(part);
        }
        t.shared.zoom_rect()
    }

    /// The tile under a point on screen (the front one where tiled windows overlap).
    pub fn tile_at(&self, p: PointI) -> Option<usize> {
        self.shared.tile_at(p).map(|(i, _)| i)
    }

    /// A tile's ink (strokes drawn over its window).
    pub fn tile_ink(&self, i: usize) -> Option<&Arc<InkModel>> {
        self.tiles.get(i).map(|t| &t.shared.ink)
    }

    /// A tile's redaction boxes.
    pub fn tile_redactions(&self, i: usize) -> Option<&Arc<Redactions>> {
        self.tiles.get(i).map(|t| &t.shared.redactions)
    }

    pub fn view(&self) -> SessionView {
        SessionView {
            active: self.is_active(),
            state: self.state,
            tiled: self.is_tiled(),
            shared: if self.is_tiled() { WindowId::NONE } else { self.target().and_then(CaptureTarget::hwnd).unwrap_or(WindowId::NONE) },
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
        self.primary().map_or(&self.idle, |t| &t.shared)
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
        self.primary().and_then(|t| t.shared.zoom_rect())
    }

    // ---- start, switch, stop ----

    /// Starts sharing `target`, stopping any share first. On failure the session is left idle.
    pub fn start(&mut self, target: CaptureTarget) -> Result<(), String> {
        self.stop();
        let size = initial_size(&self.backend, &target);
        let bounds: Vec<RectI> = self.backend.monitors().iter().map(|m| m.bounds).collect();
        let (tag, closed) = self.sink();
        let output = self.backend.create_output(size, OutputPlacement::offscreen(&bounds), closed)?; // parked from the first frame
        output.set_preview_enabled(self.preview_enabled);
        let s = self.start_state();
        match target {
            CaptureTarget::Tiled(t) => {
                // The tiles draw into their own targets; the output closes with them on failure.
                let (tiles, _) = self.build_tiles(t.windows(), Vec::new(), s).map_err(|(e, _)| e)?;
                let tiler = self.create_tiler(&output, s)?;
                self.tiler = Some(tiler);
                self.output = Some(output);
                self.output_gen = tag;
                self.use_tiles(tiles);
                self.show_tiles();
            }
            target => {
                let tile = self.new_tile(|b, o, st| b.create_pipeline(&output, o, st, None), target, s, false)?;
                self.output = Some(output);
                self.output_gen = tag;
                self.use_tiles(vec![tile]);
            }
        }
        self.set_state(s); // the loops already started in this state: no live frame slips out first
        self.emit(SessionEvent::TilesChanged);
        self.emit(SessionEvent::Started);
        Ok(())
    }

    /// A started tile for `target`. `restore`: give it the boxes stored for its window first, so
    /// a hidden area never shows.
    fn new_tile(
        &mut self,
        pipeline: impl FnOnce(&B, OverlaySource, PresentationState) -> Result<B::Pipeline, String>,
        target: CaptureTarget,
        state: PresentationState,
        restore: bool,
    ) -> Result<Tile<B>, String> {
        let shared = Arc::new(TileShared::new(self.shared.clone(), Arc::new(Redactions::new())));
        shared.zoom.set_enabled(self.zoom_on);
        shared.zoom.set_target_level(self.settings.zoom.level);
        if restore && let Some(w) = target.hwnd() {
            self.window_redactions.restore(w, &shared.redactions);
        }
        let overlays: OverlaySource = {
            let s = shared.clone();
            Arc::new(move || s.build_overlays())
        };
        let mut pipeline = pipeline(&self.backend, overlays, state)?;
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

    fn create_tiler(&self, output: &B::Output, state: PresentationState) -> Result<B::Tiler, String> {
        let fx: TiledFxSource = {
            let s = self.shared.clone();
            Arc::new(move || s.tiled_fx())
        };
        self.backend.create_tiler(output, &self.settings.placeholder, fx, state)
    }

    /// The tiles for a tiled set, in its order (C#: `BuildTiles`): tiles in `keep` showing one of
    /// its windows stay as they are (loop, retained frame, ink); the other windows get new tiles
    /// drawing into their own targets. Returns the tiles and what is left of `keep`. On failure
    /// the new ones are dropped and `keep` comes back whole.
    #[allow(clippy::type_complexity)]
    fn build_tiles(
        &mut self,
        windows: &[WindowTarget],
        keep: Vec<Tile<B>>,
        state: PresentationState,
    ) -> Result<(Vec<Tile<B>>, Vec<Tile<B>>), (String, Vec<Tile<B>>)> {
        let mut keep: Vec<Option<Tile<B>>> = keep.into_iter().map(Some).collect();
        let kept = |keep: &[Option<Tile<B>>], w: WindowId| keep.iter().flatten().any(|t| t.target.hwnd() == Some(w));
        let mut created: Vec<Tile<B>> = Vec::new();
        for w in windows.iter().filter(|w| !kept(&keep, w.hwnd)) {
            let target = CaptureTarget::Window(*w);
            let size = initial_size(&self.backend, &target);
            match self.new_tile(|b, o, st| b.create_tile_pipeline(size, o, st), target, state, true) {
                Ok(t) => created.push(t),
                Err(e) => {
                    for t in created {
                        self.dispose_tile(t);
                    }
                    return Err((e, keep.into_iter().flatten().collect()));
                }
            }
        }
        let mut tiles = Vec::with_capacity(windows.len());
        for w in windows {
            let from_keep = keep.iter_mut().find(|t| t.as_ref().is_some_and(|t| t.target.hwnd() == Some(w.hwnd))).and_then(Option::take);
            let mut tile = match from_keep {
                Some(t) => t,
                None => {
                    let i = created.iter().position(|t| t.target.hwnd() == Some(w.hwnd)).expect("created above");
                    created.remove(i)
                }
            };
            self.crop_tile(&mut tile, w.insets); // a kept window may come with another crop
            tiles.push(tile);
        }
        Ok((tiles, keep.into_iter().flatten().collect()))
    }

    /// Makes these the session's tiles; while tiled, gives each its cell.
    fn use_tiles(&mut self, tiles: Vec<Tile<B>>) {
        let cells = (self.tiler.is_some() && tiles.len() >= 2).then(|| TileLayout::cells(tiles.len(), TileLayout::CANVAS, TileLayout::GAP));
        for (i, t) in tiles.iter().enumerate() {
            t.shared.set_cell(cells.as_ref().map(|c| c[i]));
        }
        if self.tiler.is_none() {
            self.arrangement = None;
            self.arrangement_pending = false;
            self.arranged_fallback = false;
            self.shared.set_arrangement(None);
        }
        self.tiles = tiles;
        let shared: Vec<Arc<TileShared>> = self.tiles.iter().map(|t| t.shared.clone()).collect();
        self.shared.set_tiles(&shared);
        self.keep_history(); // a tile that left takes its steps with it
        self.refresh_tiled_target();
    }

    fn show_tiles(&mut self) {
        if let Some(tiler) = &mut self.tiler {
            let pipelines: Vec<&B::Pipeline> = self.tiles.iter().map(|t| &t.pipeline).collect();
            tiler.show(&pipelines);
        }
        // The tile set changed: the picture is indexed by tile, so it is computed again (applied
        // at once while Live, else at the next Live; the tiler holds the live layout meanwhile).
        self.arrangement = None;
        self.refresh_stacking();
        if self.arrangement.is_none() && self.shared.arranged() {
            self.apply_arrangement(); // back to the grid for the new set
        }
    }

    fn refresh_tiled_target(&mut self) {
        self.tiled_target = if self.tiler.is_some() && self.tiles.len() >= 2 {
            let windows = self.tiles.iter().filter_map(|t| match t.target {
                CaptureTarget::Window(w) => Some(w),
                _ => None,
            });
            TiledTarget::new(windows.collect()).ok().map(CaptureTarget::Tiled)
        } else {
            None
        };
    }

    /// Remembers a tile's boxes under its window and drops it (never one the tiler still reads).
    fn dispose_tile(&mut self, tile: Tile<B>) {
        if let Some(w) = tile.target.hwnd() {
            self.window_redactions.remember(w, &tile.shared.redactions);
        }
        drop(tile);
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
        // Before the capture starts: its first frame is already grayed (and may be retained).
        tile.pipeline.set_hiding(hiding_for(&self.settings, target));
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
            CaptureTarget::Tiled(_) => Err("A tile shows one window.".to_string()),
        };
        match attached {
            Ok(tag) => {
                tile.source_gen = tag;
                drop(old_watch);
            }
            Err(e) => {
                tile.pipeline.set_hiding(hiding_for(&self.settings, &tile.target)); // the previous source keeps running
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
        tile.shared.set_hwnd(target.hwnd());
        tile.shared.set_rect(Some(rect));
        self.emit(SessionEvent::TargetScreenRectChanged(rect));
        Ok(())
    }

    /// Shares something else while keeping the output window, which the meeting app is sharing.
    /// The state is kept; ink is cleared (except in tiled windows that stay tiled); redactions
    /// stay. Starts a session when idle. On failure the current share keeps running.
    pub fn switch_target(&mut self, target: CaptureTarget) -> Result<(), String> {
        if !self.is_active() {
            return self.start(target);
        }
        match (self.tiler.is_some(), target) {
            (false, CaptureTarget::Tiled(t)) => self.single_to_tiled(&t)?,
            (true, CaptureTarget::Tiled(t)) => self.reflow(&t)?,
            (true, target) => self.tiled_to_single(target)?,
            (false, target) => self.switch_single(target)?,
        }
        self.update_overlap();
        self.history.reset(); // the ink was cleared for the new target: nothing to take back
        self.emit(SessionEvent::TargetSwitched);
        Ok(())
    }

    fn switch_single(&mut self, target: CaptureTarget) -> Result<(), String> {
        let mut tile = self.tiles.remove(0);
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
        self.use_tiles(vec![tile]);
        switched
    }

    /// A single share becomes tiled: every window gets a new tile; the tiler takes over the output.
    fn single_to_tiled(&mut self, t: &TiledTarget) -> Result<(), String> {
        let old = self.tiles.remove(0);
        if let Some(w) = old.target.hwnd() {
            self.window_redactions.remember(w, &old.shared.redactions); // its window's new tile takes its boxes
        }
        let tiles = match self.build_tiles(t.windows(), Vec::new(), self.state) {
            Ok((tiles, _)) => tiles,
            Err((e, _)) => {
                self.use_tiles(vec![old]);
                return Err(e);
            }
        };
        self.dispose_tile(old); // its loop stops drawing into the output
        let output = self.output.as_ref().expect("an active session has an output");
        let tiler = match self.create_tiler(output, self.state) {
            Ok(t) => t,
            Err(e) => {
                for t in tiles {
                    self.dispose_tile(t);
                }
                self.stop();
                return Err(e);
            }
        };
        self.tiler = Some(tiler);
        if self.output_shown
            && let Some(o) = &self.output
        {
            // It grows to the canvas: keep it on its screen.
            let work: Vec<RectI> = self.backend.monitors().iter().map(|m| m.work_area).collect();
            let b = o.screen_bounds();
            let grown = RectI::new(b.x, b.y, TileLayout::CANVAS.width, TileLayout::CANVAS.height);
            o.move_to(OutputPlacement::keep_on_screen(grown, &work), false);
        }
        self.use_tiles(tiles);
        self.show_tiles();
        self.set_state(self.state);
        self.emit(SessionEvent::TilesChanged);
        Ok(())
    }

    /// A tiled share gains or loses windows: kept windows keep their tiles, the cells reflow.
    fn reflow(&mut self, t: &TiledTarget) -> Result<(), String> {
        let before = std::mem::take(&mut self.tiles);
        let (tiles, dropped) = match self.build_tiles(t.windows(), before, self.state) {
            Ok(r) => r,
            Err((e, before)) => {
                self.use_tiles(before);
                return Err(e);
            }
        };
        self.use_tiles(tiles);
        self.show_tiles(); // the dropped tiles are no longer read once this returns
        for d in dropped {
            self.dispose_tile(d);
        }
        self.set_state(self.state);
        self.emit(SessionEvent::TilesChanged);
        Ok(())
    }

    /// A tiled share becomes a single share (window or region): one tile draws into the output again.
    fn tiled_to_single(&mut self, target: CaptureTarget) -> Result<(), String> {
        let before = std::mem::take(&mut self.tiles);
        self.tiler = None; // nothing else draws into the output now
        for t in &before {
            if let Some(w) = t.target.hwnd() {
                self.window_redactions.remember(w, &t.shared.redactions);
            }
        }
        // The same window keeps what its tile showed live: Frozen stays on that frame.
        let adopt = target.hwnd().and_then(|h| before.iter().position(|t| t.target.hwnd() == Some(h)));
        let output = self.output.take().expect("an active session has an output");
        let state = self.state;
        let made = {
            let adopt = adopt.map(|i| &before[i].pipeline);
            self.new_tile(|b, o, st| b.create_pipeline(&output, o, st, adopt), target, state, true)
        };
        let result = match made {
            Ok(tile) => {
                for t in before {
                    self.dispose_tile(t);
                }
                self.use_tiles(vec![tile]);
                Ok(())
            }
            Err(e) => {
                // Back to the tiled picture.
                match self.create_tiler(&output, state) {
                    Ok(tiler) => {
                        self.tiler = Some(tiler);
                        self.use_tiles(before);
                        self.show_tiles();
                    }
                    Err(_) => {
                        for t in before {
                            self.dispose_tile(t);
                        }
                    }
                }
                Err(e)
            }
        };
        self.output = Some(output);
        if self.tiles.is_empty() {
            self.stop();
            return result;
        }
        self.set_state(state);
        self.emit(SessionEvent::TilesChanged);
        result
    }

    pub fn stop(&mut self) {
        if self.tiles.is_empty() && self.output.is_none() {
            return;
        }
        let had_tiles = !self.tiles.is_empty();
        self.tiler = None; // it stops reading the tiles first
        for t in std::mem::take(&mut self.tiles) {
            self.dispose_tile(t); // its loop stops before the output window goes
        }
        self.shared.set_tiles(&[]);
        self.tiled_target = None;
        self.arranged_rects = ArrangedRects::new();
        self.arrangement = None;
        self.arrangement_pending = false;
        self.arranged_fallback = false;
        self.shared.set_arrangement(None);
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
        if had_tiles {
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
        let Some(idx) = self.tiles.iter().position(|t| t.source_gen == i.tag || (t.watch_gen == i.tag && t.watch.is_some())) else {
            return;
        };
        let tile = &self.tiles[idx];
        let (source, watch) = (tile.source_gen == i.tag, tile.watch_gen == i.tag && tile.watch.is_some());
        let target = tile.target.clone();
        match (i.signal, &target) {
            (Signal::SourceClosed, CaptureTarget::Window(_)) if source => self.on_target_closed(idx),
            (Signal::SourceClosed, CaptureTarget::Region(_)) if source => {
                self.set_state(PresentationState::Covered);
                self.emit(SessionEvent::Notice("The shared monitor was disconnected.".into()));
            }
            (Signal::WindowDestroyed, _) if watch => self.on_target_closed(idx),
            (Signal::WindowBounds(b), CaptureTarget::Window(w)) if watch => {
                let rect = w.insets.resolve(b.size()).map_or(b, |r| r.offset(b.top_left()));
                self.tiles[idx].shared.set_rect(Some(rect));
                self.emit(SessionEvent::TargetScreenRectChanged(rect));
                self.update_overlap();
                self.refresh_stacking(); // a window moved, resized or was re-cropped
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

    /// A shared window closed (the capture and the watch both say so: handled once). A single
    /// share goes Covered; a closed tiled window covers only its own tile.
    fn on_target_closed(&mut self, idx: usize) {
        let tiled = self.is_tiled();
        let state = self.state;
        let Some(tile) = self.tiles.get_mut(idx) else { return };
        let Some(w) = tile.target.hwnd() else { return };
        if tile.shared.closed() {
            return;
        }
        tile.shared.set_closed(true);
        let title = self.backend.title_of(w);
        let title = if title.is_empty() { tile.title.clone() } else { title };
        if tiled {
            tile.pipeline.set_state(effective_state(state, true, true)); // the others keep playing
            if let Some(t) = &self.tiler {
                t.request_redraw();
            }
        } else {
            self.set_state(PresentationState::Covered);
        }
        self.emit(SessionEvent::Notice(closed_notice(&title, tiled)));
        self.emit(SessionEvent::TargetVisibleChanged(false));
        self.refresh_stacking(); // a closed window leaves the arranged picture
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
        let tiled = self.tiler.is_some();
        for t in &mut self.tiles {
            t.pipeline.set_state(effective_state(s, t.shared.closed(), tiled));
        }
        if let Some(t) = &mut self.tiler {
            t.set_state(s);
        }
        if s == PresentationState::Live && self.arrangement_pending {
            self.apply_arrangement();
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
        self.shared.arranged_zoom.set_enabled(zoom);
        for t in &self.tiles {
            t.shared.zoom.set_enabled(zoom);
        }
        self.shared.set_spotlight(spotlight);
        self.draw_on = draw;
        self.redact_on = redact;
        self.redraw_all();
        self.emit(SessionEvent::EffectsChanged);
    }

    fn redraw_all(&self) {
        for t in &self.tiles {
            t.request_redraw();
        }
        if let Some(t) = &self.tiler {
            t.request_redraw();
        }
    }

    // ---- ink ----

    fn keep_history(&mut self) {
        let mut models: Vec<Arc<InkModel>> = self.tiles.iter().map(|t| t.shared.ink.clone()).collect();
        models.push(self.idle.ink.clone());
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
        self.shared.arranged_zoom.set_target_level(level);
        let mut notice = None;
        for t in &mut self.tiles {
            t.shared.zoom.set_target_level(level);
            t.pipeline.set_hiding(hiding_for(&self.settings, &t.target));
            if placeholder_changed {
                notice = notice.or(t.pipeline.set_placeholder(&self.settings.placeholder));
            }
        }
        if placeholder_changed && let Some(t) = &mut self.tiler {
            t.set_placeholder(&self.settings.placeholder);
        }
        if self.settings.tile_layout_mode != TileLayoutMode::Arranged {
            self.arranged_fallback = false; // switching back on with split windows tells the presenter again
        }
        self.refresh_stacking(); // the layout setting may have changed
        self.redraw_all();
        if let Some(n) = notice {
            self.emit(SessionEvent::Notice(n));
        }
    }

    /// Screen (physical px) → output space, or `None` outside the shared area.
    pub fn screen_to_output(&self, p: PointI) -> Option<Vec2> {
        self.shared.tile_at(p).and_then(|(_, t)| t.screen_to_output(p))
    }

    /// A click anywhere on screen; inside the shared area it becomes a ripple.
    pub fn add_click(&self, p: PointI) {
        let Some((i, shared)) = self.shared.tile_at(p) else { return };
        if let Some(at) = shared.screen_to_output(p) {
            shared.ripples.add(at, shared.now());
            if let Some(t) = self.tiles.get(i) {
                t.request_redraw();
            }
        }
    }

    /// The overlays for the next frame (what the render thread asks for).
    pub fn build_overlays(&self) -> RenderOverlays {
        self.primary().map_or_else(RenderOverlays::empty, |t| t.shared.build_overlays())
    }

    /// The panel wants its audience preview. Turning it on asks for one fresh render: on a still
    /// screen nothing else would draw.
    pub fn set_preview_enabled(&mut self, on: bool) {
        let turned_on = on && !self.preview_enabled;
        self.preview_enabled = on;
        if let Some(o) = &self.output {
            o.set_preview_enabled(on);
        }
        if turned_on {
            self.redraw_all();
        }
    }

    pub fn preview_enabled(&self) -> bool {
        self.preview_enabled
    }

    // ---- the shared area and the output window ----

    /// The presenter moved or resized the frame. A region stays on one monitor (the capture
    /// switches monitors if needed); a window is re-cropped.
    pub fn update_target_screen_rect(&mut self, requested: RectI) {
        self.update_tile_screen_rect(0, requested);
    }

    /// The presenter moved or resized tile `i`'s frame (a window tile is re-cropped).
    pub fn update_tile_screen_rect(&mut self, i: usize, requested: RectI) {
        if i >= self.tiles.len() {
            return;
        }
        let mut tile = self.tiles.remove(i);
        match tile.target.clone() {
            CaptureTarget::Region(t) => {
                let monitors = self.backend.monitors();
                let bounds: Vec<RectI> = monitors.iter().map(|m| m.bounds).collect();
                let region = RegionMath::clamp_to_monitor(requested, &bounds);
                let next = RegionTarget { region, monitor: Monitor::for_rect(&monitors, region) };
                let moved = if next.monitor.handle != t.monitor.handle {
                    let (tag, closed) = self.sink();
                    tile.pipeline.set_hiding(hiding_for(&self.settings, &CaptureTarget::Region(next)));
                    let moved = tile
                        .pipeline
                        .attach(CaptureSource::Monitor(next.monitor), region_crop(&next), closed)
                        .map(|()| tile.source_gen = tag);
                    if moved.is_err() {
                        tile.pipeline.set_hiding(hiding_for(&self.settings, &tile.target));
                    }
                    moved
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
            CaptureTarget::Window(_) => {
                if let Some(watch) = &tile.watch {
                    use crate::backend::WindowWatch;
                    let b = watch.bounds();
                    let local = requested.offset(PointI::new(-b.x, -b.y)).intersect(&RectI::new(0, 0, b.width, b.height));
                    if local.width >= RegionMath::MIN_SIZE && local.height >= RegionMath::MIN_SIZE {
                        self.crop_tile(&mut tile, CropInsets::from_rect(b.size(), local));
                    }
                }
            }
            CaptureTarget::Tiled(_) => {}
        }
        self.tiles.insert(i, tile);
        self.refresh_tiled_target();
        self.update_overlap();
        self.refresh_stacking();
    }

    /// Re-crops a window tile.
    fn crop_tile(&mut self, tile: &mut Tile<B>, insets: CropInsets) {
        let Some(hwnd) = tile.target.hwnd() else { return };
        if tile.target == CaptureTarget::window(hwnd, insets) {
            return;
        }
        tile.pipeline.set_crop(Crop::Insets(insets));
        tile.target = CaptureTarget::window(hwnd, insets);
        let rect = tile.window_screen_rect(&self.backend, hwnd, insets);
        tile.shared.set_rect(Some(rect));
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

/// Hidden apps are grayed in screen and region shares only: a window share shows only the window
/// the presenter chose.
fn hiding_for(settings: &AppSettings, target: &CaptureTarget) -> Option<Hiding> {
    let CaptureTarget::Region(r) = target else { return None };
    let apps = HiddenApps::from_settings(settings)?;
    let color = crate::colors::to_rgba(&settings.colors.covered, [0.5, 0.5, 0.5, 1.0]);
    Some(Hiding { apps, origin: r.monitor.bounds.top_left(), color })
}

fn region_crop(t: &RegionTarget) -> Crop {
    Crop::Fixed(t.region.offset(PointI::new(-t.monitor.bounds.x, -t.monitor.bounds.y)))
}

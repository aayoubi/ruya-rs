//! A pretend desktop for tests (C#: `FakeFrameSource` and friends): windows, monitors and the
//! pointer are plain data; outputs and pipelines record what the session asked of them, and the
//! test fires what the platform would (a window closing, moving, a monitor unplugged).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use ruya_core::effects::Hiding;
use ruya_core::geometry::{PointI, RectI, SizeI, TileLayout};
use ruya_core::presentation::{PresentationState, RenderOverlays, TiledOverlays};
use ruya_core::scenes::WindowCandidate;
use ruya_core::settings::{PlaceholderKind, PlaceholderSettings};
use ruya_core::window::WindowId;

use crate::backend::{
    Backend, CaptureSource, Crop, CursorSource, OutputHost, OverlaySource, Pipeline, Redraw, Signal, SignalSink, TiledFxSource, Tiler,
    WindowWatch, ZRanks,
};
use crate::target::Monitor;

#[derive(Clone, Debug)]
pub struct FakeWindow {
    pub bounds: RectI,
    pub title: String,
    pub exe: String,
    pub class: String,
    pub minimized: bool,
}

/// What one pipeline was asked to do.
#[derive(Default)]
pub struct PipelineRecord {
    /// Its number, in creation order (from 0).
    pub id: usize,
    /// Drawing into its own target (a tile of a tiled share) instead of the output window.
    pub tile: bool,
    /// The pipeline whose last live frame it started with.
    pub adopted_from: Option<usize>,
    /// Every state it was put in, starting with the one it was created in.
    pub states: Vec<PresentationState>,
    pub source: Option<CaptureSource>,
    pub crop: Option<Crop>,
    pub redraws: usize,
    pub placeholder: Option<PlaceholderSettings>,
    /// The hiding in force (hidden apps).
    pub hiding: Option<Hiding>,
    /// The hiding in force when the last source was attached (its first frames get it).
    pub hiding_at_attach: Option<Hiding>,
    pub dropped: bool,
    overlays: Option<OverlaySource>,
}

impl PipelineRecord {
    /// The overlays of the next frame, as the render thread would ask.
    pub fn overlays(&self) -> RenderOverlays {
        self.overlays.as_ref().map_or_else(RenderOverlays::empty, |o| o())
    }
}

/// What the tiler was asked to do.
#[derive(Default)]
pub struct TilerRecord {
    /// The pipelines shown, by id, in cell order, each time.
    pub shown: Vec<Vec<usize>>,
    pub states: Vec<PresentationState>,
    pub redraws: usize,
    pub placeholder: Option<PlaceholderSettings>,
    pub dropped: bool,
    fx: Option<TiledFxSource>,
}

impl TilerRecord {
    /// The tiles shown now (pipeline ids).
    pub fn current(&self) -> Vec<usize> {
        self.shown.last().cloned().unwrap_or_default()
    }

    /// The tiler's effects for the next picture.
    pub fn fx(&self) -> TiledOverlays {
        self.fx.as_ref().map_or_else(TiledOverlays::default, |f| f())
    }

    pub fn state(&self) -> Option<PresentationState> {
        self.states.last().copied()
    }
}

#[derive(Debug)]
pub struct OutputRecord {
    pub id: WindowId,
    pub bounds: RectI,
    pub preview: bool,
    pub closed: bool,
    pub to_front: bool,
}

#[derive(Default)]
struct State {
    monitors: Vec<Monitor>,
    windows: HashMap<WindowId, FakeWindow>,
    z_order: Vec<WindowId>,
    cursor: Option<PointI>,
    next_id: isize,
    watches: Vec<(u64, WindowId, SignalSink)>,
    sources: Vec<(u64, CaptureSource, SignalSink)>,
    output_sinks: Vec<(WindowId, SignalSink)>,
    outputs: Vec<Arc<Mutex<OutputRecord>>>,
    pipelines: Vec<Arc<Mutex<PipelineRecord>>>,
    tilers: Vec<Arc<Mutex<TilerRecord>>>,
    brought_to_front: Vec<WindowId>,
    fail_output: Option<String>,
    next_key: u64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Cheap to clone: every clone is the same desktop.
#[derive(Clone, Default)]
pub struct FakeBackend(Arc<Mutex<State>>);

pub const PRIMARY: Monitor = Monitor { handle: 1, bounds: RectI::new(0, 0, 1920, 1080), work_area: RectI::new(0, 0, 1920, 1040) };
pub const SECOND: Monitor = Monitor { handle: 2, bounds: RectI::new(1920, 0, 1920, 1080), work_area: RectI::new(1920, 0, 1920, 1040) };

impl FakeBackend {
    /// Two 1920 × 1080 monitors side by side.
    pub fn new() -> Self {
        let b = Self::default();
        b.state().monitors = vec![PRIMARY, SECOND];
        b.state().next_id = 0x100;
        b
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.0)
    }

    pub fn set_monitors(&self, monitors: Vec<Monitor>) {
        self.state().monitors = monitors;
    }

    /// Opens a window in front of the others.
    pub fn add_window(&self, bounds: RectI, title: &str) -> WindowId {
        self.add_app_window(bounds, title, "app.exe", "AppWindow")
    }

    pub fn add_app_window(&self, bounds: RectI, title: &str, exe: &str, class: &str) -> WindowId {
        let mut s = self.state();
        s.next_id += 0x10;
        let id = WindowId(s.next_id);
        s.windows.insert(id, FakeWindow { bounds, title: title.into(), exe: exe.into(), class: class.into(), minimized: false });
        s.z_order.insert(0, id);
        id
    }

    pub fn window(&self, w: WindowId) -> Option<FakeWindow> {
        self.state().windows.get(&w).cloned()
    }

    fn watch_sinks(&self, w: WindowId) -> Vec<SignalSink> {
        self.state().watches.iter().filter(|x| x.1 == w).map(|x| x.2.clone()).collect()
    }

    fn source_sinks(&self, f: impl Fn(&CaptureSource) -> bool) -> Vec<SignalSink> {
        self.state().sources.iter().filter(|x| f(&x.1)).map(|x| x.2.clone()).collect()
    }

    /// Closes a window: its capture ends and its watch reports it, as on Windows.
    pub fn close_window(&self, w: WindowId) {
        {
            let mut s = self.state();
            s.windows.remove(&w);
            s.z_order.retain(|x| *x != w);
        }
        for sink in self.source_sinks(|src| *src == CaptureSource::Window(w)) {
            sink(Signal::SourceClosed);
        }
        for sink in self.watch_sinks(w) {
            sink(Signal::WindowDestroyed);
        }
    }

    pub fn move_window(&self, w: WindowId, bounds: RectI) {
        if let Some(x) = self.state().windows.get_mut(&w) {
            x.bounds = bounds;
        }
        for sink in self.watch_sinks(w) {
            sink(Signal::WindowBounds(bounds));
        }
    }

    pub fn minimize(&self, w: WindowId, minimized: bool) {
        if let Some(x) = self.state().windows.get_mut(&w) {
            x.minimized = minimized;
        }
        for sink in self.watch_sinks(w) {
            sink(Signal::WindowMinimized(minimized));
        }
    }

    /// Unplugs a monitor: captures of it end.
    pub fn unplug(&self, handle: isize) {
        self.state().monitors.retain(|m| m.handle != handle);
        for sink in self.source_sinks(|src| matches!(src, CaptureSource::Monitor(m) if m.handle == handle)) {
            sink(Signal::SourceClosed);
        }
    }

    /// The presenter closes the output window.
    pub fn close_output(&self, id: WindowId) {
        let sinks: Vec<SignalSink> = self.state().output_sinks.iter().filter(|x| x.0 == id).map(|x| x.1.clone()).collect();
        for sink in sinks {
            sink(Signal::OutputClosed);
        }
    }

    pub fn set_cursor(&self, p: Option<PointI>) {
        self.state().cursor = p;
    }

    /// The next output window can't be created.
    pub fn fail_next_output(&self, why: &str) {
        self.state().fail_output = Some(why.into());
    }

    pub fn outputs(&self) -> Vec<Arc<Mutex<OutputRecord>>> {
        self.state().outputs.clone()
    }

    /// The newest pipeline's record.
    pub fn pipeline(&self) -> Arc<Mutex<PipelineRecord>> {
        self.state().pipelines.last().cloned().expect("no pipeline yet")
    }

    pub fn pipelines(&self) -> usize {
        self.state().pipelines.len()
    }

    pub fn pipeline_by_id(&self, id: usize) -> Arc<Mutex<PipelineRecord>> {
        self.state().pipelines[id].clone()
    }

    /// The newest tiler's record.
    pub fn tiler(&self) -> Option<Arc<Mutex<TilerRecord>>> {
        self.state().tilers.last().cloned()
    }

    pub fn tilers(&self) -> usize {
        self.state().tilers.len()
    }

    /// Brings a window to the front of the z-order (no activation, no record).
    pub fn raise(&self, w: WindowId) {
        let mut s = self.state();
        s.z_order.retain(|x| *x != w);
        s.z_order.insert(0, w);
    }

    pub fn brought_to_front(&self) -> Vec<WindowId> {
        self.state().brought_to_front.clone()
    }

    /// Live captures and watches, for leak checks.
    pub fn live_sources(&self) -> usize {
        self.state().sources.len()
    }

    pub fn live_watches(&self) -> usize {
        self.state().watches.len()
    }

    fn new_pipeline(&self, overlays: OverlaySource, state: PresentationState, tile: bool) -> FakePipeline {
        let mut s = self.state();
        let id = s.pipelines.len();
        let record = Arc::new(Mutex::new(PipelineRecord { id, tile, states: vec![state], overlays: Some(overlays), ..Default::default() }));
        s.pipelines.push(record.clone());
        drop(s);
        FakePipeline { backend: self.clone(), record, source_key: None }
    }

    fn key(&self) -> u64 {
        let mut s = self.state();
        s.next_key += 1;
        s.next_key
    }
}

pub struct FakeOutput {
    record: Arc<Mutex<OutputRecord>>,
}

impl OutputHost for FakeOutput {
    fn id(&self) -> WindowId {
        lock(&self.record).id
    }

    fn screen_bounds(&self) -> RectI {
        lock(&self.record).bounds
    }

    fn outer_size(&self) -> SizeI {
        lock(&self.record).bounds.size()
    }

    fn move_to(&self, at: PointI, to_front: bool) {
        let mut r = lock(&self.record);
        r.bounds = RectI::new(at.x, at.y, r.bounds.width, r.bounds.height);
        r.to_front = to_front;
    }

    fn set_preview_enabled(&self, on: bool) {
        lock(&self.record).preview = on;
    }
}

impl Drop for FakeOutput {
    fn drop(&mut self) {
        lock(&self.record).closed = true;
    }
}

pub struct FakePipeline {
    backend: FakeBackend,
    record: Arc<Mutex<PipelineRecord>>,
    source_key: Option<u64>,
}

impl Pipeline for FakePipeline {
    fn attach(&mut self, source: CaptureSource, crop: Crop, closed: SignalSink) -> Result<(), String> {
        let ok = {
            let s = self.backend.state();
            match source {
                CaptureSource::Window(w) => s.windows.contains_key(&w),
                CaptureSource::Monitor(m) => s.monitors.iter().any(|x| x.handle == m.handle),
            }
        };
        if !ok {
            return Err("The item to capture is gone.".into());
        }
        let key = self.backend.key();
        {
            let mut s = self.backend.state();
            if let Some(old) = self.source_key {
                s.sources.retain(|x| x.0 != old);
            }
            s.sources.push((key, source, closed));
        }
        self.source_key = Some(key);
        let mut r = lock(&self.record);
        r.source = Some(source);
        r.crop = Some(crop);
        r.hiding_at_attach = r.hiding.clone();
        Ok(())
    }

    fn set_crop(&mut self, crop: Crop) {
        lock(&self.record).crop = Some(crop);
    }

    fn set_state(&mut self, state: PresentationState) {
        lock(&self.record).states.push(state);
    }

    fn request_redraw(&self) {
        lock(&self.record).redraws += 1;
    }

    fn redraw_handle(&self) -> Redraw {
        let r = self.record.clone();
        Arc::new(move || lock(&r).redraws += 1)
    }

    fn set_placeholder(&mut self, placeholder: &PlaceholderSettings) -> Option<String> {
        lock(&self.record).placeholder = Some(placeholder.clone());
        (placeholder.kind == PlaceholderKind::Image && placeholder.path.is_none()).then(|| "No placeholder image was chosen.".to_string())
    }

    fn set_hiding(&mut self, hiding: Option<Hiding>) {
        lock(&self.record).hiding = hiding;
    }
}

impl FakePipeline {
    pub fn id(&self) -> usize {
        lock(&self.record).id
    }
}

pub struct FakeTiler {
    record: Arc<Mutex<TilerRecord>>,
}

impl Tiler<FakePipeline> for FakeTiler {
    fn show(&mut self, tiles: &[&FakePipeline]) {
        let ids = tiles.iter().map(|t| t.id()).collect();
        lock(&self.record).shown.push(ids);
    }

    fn set_state(&mut self, state: PresentationState) {
        lock(&self.record).states.push(state);
    }

    fn request_redraw(&self) {
        lock(&self.record).redraws += 1;
    }

    fn redraw_handle(&self) -> Redraw {
        let r = self.record.clone();
        Arc::new(move || lock(&r).redraws += 1)
    }

    fn set_placeholder(&mut self, placeholder: &PlaceholderSettings) {
        lock(&self.record).placeholder = Some(placeholder.clone());
    }
}

impl Drop for FakeTiler {
    fn drop(&mut self) {
        lock(&self.record).dropped = true;
    }
}

impl Drop for FakePipeline {
    fn drop(&mut self) {
        if let Some(k) = self.source_key {
            self.backend.state().sources.retain(|x| x.0 != k);
        }
        lock(&self.record).dropped = true;
    }
}

pub struct FakeWatch {
    backend: FakeBackend,
    window: WindowId,
    key: u64,
}

impl WindowWatch for FakeWatch {
    fn bounds(&self) -> RectI {
        self.backend.window(self.window).map(|w| w.bounds).unwrap_or_default()
    }
}

impl Drop for FakeWatch {
    fn drop(&mut self) {
        self.backend.state().watches.retain(|x| x.0 != self.key);
    }
}

impl Backend for FakeBackend {
    type Output = FakeOutput;
    type Pipeline = FakePipeline;
    type Watch = FakeWatch;
    type Tiler = FakeTiler;

    fn monitors(&self) -> Vec<Monitor> {
        self.state().monitors.clone()
    }

    fn is_window(&self, w: WindowId) -> bool {
        self.state().windows.contains_key(&w)
    }

    fn frame_bounds(&self, w: WindowId) -> RectI {
        self.window(w).map(|x| x.bounds).unwrap_or_default()
    }

    fn title_of(&self, w: WindowId) -> String {
        self.window(w).map(|x| x.title).unwrap_or_default()
    }

    fn describe(&self, w: WindowId) -> WindowCandidate {
        let x = self.window(w).unwrap_or(FakeWindow {
            bounds: RectI::default(),
            title: String::new(),
            exe: String::new(),
            class: String::new(),
            minimized: false,
        });
        WindowCandidate::new(w, &x.exe, &x.class, &x.title)
    }

    fn candidates(&self) -> Vec<WindowCandidate> {
        let order = self.state().z_order.clone();
        order.into_iter().map(|w| self.describe(w)).collect()
    }

    fn bring_to_front(&self, w: WindowId) {
        let mut s = self.state();
        if let Some(x) = s.windows.get_mut(&w) {
            x.minimized = false;
        }
        s.z_order.retain(|x| *x != w);
        s.z_order.insert(0, w);
        s.brought_to_front.push(w);
    }

    fn restore_without_activating(&self, w: WindowId) {
        if let Some(x) = self.state().windows.get_mut(&w) {
            x.minimized = false;
        }
    }

    fn cursor(&self) -> CursorSource {
        let me = self.clone();
        Arc::new(move || me.state().cursor)
    }

    fn create_output(&self, size: SizeI, at: PointI, closed: SignalSink) -> Result<FakeOutput, String> {
        let mut s = self.state();
        if let Some(why) = s.fail_output.take() {
            return Err(why);
        }
        s.next_id += 0x10;
        let id = WindowId(s.next_id);
        let record = Arc::new(Mutex::new(OutputRecord {
            id,
            bounds: RectI::new(at.x, at.y, size.width, size.height),
            preview: false,
            closed: false,
            to_front: false,
        }));
        s.outputs.push(record.clone());
        s.output_sinks.push((id, closed));
        Ok(FakeOutput { record })
    }

    fn z_ranks(&self) -> ZRanks {
        let me = self.clone();
        Arc::new(move |ws: &[WindowId]| {
            let order = me.state().z_order.clone();
            ws.iter().map(|w| order.iter().position(|x| x == w).map_or(i32::MAX, |i| i as i32)).collect()
        })
    }

    fn create_pipeline(
        &self,
        _output: &FakeOutput,
        overlays: OverlaySource,
        state: PresentationState,
        adopt: Option<&FakePipeline>,
    ) -> Result<FakePipeline, String> {
        let p = self.new_pipeline(overlays, state, false);
        lock(&p.record).adopted_from = adopt.map(|a| a.id());
        Ok(p)
    }

    fn create_tile_pipeline(&self, _size: SizeI, overlays: OverlaySource, state: PresentationState) -> Result<FakePipeline, String> {
        Ok(self.new_pipeline(overlays, state, true))
    }

    fn create_tiler(
        &self,
        output: &FakeOutput,
        placeholder: &PlaceholderSettings,
        fx: TiledFxSource,
        state: PresentationState,
    ) -> Result<FakeTiler, String> {
        {
            let mut o = lock(&output.record);
            o.bounds = RectI::new(o.bounds.x, o.bounds.y, TileLayout::CANVAS.width, TileLayout::CANVAS.height);
        }
        let record = Arc::new(Mutex::new(TilerRecord {
            states: vec![state],
            placeholder: Some(placeholder.clone()),
            fx: Some(fx),
            ..Default::default()
        }));
        self.state().tilers.push(record.clone());
        Ok(FakeTiler { record })
    }

    fn watch(&self, w: WindowId, events: SignalSink) -> FakeWatch {
        let key = self.key();
        self.state().watches.push((key, w, events));
        FakeWatch { backend: self.clone(), window: w, key }
    }
}

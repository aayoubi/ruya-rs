//! The real platform: Windows Graphics Capture, the Direct3D render loop and the output window
//! from `ruya-win`. Use the session on a thread that pumps messages (the window watch's
//! WinEvent hook calls back there).

use std::sync::Arc;
use std::time::Duration;

use ruya_core::geometry::{PointI, RectI, SizeI};
use ruya_core::presentation::PresentationState;
use ruya_core::scenes::WindowCandidate;
use ruya_core::settings::PlaceholderSettings;
use ruya_core::window::WindowId;
use ruya_win::capture::{FrameSource, WgcFrameSource, item_for_monitor, item_for_window};
use ruya_win::graphics::{Compositor, Gpu, TileCompositor};
use ruya_win::output::{OutputWindow, PreviewSink, PreviewTap, RenderLoop, RenderTarget, RenderedSink, TileTarget, TiledRenderLoop};
use ruya_win::windowing::enumerator::{self, hwnd};
use ruya_win::windowing::monitors;
use ruya_win::windowing::tracker::{TrackerEvent, WindowTracker, WindowVisibility};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, IsIconic, IsWindow, SW_SHOWNOACTIVATE, ShowWindow};

use crate::backend::{
    Backend, CaptureSource, Crop, CursorSource, OutputHost, OverlaySource, Pipeline, Redraw, Signal, SignalSink, TiledFxSource, Tiler,
    WindowWatch, ZRanks,
};
use crate::target::Monitor;

/// How often the panel's audience preview is refreshed.
pub const PREVIEW_PERIOD: Duration = Duration::from_millis(250);

#[derive(Clone)]
pub struct WinBackend {
    gpu: Arc<Gpu>,
    preview: Option<PreviewSink>,
    rendered: Option<RenderedSink>,
    capture_cursor: bool,
}

impl WinBackend {
    pub fn new(gpu: Arc<Gpu>) -> Self {
        Self { gpu, preview: None, rendered: None, capture_cursor: true }
    }

    /// Where the audience preview's frames go (a background thread).
    pub fn with_preview(mut self, sink: PreviewSink) -> Self {
        self.preview = Some(sink);
        self
    }

    /// Each frame's action (the render thread). For tests.
    pub fn with_rendered(mut self, sink: RenderedSink) -> Self {
        self.rendered = Some(sink);
        self
    }

    pub fn with_cursor(mut self, capture_cursor: bool) -> Self {
        self.capture_cursor = capture_cursor;
        self
    }
}

fn err(e: windows::core::Error) -> String {
    e.message().to_string()
}

/// The output window and the preview tap in front of it (what the render loop draws into).
pub struct WinOutput {
    preview: Arc<PreviewTap>,
    window: Arc<OutputWindow>,
}

impl OutputHost for WinOutput {
    fn id(&self) -> WindowId {
        enumerator::id(self.window.hwnd())
    }

    fn screen_bounds(&self) -> RectI {
        self.window.screen_bounds()
    }

    fn outer_size(&self) -> SizeI {
        self.window.outer_size()
    }

    fn move_to(&self, at: PointI, to_front: bool) {
        self.window.move_to(at, to_front);
    }

    fn set_preview_enabled(&self, on: bool) {
        self.preview.set_enabled(on);
    }
}

impl Drop for WinOutput {
    fn drop(&mut self) {
        self.window.on_closed(None);
        self.preview.dispose(); // no readback once this returns
    }
}

/// Fields drop in order: the render loop stops before its source.
pub struct WinPipeline {
    render: RenderLoop,
    /// A tile's own target (the tiler reads it); `None` when drawing into the output window.
    tile: Option<Arc<TileTarget>>,
    compositor: Arc<Compositor>,
    source: Option<Arc<WgcFrameSource>>,
    gpu: Arc<Gpu>,
    capture_cursor: bool,
}

impl Pipeline for WinPipeline {
    fn attach(&mut self, source: CaptureSource, crop: Crop, closed: SignalSink) -> Result<(), String> {
        tracing::debug!(?source, "attach: item");
        let item = match source {
            CaptureSource::Window(w) => item_for_window(hwnd(w)),
            CaptureSource::Monitor(m) => item_for_monitor(windows::Win32::Graphics::Gdi::HMONITOR(m.handle as *mut _)),
        }
        .map_err(err)?;
        tracing::debug!("attach: frame source");
        let next = Arc::new(WgcFrameSource::new(self.gpu.clone(), item, self.capture_cursor).map_err(err)?);
        tracing::debug!("attach: start");
        next.set_closed_sink(Some(Arc::new(move || closed(Signal::SourceClosed))));
        next.start().map_err(err)?; // frames before the attach below are dropped
        tracing::debug!("attach: render");
        self.render.attach(next.clone(), resolver(crop));
        tracing::debug!("attach: done");
        if let Some(old) = self.source.replace(next) {
            old.set_closed_sink(None);
        }
        Ok(())
    }

    fn set_crop(&mut self, crop: Crop) {
        self.render.set_crop_resolver(resolver(crop));
    }

    fn set_state(&mut self, state: PresentationState) {
        self.render.set_state(state);
    }

    fn request_redraw(&self) {
        self.render.request_redraw();
    }

    fn redraw_handle(&self) -> Redraw {
        let r = self.render.redraw_handle();
        Arc::new(move || r())
    }

    fn set_hiding(&mut self, hiding: Option<ruya_core::effects::Hiding>) {
        self.render.set_hiding(hiding);
    }

    fn set_placeholder(&mut self, p: &PlaceholderSettings) -> Option<String> {
        let (mut placeholder, error) = ruya_win::graphics::placeholders::create(&self.gpu, p);
        placeholder.set_frame_ready(self.render.redraw_handle());
        self.compositor.set_placeholder(placeholder);
        self.render.request_redraw();
        error
    }
}

/// Fields drop in order: the loop stops reading the tiles before the compositor goes.
pub struct WinTiler {
    render: TiledRenderLoop,
    compositor: Arc<TileCompositor>,
    gpu: Arc<Gpu>,
}

impl Tiler<WinPipeline> for WinTiler {
    fn show(&mut self, tiles: &[&WinPipeline]) {
        self.render.set_tiles(tiles.iter().filter_map(|p| p.tile.clone()).collect());
    }

    fn set_state(&mut self, state: PresentationState) {
        self.render.set_state(state);
    }

    fn request_redraw(&self) {
        self.render.request_redraw();
    }

    fn redraw_handle(&self) -> Redraw {
        self.render.redraw_handle()
    }

    fn set_placeholder(&mut self, p: &PlaceholderSettings) {
        // The tiles report a placeholder that fails to load; the tiler doesn't repeat it.
        let (mut placeholder, _) = ruya_win::graphics::placeholders::create(&self.gpu, p);
        placeholder.set_frame_ready(self.render.redraw_handle());
        self.compositor.set_placeholder(placeholder);
        let (mut background, _) = ruya_win::graphics::placeholders::create_background(&self.gpu, p);
        background.set_frame_ready(self.render.redraw_handle());
        self.compositor.set_background(background);
        self.render.request_redraw();
    }
}

impl Drop for WinPipeline {
    fn drop(&mut self) {
        if let Some(s) = &self.source {
            s.set_closed_sink(None);
        }
    }
}

fn resolver(crop: Crop) -> ruya_win::output::CropResolver {
    match crop {
        Crop::Fixed(r) => Arc::new(move |_| Some(r)),
        Crop::Insets(i) => Arc::new(move |size| i.resolve(size)),
    }
}

pub struct WinWatch {
    tracker: WindowTracker,
}

impl WindowWatch for WinWatch {
    fn bounds(&self) -> RectI {
        self.tracker.bounds()
    }
}

impl WinBackend {
    fn pipeline(
        &self,
        compositor: Arc<Compositor>,
        target: Arc<dyn RenderTarget>,
        overlays: OverlaySource,
        state: PresentationState,
        retained: Option<SizeI>,
        tile: Option<Arc<TileTarget>>,
    ) -> Result<WinPipeline, String> {
        let render = RenderLoop::new(self.gpu.clone(), compositor.clone(), target, overlays, retained).map_err(err)?;
        render.set_state(state); // before the source delivers its first frame
        render.on_rendered(self.rendered.clone());
        Ok(WinPipeline { render, tile, compositor, source: None, gpu: self.gpu.clone(), capture_cursor: self.capture_cursor })
    }
}

impl Backend for WinBackend {
    type Output = WinOutput;
    type Pipeline = WinPipeline;
    type Watch = WinWatch;
    type Tiler = WinTiler;

    fn monitors(&self) -> Vec<Monitor> {
        monitors::monitors().into_iter().map(|m| Monitor { handle: m.handle, bounds: m.bounds, work_area: m.work_area }).collect()
    }

    fn is_window(&self, w: WindowId) -> bool {
        !w.is_none() && unsafe { IsWindow(Some(hwnd(w))) }.as_bool()
    }

    fn frame_bounds(&self, w: WindowId) -> RectI {
        if self.is_window(w) { enumerator::frame_bounds(hwnd(w)) } else { RectI::default() }
    }

    fn title_of(&self, w: WindowId) -> String {
        enumerator::title_of(hwnd(w))
    }

    fn describe(&self, w: WindowId) -> WindowCandidate {
        enumerator::describe(hwnd(w))
    }

    fn candidates(&self) -> Vec<WindowCandidate> {
        enumerator::candidates(true, false)
    }

    fn bring_to_front(&self, w: WindowId) {
        enumerator::bring_to_front(hwnd(w));
    }

    fn restore_without_activating(&self, w: WindowId) {
        unsafe {
            if IsIconic(hwnd(w)).as_bool() {
                let _ = ShowWindow(hwnd(w), SW_SHOWNOACTIVATE);
            }
        }
    }

    fn cursor(&self) -> CursorSource {
        Arc::new(|| {
            let mut p = Default::default();
            unsafe { GetCursorPos(&mut p) }.ok().map(|()| PointI::new(p.x, p.y))
        })
    }

    fn z_ranks(&self) -> ZRanks {
        Arc::new(enumerator::z_order_ranks)
    }

    fn create_output(&self, size: SizeI, at: PointI, closed: SignalSink) -> Result<WinOutput, String> {
        tracing::debug!("create_output: window");
        let window = Arc::new(OutputWindow::new(self.gpu.clone(), size, Some(at)).map_err(err)?);
        tracing::debug!("create_output: preview");
        window.on_closed(Some(Arc::new(move || closed(Signal::OutputClosed))));
        let preview = Arc::new(PreviewTap::new(self.gpu.clone(), window.clone() as Arc<dyn RenderTarget>, PREVIEW_PERIOD));
        preview.on_frame(self.preview.clone());
        Ok(WinOutput { preview, window })
    }

    fn create_pipeline(
        &self,
        output: &WinOutput,
        overlays: OverlaySource,
        state: PresentationState,
        adopt: Option<&WinPipeline>,
    ) -> Result<WinPipeline, String> {
        let compositor = Arc::new(Compositor::new(self.gpu.clone()).map_err(err)?);
        let retained = match adopt {
            Some(a) => compositor.copy_retained_from(&a.compositor).map_err(err)?,
            None => None,
        };
        self.pipeline(compositor, output.preview.clone() as Arc<dyn RenderTarget>, overlays, state, retained, None)
    }

    fn create_tile_pipeline(&self, size: SizeI, overlays: OverlaySource, state: PresentationState) -> Result<WinPipeline, String> {
        let compositor = Arc::new(Compositor::new(self.gpu.clone()).map_err(err)?);
        let target = Arc::new(TileTarget::new(self.gpu.clone(), size).map_err(err)?);
        self.pipeline(compositor, target.clone() as Arc<dyn RenderTarget>, overlays, state, None, Some(target))
    }

    fn create_tiler(
        &self,
        output: &WinOutput,
        placeholder: &PlaceholderSettings,
        fx: TiledFxSource,
        state: PresentationState,
    ) -> Result<WinTiler, String> {
        let compositor = Arc::new(TileCompositor::new(self.gpu.clone()));
        let render = TiledRenderLoop::new(self.gpu.clone(), compositor.clone(), output.preview.clone() as Arc<dyn RenderTarget>, fx, state);
        let mut tiler = WinTiler { render, compositor, gpu: self.gpu.clone() };
        tiler.set_placeholder(placeholder);
        Ok(tiler)
    }

    fn watch(&self, w: WindowId, events: SignalSink) -> WinWatch {
        let tracker = WindowTracker::new(hwnd(w), move |e| match e {
            TrackerEvent::Bounds(b) => events(Signal::WindowBounds(b)),
            TrackerEvent::Visibility(v) => events(Signal::WindowMinimized(v == WindowVisibility::Minimized)),
            TrackerEvent::Destroyed => events(Signal::WindowDestroyed),
            TrackerEvent::Title(_) => {}
        });
        WinWatch { tracker }
    }
}

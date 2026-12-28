//! The render thread (C#: `RenderLoop`). Keeps only the newest captured frame, asks
//! [`FrameSelector`] what to show, renders through the compositor and presents. Crop size changes
//! apply only while Live, so Frozen and Covered never lose the retained frame.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ruya_core::effects::{HiddenZones, Hiding};
use ruya_core::geometry::{RectI, SizeI};
use ruya_core::presentation::{FrameAction, FrameSelector, PresentationState, RenderOverlays};

use super::target::RenderTarget;
use crate::capture::{CapturedFrame, FrameSource};
use crate::graphics::{Compositor, Gpu};
use crate::windowing::desktop::DesktopSampler;

const ANIMATION_INTERVAL: Duration = Duration::from_millis(16);

/// Maps a frame's content size to the part of it to show; `None` keeps what is shown.
pub type CropResolver = Arc<dyn Fn(SizeI) -> Option<RectI> + Send + Sync>;
/// What to draw on top, read on the render thread before each render.
pub type OverlaySource = Arc<dyn Fn() -> RenderOverlays + Send + Sync>;
/// Called on the render thread after each render that was not a skip (tests, diagnostics).
pub type RenderedSink = Arc<dyn Fn(FrameAction) + Send + Sync>;

struct Shared {
    pending: Mutex<Option<CapturedFrame>>,
    woken: Mutex<bool>,
    wake: Condvar,
    state: Mutex<PresentationState>,
    redraw: AtomicBool,
    stop: AtomicBool,
    resolver: Mutex<CropResolver>,
    rendered: Mutex<Option<RenderedSink>>,
    /// Hidden apps for a monitor capture; `None` for windows, or when nothing is hidden.
    hiding: Mutex<Option<Hiding>>,
}

impl Shared {
    fn wake(&self) {
        *self.woken.lock().unwrap() = true;
        self.wake.notify_one();
    }

    fn wait(&self, timeout: Option<Duration>) {
        let mut w = self.woken.lock().unwrap();
        if !*w {
            w = match timeout {
                Some(t) => self.wake.wait_timeout(w, t).unwrap().0,
                None => self.wake.wait_while(w, |w| !*w).unwrap(),
            };
        }
        *w = false;
    }

    fn on_frame(&self, frame: CapturedFrame) {
        if self.stop.load(Ordering::SeqCst) {
            return;
        }
        let old = self.pending.lock().unwrap().replace(frame);
        drop(old); // back to the capture pool, outside the lock
        self.wake();
    }
}

pub struct RenderLoop {
    shared: Arc<Shared>,
    source: Mutex<Option<Arc<dyn FrameSource>>>,
    thread: Option<JoinHandle<()>>,
}

impl RenderLoop {
    /// `retained`: the size of a frame already in the compositor's retained texture
    /// ([`Compositor::copy_retained_from`]), shown until a live frame replaces it; the target
    /// takes its size.
    pub fn new(
        gpu: Arc<Gpu>,
        compositor: Arc<Compositor>,
        target: Arc<dyn RenderTarget>,
        overlays: OverlaySource,
        retained: Option<SizeI>,
    ) -> windows::core::Result<Self> {
        let shared = Arc::new(Shared {
            pending: Mutex::new(None),
            woken: Mutex::new(false),
            wake: Condvar::new(),
            state: Mutex::new(PresentationState::Live),
            redraw: AtomicBool::new(true),
            stop: AtomicBool::new(false),
            resolver: Mutex::new(Arc::new(|_| None)),
            rendered: Mutex::new(None),
            hiding: Mutex::new(None),
        });
        let mut selector = FrameSelector::new(PresentationState::Live);
        let mut crop = None;
        if let Some(size) = retained {
            // Before the thread starts: its first render already shows it.
            target.resize(size)?;
            crop = Some(RectI::new(0, 0, size.width, size.height));
            selector.adopt_retained();
        }
        let worker = Worker {
            gpu,
            compositor,
            target,
            overlays,
            shared: shared.clone(),
            selector,
            crop,
            hiding: None,
            sampler: None,
            regray: false,
            started: Instant::now(),
        };
        let thread = std::thread::Builder::new().name("Ruya render".into()).spawn(move || worker.run()).expect("spawn render thread");
        Ok(Self { shared, source: Mutex::new(None), thread: Some(thread) })
    }

    pub fn state(&self) -> PresentationState {
        *self.shared.state.lock().unwrap()
    }

    /// Switches to a new source; the previous one is unsubscribed but not stopped. Doesn't start it.
    pub fn attach(&self, source: Arc<dyn FrameSource>, resolver: CropResolver) {
        let mut current = self.source.lock().unwrap();
        if let Some(old) = current.take() {
            old.set_frame_sink(None);
        }
        *self.shared.resolver.lock().unwrap() = resolver;
        let weak: Weak<Shared> = Arc::downgrade(&self.shared);
        source.set_frame_sink(Some(Arc::new(move |frame| {
            if let Some(s) = weak.upgrade() {
                s.on_frame(frame);
            }
        })));
        *current = Some(source);
        drop(current);
        self.request_redraw();
    }

    /// Grays hidden apps' windows in every new live frame from now on (`None`: stops). Any thread.
    pub fn set_hiding(&self, hiding: Option<Hiding>) {
        *self.shared.hiding.lock().unwrap() = hiding;
        self.request_redraw();
    }

    /// Replaces the crop resolver (the region moved, the insets changed).
    pub fn set_crop_resolver(&self, resolver: CropResolver) {
        *self.shared.resolver.lock().unwrap() = resolver;
        self.request_redraw();
    }

    pub fn set_state(&self, state: PresentationState) {
        *self.shared.state.lock().unwrap() = state;
        self.shared.wake();
    }

    pub fn request_redraw(&self) {
        self.shared.redraw.store(true, Ordering::SeqCst);
        self.shared.wake();
    }

    /// Requests a redraw from any thread, without holding the loop.
    pub fn redraw_handle(&self) -> Arc<dyn Fn() + Send + Sync> {
        let shared = self.shared.clone();
        Arc::new(move || {
            shared.redraw.store(true, Ordering::SeqCst);
            shared.wake();
        })
    }

    pub fn on_rendered(&self, sink: Option<RenderedSink>) {
        *self.shared.rendered.lock().unwrap() = sink;
    }
}

impl Drop for RenderLoop {
    fn drop(&mut self) {
        if let Some(source) = self.source.lock().unwrap().take() {
            source.set_frame_sink(None);
        }
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.wake();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.shared.pending.lock().unwrap().take();
    }
}

struct Worker {
    gpu: Arc<Gpu>,
    compositor: Arc<Compositor>,
    target: Arc<dyn RenderTarget>,
    overlays: OverlaySource,
    shared: Arc<Shared>,
    selector: FrameSelector,
    crop: Option<RectI>,
    /// The hiding in force and its zones across frames (reset when the hiding changes).
    hiding: Option<(Hiding, HiddenZones)>,
    /// Made on first use, on this thread.
    sampler: Option<DesktopSampler>,
    /// The hiding changed since the retained frame was grayed: gray it as it is before it is shown.
    regray: bool,
    started: Instant,
}

impl Worker {
    fn run(mut self) {
        let mut animating = false;
        loop {
            self.shared.wait(animating.then_some(ANIMATION_INTERVAL));
            if self.shared.stop.load(Ordering::SeqCst) {
                break;
            }
            animating = self.render_once(animating);
        }
        self.shared.pending.lock().unwrap().take();
    }

    fn render_once(&mut self, animating: bool) -> bool {
        let frame = self.shared.pending.lock().unwrap().take();
        let state = *self.shared.state.lock().unwrap();
        let animating = self.render(frame.as_ref(), state, animating);
        // Outside Live, keep the newest frame instead of dropping it: capture only sends frames
        // on change, so on going Live this is what is on screen now. It is shown and retained only
        // then, never while Covered or Frozen. A newer frame that arrived meanwhile wins.
        if let Some(f) = frame
            && state != PresentationState::Live
            && !self.shared.stop.load(Ordering::SeqCst)
        {
            let mut pending = self.shared.pending.lock().unwrap();
            if pending.is_none() {
                *pending = Some(f);
            }
        }
        animating
    }

    fn render(&mut self, frame: Option<&CapturedFrame>, state: PresentationState, animating: bool) -> bool {
        self.selector.set_state(state);
        let redraw = self.shared.redraw.swap(false, Ordering::SeqCst) || animating;
        let mut has_new_frame = false;
        if let Some(f) = frame {
            if state == PresentationState::Live {
                let resolver = self.shared.resolver.lock().unwrap().clone();
                if let Some(c) = resolver(f.content_size) {
                    has_new_frame = true;
                    if c.size() != self.target.size() {
                        if let Err(e) = self.target.resize(c.size()) {
                            tracing::warn!("output resize to {:?} failed: {e}", c.size());
                        }
                        self.selector.invalidate_retained();
                    }
                    self.crop = Some(c);
                }
            } else {
                has_new_frame = true; // never shown or retained outside Live; the selector skips it
            }
        }
        let action = self.selector.next(has_new_frame, redraw);
        if action == FrameAction::Skip {
            return animating;
        }
        let mut overlays = (self.overlays)();
        let size = self.target.size();
        let crop = self.crop.unwrap_or(RectI::new(0, 0, size.width, size.height));
        self.sync_hiding();
        if action == FrameAction::PresentLiveAndRetain {
            self.hidden_zones(crop, &mut overlays);
            self.regray = false;
        } else if self.regray {
            // No new frame (a still screen, Frozen, Covered): gray what the audience saw last.
            let mut fresh = RenderOverlays::empty();
            self.hidden_zones(crop, &mut fresh);
            if !fresh.hidden.is_empty() {
                self.compositor.gray_retained(&self.gpu.context(), &fresh.hidden, fresh.hidden_color);
            }
            self.regray = false;
        }
        let drawn = self.target.back_buffer().and_then(|back| {
            let ctx = self.gpu.context();
            self.compositor.render(&ctx, &back, action, frame.map(|f| &f.texture), crop, &overlays)
        });
        if let Err(e) = drawn.and_then(|_| self.target.present()) {
            tracing::warn!("render {action:?} failed: {e}");
        }
        let sink = self.shared.rendered.lock().unwrap().clone();
        if let Some(sink) = sink {
            sink(action);
        }
        overlays.keeps_animating()
    }

    /// Takes up a hiding set since the last render; a new one regrays the retained frame.
    fn sync_hiding(&mut self) {
        let wanted = self.shared.hiding.lock().unwrap().clone();
        if wanted.as_ref() != self.hiding.as_ref().map(|(h, _)| h) {
            self.regray = wanted.is_some();
            self.hiding = wanted.map(|h| (h, HiddenZones::new()));
        }
    }

    /// Hidden apps' zones for a new live frame showing `crop` of the capture, sampled now: after
    /// the frame arrived, so a window shown since is already listed.
    fn hidden_zones(&mut self, crop: RectI, overlays: &mut RenderOverlays) {
        let Some((hiding, zones)) = &mut self.hiding else { return };
        let windows = self.sampler.get_or_insert_with(DesktopSampler::new).windows();
        overlays.hidden = zones.update(&windows, &hiding.apps, crop.offset(hiding.origin), self.started.elapsed());
        overlays.hidden_color = hiding.color;
    }
}

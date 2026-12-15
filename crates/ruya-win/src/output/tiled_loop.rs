//! The tiler thread of a tiled share (C#: `TiledRenderLoop`): whenever a tile presents (or the state
//! changes) it composes every tile into the output and presents, at [`TileLayout::CANVAS`] for the
//! grid or the arrangement's canvas (changed only while Live) for "As arranged". At most one picture
//! per 16 ms: wakes during the pause coalesce.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

use ruya_core::geometry::{ArrangedLayout, TileLayout};
use ruya_core::presentation::{PresentationState, TiledOverlays};

use super::target::RenderTarget;
use super::tile_target::TileTarget;
use crate::graphics::Gpu;
use crate::graphics::tile_compositor::TileCompositor;

const CADENCE: Duration = Duration::from_millis(16);

/// What the tiler draws on top, read on its thread before each picture.
pub type TiledFxSource = Arc<dyn Fn() -> TiledOverlays + Send + Sync>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Shared {
    woken: Mutex<bool>,
    wake: Condvar,
    stop: AtomicBool,
    state: Mutex<PresentationState>,
    tiles: Mutex<Vec<Arc<TileTarget>>>,
}

impl Shared {
    fn wake(&self) {
        *lock(&self.woken) = true;
        self.wake.notify_one();
    }
}

pub struct TiledRenderLoop {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl TiledRenderLoop {
    /// `state`: the state of the first picture (a share started Covered never presents a Live one).
    pub fn new(
        gpu: Arc<Gpu>,
        compositor: Arc<TileCompositor>,
        output: Arc<dyn RenderTarget>,
        fx: TiledFxSource,
        state: PresentationState,
    ) -> Self {
        let shared = Arc::new(Shared {
            woken: Mutex::new(true),
            wake: Condvar::new(),
            stop: AtomicBool::new(false),
            state: Mutex::new(state),
            tiles: Mutex::new(Vec::new()),
        });
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name("Ruya tiler".into())
            .spawn(move || run(gpu, compositor, output, fx, s))
            .expect("spawn the tiler thread");
        Self { shared, thread: Some(thread) }
    }

    /// Replaces the tiles shown (in cell order). The previous ones are no longer read once this
    /// returns, so they may be dropped afterwards.
    pub fn set_tiles(&self, tiles: Vec<Arc<TileTarget>>) {
        {
            let mut current = lock(&self.shared.tiles); // held by a render in progress: waits for it
            for t in current.iter() {
                t.on_presented(None);
            }
            let weak: Weak<Shared> = Arc::downgrade(&self.shared);
            for t in &tiles {
                let w = weak.clone();
                t.on_presented(Some(Arc::new(move || {
                    if let Some(s) = w.upgrade() {
                        s.wake();
                    }
                })));
            }
            *current = tiles;
        }
        self.shared.wake();
    }

    pub fn set_state(&self, s: PresentationState) {
        *lock(&self.shared.state) = s;
        self.shared.wake();
    }

    pub fn request_redraw(&self) {
        self.shared.wake();
    }

    /// Requests a picture from any thread.
    pub fn redraw_handle(&self) -> Arc<dyn Fn() + Send + Sync> {
        let w = Arc::downgrade(&self.shared);
        Arc::new(move || {
            if let Some(s) = w.upgrade() {
                s.wake();
            }
        })
    }
}

impl Drop for TiledRenderLoop {
    fn drop(&mut self) {
        {
            let mut tiles = lock(&self.shared.tiles);
            for t in tiles.iter() {
                t.on_presented(None);
            }
            tiles.clear();
        }
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.wake();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(gpu: Arc<Gpu>, compositor: Arc<TileCompositor>, output: Arc<dyn RenderTarget>, fx: TiledFxSource, shared: Arc<Shared>) {
    // Not under the context lock: the output window's resize waits for its own thread.
    if let Err(e) = output.resize(TileLayout::CANVAS) {
        tracing::warn!("tiler: output resize failed: {e}");
    }
    loop {
        {
            let mut w = lock(&shared.woken);
            while !*w {
                w = shared.wake.wait(w).unwrap_or_else(|e| e.into_inner());
            }
            *w = false;
        }
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        let fx = fx();
        let state = *lock(&shared.state);
        // An arranged picture is 1:1 with its canvas; its size changes only while Live.
        let size = ArrangedLayout::output_size(state == PresentationState::Live, fx.arranged.as_ref(), output.size());
        if size != output.size()
            && let Err(e) = output.resize(size)
        {
            tracing::warn!("tiler: output resize failed: {e}");
        }
        {
            let tiles = lock(&shared.tiles); // a set_tiles waits until this picture is done
            if shared.stop.load(Ordering::SeqCst) {
                break;
            }
            let drawn = output.back_buffer().and_then(|back| {
                let ctx = gpu.context();
                compositor.render(&ctx, &back, state, &tiles, &fx)
            });
            if let Err(e) = drawn.and_then(|()| output.present()) {
                tracing::warn!("tiler: render failed: {e}");
            }
        }
        if fx.animating {
            shared.wake();
        }
        std::thread::sleep(CADENCE);
    }
}

//! An offscreen target for one tile of a tiled share (C#: `TileTarget`). The tile's render loop
//! draws into it; the tiler reads the last presented texture through [`TileTarget::read`].
//!
//! Double-buffered across a resize: [`RenderTarget::resize`] gives the render loop a new texture to
//! draw into while the tiler keeps reading the last presented one, which [`RenderTarget::present`]
//! then replaces, so the tiler never shows a texture not yet drawn. Draws and reads both happen
//! under the device context lock; the textures themselves are swapped under this target's lock,
//! which a reader holds while it reads, so a texture is never released mid-read.
//!
//! Lock order: the context lock, then this target's. The render loop never takes this target's
//! lock while it holds the context lock.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use ruya_core::geometry::SizeI;
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_USAGE_DEFAULT, ID3D11Texture2D};
use windows::core::Result;

use super::target::RenderTarget;
use crate::graphics::Gpu;
use crate::graphics::gpu::texture_desc;

/// Called on the tile's render thread after each present.
pub type PresentedSink = Arc<dyn Fn() + Send + Sync>;

struct Buffers {
    /// Drawn into by the render loop.
    drawing: (ID3D11Texture2D, SizeI),
    /// Read by the tiler: the last presented texture (`drawing` unless resized since).
    presented: (ID3D11Texture2D, SizeI),
}

pub struct TileTarget {
    gpu: Arc<Gpu>,
    buffers: Mutex<Buffers>,
    has_frame: AtomicBool,
    presented: Mutex<Option<PresentedSink>>,
}

// The textures are only drawn and read under the device context lock.
unsafe impl Send for TileTarget {}
unsafe impl Sync for TileTarget {}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn create(gpu: &Gpu, s: SizeI) -> Result<ID3D11Texture2D> {
    let bind = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
    gpu.create_texture(&texture_desc(s.width.max(1) as u32, s.height.max(1) as u32, D3D11_USAGE_DEFAULT, bind, 0), None)
}

impl TileTarget {
    pub fn new(gpu: Arc<Gpu>, size: SizeI) -> Result<Self> {
        let t = create(&gpu, size)?;
        Ok(Self {
            gpu,
            buffers: Mutex::new(Buffers { drawing: (t.clone(), size), presented: (t, size) }),
            has_frame: AtomicBool::new(false),
            presented: Mutex::new(None),
        })
    }

    /// Whether anything was presented yet (before that the tiler shows the placeholder).
    pub fn has_frame(&self) -> bool {
        self.has_frame.load(Ordering::SeqCst)
    }

    /// Who hears about each present (the tiler); `None` stops it.
    pub fn on_presented(&self, sink: Option<PresentedSink>) {
        *lock(&self.presented) = sink;
    }

    /// Runs `f` with the last presented texture and its size. Call with the context lock held.
    pub fn read<R>(&self, f: impl FnOnce(&ID3D11Texture2D, SizeI) -> R) -> R {
        let b = lock(&self.buffers);
        f(&b.presented.0, b.presented.1)
    }
}

impl RenderTarget for TileTarget {
    fn size(&self) -> SizeI {
        lock(&self.buffers).drawing.1
    }

    fn resize(&self, size: SizeI) -> Result<()> {
        if lock(&self.buffers).drawing.1 == size {
            return Ok(());
        }
        let t = create(&self.gpu, size)?; // outside the lock: the tiler may be reading
        lock(&self.buffers).drawing = (t, size); // one resized again before a present is simply dropped
        Ok(())
    }

    fn back_buffer(&self) -> Result<ID3D11Texture2D> {
        Ok(lock(&self.buffers).drawing.0.clone())
    }

    fn present(&self) -> Result<()> {
        {
            let mut b = lock(&self.buffers);
            b.presented = b.drawing.clone();
        }
        self.has_frame.store(true, Ordering::SeqCst);
        let sink = lock(&self.presented).clone();
        if let Some(sink) = sink {
            sink();
        }
        Ok(())
    }
}

//! The panel's live picture of exactly what the audience gets (C#: `PreviewTapTarget`).
//!
//! Wraps the output's render target. On every present (render thread) it scales the back buffer
//! into a small GPU texture, which is cheap. A timer thread reads that texture back at most once
//! per period, and only when something was presented since, so a freeze or cover on a still
//! screen still reaches the preview and the render thread never waits for a readback. While
//! disabled it does nothing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use ruya_core::geometry::{PreviewSize, SizeI};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, ID2D1Image};
use windows::Win32::Graphics::Direct3D11::*;
use windows::core::Result;

use super::target::RenderTarget;
use crate::graphics::Gpu;
use crate::graphics::gpu::{BitmapUse, bitmap, texture_desc, texture_size};

/// One preview picture: premultiplied BGRA, `stride` bytes per row.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub bgra: Vec<u8>,
}

impl PreviewFrame {
    /// The pixel at (x, y) as 0xAARRGGBB.
    pub fn pixel(&self, x: u32, y: u32) -> u32 {
        let i = y as usize * self.stride + x as usize * 4;
        u32::from_le_bytes([self.bgra[i], self.bgra[i + 1], self.bgra[i + 2], self.bgra[i + 3]])
    }
}

/// Receives preview pictures on the timer thread.
pub type PreviewSink = Arc<dyn Fn(PreviewFrame) + Send + Sync>;

struct Textures {
    small: ID3D11Texture2D,
    staging: ID3D11Texture2D,
    size: SizeI,
}

struct Shared {
    gpu: Arc<Gpu>,
    inner: Arc<dyn RenderTarget>,
    enabled: AtomicBool,
    dirty: AtomicBool,
    disposed: AtomicBool,
    textures: Mutex<Option<Textures>>,
    sink: Mutex<Option<PreviewSink>>,
    stop: Mutex<bool>,
    stopped: Condvar,
}

pub struct PreviewTap {
    shared: Arc<Shared>,
    timer: Mutex<Option<JoinHandle<()>>>,
}

// GPU objects are only touched under the device context lock.
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

impl PreviewTap {
    pub const PERIOD: Duration = Duration::from_millis(200);

    pub fn new(gpu: Arc<Gpu>, inner: Arc<dyn RenderTarget>, period: Duration) -> Self {
        let shared = Arc::new(Shared {
            gpu,
            inner,
            enabled: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            disposed: AtomicBool::new(false),
            textures: Mutex::new(None),
            sink: Mutex::new(None),
            stop: Mutex::new(false),
            stopped: Condvar::new(),
        });
        let s = shared.clone();
        let timer = std::thread::Builder::new()
            .name("Ruya preview".into())
            .spawn(move || {
                loop {
                    let stop = s.stop.lock().unwrap();
                    let (stop, _) = s.stopped.wait_timeout_while(stop, period, |stop| !*stop).unwrap();
                    if *stop {
                        break;
                    }
                    drop(stop);
                    if let Err(e) = s.read_back() {
                        tracing::warn!("preview readback failed: {e}");
                    }
                }
            })
            .expect("spawn preview timer");
        Self { shared, timer: Mutex::new(Some(timer)) }
    }

    pub fn inner(&self) -> &Arc<dyn RenderTarget> {
        &self.shared.inner
    }

    pub fn enabled(&self) -> bool {
        self.shared.enabled.load(Ordering::SeqCst)
    }

    /// The panel wants a preview (sharing, setting on, panel visible).
    pub fn set_enabled(&self, on: bool) {
        if !on {
            // Never deliver a picture scaled before it was turned off.
            self.shared.dirty.store(false, Ordering::SeqCst);
        }
        self.shared.enabled.store(on, Ordering::SeqCst);
    }

    pub fn on_frame(&self, sink: Option<PreviewSink>) {
        *self.shared.sink.lock().unwrap() = sink;
    }

    /// Stops the timer, waits for a readback in flight and releases the textures. Presents keep
    /// passing through to the inner target. Also on drop.
    pub fn dispose(&self) {
        if self.shared.disposed.swap(true, Ordering::SeqCst) {
            return;
        }
        *self.shared.stop.lock().unwrap() = true;
        self.shared.stopped.notify_all();
        if let Some(t) = self.timer.lock().unwrap().take() {
            let _ = t.join();
        }
        let _ctx = self.shared.gpu.context();
        self.shared.textures.lock().unwrap().take();
    }
}

impl Drop for PreviewTap {
    fn drop(&mut self) {
        self.dispose();
    }
}

impl Shared {
    /// Draws the back buffer, scaled, into the small texture. Render thread.
    fn scale(&self, back: &ID3D11Texture2D) -> Result<()> {
        let (bw, bh) = texture_size(back);
        let size = PreviewSize::fit(SizeI::new(bw as i32, bh as i32), PreviewSize::MAX);
        let ctx = self.gpu.context();
        if self.disposed.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut textures = self.textures.lock().unwrap();
        if textures.as_ref().is_none_or(|t| t.size != size) {
            let (w, h) = (size.width as u32, size.height as u32);
            let bind = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
            let small = self.gpu.create_texture(&texture_desc(w, h, D3D11_USAGE_DEFAULT, bind, 0), None)?;
            let staging = self.gpu.create_texture(&texture_desc(w, h, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32), None)?;
            *textures = Some(Textures { small, staging, size });
        }
        let t = textures.as_ref().expect("just made");
        let dc = &ctx.d2d;
        let src = bitmap(dc, back, BitmapUse::Source)?;
        let dst = bitmap(dc, &t.small, BitmapUse::Target)?;
        unsafe {
            dc.SetTarget(&dst);
            dc.BeginDraw();
            let to = D2D_RECT_F { left: 0.0, top: 0.0, right: size.width as f32, bottom: size.height as f32 };
            let from = D2D_RECT_F { left: 0.0, top: 0.0, right: bw as f32, bottom: bh as f32 };
            dc.DrawBitmap(&src, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, Some(&from), None);
            let end = dc.EndDraw(None, None);
            dc.SetTarget(None::<&ID2D1Image>);
            end?;
        }
        self.dirty.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Copies the small texture to the CPU when it changed. Timer thread.
    fn read_back(&self) -> Result<()> {
        if !self.enabled.load(Ordering::SeqCst) || !self.dirty.load(Ordering::SeqCst) || self.disposed.load(Ordering::SeqCst) {
            return Ok(());
        }
        let frame = {
            let ctx = self.gpu.context();
            let textures = self.textures.lock().unwrap();
            let Some(t) = textures.as_ref() else { return Ok(()) };
            self.dirty.store(false, Ordering::SeqCst);
            let (w, h) = (t.size.width as u32, t.size.height as u32);
            let stride = w as usize * 4;
            let mut bgra = vec![0u8; stride * h as usize];
            unsafe {
                ctx.CopyResource(&t.staging, &t.small);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                ctx.Map(&t.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                for y in 0..h as usize {
                    let row = std::slice::from_raw_parts((mapped.pData as *const u8).add(y * mapped.RowPitch as usize), stride);
                    bgra[y * stride..(y + 1) * stride].copy_from_slice(row);
                }
                ctx.Unmap(&t.staging, 0);
            }
            PreviewFrame { width: w, height: h, stride, bgra }
        };
        let sink = self.sink.lock().unwrap().clone();
        if let Some(sink) = sink
            && !self.disposed.load(Ordering::SeqCst)
        {
            sink(frame);
        }
        Ok(())
    }
}

impl RenderTarget for PreviewTap {
    fn size(&self) -> SizeI {
        self.shared.inner.size()
    }

    fn resize(&self, size: SizeI) -> Result<()> {
        self.shared.inner.resize(size)
    }

    fn back_buffer(&self) -> Result<ID3D11Texture2D> {
        self.shared.inner.back_buffer()
    }

    fn present(&self) -> Result<()> {
        let s = &self.shared;
        if s.enabled.load(Ordering::SeqCst)
            && !s.disposed.load(Ordering::SeqCst)
            && let Err(e) = s.inner.back_buffer().and_then(|b| s.scale(&b))
        {
            tracing::warn!("preview scale failed: {e}");
        }
        s.inner.present()
    }
}

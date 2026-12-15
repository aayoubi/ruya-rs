//! One Windows.Graphics.Capture session on a monitor or window (C#: `WgcFrameSource`).

use std::sync::Arc;

use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureAccess, GraphicsCaptureAccessKind, GraphicsCaptureItem,
    GraphicsCaptureSession,
};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{Interface, Result};

use crate::gpu::Gpu;

/// A captured frame: the pool's texture (valid only during the callback) and its content size.
pub struct Frame<'a> {
    pub texture: &'a ID3D11Texture2D,
    pub width: u32,
    pub height: u32,
}

pub struct FrameSource {
    _pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
}

pub enum Target {
    Monitor(HMONITOR),
    Window(HWND),
}

impl FrameSource {
    /// `on_frame` runs on a WGC thread-pool thread (free-threaded pool).
    pub fn start(
        gpu: Arc<Gpu>,
        target: Target,
        cursor: bool,
        buffer: (i32, i32),
        on_frame: impl Fn(&Gpu, Frame) + Send + 'static,
    ) -> Result<Self> {
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = unsafe {
            match target {
                Target::Monitor(m) => interop.CreateForMonitor(m)?,
                Target::Window(w) => interop.CreateForWindow(w)?,
            }
        };
        let size = item.Size()?;
        // Buffers at least as large as the biggest monitor (C# invariant), so a window can grow.
        let pool_size = SizeInt32 { Width: size.Width.max(buffer.0), Height: size.Height.max(buffer.1) };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &gpu.winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            pool_size,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        session.SetIsCursorCaptureEnabled(cursor)?;
        let g = gpu.clone();
        pool.FrameArrived(&TypedEventHandler::new(
            move |pool: windows::core::Ref<Direct3D11CaptureFramePool>, _| {
                let Some(pool) = pool.as_ref() else { return Ok(()) };
                let frame = pool.TryGetNextFrame()?;
                let content = frame.ContentSize()?;
                let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
                let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
                let mut desc = Default::default();
                unsafe { texture.GetDesc(&mut desc) };
                on_frame(
                    &g,
                    Frame {
                        texture: &texture,
                        width: (content.Width as u32).min(desc.Width),
                        height: (content.Height as u32).min(desc.Height),
                    },
                );
                frame.Close()?;
                Ok(())
            },
        ))?;
        Ok(Self { _pool: pool, session })
    }

    pub fn begin(&self) -> Result<()> {
        self.session.StartCapture()
    }

    /// Asks Windows 11 to drop the yellow capture border. Cosmetic: failure is fine.
    /// Returns what happened, for the log.
    pub fn try_borderless(&self) -> String {
        let status = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless)
            .and_then(|op| op.join());
        let set = self.session.SetIsBorderRequired(false);
        let now = self.session.IsBorderRequired();
        format!("access {status:?}, SetIsBorderRequired(false) {set:?}, IsBorderRequired now {now:?}")
    }
}

impl Drop for FrameSource {
    fn drop(&mut self) {
        let _ = self.session.Close();
    }
}

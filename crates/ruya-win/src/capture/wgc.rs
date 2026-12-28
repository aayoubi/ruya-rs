//! One Windows.Graphics.Capture session on a monitor or window (C#: `WgcFrameSource`,
//! `CaptureItemFactory`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ruya_core::geometry::SizeI;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureAccess, GraphicsCaptureAccessKind, GraphicsCaptureItem,
    GraphicsCaptureSession,
};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{Interface, Ref, Result};

use super::{CapturedFrame, ClosedSink, FrameSink, FrameSource};
use crate::graphics::Gpu;
use crate::graphics::gpu::texture_size;
use crate::windowing::monitors;

const BUFFERS: i32 = 2;
const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

pub fn item_for_window(hwnd: HWND) -> Result<GraphicsCaptureItem> {
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    unsafe { interop.CreateForWindow(hwnd) }
}

pub fn item_for_monitor(monitor: HMONITOR) -> Result<GraphicsCaptureItem> {
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    unsafe { interop.CreateForMonitor(monitor) }
}

struct Sinks {
    frame: Mutex<Option<FrameSink>>,
    closed: Mutex<Option<ClosedSink>>,
    disposed: AtomicBool,
}

/// Create it on a thread that pumps messages (the UI thread): the item's `Closed` event arrives
/// through the creating thread's message queue. Frames arrive on capture thread-pool threads.
pub struct WgcFrameSource {
    item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    frame_token: i64,
    closed_token: i64,
    sinks: Arc<Sinks>,
}

/// Hands the WinRT frame to the release closure (it is agile, and closed exactly once).
struct SendFrame(Direct3D11CaptureFrame);
unsafe impl Send for SendFrame {}

impl WgcFrameSource {
    pub fn new(gpu: Arc<Gpu>, item: GraphicsCaptureItem, capture_cursor: bool) -> Result<Self> {
        let pool_size = Arc::new(Mutex::new(initial_buffer_size(item.Size()?)));
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&gpu.winrt, FORMAT, BUFFERS, *pool_size.lock().unwrap())?;
        let session = pool.CreateCaptureSession(&item)?;
        session.SetIsCursorCaptureEnabled(capture_cursor)?;
        include_secondary_windows(&session);
        let sinks = Arc::new(Sinks { frame: Mutex::new(None), closed: Mutex::new(None), disposed: AtomicBool::new(false) });
        let s = sinks.clone();
        let frame_token = pool.FrameArrived(&TypedEventHandler::new(move |pool: Ref<Direct3D11CaptureFramePool>, _| {
            let Some(pool) = pool.as_ref() else { return Ok(()) };
            on_frame(&gpu, pool, &pool_size, &s)
        }))?;
        let s = sinks.clone();
        let closed_token = item.Closed(&TypedEventHandler::new(move |_, _| {
            let sink = s.closed.lock().unwrap().clone();
            if let Some(sink) = sink
                && !s.disposed.load(Ordering::SeqCst)
            {
                sink();
            }
            Ok(())
        }))?;
        Ok(Self { item, pool, session, frame_token, closed_token, sinks })
    }

    /// Asks Windows 11 to drop the yellow capture border. Cosmetic: failure is fine (and
    /// `SetIsBorderRequired` may report 0x80070490 even when it worked).
    fn try_borderless(&self) {
        if !borderless_allowed() {
            return;
        }
        if let Err(e) = self.session.SetIsBorderRequired(false) {
            tracing::debug!("borderless capture: {e}");
        }
    }
}

/// Whether Windows took [`GraphicsCaptureSession::SetIncludeSecondaryWindows`] on the last capture
/// created (`false` before any).
static SECONDARY_WINDOWS: AtomicBool = AtomicBool::new(false);

/// A window capture also shows the window's dialogs, menus and popups (separate top-level
/// windows), so the audience sees the shared app's modal dialogs. Windows 11 24H2 and later;
/// before that the call fails and window captures show the window alone (logged once). Monitor
/// captures show every window anyway.
fn include_secondary_windows(session: &GraphicsCaptureSession) {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let ok = match session.SetIncludeSecondaryWindows(true) {
        Ok(()) => true,
        Err(e) => {
            if !LOGGED.swap(true, Ordering::Relaxed) {
                tracing::info!("capture without secondary windows (needs Windows 11 24H2): {e}");
            }
            false
        }
    };
    SECONDARY_WINDOWS.store(ok, Ordering::Relaxed);
}

/// Whether window captures include the window's dialogs (see `include_secondary_windows`).
pub fn includes_secondary_windows() -> bool {
    SECONDARY_WINDOWS.load(Ordering::Relaxed)
}

/// Asks once whether captures may drop the yellow border. On a helper thread: waiting on the async
/// request from a COM STA thread (GPUI's UI thread is one) deadlocks, since its completion is
/// delivered through that thread's message loop, which the wait blocks.
fn borderless_allowed() -> bool {
    static ALLOWED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ALLOWED.get_or_init(|| {
        std::thread::spawn(|| {
            let access = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless).and_then(|op| op.join());
            match access {
                Ok(_) => true,
                Err(e) => {
                    tracing::debug!("borderless capture not requested: {e}");
                    true // SetIsBorderRequired may still work; it reports its own failure
                }
            }
        })
        .join()
        .unwrap_or(false)
    })
}

/// Buffers at least as large as the biggest monitor, so a window can grow up to monitor size
/// without frames being clipped to a stale buffer (a static window may not send another frame).
fn initial_buffer_size(item: SizeInt32) -> SizeInt32 {
    monitors::monitors().iter().fold(item, |s, m| SizeInt32 { Width: s.Width.max(m.bounds.width), Height: s.Height.max(m.bounds.height) })
}

fn on_frame(gpu: &Gpu, pool: &Direct3D11CaptureFramePool, pool_size: &Mutex<SizeInt32>, sinks: &Sinks) -> Result<()> {
    let frame = pool.TryGetNextFrame()?;
    if sinks.disposed.load(Ordering::SeqCst) {
        return frame.Close();
    }
    let size = frame.ContentSize()?;
    {
        let mut ps = pool_size.lock().unwrap();
        if size.Width > ps.Width || size.Height > ps.Height {
            // Content outgrew the buffers (a window larger than any monitor): grow them.
            *ps = SizeInt32 { Width: size.Width.max(ps.Width), Height: size.Height.max(ps.Height) };
            pool.Recreate(&gpu.winrt, FORMAT, BUFFERS, *ps)?;
        }
    }
    let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
    let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
    // Right after a grow, this frame's buffer still has the old (smaller) size and holds the
    // top-left part of the window. Report only what the texture covers: the crop then resolves
    // inside valid pixels; the recreated pool's next frame is full size. (Dropping the frame
    // instead could stall static content, since WGC may not send another.)
    let (tw, th) = texture_size(&texture);
    let content = SizeI::new(size.Width.min(tw as i32), size.Height.min(th as i32));
    let timestamp = Duration::from_nanos(frame.SystemRelativeTime()?.Duration.max(0) as u64 * 100);
    let held = SendFrame(frame);
    let captured = CapturedFrame::new(
        texture,
        content,
        timestamp,
        Some(Box::new(move || {
            let _ = held.0.Close();
        })),
    );
    let sink = sinks.frame.lock().unwrap().clone();
    if let Some(sink) = sink {
        sink(captured);
    }
    Ok(())
}

// WinRT capture objects are agile.
unsafe impl Send for WgcFrameSource {}
unsafe impl Sync for WgcFrameSource {}

impl FrameSource for WgcFrameSource {
    fn set_frame_sink(&self, sink: Option<FrameSink>) {
        *self.sinks.frame.lock().unwrap() = sink;
    }

    fn set_closed_sink(&self, sink: Option<ClosedSink>) {
        *self.sinks.closed.lock().unwrap() = sink;
    }

    fn start(&self) -> Result<()> {
        self.try_borderless();
        self.session.StartCapture()
    }
}

impl Drop for WgcFrameSource {
    fn drop(&mut self) {
        self.sinks.disposed.store(true, Ordering::SeqCst);
        let _ = self.pool.RemoveFrameArrived(self.frame_token);
        let _ = self.item.RemoveClosed(self.closed_token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

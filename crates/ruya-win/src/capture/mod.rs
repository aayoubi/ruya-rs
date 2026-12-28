//! Captured frames and their sources (C#: `Ruya.Windows/Capture`).

mod fake;
pub mod snapshot;
mod wgc;

use std::sync::Arc;
use std::time::Duration;

use ruya_core::geometry::SizeI;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

pub use fake::FakeFrameSource;
pub use wgc::{WgcFrameSource, includes_secondary_windows, item_for_monitor, item_for_window};

/// One captured frame. `texture` always covers `content_size` and may be larger (after a shrink);
/// only the top-left `content_size` is valid. Dropping it hands the buffer back to the capture
/// pool, which has only two: drop frames promptly.
pub struct CapturedFrame {
    pub texture: ID3D11Texture2D,
    pub content_size: SizeI,
    pub timestamp: Duration,
    release: Option<Box<dyn FnOnce() + Send>>,
}

// The texture is free-threaded (D3D11, multithread-protected device); release runs once.
unsafe impl Send for CapturedFrame {}

impl CapturedFrame {
    pub fn new(texture: ID3D11Texture2D, content_size: SizeI, timestamp: Duration, release: Option<Box<dyn FnOnce() + Send>>) -> Self {
        Self { texture, content_size, timestamp, release }
    }
}

impl Drop for CapturedFrame {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            release();
        }
    }
}

/// Receives each frame; owns it. Called on any thread.
pub type FrameSink = Arc<dyn Fn(CapturedFrame) + Send + Sync>;
/// The captured window or monitor is gone. Called on the thread that created the source.
pub type ClosedSink = Arc<dyn Fn() + Send + Sync>;

/// A stream of captured frames (C#: `IFrameSource`). One frame receiver and one closed receiver.
pub trait FrameSource: Send + Sync {
    fn set_frame_sink(&self, sink: Option<FrameSink>);
    fn set_closed_sink(&self, sink: Option<ClosedSink>);
    fn start(&self) -> windows::core::Result<()>;
}

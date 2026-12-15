use std::sync::Mutex;
use std::time::Duration;

use ruya_core::geometry::SizeI;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

use super::{CapturedFrame, ClosedSink, FrameSink, FrameSource};

/// Raises frames from caller-owned textures (tests, the CLI's synthetic mode).
#[derive(Default)]
pub struct FakeFrameSource {
    frame: Mutex<Option<FrameSink>>,
    closed: Mutex<Option<ClosedSink>>,
}

impl FakeFrameSource {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn emit(&self, texture: &ID3D11Texture2D, size: SizeI) {
        let sink = self.frame.lock().unwrap().clone();
        if let Some(sink) = sink {
            sink(CapturedFrame::new(texture.clone(), size, Duration::ZERO, None));
        }
    }

    pub fn raise_closed(&self) {
        let sink = self.closed.lock().unwrap().clone();
        if let Some(sink) = sink {
            sink();
        }
    }

    pub fn has_frame_sink(&self) -> bool {
        self.frame.lock().unwrap().is_some()
    }
}

// Holds only sinks; textures are passed through.
unsafe impl Send for FakeFrameSource {}
unsafe impl Sync for FakeFrameSource {}

impl FrameSource for FakeFrameSource {
    fn set_frame_sink(&self, sink: Option<FrameSink>) {
        *self.frame.lock().unwrap() = sink;
    }

    fn set_closed_sink(&self, sink: Option<ClosedSink>) {
        *self.closed.lock().unwrap() = sink;
    }

    fn start(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

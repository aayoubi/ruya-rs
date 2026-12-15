//! What the audience sees while Covered (C#: `IPlaceholderSource`, `SolidPlaceholder`). The image,
//! message and video placeholders arrive with the session work.

use std::sync::Arc;

use ruya_core::geometry::SizeI;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap1, ID2D1DeviceContext};
use windows::core::Result;

/// Called when a placeholder changed and should be redrawn (e.g. a new video frame). Any thread.
pub type FrameReady = Arc<dyn Fn() + Send + Sync>;

pub trait Placeholder: Send {
    /// Draws into the current D2D target (`BeginDraw` already called), under the context lock.
    /// `last_frame` is the last frame the audience saw live, when [`Self::wants_last_frame`] and
    /// there is one.
    fn draw(&mut self, dc: &ID2D1DeviceContext, size: SizeI, last_frame: Option<&ID2D1Bitmap1>) -> Result<()>;

    /// True when it draws from the last live frame (Blurred).
    fn wants_last_frame(&self) -> bool {
        false
    }

    /// Hands over the redraw callback; placeholders that never change ignore it.
    fn set_frame_ready(&mut self, _ready: FrameReady) {}
}

/// One colour (straight RGBA, 0–1).
pub struct SolidPlaceholder(pub [f32; 4]);

impl SolidPlaceholder {
    pub const BLACK: SolidPlaceholder = SolidPlaceholder([0.0, 0.0, 0.0, 1.0]);
}

impl Placeholder for SolidPlaceholder {
    fn draw(&mut self, dc: &ID2D1DeviceContext, _size: SizeI, _last: Option<&ID2D1Bitmap1>) -> Result<()> {
        let [r, g, b, a] = self.0;
        unsafe { dc.Clear(Some(&D2D1_COLOR_F { r, g, b, a })) };
        Ok(())
    }
}

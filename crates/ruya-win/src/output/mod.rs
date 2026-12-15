//! Render targets, the render thread, the audience preview tap and the "Sharing Region" window
//! (C#: `Ruya.Windows/Output`).

pub mod preview;
pub mod render_loop;
pub mod target;
pub mod window;

pub use preview::{PreviewFrame, PreviewSink, PreviewTap};
pub use render_loop::{CropResolver, OverlaySource, RenderLoop, RenderedSink};
pub use target::{OffscreenTarget, RenderTarget};
pub use window::OutputWindow;

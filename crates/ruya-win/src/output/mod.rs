//! Render targets, the render thread, the audience preview tap and the "Sharing Region" window
//! (C#: `Ruya.Windows/Output`).

pub mod preview;
pub mod render_loop;
pub mod target;
pub mod window;

pub use preview::{PreviewFrame, PreviewTap};
pub use render_loop::{CropResolver, OverlaySource, RenderLoop};
pub use target::{OffscreenTarget, RenderTarget};
pub use window::OutputWindow;

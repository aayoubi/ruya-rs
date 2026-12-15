//! Direct3D 11 / Direct2D: the shared device, compositor, placeholders (C#: `Ruya.Windows/Graphics`).

pub mod compositor;
pub mod gpu;
pub mod placeholder;
pub mod placeholders;
pub mod tile_compositor;

pub use compositor::Compositor;
pub use gpu::{ContextGuard, Contexts, Gpu};
pub use placeholder::{Placeholder, SolidPlaceholder};
pub use tile_compositor::TileCompositor;

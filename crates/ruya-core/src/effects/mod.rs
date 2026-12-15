//! Redaction, zoom and spotlight state (C#: `Ruya.Core/Effects`).

mod redactions;
mod zoom;

pub use redactions::{RedactBox, Redactions, WindowRedactions};
pub use zoom::{ViewRect, ZoomFollower, ZoomView};

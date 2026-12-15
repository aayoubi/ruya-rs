//! Annotation ink, click ripples and the colour picker's maths (C#: `Ruya.Core/Ink`).

mod history;
mod hsv;
mod model;
mod palette;
mod ripple;

pub use history::InkHistory;
pub use hsv::Hsv;
pub use model::{InkGesture, InkModel, InkPen, InkStroke, InkTool};
pub use palette::{InkColour, InkPalette};
pub use ripple::{RippleFrame, RippleModel};

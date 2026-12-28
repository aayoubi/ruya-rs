//! Redaction, zoom and spotlight state (C#: `Ruya.Core/Effects`).

mod hidden_zones;
mod redactions;
mod zoom;

pub use hidden_zones::{DesktopWindow, HiddenApps, HiddenZone, HiddenZones, Hiding};
pub use redactions::{RedactBox, Redactions, WindowRedactions};
pub use zoom::{ViewRect, ZoomFollower, ZoomView};

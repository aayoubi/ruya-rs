//! Everything drawn on top of the frame (C#: `Ruya.Windows/Graphics/RenderOverlays`). Plain data,
//! so the session builds it on any platform and the compositor only draws it.

use std::sync::Arc;

use crate::effects::{HiddenZone, RedactBox, ViewRect};
use crate::geometry::Vec2;
use crate::ink::{InkStroke, RippleFrame};

/// The default look of strokes without their own pen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct InkStyle {
    /// Straight RGBA, 0–1.
    pub color_rgba: [f32; 4],
    pub width: f32,
}

impl InkStyle {
    /// #FF3B30, 4 px.
    pub const DEFAULT: InkStyle = InkStyle { color_rgba: [1.0, 0x3B as f32 / 255.0, 0x30 as f32 / 255.0, 1.0], width: 4.0 };

    pub const fn new(color_rgba: [f32; 4], width: f32) -> Self {
        Self { color_rgba, width }
    }
}

impl Default for InkStyle {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Dim everything except a soft circle (output-space pixels) around the pointer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SpotlightFx {
    pub center: Vec2,
    pub radius: f32,
    pub dim: f32,
}

/// Everything drawn on top of the frame, in output-space pixels. `zoom` is the part of the output
/// to magnify; `animating` asks the render loop to keep drawing (zoom easing, spotlight).
/// `fx_scale` enlarges ink, cursor highlight and ripples (for tiles that are scaled down later).
/// `redactions` are blurred for the audience in Live and Frozen.
#[derive(Clone, PartialEq, Debug)]
pub struct RenderOverlays {
    pub ink: Arc<[InkStroke]>,
    pub ripples: Vec<RippleFrame>,
    pub cursor: Option<Vec2>,
    pub show_ink: bool,
    pub show_cursor_fx: bool,
    pub style: InkStyle,
    pub zoom: Option<ViewRect>,
    pub spotlight: Option<SpotlightFx>,
    pub animating: bool,
    pub redactions: Vec<RedactBox>,
    pub fx_scale: f32,
    /// Hidden apps' gray zones for a new live frame: burned into the retained frame (so Frozen
    /// keeps them), filled with `hidden_color` (straight RGBA, 0–1). Set by the render loop.
    pub hidden: Vec<HiddenZone>,
    pub hidden_color: [f32; 4],
}

impl RenderOverlays {
    pub fn empty() -> Self {
        Self {
            ink: Arc::from([]),
            ripples: Vec::new(),
            cursor: None,
            show_ink: false,
            show_cursor_fx: false,
            style: InkStyle::DEFAULT,
            zoom: None,
            spotlight: None,
            animating: false,
            redactions: Vec::new(),
            fx_scale: 1.0,
            hidden: Vec::new(),
            hidden_color: [0.5, 0.5, 0.5, 1.0],
        }
    }

    /// Keep rendering without new frames (ripples fading, zoom easing).
    pub fn keeps_animating(&self) -> bool {
        (self.show_cursor_fx && !self.ripples.is_empty()) || self.animating
    }
}

impl Default for RenderOverlays {
    fn default() -> Self {
        Self::empty()
    }
}

/// Per-picture input of a tiled share (C#: `TiledOverlays`). Grid: the spotlit tile (the others are
/// dimmed by `dim`). `arranged` set: the "As arranged" layout, with whole-picture `spotlight` and
/// `zoom` in canvas coordinates. `animating`: keep rendering without tile frames (zoom easing, a
/// spotlight following the pointer).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct TiledOverlays {
    pub spotlight_tile: Option<usize>,
    pub dim: f32,
    pub arranged: Option<crate::geometry::Arrangement>,
    pub spotlight: Option<SpotlightFx>,
    pub zoom: Option<crate::effects::ViewRect>,
    pub animating: bool,
}

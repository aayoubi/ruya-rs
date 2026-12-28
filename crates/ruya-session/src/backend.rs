//! What the session needs from the platform. `ruya-win` provides the real thing on Windows
//! ([`crate::win`]); [`crate::fake`] stands in for it in tests.
//!
//! Signals (a capture closed, the shared window moved) arrive on any thread through a
//! [`SignalSink`]; the session queues them and handles them on its own thread in
//! [`crate::Session::process_inputs`].

use std::sync::Arc;

use ruya_core::effects::Hiding;
use ruya_core::geometry::{CropInsets, PointI, RectI, SizeI};
use ruya_core::presentation::{PresentationState, RenderOverlays, TiledOverlays};
use ruya_core::scenes::WindowCandidate;
use ruya_core::settings::PlaceholderSettings;
use ruya_core::window::WindowId;

use crate::target::Monitor;

/// Something happened to what the session shares, or to its output window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Signal {
    /// The capture ended: the window closed, or the monitor was unplugged.
    SourceClosed,
    /// The tracked window moved or resized (its frame, physical px).
    WindowBounds(RectI),
    /// The tracked window was minimised (true) or restored.
    WindowMinimized(bool),
    WindowDestroyed,
    /// The output window was closed (by the presenter, or the meeting app).
    OutputClosed,
}

pub type SignalSink = Arc<dyn Fn(Signal) + Send + Sync>;
/// Called on the render thread for every frame.
pub type OverlaySource = Arc<dyn Fn() -> RenderOverlays + Send + Sync>;
/// The pointer on screen (physical px), from any thread.
pub type CursorSource = Arc<dyn Fn() -> Option<PointI> + Send + Sync>;
pub type Redraw = Arc<dyn Fn() + Send + Sync>;
/// The tiler's audience-only effects, asked for before each tiled picture (any thread).
pub type TiledFxSource = Arc<dyn Fn() -> TiledOverlays + Send + Sync>;
/// Z-order ranks of windows (0: frontmost), from any thread.
pub type ZRanks = Arc<dyn Fn(&[WindowId]) -> Vec<i32> + Send + Sync>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaptureSource {
    Monitor(Monitor),
    Window(WindowId),
}

/// The part of each captured frame that is shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Crop {
    /// A fixed rectangle of the frame (a region of its monitor).
    Fixed(RectI),
    /// Insets from the frame's edges (a window, whatever its size).
    Insets(CropInsets),
}

/// The window the meeting app shares ("Sharing Region"). Dropping it closes the window.
pub trait OutputHost {
    fn id(&self) -> WindowId;
    fn screen_bounds(&self) -> RectI;
    fn outer_size(&self) -> SizeI;
    fn move_to(&self, at: PointI, to_front: bool);
    /// The panel's small picture of what the audience sees (frames go where the backend says).
    fn set_preview_enabled(&self, on: bool);
}

/// Capture → render loop → output window, for one shared target. Dropping it stops everything.
pub trait Pipeline {
    /// Captures `source` from now on. On failure the previous source keeps running.
    fn attach(&mut self, source: CaptureSource, crop: Crop, closed: SignalSink) -> Result<(), String>;
    fn set_crop(&mut self, crop: Crop);
    fn set_state(&mut self, state: PresentationState);
    fn request_redraw(&self);
    /// A handle that requests a redraw from any thread (ink and redactions changing).
    fn redraw_handle(&self) -> Redraw;
    /// Replaces the placeholder; a notice for the presenter when the setting can't be honoured.
    fn set_placeholder(&mut self, placeholder: &PlaceholderSettings) -> Option<String>;
    /// Grays hidden apps' windows in each new live frame (a monitor capture); `None`: stops.
    fn set_hiding(&mut self, hiding: Option<Hiding>);
}

/// The tiled share's picture: the tiles' pipelines draw into their own targets, the tiler scales
/// them into the output window (C#: `TiledPipeline`). Dropping it stops; nothing draws into the
/// output, and no tile is read, once it is dropped.
pub trait Tiler<P> {
    /// Shows these tiles, in cell order. Tiles shown before are no longer read once this returns.
    fn show(&mut self, tiles: &[&P]);
    fn set_state(&mut self, state: PresentationState);
    fn request_redraw(&self);
    fn redraw_handle(&self) -> Redraw;
    /// The placeholder setting changed (Covered, empty cells, the arranged background).
    fn set_placeholder(&mut self, placeholder: &PlaceholderSettings);
}

/// Follows one window; dropping it stops.
pub trait WindowWatch {
    /// The window's frame now (physical px).
    fn bounds(&self) -> RectI;
}

pub trait Backend {
    type Output: OutputHost;
    type Pipeline: Pipeline;
    type Watch: WindowWatch;
    type Tiler: Tiler<Self::Pipeline>;

    fn monitors(&self) -> Vec<Monitor>;
    fn is_window(&self, w: WindowId) -> bool;
    /// The window's frame (physical px); empty when it is gone.
    fn frame_bounds(&self, w: WindowId) -> RectI;
    fn title_of(&self, w: WindowId) -> String;
    fn describe(&self, w: WindowId) -> WindowCandidate;
    /// Shareable windows, front first.
    fn candidates(&self) -> Vec<WindowCandidate>;
    /// Restores a minimised window and brings it to the front.
    fn bring_to_front(&self, w: WindowId);
    /// Un-minimises a window without activating it.
    fn restore_without_activating(&self, w: WindowId);
    fn cursor(&self) -> CursorSource;
    fn z_ranks(&self) -> ZRanks;

    fn create_output(&self, size: SizeI, at: PointI, closed: SignalSink) -> Result<Self::Output, String>;
    /// A pipeline drawing into the output window. `adopt`: a pipeline whose last live frame it
    /// starts with (a window leaving tiling keeps what its tile showed, so Frozen stays on it).
    fn create_pipeline(
        &self,
        output: &Self::Output,
        overlays: OverlaySource,
        state: PresentationState,
        adopt: Option<&Self::Pipeline>,
    ) -> Result<Self::Pipeline, String>;
    /// A pipeline drawing into its own target, for a tiler to read.
    fn create_tile_pipeline(&self, size: SizeI, overlays: OverlaySource, state: PresentationState) -> Result<Self::Pipeline, String>;
    /// Draws tiles into the output window, starting in `state` (the output grows to the canvas).
    fn create_tiler(
        &self,
        output: &Self::Output,
        placeholder: &PlaceholderSettings,
        fx: TiledFxSource,
        state: PresentationState,
    ) -> Result<Self::Tiler, String>;
    fn watch(&self, w: WindowId, events: SignalSink) -> Self::Watch;
}

//! Ruya's sharing session as a toolkit-free state machine (C#: `PresentationSession`, `ShareTile`,
//! `SessionStarter`, `SceneResolver`, `FollowMeController`).
//!
//! The platform sits behind the traits in [`backend`]: [`win::WinBackend`] on Windows,
//! [`fake::FakeBackend`] in tests (any OS).

pub mod backend;
pub mod colors;
pub mod fake;
pub mod follow_me;
pub mod scene_resolver;
pub mod session;
pub mod starter;
pub mod target;
mod tile;
#[cfg(windows)]
pub mod win;

pub use backend::{Backend, CaptureSource, Crop, OutputHost, Pipeline, Signal, WindowWatch};
pub use follow_me::FollowMeController;
pub use session::{Session, SessionEvent, SessionView};
pub use target::{CaptureTarget, Monitor, RegionTarget, TiledTarget, WindowTarget};

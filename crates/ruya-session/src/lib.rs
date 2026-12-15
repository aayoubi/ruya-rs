//! The sharing session: what is shared, its state, tiles, effects and notices, as a state
//! machine (`Session::handle(Command) -> Vec<Event>`). No Windows and no UI toolkit: the platform
//! sits behind traits that `ruya-app` and `ruya-cli` implement with `ruya-win`, and tests with
//! fakes. Builds and tests on Linux.
//!
//! C#: `PresentationSession`, `ShareTile`, `SessionStarter`, `SceneResolver`, `CaptureTarget`,
//! `FollowMeController`, `TileStackingController`, `TiledPipeline`.

#![forbid(unsafe_code)]

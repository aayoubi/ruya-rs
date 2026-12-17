//! Scenes, quick switching, tiling picks and the panel's lists (C#: `Ruya.Core/Scenes`).

mod choices;
mod follow_me;
mod quick_switch;
mod recent;
mod scene;
mod tiles;

pub use choices::{NowSharing, ScreenChoice, WindowChoice, app_name, screen_choices, window_choices};
pub use follow_me::FollowMe;
pub use quick_switch::{QuickSwitch, SwitchItem};
pub use recent::RecentWindows;
pub use scene::{Scene, SceneKind, SceneList, SceneMatcher, SceneNames, WindowCandidate};
pub use tiles::{FrontAppAdd, FrontAppResult, SharedKind, TileButton, TilePicks, TileSet};

/// The first `max` chars of `s`, as C#'s `s[..max]` on UTF-16 text (the port counts chars).
pub(crate) fn truncate_chars(s: &str, max: usize) -> &str {
    s.char_indices().nth(max).map_or(s, |(i, _)| &s[..i])
}

//! Ruya's settings and their JSON file (C#: `Ruya.Core/Settings`).
//!
//! The file stays byte-compatible with the C# app (System.Text.Json): same property names and
//! order, string enums, explicit nulls, CRLF, two-space indent and the same escaping. Reading
//! follows its rules too: a missing property is the type's default (0, false, null) and null
//! sections fall back to defaults, then [`normalize`] repairs values out of range and
//! [`HotkeyMigration::upgrade_defaults`] moves old default hotkeys.

pub mod draft;
mod json;
mod migration;
mod raw;
mod store;

use serde::Serialize;

use crate::geometry::{PointI, RectI};
use crate::scenes::Scene;

pub use migration::HotkeyMigration;
pub use store::{SettingsStore, from_json, to_json};

/// What the audience sees while Covered. All but Black, White, Image and Video show the message.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize)]
pub enum PlaceholderKind {
    Black,
    White,
    Image,
    Video,
    Gradient,
    Blurred,
    #[default]
    Paused,
    Aurora,
    Constellation,
    Ripples,
}

impl PlaceholderKind {
    pub const ALL: [PlaceholderKind; 10] = [
        Self::Black,
        Self::White,
        Self::Image,
        Self::Video,
        Self::Gradient,
        Self::Blurred,
        Self::Paused,
        Self::Aurora,
        Self::Constellation,
        Self::Ripples,
    ];

    /// Whether this background shows the message.
    pub fn shows_message(self) -> bool {
        !matches!(self, Self::Black | Self::White | Self::Image | Self::Video)
    }
}

/// How a tiled share lays out its windows: a grid of equal cells, or as arranged on the desktop.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize)]
pub enum TileLayoutMode {
    #[default]
    Grid,
    Arranged,
}

/// Hotkeys, registered only while sharing (show panel: always). Win+Alt avoids AltGr (= Ctrl+Alt).
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeySettings {
    pub toggle_freeze: String,
    pub toggle_cover: String,
    pub clear_ink: String,
    pub zoom: String,
    pub draw: String,
    pub spotlight: String,
    pub fit_to_window: String,
    pub redact: String,
    pub show_panel: String,
    pub add_front_app: String,
}

impl Default for HotkeySettings {
    fn default() -> Self {
        Self {
            toggle_freeze: "Win+Alt+S".into(),
            toggle_cover: "Win+Alt+C".into(),
            clear_ink: "Win+Alt+E".into(),
            zoom: "Ctrl+1".into(),
            draw: "Ctrl+2".into(),
            spotlight: "Ctrl+3".into(),
            fit_to_window: "Ctrl+4".into(),
            redact: "Ctrl+5".into(),
            show_panel: "Win+Alt+Q".into(),
            add_front_app: "Win+Alt+A".into(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct PlaceholderSettings {
    pub kind: PlaceholderKind,
    pub path: Option<String>,
    pub message: String,
}

impl PlaceholderSettings {
    pub const DEFAULT_MESSAGE: &str = "One moment…";
}

impl Default for PlaceholderSettings {
    fn default() -> Self {
        Self { kind: PlaceholderKind::Paused, path: None, message: Self::DEFAULT_MESSAGE.into() }
    }
}

/// Spotlight: radius in output pixels and how dark the rest gets (0–1).
#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
pub struct SpotlightSettings {
    pub radius: f32,
    pub dim: f32,
}

impl Default for SpotlightSettings {
    fn default() -> Self {
        Self { radius: 140.0, dim: 0.6 }
    }
}

/// Zoom magnification (1.5–4).
#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
pub struct ZoomSettings {
    pub level: f32,
}

impl Default for ZoomSettings {
    fn default() -> Self {
        Self { level: 2.0 }
    }
}

/// The presenter-side frame's colour in each state, "#RRGGBB".
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct FrameColors {
    pub live: String,
    pub frozen: String,
    pub covered: String,
}

impl Default for FrameColors {
    fn default() -> Self {
        Self { live: "#E5484D".into(), frozen: "#3E8EED".into(), covered: "#8B8D98".into() }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub hotkeys: HotkeySettings,
    pub placeholder: PlaceholderSettings,
    pub colors: FrameColors,
    pub ink_color: String,
    pub ink_width: f32,
    pub spotlight: SpotlightSettings,
    pub zoom: ZoomSettings,
    pub last_region: Option<RectI>,
    /// Every share starts Covered: get ready (redact, arrange) before the audience sees anything.
    pub start_covered: bool,
    /// Hides the panel's live picture of what the audience sees (a file from before the preview
    /// existed has no value: shown).
    pub hide_audience_preview: bool,
    /// Follow me: while sharing, switch to a quick-switch window the presenter clicks or Alt+Tabs into.
    pub follow_me: bool,
    /// No reminder to share "🟢 Ruya Sharing Window" in the meeting app when mirroring starts
    /// (Rust only; a file without it reminds). Written only when set, so a default file stays
    /// byte for byte C#'s; C# skips it when reading and drops it when it saves.
    #[serde(skip_serializing_if = "is_false")]
    pub hide_share_reminder: bool,
    /// No suggestion to mirror with Ruya when Teams starts (Rust only; written only when set).
    #[serde(skip_serializing_if = "is_false")]
    pub hide_teams_suggestion: bool,
    /// How many shares have shown the panel's hotkey hint (Rust only; it stops at `tips::HINT_SHARES`).
    #[serde(skip_serializing_if = "is_zero")]
    pub sharing_hints_shown: i32,
    /// The compact panel while sharing: no preview, no tool card (Rust only; written only when set).
    #[serde(skip_serializing_if = "is_false")]
    pub compact_panel: bool,
    /// The first-run tour was finished or skipped (Rust only; written only when set).
    #[serde(skip_serializing_if = "is_false")]
    pub tour_done: bool,
    pub tile_layout_mode: TileLayoutMode,
    /// Which hotkey defaults this file has been upgraded to; a file without it (0) still holds the
    /// Win+Alt+Space/H/X defaults, which loading upgrades once.
    pub hotkey_defaults_version: i32,
    /// Control panel top-left in physical pixels; None until the presenter moves it.
    pub panel_position: Option<PointI>,
    /// Top of the panel strip on the right screen edge, physical pixels; None = vertically centred.
    pub strip_top: Option<i32>,
    /// Saved targets, numbered by position.
    pub scenes: Vec<Scene>,
    /// Apps shown as gray zones in screen and region shares, by exe name, lower-case (Rust only;
    /// written only when set).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_apps: Vec<String>,
    /// Windows notification pop-ups are hidden too (Rust only; written only when set).
    #[serde(skip_serializing_if = "is_false")]
    pub hide_windows_notifications: bool,
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

impl AppSettings {
    pub const MIN_INK_WIDTH: f32 = 1.0;
    pub const MAX_INK_WIDTH: f32 = 20.0;

    /// Exe names as the hidden-apps list keeps them: trimmed, lower-case, no empty ones, each once,
    /// in their first order.
    pub fn normal_hidden_apps(apps: impl IntoIterator<Item = String>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for a in apps {
            let a = a.trim().to_lowercase();
            if !a.is_empty() && !out.contains(&a) {
                out.push(a);
            }
        }
        out
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            hotkeys: HotkeySettings::default(),
            placeholder: PlaceholderSettings::default(),
            colors: FrameColors::default(),
            ink_color: "#FF3B30".into(),
            ink_width: 4.0,
            spotlight: SpotlightSettings::default(),
            zoom: ZoomSettings::default(),
            last_region: None,
            start_covered: false,
            hide_audience_preview: false,
            follow_me: false,
            hide_share_reminder: false,
            hide_teams_suggestion: false,
            sharing_hints_shown: 0,
            compact_panel: false,
            tour_done: false,
            tile_layout_mode: TileLayoutMode::Grid,
            hotkey_defaults_version: HotkeyMigration::CURRENT_DEFAULTS_VERSION,
            panel_position: None,
            strip_top: None,
            scenes: Vec::new(),
            hidden_apps: Vec::new(),
            hide_windows_notifications: false,
        }
    }
}

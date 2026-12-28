//! The settings file as System.Text.Json reads it, before repair: a missing property is the type's
//! default (0, false, null), a missing record member its constructor default, and null where the
//! C# type is nullable stays null until [`normalize`] fills it.

use serde::{Deserialize, Deserializer};

use super::{
    AppSettings, FrameColors, HotkeySettings, PlaceholderKind, PlaceholderSettings, SpotlightSettings, TileLayoutMode, ZoomSettings,
};
use crate::geometry::{CropInsets, PointI, RectI};
use crate::scenes::{Scene, SceneKind, SceneList};

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct RawSettings {
    hotkeys: Option<RawHotkeys>,
    placeholder: Option<RawPlaceholder>,
    colors: Option<RawColors>,
    ink_color: Option<String>,
    #[serde(default)]
    ink_width: f32,
    spotlight: Option<RawSpotlight>,
    zoom: Option<RawZoom>,
    last_region: Option<RectI>,
    #[serde(default)]
    start_covered: bool,
    #[serde(default)]
    hide_audience_preview: bool,
    #[serde(default)]
    follow_me: bool,
    #[serde(default)]
    hide_share_reminder: bool,
    #[serde(default)]
    hide_teams_suggestion: bool,
    #[serde(default)]
    sharing_hints_shown: i32,
    #[serde(default)]
    compact_panel: bool,
    #[serde(default)]
    tour_done: bool,
    #[serde(default, deserialize_with = "tile_layout_mode")]
    tile_layout_mode: TileLayoutMode,
    #[serde(default)]
    hotkey_defaults_version: i32,
    panel_position: Option<PointI>,
    strip_top: Option<i32>,
    scenes: Option<Vec<Option<RawScene>>>,
    hidden_apps: Option<Vec<Option<String>>>,
    #[serde(default)]
    hide_windows_notifications: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawHotkeys {
    toggle_freeze: Option<String>,
    toggle_cover: Option<String>,
    clear_ink: Option<String>,
    zoom: Option<String>,
    draw: Option<String>,
    spotlight: Option<String>,
    fit_to_window: Option<String>,
    redact: Option<String>,
    show_panel: Option<String>,
    add_front_app: Option<String>,
}

#[derive(Deserialize)]
struct RawPlaceholder {
    #[serde(default = "paused", deserialize_with = "placeholder_kind")]
    kind: PlaceholderKind,
    path: Option<String>,
    message: Option<String>,
}

fn paused() -> PlaceholderKind {
    PlaceholderKind::Paused
}

/// C# keeps a null colour inside `colors` as null; the port uses the default colour instead.
#[derive(Deserialize)]
struct RawColors {
    live: Option<String>,
    frozen: Option<String>,
    covered: Option<String>,
}

#[derive(Deserialize)]
struct RawSpotlight {
    #[serde(default = "default_radius")]
    radius: f32,
    #[serde(default = "default_dim")]
    dim: f32,
}

fn default_radius() -> f32 {
    SpotlightSettings::default().radius
}

fn default_dim() -> f32 {
    SpotlightSettings::default().dim
}

#[derive(Deserialize)]
struct RawZoom {
    #[serde(default = "default_level")]
    level: f32,
}

fn default_level() -> f32 {
    ZoomSettings::default().level
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawScene {
    name: Option<String>,
    #[serde(default, deserialize_with = "scene_kind")]
    kind: SceneKind,
    region: Option<RectI>,
    exe: Option<String>,
    window_class: Option<String>,
    title: Option<String>,
    insets: Option<CropInsets>,
}

/// System.Text.Json's string enum converter: a name in any case, or a number.
fn enum_value<'de, D: Deserializer<'de>, T: Copy>(d: D, names: &[(&str, T)], fallback: T) -> Result<T, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Token {
        Name(String),
        Number(i64),
    }
    match Token::deserialize(d)? {
        Token::Name(s) => names
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(s.trim()))
            .map(|&(_, v)| v)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown value {s:?}"))),
        // C# keeps an undefined number as is; the port takes the default.
        Token::Number(n) => Ok(usize::try_from(n).ok().and_then(|i| names.get(i)).map_or(fallback, |&(_, v)| v)),
    }
}

fn tile_layout_mode<'de, D: Deserializer<'de>>(d: D) -> Result<TileLayoutMode, D::Error> {
    enum_value(d, &[("Grid", TileLayoutMode::Grid), ("Arranged", TileLayoutMode::Arranged)], TileLayoutMode::Grid)
}

fn scene_kind<'de, D: Deserializer<'de>>(d: D) -> Result<SceneKind, D::Error> {
    enum_value(d, &[("Region", SceneKind::Region), ("Window", SceneKind::Window)], SceneKind::Region)
}

fn placeholder_kind<'de, D: Deserializer<'de>>(d: D) -> Result<PlaceholderKind, D::Error> {
    let names: Vec<(String, PlaceholderKind)> = PlaceholderKind::ALL.iter().map(|k| (format!("{k:?}"), *k)).collect();
    let names: Vec<(&str, PlaceholderKind)> = names.iter().map(|(n, k)| (n.as_str(), *k)).collect();
    enum_value(d, &names, PlaceholderKind::Paused)
}

/// Repairs values a hand-edited (or partial) file left null or out of range (C#: `Normalized`).
pub(super) fn normalize(raw: RawSettings) -> AppSettings {
    let d = AppSettings::default();
    let hotkeys = match raw.hotkeys {
        None => d.hotkeys,
        Some(h) => {
            let dh = HotkeySettings::default();
            HotkeySettings {
                toggle_freeze: h.toggle_freeze.unwrap_or(dh.toggle_freeze),
                toggle_cover: h.toggle_cover.unwrap_or(dh.toggle_cover),
                clear_ink: h.clear_ink.unwrap_or(dh.clear_ink),
                zoom: h.zoom.unwrap_or(dh.zoom),
                draw: h.draw.unwrap_or(dh.draw),
                spotlight: h.spotlight.unwrap_or(dh.spotlight),
                fit_to_window: h.fit_to_window.unwrap_or(dh.fit_to_window),
                redact: h.redact.unwrap_or(dh.redact),
                show_panel: h.show_panel.unwrap_or(dh.show_panel),
                add_front_app: h.add_front_app.unwrap_or(dh.add_front_app),
            }
        }
    };
    let spotlight = raw.spotlight.map_or(d.spotlight, |s| SpotlightSettings {
        radius: finite(s.radius, d.spotlight.radius, 40.0, 600.0),
        dim: finite(s.dim, d.spotlight.dim, 0.2, 0.9),
    });
    let zoom = raw.zoom.map_or(d.zoom, |z| ZoomSettings { level: finite(z.level, d.zoom.level, 1.5, 4.0) });
    let placeholder = raw.placeholder.map_or(d.placeholder, |p| PlaceholderSettings {
        kind: p.kind,
        path: p.path,
        message: p.message.unwrap_or_else(|| PlaceholderSettings::DEFAULT_MESSAGE.into()),
    });
    let colors = raw.colors.map_or(d.colors, |c| {
        let dc = FrameColors::default();
        FrameColors { live: c.live.unwrap_or(dc.live), frozen: c.frozen.unwrap_or(dc.frozen), covered: c.covered.unwrap_or(dc.covered) }
    });
    let scenes = raw
        .scenes
        .unwrap_or_default()
        .into_iter()
        .flatten()
        .filter(usable)
        .take(SceneList::MAX)
        .map(|sc| Scene {
            name: sc.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "Scene".into()),
            kind: sc.kind,
            region: sc.region,
            exe: sc.exe,
            window_class: sc.window_class,
            title: sc.title,
            insets: (sc.kind == SceneKind::Window).then(|| sc.insets.unwrap_or(CropInsets::NONE)),
        })
        .collect();
    AppSettings {
        hotkeys,
        placeholder,
        colors,
        ink_color: raw.ink_color.unwrap_or(d.ink_color),
        ink_width: if raw.ink_width.is_finite() && raw.ink_width > 0.0 {
            raw.ink_width.clamp(AppSettings::MIN_INK_WIDTH, AppSettings::MAX_INK_WIDTH)
        } else {
            d.ink_width
        },
        spotlight,
        zoom,
        last_region: raw.last_region,
        start_covered: raw.start_covered,
        hide_audience_preview: raw.hide_audience_preview,
        follow_me: raw.follow_me,
        hide_share_reminder: raw.hide_share_reminder,
        hide_teams_suggestion: raw.hide_teams_suggestion,
        sharing_hints_shown: raw.sharing_hints_shown.max(0),
        compact_panel: raw.compact_panel,
        tour_done: raw.tour_done,
        tile_layout_mode: raw.tile_layout_mode,
        hotkey_defaults_version: raw.hotkey_defaults_version,
        panel_position: raw.panel_position,
        strip_top: raw.strip_top,
        scenes,
        hidden_apps: AppSettings::normal_hidden_apps(raw.hidden_apps.unwrap_or_default().into_iter().flatten()),
        hide_windows_notifications: raw.hide_windows_notifications,
    }
}

fn finite(v: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if v.is_finite() { v.clamp(min, max) } else { fallback }
}

fn usable(s: &RawScene) -> bool {
    match s.kind {
        SceneKind::Region => s.region.is_some_and(|r| r.width > 0 && r.height > 0),
        SceneKind::Window => s.exe.as_deref().is_some_and(|e| !e.is_empty()) && s.window_class.is_some(),
    }
}

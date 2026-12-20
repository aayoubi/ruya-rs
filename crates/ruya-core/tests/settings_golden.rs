//! The settings file against what the C# app writes and reads (fixtures from
//! `tools/settings-fixtures`, regenerated with `make fixtures`).

use ruya_core::geometry::{CropInsets, PointI, RectI};
use ruya_core::scenes::{Scene, SceneKind};
use ruya_core::settings::{
    AppSettings, FrameColors, HotkeySettings, PlaceholderKind, PlaceholderSettings, SpotlightSettings, TileLayoutMode, ZoomSettings,
    from_json, to_json,
};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("fixtures/settings/", $name, ".json"))
    };
}

/// `X.json` as C# loads it, saved again by C#.
const LOADED: [(&str, &str, &str); 11] = [
    ("defaults", fixture!("defaults"), fixture!("defaults.loaded")),
    ("full", fixture!("full"), fixture!("full.loaded")),
    ("empty-object", fixture!("empty-object"), fixture!("empty-object.loaded")),
    ("partial", fixture!("partial"), fixture!("partial.loaded")),
    ("nulls", fixture!("nulls"), fixture!("nulls.loaded")),
    ("legacy-hotkeys", fixture!("legacy-hotkeys"), fixture!("legacy-hotkeys.loaded")),
    ("old-defaults", fixture!("old-defaults"), fixture!("old-defaults.loaded")),
    ("old-defaults-clash", fixture!("old-defaults-clash"), fixture!("old-defaults-clash.loaded")),
    ("old-defaults-v1", fixture!("old-defaults-v1"), fixture!("old-defaults-v1.loaded")),
    ("ten-scenes", fixture!("ten-scenes"), fixture!("ten-scenes.loaded")),
    ("corrupt", fixture!("corrupt"), fixture!("corrupt.loaded")),
];

#[track_caller]
fn assert_same_text(name: &str, expected: &str, actual: &str) {
    if expected != actual {
        let line = expected.lines().zip(actual.lines()).position(|(a, b)| a != b).unwrap_or(0);
        panic!(
            "{name}: differs from C# at line {}:\n  C#:   {:?}\n  Rust: {:?}\n--- Rust output ---\n{actual}",
            line + 1,
            expected.lines().nth(line),
            actual.lines().nth(line)
        );
    }
}

#[test]
fn defaults_are_written_byte_for_byte_as_csharp_writes_them() {
    assert_same_text("defaults", fixture!("defaults"), &to_json(&AppSettings::default()));
}

fn full() -> AppSettings {
    AppSettings {
        hotkeys: HotkeySettings { toggle_freeze: "Ctrl+Alt+F9".into(), zoom: "Ctrl+Shift+Z".into(), ..Default::default() },
        placeholder: PlaceholderSettings {
            kind: PlaceholderKind::Image,
            path: Some(r"C:\Users\presenter\Pictures\brb.png".into()),
            message: "Back in five".into(),
        },
        colors: FrameColors { live: "#FF0000".into(), frozen: "#0000FF".into(), covered: "#808080".into() },
        ink_color: "#34C759".into(),
        ink_width: 6.5,
        spotlight: SpotlightSettings { radius: 200.0, dim: 0.75 },
        zoom: ZoomSettings { level: 3.0 },
        last_region: Some(RectI::new(100, 200, 1280, 720)),
        start_covered: true,
        hide_audience_preview: true,
        follow_me: true,
        tile_layout_mode: TileLayoutMode::Arranged,
        panel_position: Some(PointI::new(-1800, 640)),
        strip_top: Some(300),
        scenes: vec![
            Scene::for_region("Region 1280×720", RectI::new(0, 0, 1280, 720)),
            Scene::for_window(
                "Slides – Q4 review",
                "POWERPNT.EXE",
                "PPTFrameClass",
                "Q4 review.pptx - PowerPoint",
                CropInsets::new(0, 120, 0, 0),
            ),
            Scene {
                name: "Ünïcödé “quotes” & <tags>".into(),
                kind: SceneKind::Window,
                region: None,
                exe: Some("msedge.exe".into()),
                window_class: Some("Chrome_WidgetWin_1".into()),
                title: Some("Edge".into()),
                insets: None,
            },
        ],
        ..Default::default()
    }
}

#[test]
fn every_field_is_written_byte_for_byte_as_csharp_writes_it() {
    assert_same_text("full", fixture!("full"), &to_json(&full()));
}

#[test]
fn the_full_file_reads_back_to_the_same_settings() {
    let mut expected = full();
    // Loading gives a window scene without insets CropInsets::NONE, as C# does.
    expected.scenes[2].insets = Some(CropInsets::NONE);
    assert_eq!(expected, from_json(fixture!("full")).unwrap());
}

#[test]
fn every_input_loads_and_saves_as_csharp_does() {
    for (name, input, loaded) in LOADED {
        let settings = from_json(input).unwrap_or_else(|_| {
            assert_eq!("corrupt", name, "only the corrupt fixture should fail to parse");
            AppSettings::default()
        });
        assert_same_text(name, loaded, &to_json(&settings));
    }
}

#[test]
fn json_null_and_bom_are_handled() {
    assert_eq!(AppSettings::default(), from_json("null").unwrap());
    assert_eq!(6.0, from_json("\u{FEFF}{\"inkWidth\":6}").unwrap().ink_width);
}

#[test]
fn wrong_types_are_corrupt_like_in_csharp() {
    for bad in ["[]", "5", "{\"inkWidth\":\"x\"}", "{\"startCovered\":null}", "{\"tileLayoutMode\":\"Diagonal\"}", "{\"inkWidth\":4,}"] {
        assert!(from_json(bad).is_err(), "{bad} should not load");
    }
}

#[test]
fn enums_read_in_any_case_or_as_numbers() {
    assert_eq!(TileLayoutMode::Arranged, from_json(r#"{"tileLayoutMode":"arranged"}"#).unwrap().tile_layout_mode);
    assert_eq!(TileLayoutMode::Arranged, from_json(r#"{"tileLayoutMode":1}"#).unwrap().tile_layout_mode);
    assert_eq!(TileLayoutMode::Grid, from_json(r#"{"tileLayoutMode":7}"#).unwrap().tile_layout_mode);
    assert_eq!(PlaceholderKind::Video, from_json(r#"{"placeholder":{"kind":"VIDEO"}}"#).unwrap().placeholder.kind);
}

#[test]
fn rust_only_fields_are_written_when_set_and_read_back() {
    let s = AppSettings {
        hide_share_reminder: true,
        hide_teams_suggestion: true,
        sharing_hints_shown: 3,
        compact_panel: true,
        tour_done: true,
        ..AppSettings::default()
    };
    let json = to_json(&s);
    assert!(json.contains("\"hideShareReminder\": true") && json.contains("\"sharingHintsShown\": 3"), "{json}");
    assert_eq!(s, from_json(&json).unwrap());
}

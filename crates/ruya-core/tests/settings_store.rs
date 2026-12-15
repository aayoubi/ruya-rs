//! C#: SettingsStoreTests.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use ruya_core::geometry::{CropInsets, PointI, RectI};
use ruya_core::scenes::Scene;
use ruya_core::settings::{
    AppSettings, FrameColors, HotkeySettings, PlaceholderKind, PlaceholderSettings, SettingsStore, SpotlightSettings, TileLayoutMode,
};

/// A fresh directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!("ruya-settings-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }

    /// `<dir>/sub/settings.json`, whose folder does not exist yet.
    fn p(&self) -> PathBuf {
        self.0.join("sub").join("settings.json")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn load_json(dir: &TempDir, json: &str) -> AppSettings {
    write(&dir.p(), json);
    SettingsStore::new(dir.p()).load().unwrap()
}

fn write(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn hotkeys(f: impl FnOnce(&mut HotkeySettings)) -> HotkeySettings {
    let mut h = HotkeySettings::default();
    f(&mut h);
    h
}

fn triple(h: &HotkeySettings) -> (&str, &str, &str) {
    (&h.toggle_freeze, &h.toggle_cover, &h.clear_ink)
}

#[test]
fn defaults_match_spec() {
    let s = AppSettings::default();
    assert_eq!(
        HotkeySettings {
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
        },
        s.hotkeys
    );
    assert_eq!(None, s.strip_top);
    assert_eq!(SpotlightSettings { radius: 140.0, dim: 0.6 }, s.spotlight);
    assert_eq!(2.0, s.zoom.level);
    assert_eq!(None, s.panel_position);
    assert_eq!(FrameColors { live: "#E5484D".into(), frozen: "#3E8EED".into(), covered: "#8B8D98".into() }, s.colors);
    assert_eq!(PlaceholderKind::Paused, s.placeholder.kind);
    assert_eq!("One moment…", s.placeholder.message);
    assert_eq!("#FF3B30", s.ink_color);
    assert_eq!(4.0, s.ink_width);
    assert_eq!(None, s.last_region);
    assert!(!s.start_covered);
}

#[test]
fn normalized_fills_the_new_hotkeys() {
    let d = TempDir::new();
    let h = load_json(
        &d,
        r#"{"hotkeyDefaultsVersion":1,"hotkeys":{"toggleFreeze":"Win+Alt+S","toggleCover":"Win+Alt+C","clearInk":"Win+Alt+E"}}"#,
    )
    .hotkeys;
    assert_eq!(("Win+Alt+Q", "Win+Alt+A"), (h.show_panel.as_str(), h.add_front_app.as_str()));
}

#[test]
fn strip_top_round_trips() {
    let d = TempDir::new();
    SettingsStore::new(d.p()).save(&AppSettings { strip_top: Some(412), ..Default::default() }).unwrap();
    assert_eq!(Some(412), SettingsStore::new(d.p()).load().unwrap().strip_top);
    assert_eq!(None, load_json(&d, "{}").strip_top);
}

#[test]
fn load_previous_win_alt_defaults_become_sce() {
    let d = TempDir::new();
    let h = load_json(&d, r#"{"hotkeys":{"toggleFreeze":"Win+Alt+Space","toggleCover":"Win+Alt+H","clearInk":"Win+Alt+X"}}"#).hotkeys;
    assert_eq!(("Win+Alt+S", "Win+Alt+C", "Win+Alt+E"), triple(&h));
}

#[test]
fn load_previous_defaults_customised_ones_kept() {
    let d = TempDir::new();
    let h = load_json(&d, r#"{"hotkeys":{"toggleFreeze":"Ctrl+Shift+F9","toggleCover":"Win+Alt+H","clearInk":"Win+Alt+X"}}"#).hotkeys;
    assert_eq!(("Ctrl+Shift+F9", "Win+Alt+C", "Win+Alt+E"), triple(&h));
}

#[test]
fn load_previous_default_kept_when_its_new_default_is_already_in_use() {
    let d = TempDir::new();
    let h = load_json(&d, r#"{"hotkeys":{"toggleFreeze":"Win+Alt+C","toggleCover":"Win+Alt+H","clearInk":"Win+Alt+X"}}"#).hotkeys;
    assert_eq!(("Win+Alt+C", "Win+Alt+H", "Win+Alt+E"), triple(&h));
}

#[test]
fn load_after_the_upgrade_an_old_chord_chosen_on_purpose_stays() {
    let d = TempDir::new();
    let h = load_json(
        &d,
        r#"{"hotkeyDefaultsVersion":1,"hotkeys":{"toggleFreeze":"Win+Alt+Space","toggleCover":"Win+Alt+H","clearInk":"Win+Alt+X"}}"#,
    )
    .hotkeys;
    assert_eq!(("Win+Alt+Space", "Win+Alt+H", "Win+Alt+X"), triple(&h));
}

#[test]
fn save_marks_the_upgrade_done() {
    let d = TempDir::new();
    SettingsStore::new(d.p()).save(&AppSettings::default()).unwrap();
    let saved: serde_json::Value = serde_json::from_str(&fs::read_to_string(d.p()).unwrap()).unwrap();
    assert_eq!(1, saved["hotkeyDefaultsVersion"]);
}

#[test]
fn tile_layout_mode_round_trips() {
    let d = TempDir::new();
    SettingsStore::new(d.p()).save(&AppSettings { tile_layout_mode: TileLayoutMode::Arranged, ..Default::default() }).unwrap();
    assert_eq!(TileLayoutMode::Arranged, SettingsStore::new(d.p()).load().unwrap().tile_layout_mode);
}

#[test]
fn tile_layout_mode_missing_in_file_is_grid() {
    let d = TempDir::new();
    assert_eq!(TileLayoutMode::Grid, load_json(&d, "{}").tile_layout_mode);
}

#[test]
fn tile_layout_mode_unknown_value_is_grid() {
    let d = TempDir::new();
    assert_eq!(TileLayoutMode::Grid, load_json(&d, r#"{"TileLayoutMode": 7}"#).tile_layout_mode);
    assert_eq!(TileLayoutMode::Grid, load_json(&d, r#"{"tileLayoutMode": 7}"#).tile_layout_mode);
}

#[test]
fn hide_audience_preview_round_trips() {
    let d = TempDir::new();
    SettingsStore::new(d.p()).save(&AppSettings { hide_audience_preview: true, ..Default::default() }).unwrap();
    assert!(SettingsStore::new(d.p()).load().unwrap().hide_audience_preview);
}

#[test]
fn hide_audience_preview_missing_in_old_file_is_shown() {
    let d = TempDir::new();
    assert!(!load_json(&d, "{}").hide_audience_preview);
}

#[test]
fn follow_me_missing_in_file_is_off_and_round_trips() {
    let d = TempDir::new();
    assert!(!load_json(&d, "{}").follow_me);
    SettingsStore::new(d.p()).save(&AppSettings { follow_me: true, ..Default::default() }).unwrap();
    assert!(SettingsStore::new(d.p()).load().unwrap().follow_me);
}

#[test]
fn adopt_legacy_copies_old_file_when_new_missing() {
    let d = TempDir::new();
    let old = d.0.join("Guckloch").join("settings.json");
    SettingsStore::new(&old).save(&AppSettings { ink_color: "#00FF00".into(), ..Default::default() }).unwrap();
    SettingsStore::adopt_legacy(&old, &d.p()).unwrap();
    assert_eq!("#00FF00", SettingsStore::new(d.p()).load().unwrap().ink_color);
    assert!(old.exists());
}

#[test]
fn adopt_legacy_keeps_existing_new_file() {
    let d = TempDir::new();
    let old = d.0.join("Guckloch").join("settings.json");
    SettingsStore::new(&old).save(&AppSettings { ink_color: "#00FF00".into(), ..Default::default() }).unwrap();
    SettingsStore::new(d.p()).save(&AppSettings { ink_color: "#0000FF".into(), ..Default::default() }).unwrap();
    SettingsStore::adopt_legacy(&old, &d.p()).unwrap();
    assert_eq!("#0000FF", SettingsStore::new(d.p()).load().unwrap().ink_color);
}

#[test]
fn adopt_legacy_no_old_file_does_nothing() {
    let d = TempDir::new();
    SettingsStore::adopt_legacy(&d.0.join("none").join("settings.json"), &d.p()).unwrap();
    assert!(!d.p().exists());
}

#[test]
fn round_trip_scenes() {
    let d = TempDir::new();
    let s = AppSettings {
        scenes: vec![
            Scene::for_region("Slides", RectI::new(0, 0, 1280, 720)),
            Scene::for_window("Code", "Code.exe", "Chrome_WidgetWin_1", "main.rs", CropInsets::new(0, 30, 0, 0)),
        ],
        ..Default::default()
    };
    let st = SettingsStore::new(d.p());
    st.save(&s).unwrap();
    assert_eq!(s, st.load().unwrap());
}

#[test]
fn load_scenes_repaired() {
    let d = TempDir::new();
    let ten: Vec<String> =
        (0..10).map(|i| format!(r#"{{"name":"r{i}","kind":"Region","region":{{"x":{i},"y":0,"width":100,"height":100}}}}"#)).collect();
    let scenes = load_json(&d, &format!(r#"{{"scenes":[{{"kind":"Region"}},{},{{"name":"w","kind":"Window"}}]}}"#, ten.join(","))).scenes;
    assert_eq!(9, scenes.len());
    assert!(scenes.iter().all(|s| s.region.is_some()));
    assert_eq!("r0", scenes[0].name);
}

#[test]
fn load_older_file_gets_new_hotkeys_and_effects() {
    let d = TempDir::new();
    let s = load_json(
        &d,
        r#"{"hotkeys":{"toggleFreeze":"Ctrl+Shift+F9","toggleCover":"Win+Alt+H","clearInk":"Win+Alt+X","toggleZoom":"Win+Alt+Z"},"zoom":{"level":40}}"#,
    );
    assert_eq!("Ctrl+Shift+F9", s.hotkeys.toggle_freeze);
    assert_eq!(
        ("Ctrl+1", "Ctrl+2", "Ctrl+3", "Ctrl+4"),
        (&*s.hotkeys.zoom, &*s.hotkeys.draw, &*s.hotkeys.spotlight, &*s.hotkeys.fit_to_window)
    );
    assert_eq!(4.0, s.zoom.level);
    assert_eq!(SpotlightSettings::default(), s.spotlight);
}

#[test]
fn load_missing_returns_defaults() {
    let d = TempDir::new();
    assert_eq!(AppSettings::default(), SettingsStore::new(d.p()).load().unwrap());
}

#[test]
fn round_trip() {
    let d = TempDir::new();
    let s = AppSettings {
        start_covered: true,
        placeholder: PlaceholderSettings { kind: PlaceholderKind::Video, path: Some(r"C:\v.mp4".into()), ..Default::default() },
        last_region: Some(RectI::new(1, 2, 300, 400)),
        panel_position: Some(PointI::new(-1500, 40)),
        ..Default::default()
    };
    let st = SettingsStore::new(d.p());
    st.save(&s).unwrap();
    assert_eq!(s, st.load().unwrap());
    assert!(fs::read_to_string(d.p()).unwrap().to_lowercase().contains("\"video\""));
}

#[test]
fn load_corrupt_backs_up_and_returns_defaults() {
    let d = TempDir::new();
    write(&d.p(), "{ not json");
    let st = SettingsStore::new(d.p());
    assert_eq!(AppSettings::default(), st.load().unwrap());
    assert!(st.backup_path().exists());
    assert!(!d.p().exists());
}

#[test]
fn load_unknown_property_ignored() {
    let d = TempDir::new();
    let s = load_json(&d, r#"{"inkWidth":6,"futureThing":true}"#);
    assert_eq!(6.0, s.ink_width);
    assert_eq!(HotkeySettings::default(), s.hotkeys);
}

#[test]
fn load_null_section_falls_back_to_default() {
    let d = TempDir::new();
    assert_eq!(AppSettings::default(), load_json(&d, r#"{"hotkeys":null,"placeholder":null,"colors":null,"inkColor":null}"#));
}

#[test]
fn load_legacy_hotkeys_migrated() {
    let d = TempDir::new();
    let s = load_json(
        &d,
        r#"{"hotkeys":{"live":"Ctrl+Alt+Shift+L","frozen":"Ctrl+Shift+F9","covered":"Ctrl+Alt+Shift+C","clearInk":"Ctrl+Alt+Shift+X"},"inkWidth":6}"#,
    );
    assert_eq!(hotkeys(|h| h.toggle_freeze = "Ctrl+Shift+F9".into()), s.hotkeys);
    assert_eq!(6.0, s.ink_width);
}

#[test]
fn load_new_format_not_migrated() {
    let d = TempDir::new();
    let s = load_json(&d, r#"{"hotkeys":{"toggleFreeze":"Ctrl+Shift+F9","clearInk":"Ctrl+Alt+Shift+X"}}"#);
    assert_eq!(
        hotkeys(|h| {
            h.toggle_freeze = "Ctrl+Shift+F9".into();
            h.clear_ink = "Ctrl+Alt+Shift+X".into();
        }),
        s.hotkeys
    );
}

#[rstest::rstest]
#[case("0", 4.0)]
#[case("-3", 4.0)]
#[case("50", 20.0)]
#[case("0.5", 1.0)]
fn load_ink_width_invalid_or_out_of_range_normalized(#[case] json: &str, #[case] expected: f32) {
    let d = TempDir::new();
    assert_eq!(expected, load_json(&d, &format!("{{\"inkWidth\":{json}}}")).ink_width);
}

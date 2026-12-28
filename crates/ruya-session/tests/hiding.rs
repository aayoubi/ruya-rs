//! Hidden apps: the session turns hiding on for screen and region shares only.

use ruya_core::effects::{HiddenApps, Hiding};
use ruya_core::geometry::{CropInsets, PointI, RectI};
use ruya_core::settings::AppSettings;
use ruya_session::fake::{FakeBackend, PRIMARY, SECOND};
use ruya_session::{CaptureTarget, Session, TiledTarget, WindowTarget};

fn hiding_teams() -> AppSettings {
    AppSettings { hidden_apps: vec!["ms-teams.exe".into()], ..Default::default() }
}

fn desk(settings: AppSettings) -> (FakeBackend, Session<FakeBackend>) {
    let b = FakeBackend::new();
    let s = Session::new(b.clone(), settings);
    (b, s)
}

fn hiding(b: &FakeBackend) -> Option<Hiding> {
    b.pipeline().lock().unwrap().hiding.clone()
}

#[test]
fn region_share_turns_hiding_on() {
    let (b, mut s) = desk(hiding_teams());
    s.start(CaptureTarget::region(RectI::new(100, 100, 800, 600), PRIMARY)).unwrap();
    let h = hiding(&b).expect("hiding on");
    assert_eq!(h.apps, HiddenApps { exes: vec!["ms-teams.exe".into()], notifications: false });
    assert_eq!(h.origin, PointI::new(0, 0));
    // The Covered frame colour (#8E8E93 by default).
    let covered = ruya_session::colors::to_rgba(&AppSettings::default().colors.covered, [0.0; 4]);
    assert_eq!(h.color, covered);
}

#[test]
fn hiding_origin_is_the_monitor_origin() {
    let (b, mut s) = desk(hiding_teams());
    s.start(CaptureTarget::region(SECOND.bounds, SECOND)).unwrap();
    assert_eq!(hiding(&b).expect("hiding on").origin, PointI::new(1920, 0));
}

#[test]
fn no_hidden_apps_no_hiding() {
    let (b, mut s) = desk(AppSettings::default());
    s.start(CaptureTarget::region(RectI::new(100, 100, 800, 600), PRIMARY)).unwrap();
    assert_eq!(hiding(&b), None);
}

#[test]
fn window_share_turns_hiding_off() {
    let (b, mut s) = desk(hiding_teams());
    let w = b.add_window(RectI::new(300, 300, 320, 240), "Deck");
    s.start(CaptureTarget::region(RectI::new(100, 100, 800, 600), PRIMARY)).unwrap();
    assert!(hiding(&b).is_some());
    s.switch_target(CaptureTarget::window(w, CropInsets::NONE)).unwrap();
    assert_eq!(hiding(&b), None);
}

#[test]
fn tiled_tiles_never_hide() {
    let (b, mut s) = desk(hiding_teams());
    let ws: Vec<WindowTarget> =
        (0..2).map(|i| WindowTarget::new(b.add_window(RectI::new(100 + 400 * i, 100, 320, 240), "App"), CropInsets::NONE)).collect();
    s.start(CaptureTarget::Tiled(TiledTarget::new(ws).unwrap())).unwrap();
    for i in 0..b.pipelines() {
        assert_eq!(b.pipeline_by_id(i).lock().unwrap().hiding, None, "pipeline {i}");
    }
}

#[test]
fn settings_change_updates_hiding() {
    let (b, mut s) = desk(AppSettings::default());
    s.start(CaptureTarget::region(RectI::new(100, 100, 800, 600), PRIMARY)).unwrap();
    assert_eq!(hiding(&b), None);
    s.apply_settings(AppSettings { hide_windows_notifications: true, ..Default::default() });
    assert_eq!(hiding(&b).expect("hiding on").apps, HiddenApps { exes: vec![], notifications: true });
    s.apply_settings(AppSettings::default());
    assert_eq!(hiding(&b), None);
}

#[test]
fn moving_the_region_to_another_monitor_moves_the_origin() {
    let (b, mut s) = desk(hiding_teams());
    s.start(CaptureTarget::region(RectI::new(100, 100, 800, 600), PRIMARY)).unwrap();
    s.update_tile_screen_rect(0, RectI::new(2000, 100, 800, 600));
    assert_eq!(hiding(&b).expect("hiding on").origin, PointI::new(1920, 0));
}

#[test]
fn hiding_is_set_before_the_capture_starts() {
    let (b, mut s) = desk(hiding_teams());
    let w = b.add_window(RectI::new(300, 300, 320, 240), "Deck");
    s.start(CaptureTarget::window(w, CropInsets::NONE)).unwrap();
    s.switch_target(CaptureTarget::region(RectI::new(100, 100, 800, 600), PRIMARY)).unwrap();
    assert!(b.pipeline().lock().unwrap().hiding_at_attach.is_some(), "the first monitor frame must already be grayed");
    s.update_tile_screen_rect(0, RectI::new(2000, 100, 800, 600));
    let at_attach = b.pipeline().lock().unwrap().hiding_at_attach.clone();
    assert_eq!(at_attach.map(|h| h.origin), Some(PointI::new(1920, 0)), "the new monitor's first frame uses its origin");
}

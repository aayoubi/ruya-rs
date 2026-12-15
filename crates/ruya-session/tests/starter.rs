//! C#: `SessionStarterTests`, `SceneResolverTests`, on the fake desktop.

use ruya_core::geometry::{CropInsets, RectI};
use ruya_core::presentation::PresentationState;
use ruya_core::scenes::{QuickSwitch, Scene, SceneKind, SwitchItem};
use ruya_core::settings::AppSettings;
use ruya_core::window::WindowId;
use ruya_session::fake::{FakeBackend, PRIMARY};
use ruya_session::{CaptureTarget, Session, TiledTarget, WindowTarget, scene_resolver, starter};

const GONE: WindowId = WindowId(0x7FFF0001);

fn desk() -> (FakeBackend, Session<FakeBackend>) {
    let b = FakeBackend::new();
    let s = Session::new(b.clone(), AppSettings::default());
    (b, s)
}

#[test]
fn try_start_invalid_window_notifies_instead_of_throwing() {
    let (_b, mut s) = desk();
    let mut n = Vec::new();
    assert!(!starter::try_start(&mut s, CaptureTarget::window(GONE, CropInsets::NONE), &mut |m| n.push(m)));
    assert!(!s.is_active());
    assert!(n.iter().any(|m| m.starts_with("Could not start sharing")), "{n:?}");
}

#[test]
fn try_share_listed_window_restores_a_minimized_window_shares_it_whole() {
    let (b, mut s) = desk();
    let w = b.add_window(RectI::new(300, 300, 320, 240), "w");
    b.minimize(w, true);
    assert!(starter::try_share_listed_window(&mut s, w, &mut |_| {}));
    assert!(!b.window(w).unwrap().minimized);
    assert_eq!(b.brought_to_front(), [w]);
    assert_eq!(s.target(), Some(&CaptureTarget::window(w, CropInsets::NONE)));
    assert_eq!(s.target_screen_rect(), Some(RectI::new(300, 300, 320, 240)));
}

#[test]
fn try_share_listed_window_closed_since_listed_notifies() {
    let (_b, mut s) = desk();
    let mut n = Vec::new();
    assert!(!starter::try_share_listed_window(&mut s, GONE, &mut |m| n.push(m)));
    assert!(!s.is_active());
    assert_eq!(n, ["That window has closed."]);
}

#[test]
fn try_share_screen_shares_the_whole_monitor_and_switches_while_sharing() {
    let (b, mut s) = desk();
    let w = b.add_window(RectI::new(300, 300, 320, 240), "w");
    assert!(starter::try_share_screen(&mut s, PRIMARY.bounds, &mut |_| {}));
    assert_eq!(s.target(), Some(&CaptureTarget::region(PRIMARY.bounds, PRIMARY)));
    assert_eq!(s.target_screen_rect(), Some(PRIMARY.bounds));
    s.switch_target(CaptureTarget::window(w, CropInsets::NONE)).unwrap();
    let output = s.output_id();
    assert!(starter::try_share_screen(&mut s, PRIMARY.bounds, &mut |_| {}));
    assert_eq!(s.target(), Some(&CaptureTarget::region(PRIMARY.bounds, PRIMARY)));
    assert_eq!(s.output_id(), output); // the meeting app keeps sharing the same window
}

#[test]
fn try_share_screen_unplugged_since_listed_notifies() {
    let (_b, mut s) = desk();
    let mut n = Vec::new();
    assert!(!starter::try_share_screen(&mut s, RectI::new(-90000, -90000, 1920, 1080), &mut |m| n.push(m)));
    assert!(!s.is_active());
    assert_eq!(n, ["That screen is no longer connected."]);
}

#[test]
fn try_switch_to_one_click_between_picked_windows_each_keeps_its_crop() {
    let (b, mut s) = desk();
    let a = b.add_window(RectI::new(300, 300, 320, 240), "a");
    let c = b.add_window(RectI::new(700, 300, 320, 240), "b");
    let mut q = QuickSwitch::new();
    q.toggle(SwitchItem::Window(a));
    q.toggle(SwitchItem::Window(c));
    let (first, second) = (q.items()[0], q.items()[1]);
    assert!(starter::try_switch_to(&mut s, &mut q, first, &mut |_| {}));
    s.update_target_screen_rect(RectI::new(300, 340, 320, 200)); // the presenter trims 40 px off A's top
    let output = s.output_id();
    assert!(starter::try_switch_to(&mut s, &mut q, second, &mut |_| {}));
    assert_eq!(s.target(), Some(&CaptureTarget::window(c, CropInsets::NONE)));
    assert!(starter::try_switch_to(&mut s, &mut q, first, &mut |_| {}));
    assert_eq!(s.target(), Some(&CaptureTarget::window(a, CropInsets::new(0, 40, 0, 0))));
    assert_eq!(s.output_id(), output);
}

#[test]
fn try_switch_to_closed_window_notifies() {
    let (_b, mut s) = desk();
    let mut q = QuickSwitch::new();
    q.toggle(SwitchItem::Window(GONE));
    let mut n = Vec::new();
    let first = q.items()[0];
    assert!(!starter::try_switch_to(&mut s, &mut q, first, &mut |m| n.push(m)));
    assert_eq!(n, ["That window has closed."]);
}

#[test]
fn try_tile_one_alive_shares_that_window() {
    let (b, mut s) = desk();
    let a = b.add_window(RectI::new(300, 300, 320, 240), "a");
    let mut n = Vec::new();
    assert!(starter::try_tile(&mut s, &mut QuickSwitch::new(), &[a, GONE], &mut |m| n.push(m)));
    assert_eq!(s.target(), Some(&CaptureTarget::window(a, CropInsets::NONE)));
    assert_eq!(n, ["One of those windows has closed."]);
}

#[test]
fn try_tile_none_alive_notifies() {
    let (_b, mut s) = desk();
    let mut n = Vec::new();
    assert!(!starter::try_tile(&mut s, &mut QuickSwitch::new(), &[GONE, WindowId(0x7FFF0002)], &mut |m| n.push(m)));
    assert!(!s.is_active());
    assert_eq!(n, ["Those windows have closed."]);
}

#[test]
fn try_toggle_follow_region_becomes_the_window_cropped_alike_and_back() {
    let (b, mut s) = desk();
    let w = b.add_window(RectI::new(300, 300, 320, 240), "w");
    let region = RectI::new(320, 340, 200, 150);
    let windows = [(w, RectI::new(300, 300, 320, 240))];
    s.start(CaptureTarget::region(region, PRIMARY)).unwrap();
    let output = s.output_id();
    assert!(starter::try_toggle_follow(&mut s, &windows, &mut |_| {}));
    assert_eq!(s.target(), Some(&CaptureTarget::window(w, CropInsets::new(20, 40, 100, 50))));
    assert_eq!(s.target_screen_rect(), Some(region));
    assert_eq!(s.output_id(), output); // the meeting app keeps sharing the same window
    assert!(starter::try_toggle_follow(&mut s, &windows, &mut |_| {}));
    assert_eq!(s.target(), Some(&CaptureTarget::region(region, PRIMARY)));
}

#[test]
fn try_toggle_follow_region_not_in_one_window_notifies() {
    let (_b, mut s) = desk();
    let region = RectI::new(320, 340, 200, 150);
    s.start(CaptureTarget::region(region, PRIMARY)).unwrap();
    let mut n = Vec::new();
    assert!(!starter::try_toggle_follow(&mut s, &[], &mut |m| n.push(m)));
    assert!(matches!(s.target(), Some(CaptureTarget::Region(_))));
    assert_eq!(n.iter().filter(|m| m.contains("single window")).count(), 1);
}

#[test]
fn try_tile_none_alive_while_sharing_keeps_the_state() {
    // Only a tiled share goes Covered (M8): a single share is left alone.
    let (b, mut s) = desk();
    let a = b.add_window(RectI::new(300, 300, 320, 240), "a");
    s.start(CaptureTarget::window(a, CropInsets::NONE)).unwrap();
    assert!(!starter::try_tile(&mut s, &mut QuickSwitch::new(), &[GONE], &mut |_| {}));
    assert_eq!(s.state(), PresentationState::Live);
}

// ---- SceneResolverTests ----

#[test]
fn from_target_window_remembers_app_class_title_and_crop() {
    let b = FakeBackend::new();
    let w = b.add_app_window(RectI::new(300, 300, 320, 240), "Budget.xlsx - Excel", "EXCEL.EXE", "XLMAIN");
    let scene = scene_resolver::from_target(&b, &CaptureTarget::window(w, CropInsets::new(0, 20, 0, 0))).unwrap();
    assert_eq!(scene.kind, SceneKind::Window);
    assert_eq!(scene.exe.as_deref(), Some("EXCEL.EXE"));
    assert_eq!(scene.window_class.as_deref(), Some("XLMAIN"));
    assert_eq!(scene.insets, Some(CropInsets::new(0, 20, 0, 0)));
    assert_eq!(scene_resolver::resolve(&b, &scene), Ok(CaptureTarget::window(w, CropInsets::new(0, 20, 0, 0))));
}

#[test]
fn region_round_trips() {
    let b = FakeBackend::new();
    let region = RectI::new(100, 100, 640, 360);
    let scene = scene_resolver::from_target(&b, &CaptureTarget::region(region, PRIMARY)).unwrap();
    assert_eq!(scene.name, "Region 640×360");
    assert_eq!(scene_resolver::resolve(&b, &scene), Ok(CaptureTarget::region(region, PRIMARY)));
}

#[test]
fn resolve_missing_window_explains_why() {
    let b = FakeBackend::new();
    let scene = Scene::for_window("Gone", "nope-not-running.exe", "X", "t", CropInsets::NONE);
    let error = scene_resolver::resolve(&b, &scene).unwrap_err();
    assert!(error.contains("Gone"), "{error}");
}

// ---- tiled (M8) ----

#[test]
fn try_tile_two_starts_tiled() {
    let (b, mut s) = desk();
    let a = b.add_window(RectI::new(300, 300, 320, 240), "A");
    let c = b.add_window(RectI::new(700, 300, 320, 240), "C");
    let mut n = Vec::new();
    assert!(starter::try_tile(&mut s, &mut QuickSwitch::new(), &[a, c], &mut |m| n.push(m)));
    let want = TiledTarget::new(vec![WindowTarget::new(a, CropInsets::NONE), WindowTarget::new(c, CropInsets::NONE)]).unwrap();
    assert_eq!(s.target(), Some(&CaptureTarget::Tiled(want)));
    assert_eq!(2, s.tile_rects().len());
    assert!(n.is_empty(), "{n:?}");
}

#[test]
fn try_tile_none_alive_while_tiled_goes_covered() {
    let (b, mut s) = desk();
    let a = b.add_window(RectI::new(300, 300, 320, 240), "A");
    let c = b.add_window(RectI::new(700, 300, 320, 240), "C");
    assert!(starter::try_tile(&mut s, &mut QuickSwitch::new(), &[a, c], &mut |_| {}));
    b.close_window(a);
    b.close_window(c);
    let mut n = Vec::new();
    assert!(!starter::try_tile(&mut s, &mut QuickSwitch::new(), &[a, c], &mut |m| n.push(m)));
    assert_eq!(PresentationState::Covered, s.state(), "nothing left to show: the audience gets the cover");
    assert!(s.is_active(), "the meeting app keeps its window");
    assert_eq!(vec!["Those windows have closed.".to_string()], n);
}

#[test]
fn try_switch_to_from_tiled_remembers_each_crop() {
    let (b, mut s) = desk();
    let a = b.add_window(RectI::new(300, 300, 320, 240), "A");
    let c = b.add_window(RectI::new(700, 300, 320, 240), "C");
    let mut q = QuickSwitch::new();
    q.toggle(SwitchItem::Window(a));
    q.toggle(SwitchItem::Window(c));
    assert!(starter::try_tile(&mut s, &mut q, &[a, c], &mut |_| {}));
    s.update_tile_screen_rect(0, RectI::new(300, 340, 320, 200)); // the presenter trims 40 px off A's top
    let outputs = b.outputs().len();
    let item = q.items()[1];
    assert!(starter::try_switch_to(&mut s, &mut q, item, &mut |_| {})); // C's chip: leaves tiling
    assert_eq!(s.target(), Some(&CaptureTarget::window(c, CropInsets::NONE)));
    assert_eq!(CropInsets::new(0, 40, 0, 0), q.crop_for(a));
    assert_eq!(outputs, b.outputs().len(), "the same output window");
}

#[test]
fn try_tile_restores_remembered_crops() {
    let (b, mut s) = desk();
    let a = b.add_window(RectI::new(300, 300, 320, 240), "A");
    let c = b.add_window(RectI::new(700, 300, 320, 240), "C");
    let mut q = QuickSwitch::new();
    q.toggle(SwitchItem::Window(a));
    s.start(CaptureTarget::window(a, CropInsets::NONE)).unwrap();
    s.update_target_screen_rect(RectI::new(300, 340, 320, 200)); // A cropped while shared alone
    assert!(starter::try_tile(&mut s, &mut q, &[a, c], &mut |_| {}));
    let want = TiledTarget::new(vec![WindowTarget::new(a, CropInsets::new(0, 40, 0, 0)), WindowTarget::new(c, CropInsets::NONE)]).unwrap();
    assert_eq!(s.target(), Some(&CaptureTarget::Tiled(want)));
    assert_eq!(1, b.outputs().len());
}

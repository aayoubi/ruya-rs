//! C#: `SessionTests`, `SessionOverlayTests`, `PreviewSessionTests`, on the fake desktop.

use rstest::rstest;
use ruya_core::effects::RedactBox;
use ruya_core::geometry::{CropInsets, PointI, RectI, Vec2};
use ruya_core::ink::{InkModel, InkTool};
use ruya_core::presentation::{PresentationState, StateToggle};
use ruya_core::settings::{AppSettings, PlaceholderKind, PlaceholderSettings, ZoomSettings};
use ruya_core::window::WindowId;
use ruya_session::fake::{FakeBackend, PRIMARY, SECOND};
use ruya_session::{CaptureSource, CaptureTarget, Crop, Session, SessionEvent};

fn desk(settings: AppSettings) -> (FakeBackend, Session<FakeBackend>) {
    let b = FakeBackend::new();
    let s = Session::new(b.clone(), settings);
    (b, s)
}

fn region(x: i32) -> CaptureTarget {
    CaptureTarget::region(RectI::new(x, 200, 400, 300), PRIMARY)
}

fn window(b: &FakeBackend, r: RectI) -> WindowId {
    b.add_window(r, "Quarterly review")
}

fn stroke(m: &InkModel, y: f32) {
    m.begin(Vec2::new(10.0, y), None);
    m.add(Vec2::new(60.0, y));
    m.end();
}

fn notices(events: &[SessionEvent]) -> Vec<String> {
    events.iter().filter_map(|e| if let SessionEvent::Notice(n) = e { Some(n.clone()) } else { None }).collect()
}

fn count(events: &[SessionEvent], e: &SessionEvent) -> usize {
    events.iter().filter(|x| *x == e).count()
}

// ---- SessionTests ----

#[test]
fn session_toggle_cover_returns_to_state_before_covering() {
    let (b, mut s) = desk(AppSettings::default());
    let w = window(&b, RectI::new(300, 300, 320, 240));
    s.start(CaptureTarget::window(w, CropInsets::NONE)).unwrap();
    s.set_state(PresentationState::Frozen);
    s.set_state(PresentationState::Covered); // covered from the panel or tray, not the hotkey
    s.toggle(StateToggle::Cover);
    assert_eq!(s.state(), PresentationState::Frozen);
    s.set_state(PresentationState::Covered);
    s.stop();
    assert_eq!(s.state_before_cover(), None);
}

#[test]
fn session_target_closed_switches_to_covered() {
    let (b, mut s) = desk(AppSettings::default());
    let w = window(&b, RectI::new(300, 300, 320, 240));
    s.start(CaptureTarget::window(w, CropInsets::new(0, 20, 0, 0))).unwrap();
    assert_eq!(s.target_screen_rect(), Some(RectI::new(300, 320, 320, 220)));
    s.take_events();
    b.close_window(w); // the capture and the watch both report it
    s.process_inputs();
    let events = s.take_events();
    assert_eq!(s.state(), PresentationState::Covered);
    assert_eq!(count(&events, &SessionEvent::StateChanged(PresentationState::Covered)), 1);
    let closed: Vec<String> = notices(&events).into_iter().filter(|n| n.to_lowercase().contains("closed")).collect();
    assert_eq!(closed.len(), 1, "{closed:?}");
    assert!(events.contains(&SessionEvent::TargetVisibleChanged(false)));
}

#[test]
fn session_window_moved_updates_target_screen_rect() {
    let (b, mut s) = desk(AppSettings::default());
    let w = window(&b, RectI::new(300, 300, 320, 240));
    s.start(CaptureTarget::window(w, CropInsets::new(10, 20, 10, 10))).unwrap();
    s.take_events();
    b.move_window(w, RectI::new(400, 350, 320, 240));
    s.process_inputs();
    assert_eq!(s.take_events(), [SessionEvent::TargetScreenRectChanged(RectI::new(410, 370, 300, 210))]);
    assert_eq!(s.target_screen_rect(), Some(RectI::new(410, 370, 300, 210)));
}

#[test]
fn session_start_on_invalid_window_throws_and_leaves_idle() {
    let (b, mut s) = desk(AppSettings::default());
    assert!(s.start(CaptureTarget::window(WindowId(0x7FFF0001), CropInsets::NONE)).is_err());
    assert!(!s.is_active());
    assert!(!s.take_events().contains(&SessionEvent::Started));
    assert!(b.outputs().iter().all(|o| o.lock().unwrap().closed), "the half-built output window is closed");
    assert_eq!((b.live_sources(), b.live_watches()), (0, 0));
}

#[test]
fn session_switch_target_keeps_output_window_and_state() {
    let (b, mut s) = desk(AppSettings::default());
    let a = window(&b, RectI::new(300, 300, 320, 240));
    let w2 = window(&b, RectI::new(700, 320, 400, 260));
    s.start(CaptureTarget::window(a, CropInsets::NONE)).unwrap();
    let output = s.output_id();
    s.set_state(PresentationState::Frozen);
    stroke(s.ink(), 5.0);
    b.minimize(a, true);
    s.process_inputs();
    s.switch_target(CaptureTarget::window(w2, CropInsets::NONE)).unwrap();
    let events = s.take_events();
    assert_ne!(output, WindowId::NONE);
    assert_eq!(s.output_id(), output); // the meeting app keeps sharing the same window
    assert_eq!(b.pipelines(), 1);
    assert_eq!(s.target(), Some(&CaptureTarget::window(w2, CropInsets::NONE)));
    assert_eq!(s.target_screen_rect(), Some(RectI::new(700, 320, 400, 260)));
    assert_eq!(s.state(), PresentationState::Frozen);
    assert!(s.ink().snapshot().is_empty()); // ink belonged to the old content
    assert_eq!((count(&events, &SessionEvent::Started), count(&events, &SessionEvent::TargetSwitched)), (1, 1));
    assert_eq!(
        events.iter().rev().find(|e| matches!(e, SessionEvent::TargetVisibleChanged(_))),
        Some(&SessionEvent::TargetVisibleChanged(true))
    );
    assert_eq!(b.live_watches(), 1, "the old window's watch stopped");
}

#[test]
fn session_switch_target_when_idle_starts() {
    let (b, mut s) = desk(AppSettings::default());
    let a = window(&b, RectI::new(300, 300, 320, 240));
    s.switch_target(CaptureTarget::window(a, CropInsets::NONE)).unwrap();
    assert!(s.is_active());
}

#[test]
fn session_output_starts_offscreen_show_and_hide_from_the_panel() {
    let (_b, mut s) = desk(AppSettings::default());
    let monitors = [PRIMARY.bounds, SECOND.bounds];
    let on_any = |s: &Session<FakeBackend>| monitors.iter().any(|m| m.intersects(&s.output_screen_bounds().unwrap()));
    let target = CaptureTarget::region(RectI::new(200, 200, 400, 300), PRIMARY);
    s.start(target.clone()).unwrap();
    assert_eq!((s.output_shown(), on_any(&s), s.output_overlaps_region()), (false, false, false)); // parked: no mirror
    s.toggle_output_shown();
    assert_eq!((s.output_shown(), on_any(&s)), (true, true));
    s.toggle_output_shown();
    assert_eq!((s.output_shown(), on_any(&s)), (false, false));
    s.toggle_output_shown();
    s.stop();
    assert!(!s.output_shown());
    s.start(target).unwrap();
    assert_eq!((s.output_shown(), on_any(&s)), (false, false)); // every share starts parked
    assert_eq!(count(&s.take_events(), &SessionEvent::OutputShownChanged), 4);
}

#[rstest]
#[case(true)]
#[case(false)]
fn session_start_covered_no_live_frame_until_uncovered(#[case] start_covered: bool) {
    let (b, mut s) = desk(AppSettings { start_covered, ..AppSettings::default() });
    let w = window(&b, RectI::new(300, 300, 320, 240));
    s.start(CaptureTarget::window(w, CropInsets::NONE)).unwrap();
    let expected = if start_covered { PresentationState::Covered } else { PresentationState::Live };
    assert_eq!(s.state(), expected);
    let p = b.pipeline();
    // The loop is created in the start state: it never shows a live frame first.
    assert!(p.lock().unwrap().states.iter().all(|st| *st == expected), "{:?}", p.lock().unwrap().states);
    if !start_covered {
        return;
    }
    s.toggle(StateToggle::Cover); // Win+Alt+C
    assert_eq!(s.state(), PresentationState::Live); // uncovering goes live
    assert_eq!(p.lock().unwrap().states.last(), Some(&PresentationState::Live));
}

#[test]
fn session_undo_ink_removes_last_stroke_on_the_share() {
    let (_b, mut s) = desk(AppSettings::default());
    s.start(region(200)).unwrap();
    stroke(s.ink(), 20.0);
    stroke(s.ink(), 40.0);
    assert!(s.undo_ink());
    assert_eq!(s.ink().snapshot().len(), 1);
    assert!(s.redo_ink());
    assert_eq!(s.ink().snapshot().len(), 2);
}

#[test]
fn session_clear_ink_is_undoable() {
    let (_b, mut s) = desk(AppSettings::default());
    s.start(region(200)).unwrap();
    stroke(s.ink(), 20.0);
    stroke(s.ink(), 40.0);
    s.clear_ink();
    assert_eq!(s.ink().snapshot().len(), 0);
    s.undo_ink();
    assert_eq!(s.ink().snapshot().len(), 2);
}

#[test]
fn session_switch_target_forgets_history() {
    let (_b, mut s) = desk(AppSettings::default());
    s.start(region(200)).unwrap();
    stroke(s.ink(), 20.0);
    s.switch_target(region(260)).unwrap();
    assert!(!s.undo_ink());
    assert!(!s.redo_ink());
}

#[test]
fn session_stop_forgets_history() {
    let (_b, mut s) = desk(AppSettings::default());
    s.start(region(200)).unwrap();
    stroke(s.ink(), 20.0);
    s.stop();
    assert!(!s.undo_ink());
}

// ---- beyond the C# tests: the rules the fake desktop makes cheap to check ----

#[test]
fn session_switch_failure_keeps_the_current_share() {
    let (b, mut s) = desk(AppSettings::default());
    let a = window(&b, RectI::new(300, 300, 320, 240));
    s.start(CaptureTarget::window(a, CropInsets::NONE)).unwrap();
    s.take_events();
    assert!(s.switch_target(CaptureTarget::window(WindowId(0x7FFF0001), CropInsets::NONE)).is_err());
    assert_eq!(s.target(), Some(&CaptureTarget::window(a, CropInsets::NONE)));
    assert_eq!(b.pipeline().lock().unwrap().source, Some(CaptureSource::Window(a)));
    assert!(s.take_events().is_empty());
    b.move_window(a, RectI::new(310, 300, 320, 240)); // its watch still runs
    s.process_inputs();
    assert_eq!(s.target_screen_rect(), Some(RectI::new(310, 300, 320, 240)));
}

#[test]
fn session_old_window_closing_after_a_switch_changes_nothing() {
    let (b, mut s) = desk(AppSettings::default());
    let a = window(&b, RectI::new(300, 300, 320, 240));
    let c = window(&b, RectI::new(700, 300, 320, 240));
    s.start(CaptureTarget::window(a, CropInsets::NONE)).unwrap();
    s.switch_target(CaptureTarget::window(c, CropInsets::NONE)).unwrap();
    s.take_events();
    b.close_window(a);
    s.process_inputs();
    assert_eq!(s.state(), PresentationState::Live);
    assert!(s.take_events().is_empty());
}

#[test]
fn session_minimized_window_hides_overlays_with_a_notice() {
    let (b, mut s) = desk(AppSettings::default());
    let a = window(&b, RectI::new(300, 300, 320, 240));
    s.start(CaptureTarget::window(a, CropInsets::NONE)).unwrap();
    s.take_events();
    b.minimize(a, true);
    b.minimize(a, false);
    s.process_inputs();
    let events = s.take_events();
    assert_eq!(events[0], SessionEvent::TargetVisibleChanged(false));
    assert!(matches!(&events[1], SessionEvent::Notice(n) if n.contains("minimized")));
    assert_eq!(events[2], SessionEvent::TargetVisibleChanged(true));
}

#[test]
fn session_monitor_unplugged_goes_covered() {
    let (b, mut s) = desk(AppSettings::default());
    s.start(CaptureTarget::region(RectI::new(2000, 100, 400, 300), SECOND)).unwrap();
    b.unplug(SECOND.handle);
    s.process_inputs();
    assert_eq!(s.state(), PresentationState::Covered);
    assert_eq!(notices(&s.take_events()), ["The shared monitor was disconnected."]);
}

#[test]
fn session_output_closed_stops_the_share() {
    let (b, mut s) = desk(AppSettings::default());
    s.start(region(200)).unwrap();
    b.close_output(s.output_id());
    s.process_inputs();
    assert!(!s.is_active());
    assert!(s.take_events().contains(&SessionEvent::Stopped));
}

#[test]
fn session_waker_is_called_when_signals_wait() {
    let (b, mut s) = desk(AppSettings::default());
    let a = window(&b, RectI::new(300, 300, 320, 240));
    let woken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let w = woken.clone();
    s.set_waker(move || {
        w.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    s.start(CaptureTarget::window(a, CropInsets::NONE)).unwrap();
    b.move_window(a, RectI::new(320, 300, 320, 240));
    assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn session_region_moved_to_another_monitor_captures_that_monitor() {
    let (b, mut s) = desk(AppSettings::default());
    s.start(region(200)).unwrap();
    s.update_target_screen_rect(RectI::new(300, 300, 400, 300));
    assert_eq!(b.pipeline().lock().unwrap().crop, Some(Crop::Fixed(RectI::new(300, 300, 400, 300))));
    s.update_target_screen_rect(RectI::new(2100, 100, 400, 300));
    let p = b.pipeline();
    assert_eq!(p.lock().unwrap().source, Some(CaptureSource::Monitor(SECOND)));
    assert_eq!(p.lock().unwrap().crop, Some(Crop::Fixed(RectI::new(180, 100, 400, 300))));
    assert_eq!(s.target(), Some(&CaptureTarget::region(RectI::new(2100, 100, 400, 300), SECOND)));
    assert_eq!(b.live_sources(), 1);
}

#[test]
fn session_window_frame_dragged_recrops_the_window() {
    let (b, mut s) = desk(AppSettings::default());
    let a = window(&b, RectI::new(300, 300, 320, 240));
    s.start(CaptureTarget::window(a, CropInsets::NONE)).unwrap();
    s.update_target_screen_rect(RectI::new(300, 340, 320, 200)); // 40 px off the top
    assert_eq!(s.target(), Some(&CaptureTarget::window(a, CropInsets::new(0, 40, 0, 0))));
    assert_eq!(s.target_screen_rect(), Some(RectI::new(300, 340, 320, 200)));
    assert_eq!(b.pipeline().lock().unwrap().crop, Some(Crop::Insets(CropInsets::new(0, 40, 0, 0))));
    s.update_target_screen_rect(RectI::new(300, 340, 10, 10)); // too small: ignored
    assert_eq!(s.target_screen_rect(), Some(RectI::new(300, 340, 320, 200)));
}

#[test]
fn session_tiled_target_is_refused_for_now() {
    let (b, mut s) = desk(AppSettings::default());
    let a = window(&b, RectI::new(300, 300, 320, 240));
    let c = window(&b, RectI::new(700, 300, 320, 240));
    let tiled = ruya_session::TiledTarget::new(vec![
        ruya_session::WindowTarget::new(a, CropInsets::NONE),
        ruya_session::WindowTarget::new(c, CropInsets::NONE),
    ])
    .unwrap();
    assert!(s.start(CaptureTarget::Tiled(tiled)).is_err());
    assert!(!s.is_active());
}

// ---- SessionOverlayTests ----

fn shared_window(settings: AppSettings, insets: CropInsets) -> (FakeBackend, Session<FakeBackend>) {
    let (b, mut s) = desk(settings);
    let w = window(&b, RectI::new(300, 300, 320, 240));
    s.start(CaptureTarget::window(w, insets)).unwrap();
    (b, s)
}

#[test]
fn overlays_follow_state_rules_and_clicks_map_to_output_space() {
    let settings = AppSettings { ink_color: "#00FF00".into(), ink_width: 6.0, ..AppSettings::default() };
    let (_b, mut s) = shared_window(settings, CropInsets::new(0, 40, 0, 0));
    s.add_click(PointI::new(310, 350)); // inside the cropped area (starts at y=340)
    s.add_click(PointI::new(310, 310)); // inside the window but cropped away: no ripple
    let o = s.build_overlays();
    assert_eq!(o.ripples.len(), 1);
    assert_eq!(o.ripples[0].center, Vec2::new(10.0, 10.0));
    assert!(o.show_cursor_fx);
    assert!(o.show_ink);
    assert_eq!(o.style.width, 6.0);
    assert_eq!(o.style.color_rgba, [0.0, 1.0, 0.0, 1.0]);
    s.set_state(PresentationState::Frozen);
    let o = s.build_overlays();
    assert!(!o.show_cursor_fx);
    assert!(o.show_ink);
    s.set_state(PresentationState::Covered);
    assert!(!s.build_overlays().show_ink);
}

#[test]
fn screen_to_output_maps_and_rejects_outside() {
    let (_b, s) = shared_window(AppSettings::default(), CropInsets::NONE);
    assert_eq!(s.screen_to_output(PointI::new(320, 330)), Some(Vec2::new(20.0, 30.0)));
    assert_eq!(s.screen_to_output(PointI::new(10, 10)), None);
}

#[test]
fn apply_settings_updates_ink_style_live() {
    let (b, mut s) = shared_window(AppSettings::default(), CropInsets::NONE);
    let white = PlaceholderSettings { kind: PlaceholderKind::White, ..PlaceholderSettings::default() };
    s.apply_settings(AppSettings { ink_color: "#0000FF".into(), ink_width: 9.0, placeholder: white.clone(), ..AppSettings::default() });
    let o = s.build_overlays();
    assert_eq!(o.style.color_rgba, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(o.style.width, 9.0);
    assert_eq!(b.pipeline().lock().unwrap().placeholder, Some(white)); // the placeholder is replaced live too
    assert_eq!(b.pipeline().lock().unwrap().overlays().style.width, 9.0); // what the render thread reads
}

#[test]
fn effects_zoom_and_spotlight_follow_state_rules() {
    let (b, mut s) = shared_window(AppSettings { zoom: ZoomSettings { level: 3.0 }, ..AppSettings::default() }, CropInsets::NONE);
    b.set_cursor(Some(PointI::new(460, 420)));
    s.take_events();
    s.toggle_zoom();
    s.toggle_spotlight();
    assert!(s.zoom_on() && s.spotlight_on());
    let mut o = s.build_overlays();
    for _ in 0..60 {
        std::thread::sleep(std::time::Duration::from_millis(10)); // real time drives the easing
        o = s.build_overlays();
    }
    let zoom = o.zoom.expect("zoomed");
    assert!((zoom.width - 320.0 / 3.0).abs() < 1.0, "{}", zoom.width);
    assert!(o.animating);
    assert!(o.spotlight.is_some());
    let z = s.zoom_screen_rect().expect("zoom rect on screen");
    assert!(RectI::new(300, 300, 320, 240).contains(z.top_left()));
    s.set_state(PresentationState::Covered);
    let o = s.build_overlays();
    assert!(o.zoom.is_none());
    assert!(o.spotlight.is_none());
    s.stop();
    assert!(!(s.zoom_on() || s.spotlight_on())); // a new share starts plain
    assert_eq!(count(&s.take_events(), &SessionEvent::EffectsChanged), 3);
}

#[test]
fn draw_mode_toggles_with_effects_and_ends_with_the_share() {
    let (b, mut s) = desk(AppSettings { ink_color: "#0A84FF".into(), ink_width: 6.0, ..AppSettings::default() });
    s.toggle_draw(); // idle: nothing to draw on
    assert!(!s.draw_on());
    let w = window(&b, RectI::new(300, 300, 320, 240));
    s.start(CaptureTarget::window(w, CropInsets::NONE)).unwrap();
    s.toggle_draw();
    assert!(s.draw_on());
    let pen = s.pen_for(InkTool::Ellipse);
    s.stop();
    assert!(!s.draw_on());
    assert_eq!(count(&s.take_events(), &SessionEvent::EffectsChanged), 2);
    assert_eq!(pen.tool, InkTool::Ellipse);
    assert_eq!(pen.width, 6.0);
    assert_eq!(pen.color_rgba, [0x0A as f32 / 255.0, 0x84 as f32 / 255.0, 1.0, 1.0]);
}

#[test]
fn redact_exclusive_with_draw_kept_across_scene_switches_cleared_on_stop() {
    let (b, mut s) = desk(AppSettings::default());
    let a = window(&b, RectI::new(300, 300, 320, 240));
    let c = window(&b, RectI::new(700, 320, 400, 260));
    s.start(CaptureTarget::window(a, CropInsets::NONE)).unwrap();
    s.toggle_draw();
    s.toggle_redact();
    assert_eq!((s.draw_on(), s.redact_on()), (false, true)); // redact replaced draw: both catch the mouse
    s.redactions().begin(Vec2::new(10.0, 10.0));
    s.redactions().update(Vec2::new(60.0, 40.0));
    s.redactions().end();
    assert_eq!(s.build_overlays().redactions, [RedactBox::between(Vec2::new(10.0, 10.0), Vec2::new(60.0, 40.0))]);
    s.switch_target(CaptureTarget::window(c, CropInsets::NONE)).unwrap();
    assert_eq!(s.redactions().snapshot().len(), 1); // a hidden secret must not reappear by switching back
    s.toggle_draw();
    assert_eq!((s.draw_on(), s.redact_on()), (true, false));
    s.stop();
    assert_eq!(s.redactions().snapshot().len(), 0);
    assert!(!s.redact_on());
}

// ---- PreviewSessionTests ----

#[test]
fn share_with_preview_enabled_delivers_the_targets_colour_and_stops_with_the_share() {
    // The fake has no pixels: the session's part is turning the output's preview on, and off with the share.
    let (b, mut s) = desk(AppSettings::default());
    let w = window(&b, RectI::new(300, 300, 320, 240));
    s.set_preview_enabled(true);
    s.start(CaptureTarget::window(w, CropInsets::NONE)).unwrap();
    let out = b.outputs().last().cloned().unwrap();
    assert!(out.lock().unwrap().preview);
    s.stop();
    assert!(out.lock().unwrap().closed); // no preview readback once the share stopped
    assert!(s.preview_enabled()); // kept across shares
}

#[test]
fn preview_turned_on_on_a_still_screen_shows_the_current_picture_even_after_a_state_change_while_off() {
    let (b, mut s) = desk(AppSettings::default());
    let w = window(&b, RectI::new(300, 300, 320, 240));
    s.start(CaptureTarget::window(w, CropInsets::NONE)).unwrap();
    let p = b.pipeline();
    let before = p.lock().unwrap().redraws;
    s.set_preview_enabled(true);
    assert_eq!(p.lock().unwrap().redraws, before + 1); // a fresh picture on a still screen
    s.set_preview_enabled(false);
    s.set_state(PresentationState::Covered);
    s.set_preview_enabled(true);
    assert_eq!(p.lock().unwrap().redraws, before + 2);
    s.set_preview_enabled(true); // already on: nothing new
    assert_eq!(p.lock().unwrap().redraws, before + 2);
}

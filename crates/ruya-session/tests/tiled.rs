//! C#: `TiledSessionTests`, `ShareTileTests` (the session side), on the fake desktop. The
//! pictures themselves are checked by `ruya-win/tests/tiles.rs`.

use ruya_core::effects::{RedactBox, Redactions};
use ruya_core::geometry::{CropInsets, PointI, RectI, TileLayout, Vec2};
use ruya_core::presentation::PresentationState;
use ruya_core::settings::AppSettings;
use ruya_core::window::WindowId;
use ruya_session::fake::{FakeBackend, PRIMARY};
use ruya_session::{CaptureTarget, Crop, Session, SessionEvent, TiledTarget, WindowTarget};

use PresentationState::*;

fn desk() -> (FakeBackend, Session<FakeBackend>) {
    let b = FakeBackend::new();
    let s = Session::new(b.clone(), AppSettings::default());
    (b, s)
}

fn windows(b: &FakeBackend, n: usize) -> Vec<WindowId> {
    (0..n).map(|i| b.add_window(RectI::new(100 + 400 * i as i32, 100, 320, 240), &format!("Window {}", i + 1))).collect()
}

fn w(id: WindowId) -> WindowTarget {
    WindowTarget::new(id, CropInsets::NONE)
}

fn tiled(ws: &[WindowTarget]) -> CaptureTarget {
    CaptureTarget::Tiled(TiledTarget::new(ws.to_vec()).unwrap())
}

fn redact(r: &Redactions, b: RedactBox) {
    r.begin(Vec2::new(b.x, b.y));
    r.update(Vec2::new(b.x + b.width, b.y + b.height));
    r.end();
}

fn shown(b: &FakeBackend) -> Vec<usize> {
    b.tiler().unwrap().lock().unwrap().current()
}

fn count(events: &[SessionEvent], e: &SessionEvent) -> usize {
    events.iter().filter(|x| *x == e).count()
}

fn notices(events: &[SessionEvent]) -> Vec<String> {
    events.iter().filter_map(|e| if let SessionEvent::Notice(n) = e { Some(n.clone()) } else { None }).collect()
}

#[test]
fn tiled_two_each_window_gets_a_tile_the_output_is_the_canvas() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    s.start(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    assert!(s.is_tiled());
    assert_eq!(s.target(), Some(&tiled(&[w(ws[0]), w(ws[1])])));
    assert_eq!(2, s.tile_rects().len());
    assert_eq!(2, b.pipelines());
    for id in 0..2 {
        assert!(b.pipeline_by_id(id).lock().unwrap().tile, "each tile draws into its own target");
    }
    assert_eq!(vec![0, 1], shown(&b));
    assert_eq!(TileLayout::CANVAS, b.outputs()[0].lock().unwrap().bounds.size());
    assert_eq!(WindowId::NONE, s.view().shared);
    assert!(s.view().tiled);
}

#[test]
fn reflow_two_to_three_keeps_the_output_and_the_kept_tiles() {
    let (b, mut s) = desk();
    let ws = windows(&b, 3);
    s.start(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    s.take_events();
    s.switch_target(tiled(&[w(ws[0]), w(ws[1]), w(ws[2])])).unwrap();
    let events = s.take_events();
    assert_eq!(1, b.outputs().len(), "the output the meeting app shares stays");
    assert_eq!(1, b.tilers());
    assert_eq!(1, count(&events, &SessionEvent::TilesChanged));
    assert_eq!(vec![0, 1, 2], shown(&b), "kept with their loops, retained frames and ink");
    assert_eq!(s.target(), Some(&tiled(&[w(ws[0]), w(ws[1]), w(ws[2])])));
}

#[test]
fn reflow_untick_drops_that_tile_after_the_tiler_lets_it_go() {
    let (b, mut s) = desk();
    let ws = windows(&b, 3);
    s.start(tiled(&[w(ws[0]), w(ws[1]), w(ws[2])])).unwrap();
    s.switch_target(tiled(&[w(ws[2]), w(ws[0])])).unwrap();
    assert_eq!(vec![2, 0], shown(&b), "cell order follows the target");
    assert!(b.pipeline_by_id(1).lock().unwrap().dropped);
    assert!(!b.pipeline_by_id(0).lock().unwrap().dropped);
}

#[test]
fn frozen_add_tile_the_new_tile_starts_frozen() {
    let (b, mut s) = desk();
    let ws = windows(&b, 3);
    s.start(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    s.set_state(Frozen);
    s.switch_target(tiled(&[w(ws[0]), w(ws[1]), w(ws[2])])).unwrap();
    // Started Frozen, with no live frame: its cell shows the placeholder until Live.
    assert_eq!(Some(Frozen), b.pipeline_by_id(2).lock().unwrap().states.first().copied());
    assert_eq!(Frozen, s.state());
}

#[test]
fn frozen_single_to_tiled_tiles_and_tiler_start_frozen() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    s.start(CaptureTarget::Window(w(ws[0]))).unwrap();
    s.set_state(Frozen);
    s.switch_target(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    assert!(b.pipeline_by_id(0).lock().unwrap().dropped, "the single share's loop stops drawing into the output");
    for id in 1..3 {
        assert_eq!(Some(Frozen), b.pipeline_by_id(id).lock().unwrap().states.first().copied(), "no frame captured while Frozen shows");
    }
    assert_eq!(Some(Frozen), b.tiler().unwrap().lock().unwrap().states.first().copied());
    assert_eq!(1, b.outputs().len());
}

#[test]
fn tiled_to_one_becomes_a_single_share_with_its_crop() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    let crop = CropInsets::new(10, 20, 10, 10);
    s.start(tiled(&[WindowTarget::new(ws[0], crop), WindowTarget::new(ws[1], CropInsets::new(0, 30, 0, 0))])).unwrap();
    s.switch_target(CaptureTarget::window(ws[0], crop)).unwrap();
    assert!(!s.is_tiled());
    assert_eq!(s.target(), Some(&CaptureTarget::window(ws[0], crop)));
    assert_eq!(1, s.tile_rects().len());
    assert!(b.tiler().unwrap().lock().unwrap().dropped);
    let p = b.pipeline();
    let p = p.lock().unwrap();
    assert!(!p.tile, "it draws into the output window again");
    assert_eq!(Some(Crop::Insets(crop)), p.crop);
    assert_eq!(Some(0), p.adopted_from, "it starts from what its tile showed (Frozen stays on it)");
    assert_eq!(1, b.outputs().len());
}

#[test]
fn tiled_to_a_region_adopts_nothing() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    s.start(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    s.switch_target(CaptureTarget::region(RectI::new(0, 0, 400, 300), PRIMARY)).unwrap();
    assert_eq!(None, b.pipeline().lock().unwrap().adopted_from);
    assert!(!s.is_tiled());
}

#[test]
fn shown_output_growing_to_tiles_stays_on_its_screen() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    s.start(CaptureTarget::Window(w(ws[0]))).unwrap();
    s.toggle_output_shown();
    s.switch_target(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    let bounds = s.output_screen_bounds().unwrap();
    let home = [PRIMARY.work_area, ruya_session::fake::SECOND.work_area].into_iter().find(|a| a.contains(bounds.top_left())).unwrap();
    assert!(bounds.right() <= home.right() || bounds.x == home.x, "{bounds:?} runs past {home:?}");
    assert!(bounds.bottom() <= home.bottom() || bounds.y == home.y, "{bounds:?} runs past {home:?}");
}

#[test]
fn closed_tile_shows_the_placeholder_the_others_stay_live() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    s.start(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    s.take_events();
    b.close_window(ws[1]); // the capture and the watch both report it
    s.process_inputs();
    let events = s.take_events();
    assert_eq!(Live, s.state());
    assert_eq!(vec![false, true], s.tile_rects().iter().map(|t| t.2).collect::<Vec<_>>());
    assert_eq!(Some(Covered), b.pipeline_by_id(1).lock().unwrap().states.last().copied());
    assert_eq!(Some(Live), b.pipeline_by_id(0).lock().unwrap().states.last().copied());
    assert_eq!(vec!["“Window 2” was closed. Its tile shows the placeholder.".to_string()], notices(&events));
    // A closed tile stays covered whatever the session does.
    s.set_state(Frozen);
    s.set_state(Live);
    assert_eq!(Some(Covered), b.pipeline_by_id(1).lock().unwrap().states.last().copied());
}

#[test]
fn covered_tiled_covers_every_tile_and_the_tiler() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    s.start(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    s.set_state(Covered);
    assert_eq!(Some(Covered), b.tiler().unwrap().lock().unwrap().state());
    for id in 0..2 {
        assert_eq!(Some(Covered), b.pipeline_by_id(id).lock().unwrap().states.last().copied());
    }
}

fn box_at(x: f32) -> RedactBox {
    RedactBox::between(Vec2::new(x, 10.0), Vec2::new(x + 60.0, 50.0))
}

#[test]
fn redactions_follow_their_window_between_single_and_tiled() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    s.start(CaptureTarget::Window(w(ws[0]))).unwrap();
    redact(s.redactions(), box_at(10.0));
    s.switch_target(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    assert_eq!(vec![box_at(10.0)], s.tile_redactions(0).unwrap().snapshot(), "still hidden once tiled");
    assert!(s.tile_redactions(1).unwrap().snapshot().is_empty());
    redact(s.tile_redactions(1).unwrap(), box_at(50.0));
    s.switch_target(CaptureTarget::Window(w(ws[1]))).unwrap();
    assert_eq!(vec![box_at(50.0)], s.redactions().snapshot(), "and back in a single share of that window");
    s.switch_target(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    assert_eq!(vec![box_at(10.0)], s.tile_redactions(0).unwrap().snapshot(), "left the share and came back: still hidden");
    assert_eq!(vec![box_at(50.0)], s.tile_redactions(1).unwrap().snapshot());
}

#[test]
fn redactions_survive_leaving_tiling_for_one_window_and_coming_back() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    s.start(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    redact(s.tile_redactions(1).unwrap(), box_at(20.0));
    s.switch_target(CaptureTarget::Window(w(ws[0]))).unwrap();
    assert!(s.redactions().snapshot().is_empty());
    s.switch_target(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    assert!(s.tile_redactions(0).unwrap().snapshot().is_empty());
    assert_eq!(vec![box_at(20.0)], s.tile_redactions(1).unwrap().snapshot(), "never shown unredacted");
}

#[test]
fn redactions_survive_leaving_tiling_then_switching_alone_to_that_window() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    s.start(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    redact(s.tile_redactions(1).unwrap(), box_at(20.0));
    s.switch_target(CaptureTarget::Window(w(ws[0]))).unwrap();
    s.switch_target(CaptureTarget::Window(w(ws[1]))).unwrap();
    assert_eq!(vec![box_at(20.0)], s.redactions().snapshot());
}

#[test]
fn redactions_survive_untick_and_retick() {
    let (b, mut s) = desk();
    let ws = windows(&b, 3);
    s.start(tiled(&[w(ws[0]), w(ws[1]), w(ws[2])])).unwrap();
    redact(s.tile_redactions(1).unwrap(), box_at(20.0));
    s.switch_target(tiled(&[w(ws[0]), w(ws[2])])).unwrap();
    s.switch_target(tiled(&[w(ws[0]), w(ws[2]), w(ws[1])])).unwrap();
    assert!(s.tile_redactions(0).unwrap().snapshot().is_empty());
    assert!(s.tile_redactions(1).unwrap().snapshot().is_empty());
    assert_eq!(vec![box_at(20.0)], s.tile_redactions(2).unwrap().snapshot());
}

#[test]
fn redactions_cleared_by_stop() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    s.start(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    redact(s.tile_redactions(1).unwrap(), box_at(20.0));
    s.stop();
    assert!(b.tiler().unwrap().lock().unwrap().dropped);
    s.start(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    assert!(s.tile_redactions(1).unwrap().snapshot().is_empty(), "a new session starts clean");
}

#[test]
fn tile_at_picks_the_front_window_where_tiled_windows_overlap() {
    let (b, mut s) = desk();
    let a = b.add_window(RectI::new(100, 100, 400, 300), "A");
    let c = b.add_window(RectI::new(300, 200, 400, 300), "C"); // added last: in front
    s.start(tiled(&[w(a), w(c)])).unwrap();
    assert_eq!(Some(1), s.tile_at(PointI::new(350, 250)));
    assert_eq!(Some(0), s.tile_at(PointI::new(150, 150)));
    assert_eq!(None, s.tile_at(PointI::new(1500, 900)));
    b.raise(a);
    assert_eq!(Some(0), s.tile_at(PointI::new(350, 250)));
}

#[test]
fn ink_and_ripples_land_in_the_tile_under_the_pointer() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    s.start(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    // 520,150 is 20,50 inside window 2.
    assert_eq!(Some(Vec2::new(20.0, 50.0)), s.screen_to_output(PointI::new(520, 150)));
    assert_eq!(Some(Vec2::new(20.0, 50.0)), s.screen_to_output(PointI::new(120, 150)));
    assert_eq!(None, s.screen_to_output(PointI::new(1800, 900)));
}

#[test]
fn spotlight_lights_the_tile_under_the_pointer() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    s.start(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    let fx = || b.tiler().unwrap().lock().unwrap().fx();
    b.set_cursor(Some(PointI::new(520, 150)));
    assert_eq!(None, fx().spotlight_tile, "off until switched on");
    s.toggle_spotlight();
    assert_eq!(Some(1), fx().spotlight_tile);
    b.set_cursor(Some(PointI::new(120, 150)));
    assert_eq!(Some(0), fx().spotlight_tile);
    s.set_state(Frozen);
    assert_eq!(None, fx().spotlight_tile, "only while Live");
}

#[test]
fn only_the_tile_under_the_pointer_draws_the_cursor() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    s.start(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    b.set_cursor(Some(PointI::new(520, 150)));
    let o0 = b.pipeline_by_id(0).lock().unwrap().overlays();
    let o1 = b.pipeline_by_id(1).lock().unwrap().overlays();
    assert_eq!(None, o0.cursor);
    assert_eq!(Some(Vec2::new(20.0, 50.0)), o1.cursor);
    let cell = TileLayout::cells(2, TileLayout::CANVAS, TileLayout::GAP)[1];
    // A small window is enlarged into its cell: its cursor effects shrink to keep their size.
    assert_eq!(TileLayout::fx_scale(ruya_core::geometry::SizeI::new(320, 240), cell), o1.fx_scale);
    assert!(o1.fx_scale < 1.0);
}

#[test]
fn a_failed_tile_leaves_the_running_share_alone() {
    let (b, mut s) = desk();
    let ws = windows(&b, 2);
    s.start(CaptureTarget::Window(w(ws[0]))).unwrap();
    let gone = WindowId(999_999);
    assert!(s.switch_target(tiled(&[w(ws[0]), w(gone)])).is_err());
    assert!(!s.is_tiled());
    assert_eq!(s.target(), Some(&CaptureTarget::Window(w(ws[0]))));
    assert!(!b.pipeline_by_id(0).lock().unwrap().dropped);
    assert_eq!(0, b.tilers());
}

#[test]
fn occluders_are_the_tiled_windows_in_front() {
    let (b, mut s) = desk();
    let a = b.add_window(RectI::new(100, 100, 400, 300), "A");
    let c = b.add_window(RectI::new(300, 200, 400, 300), "C"); // added last: in front
    s.start(tiled(&[w(a), w(c)])).unwrap();
    assert_eq!(vec![vec![RectI::new(300, 200, 400, 300)], vec![]], s.tile_occluders());
    b.raise(a);
    assert_eq!(vec![vec![], vec![RectI::new(100, 100, 400, 300)]], s.tile_occluders());
    b.close_window(a);
    s.process_inputs();
    assert_eq!(vec![Vec::<RectI>::new(), vec![]], s.tile_occluders(), "a closed window covers nothing");
}

#[test]
fn a_single_share_has_no_occluders() {
    let (b, mut s) = desk();
    let ws = windows(&b, 1);
    s.start(CaptureTarget::Window(w(ws[0]))).unwrap();
    assert_eq!(vec![Vec::<RectI>::new()], s.tile_occluders());
}

// ---- As arranged (C#: TiledSessionTests.Arranged_*) ----

fn arranged_settings() -> AppSettings {
    AppSettings { tile_layout_mode: ruya_core::settings::TileLayoutMode::Arranged, ..AppSettings::default() }
}

/// Red at (100,100) 400×300, green at (300,200) 400×300 in front of it.
fn start_arranged() -> (FakeBackend, Session<FakeBackend>, WindowId, WindowId) {
    let b = FakeBackend::new();
    let mut s = Session::new(b.clone(), arranged_settings());
    let red = b.add_window(RectI::new(100, 100, 400, 300), "Red");
    let green = b.add_window(RectI::new(300, 200, 400, 300), "Green"); // added last: in front
    s.start(tiled(&[w(red), w(green)])).unwrap();
    (b, s, red, green)
}

fn canvas(s: &Session<FakeBackend>) -> Option<ruya_core::geometry::SizeI> {
    s.arrangement().map(|a| a.canvas)
}

#[test]
fn arranged_two_overlapping_front_drawn_last() {
    let (b, s, _, _) = start_arranged();
    assert!(s.is_arranged());
    let a = s.arrangement().unwrap();
    assert_eq!(ruya_core::geometry::SizeI::new(600, 400), a.canvas);
    assert_eq!(PointI::new(100, 100), a.origin);
    assert_eq!(vec![RectI::new(0, 0, 400, 300), RectI::new(200, 100, 400, 300)], a.placed);
    assert_eq!(vec![0, 1], a.back_to_front, "green in front: drawn last");
    assert_eq!(Some(a), b.tiler().unwrap().lock().unwrap().fx().arranged, "the tiler draws it");
}

#[test]
fn arranged_bring_back_to_front_swaps_the_overlap() {
    let (b, mut s, red, _) = start_arranged();
    b.raise(red); // a z-order change nothing reports: the app's timer refreshes
    s.refresh_stacking();
    assert_eq!(vec![1, 0], s.arrangement().unwrap().back_to_front);
}

#[test]
fn arranged_move_window_the_picture_grows() {
    let (b, mut s, _, green) = start_arranged();
    b.move_window(green, RectI::new(600, 200, 400, 300));
    s.process_inputs();
    assert_eq!(Some(ruya_core::geometry::SizeI::new(900, 400)), canvas(&s));
    assert_eq!(1, b.outputs().len());
}

#[test]
fn arranged_frozen_move_window_keeps_the_picture_until_live() {
    let (b, mut s, _, green) = start_arranged();
    s.set_state(Frozen);
    b.move_window(green, RectI::new(600, 200, 400, 300));
    s.process_inputs();
    assert_eq!(Some(ruya_core::geometry::SizeI::new(600, 400)), canvas(&s), "the audience's picture doesn't change outside Live");
    s.set_state(Live);
    assert_eq!(Some(ruya_core::geometry::SizeI::new(900, 400)), canvas(&s));
}

#[test]
fn arranged_switch_to_grid_and_back_keeps_the_output() {
    let (b, mut s, _, _) = start_arranged();
    s.take_events();
    s.apply_settings(AppSettings::default());
    assert!(!s.is_arranged());
    assert_eq!(None, b.tiler().unwrap().lock().unwrap().fx().arranged);
    assert!(s.take_events().contains(&SessionEvent::TilesChanged), "the sharing line says Tiled again");
    s.apply_settings(arranged_settings());
    assert!(s.is_arranged());
    assert_eq!(1, b.outputs().len());
    assert_eq!(1, b.tilers());
}

#[test]
fn arranged_cells_are_one_to_one_so_effects_keep_their_size() {
    let (b, s, _, _) = start_arranged();
    b.set_cursor(Some(PointI::new(150, 150)));
    let o = b.pipeline_by_id(0).lock().unwrap().overlays();
    assert_eq!(1.0, o.fx_scale);
    assert_eq!(None, o.spotlight, "the whole picture has the spotlight, not a tile");
    drop(s);
}

#[test]
fn arranged_closed_tile_leaves_the_picture() {
    let b = FakeBackend::new();
    let mut s = Session::new(b.clone(), arranged_settings());
    let red = b.add_window(RectI::new(100, 100, 400, 300), "Red");
    let green = b.add_window(RectI::new(300, 200, 400, 300), "Green");
    let blue = b.add_window(RectI::new(800, 100, 300, 200), "Blue");
    s.start(tiled(&[w(red), w(green), w(blue)])).unwrap();
    assert_eq!(Some(ruya_core::geometry::SizeI::new(1000, 400)), canvas(&s));
    b.close_window(blue);
    s.process_inputs();
    assert_eq!(Some(ruya_core::geometry::SizeI::new(600, 400)), canvas(&s));
}

#[test]
fn arranged_second_monitor_falls_back_with_a_notice_and_comes_back() {
    let (b, mut s, _, green) = start_arranged();
    s.take_events();
    b.move_window(green, RectI::new(2100, 200, 400, 300)); // on the second monitor
    s.process_inputs();
    assert!(!s.is_arranged(), "falls back to the grid");
    assert!(notices(&s.take_events()).contains(&ruya_session::session::ARRANGED_FALLBACK.to_string()));
    b.move_window(green, RectI::new(300, 200, 400, 300));
    s.process_inputs();
    assert!(s.is_arranged(), "back to As arranged");
}

fn split_monitors(b: &FakeBackend) {
    // Split at x = 400: red (100..500) is mostly on the left one, green (300..700) on the right.
    let m = |h, r| ruya_session::Monitor { handle: h, bounds: r, work_area: r };
    b.set_monitors(vec![m(1, RectI::new(0, 0, 400, 1080)), m(2, RectI::new(400, 0, 1520, 1080))]);
}

#[test]
fn arranged_start_on_two_monitors_notice_and_grid() {
    let b = FakeBackend::new();
    split_monitors(&b);
    let mut s = Session::new(b.clone(), arranged_settings());
    let red = b.add_window(RectI::new(100, 100, 400, 300), "Red");
    let green = b.add_window(RectI::new(300, 200, 400, 300), "Green");
    s.start(tiled(&[w(red), w(green)])).unwrap();
    assert!(!s.is_arranged());
    assert_eq!(vec![ruya_session::session::ARRANGED_FALLBACK.to_string()], notices(&s.take_events()));
}

#[test]
fn arranged_on_two_monitors_switched_back_on_notice_again() {
    let b = FakeBackend::new();
    split_monitors(&b);
    let mut s = Session::new(b.clone(), arranged_settings());
    let red = b.add_window(RectI::new(100, 100, 400, 300), "Red");
    let green = b.add_window(RectI::new(300, 200, 400, 300), "Green");
    s.start(tiled(&[w(red), w(green)])).unwrap();
    s.apply_settings(AppSettings::default());
    s.apply_settings(arranged_settings());
    s.refresh_stacking(); // the timer: no third notice
    let n: Vec<String> = notices(&s.take_events()).into_iter().filter(|n| n == ruya_session::session::ARRANGED_FALLBACK).collect();
    assert_eq!(2, n.len());
}

#[test]
fn arranged_switch_to_grid_while_frozen_tiles_keep_their_places_until_live() {
    let (b, mut s, _, _) = start_arranged();
    b.set_cursor(Some(PointI::new(150, 150)));
    s.set_state(Frozen);
    s.apply_settings(AppSettings::default());
    assert!(s.is_arranged(), "the picture waits for Live");
    assert_eq!(1.0, b.pipeline_by_id(0).lock().unwrap().overlays().fx_scale, "the tile keeps its 1:1 place");
    s.set_state(Live);
    assert!(!s.is_arranged());
    assert_ne!(1.0, b.pipeline_by_id(0).lock().unwrap().overlays().fx_scale, "now in its grid cell");
}

#[test]
fn arranged_tile_has_no_own_zoom_or_spotlight() {
    let (b, mut s, _, _) = start_arranged();
    b.set_cursor(Some(PointI::new(150, 150)));
    s.toggle_spotlight();
    s.toggle_zoom();
    let o = b.pipeline_by_id(0).lock().unwrap().overlays();
    assert_eq!(None, o.spotlight);
    assert_eq!(None, o.zoom);
    let fx = b.tiler().unwrap().lock().unwrap().fx();
    assert!(fx.spotlight.is_some(), "the whole picture is spotlit");
    assert_eq!(Vec2::new(50.0, 50.0), fx.spotlight.unwrap().center, "in canvas coordinates");
}

#[test]
fn start_covered_tiled_every_tile_and_the_tiler_start_covered() {
    let b = FakeBackend::new();
    let mut s = Session::new(b.clone(), AppSettings { start_covered: true, ..AppSettings::default() });
    let ws = windows(&b, 2);
    s.start(tiled(&[w(ws[0]), w(ws[1])])).unwrap();
    assert_eq!(Covered, s.state());
    for id in 0..2 {
        assert_eq!(Some(Covered), b.pipeline_by_id(id).lock().unwrap().states.first().copied(), "no live frame slips out first");
    }
    assert_eq!(Some(Covered), b.tiler().unwrap().lock().unwrap().states.first().copied());
}

//! `Ruya --self-test`: starts the app, drives it the way the panel's buttons do (through the
//! model, never with injected input), checks the windows it makes, prints PASS/FAIL lines and
//! exits. It never takes the foreground, so it is safe to run while someone is typing; the
//! pickers and the tray menu, which do, are left to `make test-input`.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use ruya_core::geometry::{PointI, RectI, TileLayout};
use ruya_core::presentation::{PresentationState, StateToggle};
use ruya_core::scenes::{SwitchItem, TileButton, TilePicks};
use ruya_core::settings::TileLayoutMode;
use ruya_session::Backend as _;
use ruya_win::windowing::probe::ProbeWindows;
use ruya_win::windowing::{exclusion, info, presenter};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LEFT, VK_RIGHT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::model::ruya;
use crate::panel::PanelMode;

type Job = Box<dyn FnOnce(&mut App) + Send>;

/// Runs `f` on the UI thread and waits for its answer.
pub struct Ui(async_channel::Sender<Job>);

impl Ui {
    pub fn run<R: Send + 'static>(&self, f: impl FnOnce(&mut App) -> R + Send + 'static) -> R {
        let (tx, rx) = mpsc::channel();
        self.0
            .send_blocking(Box::new(move |cx| {
                let _ = tx.send(f(cx));
            }))
            .expect("UI thread gone");
        rx.recv_timeout(Duration::from_secs(20)).expect("UI thread answers")
    }
}

/// A `Ui` whose jobs run on this (the UI) thread, for a driver on another thread.
pub fn runner(cx: &mut App) -> Ui {
    let (tx, rx) = async_channel::unbounded::<Job>();
    cx.spawn(async move |cx| {
        while let Ok(job) = rx.recv().await {
            cx.update(job);
        }
    })
    .detach();
    Ui(tx)
}

pub fn start(demo: bool, input: bool, cx: &mut App) {
    let ui = runner(cx);
    std::thread::spawn(move || run(demo, input, ui));
}

pub fn visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() }
}

pub fn wait(what: impl Fn() -> bool, ms: u64) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(ms) {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    what()
}

/// `RUYA_SELFTEST_PAUSE=ms`: holds at the interesting moments, to look at the windows from outside
/// (e.g. `ruya-cli --snapshot Ruya.exe`).
fn pause(at: &str) {
    if let Some(ms) = std::env::var("RUYA_SELFTEST_PAUSE").ok().and_then(|v| v.parse::<u64>().ok()) {
        println!("PAUSE {at}");
        std::thread::sleep(Duration::from_millis(ms));
    }
}

/// The visible rectangle (without the invisible resize border).
pub fn rect(h: HWND) -> RectI {
    ruya_win::windowing::enumerator::frame_bounds(h)
}

/// All mouse input passes through it.
fn click_through(h: HWND) -> bool {
    unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) & WS_EX_TRANSPARENT.0 as isize != 0 }
}

/// Ctrl+Z can be taken as a hotkey (so Ruya doesn't hold it). Gives it straight back.
fn ctrl_z_free() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
    unsafe {
        let ok = RegisterHotKey(None, 0x7E01, MOD_CONTROL | MOD_NOREPEAT, 'Z' as u32).is_ok();
        if ok {
            let _ = UnregisterHotKey(None, 0x7E01);
        }
        ok
    }
}

/// The window rectangle (layered windows have no invisible border).
fn hwnd_of(w: ruya_core::window::WindowId) -> HWND {
    ruya_win::windowing::enumerator::hwnd(w)
}

fn win_rect(h: HWND) -> RectI {
    let r = info::rect(h);
    RectI::from_edges(r.left, r.top, r.right, r.bottom)
}

/// What a drag does, without the mouse: the window moves, then its move loop ends. First waits
/// until the window has settled (a layout change may still be placing it).
fn move_and_drop(h: HWND, x: i32, y: i32) {
    let mut last = rect(h);
    let mut still = 0;
    while still < 5 {
        std::thread::sleep(Duration::from_millis(60));
        let now = rect(h);
        still = if now == last { still + 1 } else { 0 };
        last = now;
    }
    unsafe {
        let w = info::rect(h);
        let (dx, dy) = (last.x - w.left, last.y - w.top); // the invisible border
        let _ = SetWindowPos(h, None, x - dx, y - dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        SendMessageW(h, WM_EXITSIZEMOVE, None, None);
    }
    std::thread::sleep(Duration::from_millis(300));
}

fn height(h: HWND) -> i32 {
    rect(h).height
}

fn run(demo: bool, input: bool, ui: Ui) {
    let mut fails = 0;
    let mut check = |ok: bool, what: &str| {
        println!("{} {what}", if ok { "PASS" } else { "FAIL" });
        tracing::info!(ok, "self-test: {what}");
        fails += usize::from(!ok);
    };
    let before = info::foreground();
    let excluded = |h: HWND| if demo { exclusion::affinity(h) == 0 } else { exclusion::affinity(h) == exclusion::EXCLUDED };

    // --- the shell (M0)
    wait(|| crate::panel::hwnd().is_some_and(visible), 15_000);
    std::thread::sleep(Duration::from_millis(500));
    let panel = crate::panel::hwnd().unwrap_or_default();
    check(visible(panel), "panel window is shown");
    check(presenter::is_non_activating(panel), "panel is non-activating");
    check(info::foreground() != panel, "showing the panel left the foreground alone");
    check(excluded(panel), &format!("panel capture exclusion as expected (affinity {:#x}, demo {demo})", exclusion::affinity(panel)));
    std::thread::sleep(Duration::from_millis(300));
    let r = rect(panel);
    let mut wa = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    let m = ruya_core::geometry::PanelPlacement::MARGIN;
    check(
        r.right() == wa.right - m && r.bottom() == wa.bottom - m,
        &format!("panel sits bottom-right in the work area ({r:?}, work area right {} bottom {})", wa.right, wa.bottom),
    );
    check(crate::tray().is_some(), "tray icon created");
    let log_ok = std::fs::read_dir(crate::logging::log_dir()).map(|d| d.count() > 0).unwrap_or(false);
    check(log_ok, "log file written");
    // The first run's welcome tour (Rust only): on the idle panel until finished or skipped.
    check(ui.run(|cx| ruya(cx).read(cx).tour_step) == Some(0), "first run: the welcome tour shows on the idle panel");
    let with_tour = height(panel);
    for _ in 0..ruya_core::tips::TOUR.len() {
        ui.run(|cx| ruya(cx).update(cx, |r, cx| r.tour_next(cx)));
    }
    let (step, done) = ui.run(|cx| {
        let r = ruya(cx).read(cx);
        (r.tour_step, r.settings.tour_done)
    });
    check(step.is_none() && done, &format!("its last Next ends it for good (step {step:?}, done {done})"));
    check(wait(|| height(panel) < with_tour, 2000), &format!("and the panel shrinks ({with_tour} → {})", height(panel)));
    let idle_height = height(panel);
    let idle_width = r.width;
    let settings = ui.run(|cx| ruya(cx).read(cx).settings_path());
    check(
        settings.as_ref().is_some_and(|p| p.to_string_lossy().contains("ruya-selftest")),
        &format!("the self-test keeps its settings apart ({settings:?})"),
    );

    // --- sharing a region (A1, F1)
    let primary = ui.run(|cx| ruya(cx).read(cx).session.backend().monitors()[0].bounds);
    let region = RectI::new(primary.x + 40, primary.y + 40, 480, 270);
    ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.share_region(region, cx)));
    let (sharing, line, output) = ui.run(|cx| {
        let r = ruya(cx).read(cx);
        (r.is_sharing(), r.sharing_line(), r.session.output_id())
    });
    check(sharing, "a region share starts");
    check(line.as_deref().is_some_and(|l| l.starts_with("Region 480 × 270")), &format!("the sharing line names it ({line:?})"));
    let out = ruya_win::windowing::enumerator::hwnd(output);
    check(!out.is_invalid() && visible(out), "the sharing window exists");
    check(
        wait(|| height(panel) > idle_height, 3000),
        &format!("the panel grows for the sharing controls ({idle_height} → {})", height(panel)),
    );
    check(
        rect(panel).width > idle_width && rect(panel).right() == wa.right - m,
        &format!("it widens for the preview and keeps its right edge ({idle_width} → {:?})", rect(panel)),
    );
    let preview = wait(|| ui.run(|cx| ruya(cx).read(cx).preview_seq) > 0, 3000);
    check(preview, "the panel gets audience previews");
    let (tip, hint) = ui.run(|cx| {
        let r = ruya(cx).read(cx);
        (r.share_tip, r.show_hint)
    });
    check(tip && hint, &format!("the panel reminds to share Ruya's window, with the hotkey hint (tip {tip}, hint {hint})"));
    let since = ui.run(|cx| ruya(cx).read(cx).sharing_since);
    check(since.is_some(), "the badge's clock started");
    // Screen readers (UI Automation) name every button: the panel's own controls aren't gpui-kit's.
    // GPUI builds its accessibility tree once asked (the first request only switches it on).
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut read = ruya_win::windowing::uia::button_names(panel);
    while read.as_ref().is_ok_and(|n| n.is_empty()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
        read = ruya_win::windowing::uia::button_names(panel);
    }
    match read {
        Ok(names) => {
            let unnamed = names.iter().filter(|n| n.is_empty()).count();
            check(
                !names.is_empty() && unnamed == 0,
                &format!("every panel button has a name for screen readers ({} buttons, {unnamed} unnamed)", names.len()),
            );
            let want = ["Stop", "Zoom", "Live", "Shortcuts", "Got it"];
            let missing: Vec<_> = want.iter().filter(|w| !names.iter().any(|n| n == *w)).collect();
            check(missing.is_empty(), &format!("they are named as they read ({missing:?} missing from {names:?})"));
        }
        Err(e) => check(false, &format!("UI Automation reads the panel ({e})")),
    }
    check(info::foreground() == before || before.is_invalid(), "starting a share left the foreground alone");

    // The compact panel: no preview, no tool card; back to full.
    let full = height(panel);
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.toggle_compact(cx)));
    check(
        wait(|| height(panel) + 150 < full, 2000),
        &format!("the compact panel drops the preview and the tools ({full} → {})", height(panel)),
    );
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.toggle_compact(cx)));
    check(wait(|| height(panel) == full, 2000), "and the full panel has them back");

    let sharing_height = height(panel);

    // --- the frame around the shared area (E1–E7)
    let frame = HWND(ui.run(|cx| ruya(cx).read(cx).frame_hwnd().map_or(0, |h| h.0 as isize)) as *mut _);
    check(wait(|| visible(frame), 2000), "the frame shows around the region");
    let gutter = ruya_win::overlay::BAND / 2 + ruya_win::overlay::BORDER;
    let around = RectI::new(region.x - gutter, region.y - gutter, region.width + 2 * gutter, region.height + 2 * gutter);
    check(wait(|| win_rect(frame) == around, 2000), &format!("exactly around it ({:?})", win_rect(frame)));
    check(excluded(frame), "the frame is excluded from capture as expected");
    check(info::foreground() != frame, "the frame did not take the foreground");
    pause("frame");
    unsafe {
        let _ = PostMessageW(Some(frame), WM_KEYDOWN, WPARAM(VK_RIGHT.0 as usize), LPARAM(0));
    }
    let moved = RectI::new(region.x + 10, region.y, region.width, region.height);
    check(
        wait(|| ui.run(|cx| ruya(cx).read(cx).session.target_screen_rect()) == Some(moved), 2000),
        "→ on the frame nudges the shared region 10 px",
    );
    check(wait(|| win_rect(frame).x == around.x + 10, 2000), "and the frame follows");
    unsafe {
        let _ = PostMessageW(Some(frame), WM_KEYDOWN, WPARAM(VK_LEFT.0 as usize), LPARAM(0));
    }
    check(wait(|| ui.run(|cx| ruya(cx).read(cx).session.target_screen_rect()) == Some(region), 2000), "← nudges it back");

    // --- presenter tools: draw, ink, redact (strokes go straight into the model, as the overlay adds them)
    let ink = HWND(ui.run(|cx| ruya(cx).read(cx).ink_hwnd().map_or(0, |h| h.0 as isize)) as *mut _);
    check(!visible(ink), "no ink overlay while there is nothing to show");
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.tool("draw", cx)));
    check(ui.run(|cx| ruya(cx).read(cx).session.draw_on()), "Draw turns draw mode on");
    check(wait(|| visible(ink), 2000), "the ink overlay covers the region in draw mode");
    check(win_rect(ink) == region, &format!("exactly over it ({:?})", win_rect(ink)));
    check(excluded(ink), "the ink overlay is excluded from capture as expected");
    check(!click_through(ink), "it catches the mouse in draw mode");
    check(wait(|| !ctrl_z_free(), 2000), "Ruya holds Ctrl+Z while drawing");
    ui.run(|cx| {
        let m = ruya(cx).read(cx).session.ink().clone();
        m.begin(ruya_core::geometry::Vec2::new(20.0, 20.0), None);
        m.add(ruya_core::geometry::Vec2::new(120.0, 80.0));
        m.end();
    });
    check(ui.run(|cx| ruya(cx).read(cx).session.ink().snapshot().len()) == 1, "a stroke is kept");
    pause("ink");
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.tool("inkColour.B", cx)));
    check(ui.run(|cx| ruya(cx).read(cx).settings.ink_color.clone()) == "#0A84FF", "B in draw mode picks blue ink");
    // The ink colour picker (D2).
    ui.run(crate::colour::open);
    let picker = || crate::colour::hwnd().unwrap_or_default();
    check(wait(|| visible(picker()), 2000), "the swatch opens the colour picker");
    check(excluded(picker()), "the colour picker is excluded from capture as expected");
    check(info::foreground() != picker(), "it did not take the foreground");
    pause("colour");
    check(wait(ctrl_z_free, 2000), "its hex box gets Ctrl+Z and the letters while it is open");
    ui.run(|cx| crate::colour::choose("#34C759", cx));
    check(ui.run(|cx| ruya(cx).read(cx).settings.ink_color.clone()) == "#34C759", "a preset sets the ink colour");
    check(wait(|| crate::colour::hwnd().is_none(), 2000), "and closes the picker");
    check(wait(|| !ctrl_z_free(), 2000), "drawing holds Ctrl+Z again");
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.tool("draw", cx)));
    check(wait(|| click_through(ink), 2000), "draw off: the overlay lets clicks through");
    check(visible(ink), "and still shows the ink");
    check(wait(ctrl_z_free, 2000), "Ctrl+Z goes back to the apps");
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.tool("clearInk", cx)));
    check(wait(|| !visible(ink), 2000), "Clear ink: nothing left to show");
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.tool("inkUndo", cx)));
    check(ui.run(|cx| ruya(cx).read(cx).session.ink().snapshot().len()) == 1, "undo brings the stroke back");
    check(wait(|| visible(ink), 2000), "and the overlay shows it again");
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.tool("clearInk", cx)));
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.tool("redact", cx)));
    check(wait(|| visible(ink) && !click_through(ink), 2000), "Redact catches the mouse too");
    ui.run(|cx| {
        let m = ruya(cx).read(cx).session.redactions().clone();
        m.begin(ruya_core::geometry::Vec2::new(10.0, 10.0));
        m.update(ruya_core::geometry::Vec2::new(200.0, 60.0));
        m.end();
    });
    check(ui.run(|cx| ruya(cx).read(cx).session.redactions().snapshot().len()) == 1, "a redaction box is kept");
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.tool("redact", cx)));
    check(wait(|| visible(ink) && click_through(ink), 2000), "redact off: the box stays outlined, clicks pass");
    ui.run(|cx| {
        let m = ruya(cx).read(cx).session.redactions().clone();
        m.clear();
    });
    check(wait(|| !visible(ink), 2000), "no boxes, no overlay");
    for (id, name) in [("zoom", "Zoom"), ("spotlight", "Spotlight")] {
        let on = move |cx: &mut App| {
            let r = ruya(cx).read(cx);
            if id == "zoom" { r.session.zoom_on() } else { r.session.spotlight_on() }
        };
        ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.tool(id, cx)));
        check(ui.run(on), &format!("{name} on"));
        ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.tool(id, cx)));
        check(!ui.run(on), &format!("{name} off"));
    }

    // --- presentation states (A3)
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.set_state(PresentationState::Frozen, cx)));
    check(ui.run(|cx| ruya(cx).read(cx).state()) == PresentationState::Frozen, "Frozen");
    let tip = ui.run(|cx| crate::tray::tooltip(ruya(cx).read(cx)));
    check(tip.starts_with("Ruya – Region") && tip.ends_with(" · Frozen"), &format!("the tray tooltip follows ({tip:?})"));
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.set_state(PresentationState::Covered, cx)));
    check(ui.run(|cx| ruya(cx).read(cx).state()) == PresentationState::Covered, "Covered");
    // A still picture renders once; the animation keeps the (4 fps) preview coming.
    std::thread::sleep(Duration::from_millis(300));
    let seq = ui.run(|cx| ruya(cx).read(cx).preview_seq);
    std::thread::sleep(Duration::from_millis(1000));
    let frames = ui.run(|cx| ruya(cx).read(cx).preview_seq) - seq;
    check(frames >= 2, &format!("the Paused placeholder moves for the audience ({frames} preview frames in 1 s)"));
    pause("covered");
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.set_state(PresentationState::Live, cx)));
    check(ui.run(|cx| ruya(cx).read(cx).state()) == PresentationState::Live, "back to Live");

    // --- the tray menu (F7), opened without the foreground (picking from it is in --input)
    let front = info::foreground();
    let (ax, ay) = (wa.right - 60, wa.bottom);
    ui.run(move |cx| crate::menu::open_at(ax, ay, false, cx));
    check(wait(|| crate::menu::hwnd().is_some_and(visible), 3000), "the tray menu opens");
    let menu = crate::menu::hwnd().unwrap_or_default();
    let labels: Vec<String> = crate::menu::rows().into_iter().map(|(l, _)| l).collect();
    check(
        labels
            == [
                "Hide panel",
                "Switch to a region…",
                "Switch to a window…",
                "Live",
                "Frozen",
                "Covered",
                "Stop mirroring",
                "Settings…",
                "Quit Ruya",
            ],
        &format!("its rows while sharing ({labels:?})"),
    );
    check(round_corners(menu), "it has Windows 11's rounded corners");
    let m = rect(menu);
    check(m.right() <= wa.right && m.bottom() <= wa.bottom, &format!("it stays inside the work area ({m:?})"));
    check(info::foreground() == front, "opening it inactive left the foreground alone");
    pause("menu");
    unsafe {
        let _ = PostMessageW(Some(menu), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    check(wait(|| !visible(menu), 2000), "it closes");

    // --- scenes (F2)
    let before_scene = height(panel);
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.save_scene(cx)));
    let (count, active, name) = ui.run(|cx| {
        let r = ruya(cx).read(cx);
        (r.settings.scenes.len(), r.active_scene(), r.settings.scenes.first().map(|s| s.name.clone()))
    });
    check(count == 1 && active == Some(0), &format!("Save scene keeps what is shared ({count} scene, active {active:?}, {name:?})"));
    check(wait(|| height(panel) >= before_scene, 2000), "its chip shows");
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.save_scene(cx)));
    check(ui.run(|cx| ruya(cx).read(cx).settings.scenes.len()) == 1, "saving the same target again replaces it");
    ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.share_screen(primary, cx)));
    check(ui.run(|cx| ruya(cx).read(cx).active_scene()).is_none(), "sharing something else leaves no scene active");
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.activate_scene(0, cx)));
    let back = ui.run(|cx| ruya(cx).read(cx).session.target().cloned());
    check(matches!(back, Some(ruya_session::CaptureTarget::Region(t)) if t.region == region), "its chip shares the scene again");
    // Thumbnails (Rust only), beside the throwaway settings; dragging a scene chip renumbers it.
    let thumb = ui.run(|cx| {
        let r = ruya(cx).read(cx);
        r.settings.scenes.first().and_then(|sc| r.thumbnail_path(sc))
    });
    check(
        thumb.as_ref().is_some_and(|p| p.exists() && p.to_string_lossy().contains("ruya-selftest")),
        &format!("the scene keeps a thumbnail of the preview, in the self-test's folder ({thumb:?})"),
    );
    ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.share_screen(primary, cx)));
    wait(|| ui.run(|cx| ruya(cx).read(cx).preview_seq) > 0, 2000);
    std::thread::sleep(Duration::from_millis(300));
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.save_scene(cx)));
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.move_scene(1, 0, cx)));
    let kinds = ui.run(|cx| ruya(cx).read(cx).settings.scenes.iter().map(|s| s.region).collect::<Vec<_>>());
    check(kinds == [Some(primary), Some(region)], &format!("a dragged scene takes its new number ({kinds:?})"));
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.activate_scene(1, cx)));
    let back = ui.run(|cx| ruya(cx).read(cx).session.target().cloned());
    check(matches!(back, Some(ruya_session::CaptureTarget::Region(t)) if t.region == region), "and shares its scene under it");

    // --- the window list (A6)
    ui.run(crate::list::open);
    check(wait(|| crate::list::hwnd().is_some_and(visible), 3000), "the window list opens");
    let list = crate::list::hwnd().unwrap_or_default();
    check(wait(|| presenter::is_non_activating(list), 2000), "the window list is non-activating");
    check(excluded(list), "the window list is excluded from capture as expected");
    check(info::foreground() != list, "the window list did not take the foreground");
    let screen = SwitchItem::Screen(primary);
    ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.toggle_quick(screen, cx)));
    check(ui.run(move |cx| ruya(cx).read(cx).quick.contains(&screen)), "ticking a screen adds it to quick switch");
    ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.switch_to(screen, cx)));
    let target = ui.run(|cx| ruya(cx).read(cx).session.target().cloned());
    check(matches!(target, Some(ruya_session::CaptureTarget::Region(t)) if t.region == primary), "its chip switches to the screen");
    ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.toggle_quick(screen, cx)));
    let without_chip = {
        std::thread::sleep(Duration::from_millis(300));
        height(panel)
    };
    ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.toggle_quick(screen, cx)));
    check(
        wait(|| height(panel) > without_chip, 2000),
        &format!("the panel shows a row of quick-switch chips ({without_chip} → {})", height(panel)),
    );
    ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.toggle_quick(screen, cx)));
    check(!ui.run(move |cx| ruya(cx).read(cx).quick.contains(&screen)), "unticking removes it");
    ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.toggle_quick(screen, cx)));
    pause("list and chips");
    ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.toggle_quick(screen, cx)));
    ui.run(crate::list::close);
    check(wait(|| !visible(list), 3000), "the window list closes");

    // --- the cheatsheet (F4)
    ui.run(crate::help::open);
    check(wait(|| crate::help::hwnd().is_some_and(visible), 3000), "? opens the cheatsheet");
    let help = crate::help::hwnd().unwrap_or_default();
    check(wait(|| presenter::is_non_activating(help), 2000), "the cheatsheet is non-activating");
    check(excluded(help), "the cheatsheet is excluded from capture as expected");
    check(info::foreground() != help, "the cheatsheet did not take the foreground");
    check(wait(|| rect(help).right() <= rect(panel).x, 2000), &format!("it sits left of the panel ({:?} | {:?})", rect(help), rect(panel)));
    pause("cheatsheet");
    ui.run(crate::list::open);
    check(wait(|| !visible(help), 2000), "opening the window list closes the cheatsheet");
    ui.run(crate::list::close);

    // --- Settings (G1–G5), opened without taking the foreground
    ui.run(|cx| crate::settings::open_with(None, false, cx));
    check(wait(|| crate::settings::hwnd().is_some_and(visible), 3000), "Settings opens");
    let settings_hwnd = crate::settings::hwnd().unwrap_or_default();
    check(info::foreground() != settings_hwnd, "Settings opened without the foreground (self-test)");
    let probe = |ui: &Ui| ui.run(|cx| crate::settings::with_view(cx, |v, _| (v.can_save(), v.hotkey_errors())));
    let (can_save, errors) = probe(&ui).unwrap_or((false, vec![("none".into(), "no view".into())]));
    check(can_save && errors.is_empty(), &format!("the current settings are valid while sharing ({errors:?})"));
    for (i, name) in ruya_core::settings::draft::SECTIONS.iter().enumerate() {
        ui.run(move |cx| {
            crate::settings::with_view(cx, |v, cx| {
                v.section = i;
                cx.notify();
            })
        });
        std::thread::sleep(Duration::from_millis(150));
        pause(&format!("settings {name}"));
    }
    check(unsafe { IsWindow(Some(settings_hwnd)).as_bool() }, "every section renders");
    // Hidden apps: each listed app has a named button that stops hiding it (a draft only: not saved).
    let last = ruya_core::settings::draft::SECTIONS.len() - 1;
    ui.run(move |cx| {
        crate::settings::with_view(cx, |v, cx| {
            v.edit(|d| d.add_hidden_app("ruya-selftest-hidden.exe"), cx);
            v.section = last;
            cx.notify();
        })
    });
    let stop_hiding = || ruya_win::windowing::uia::button_names(settings_hwnd).is_ok_and(|n| n.iter().any(|n| n == "Stop hiding"));
    check(wait(stop_hiding, 2000), "Hidden apps: the listed app has a “Stop hiding” button");
    ui.run(|cx| crate::settings::with_view(cx, |v, cx| v.edit(|d| d.remove_hidden_app(0), cx)));
    // A problem disables Save; fixing it enables it again.
    ui.run(|cx| crate::settings::with_view(cx, |v, cx| v.edit(|d| d.set_hotkey("zoom", "Shift+Z"), cx)));
    check(
        probe(&ui).is_some_and(|(ok, e)| !ok && e.iter().any(|(id, m)| id == "zoom" && m == "Add Ctrl, Alt or Win")),
        "Shift alone is refused",
    );
    // Save moves the draw hotkey to a new chord at once, while sharing.
    let fresh = ruya_core::input::HotkeyChord::parse("Ctrl+Alt+F9").expect("a chord");
    check(!ruya_win::input::is_taken(fresh), "Ctrl+Alt+F9 is free to begin with");
    let old_draw = ui.run(|cx| ruya(cx).read(cx).settings.hotkeys.draw.clone());
    ui.run(|cx| {
        crate::settings::with_view(cx, |v, cx| {
            v.edit(
                |d| {
                    d.set_hotkey("zoom", "Ctrl+1");
                    d.set_hotkey("draw", "Ctrl+Alt+F9");
                    d.zoom = 3.0;
                },
                cx,
            )
        })
    });
    check(probe(&ui).is_some_and(|(ok, _)| ok), "fixed, Save is enabled");
    ui.run(|cx| crate::settings::with_window(cx, |v, window, cx| v.press_save(window, cx)));
    check(wait(|| !unsafe { IsWindow(Some(settings_hwnd)).as_bool() }, 2000), "Save closes Settings");
    let saved = ui.run(|cx| ruya(cx).read(cx).settings.clone());
    check(saved.hotkeys.draw == "Ctrl+Alt+F9" && saved.zoom.level == 3.0, "Save applies the settings");
    check(wait(|| ruya_win::input::is_taken(fresh), 2000), "the new draw chord is registered at once");
    check(
        wait(|| !ruya_win::input::is_taken(ruya_core::input::HotkeyChord::parse(&old_draw).expect("a chord")), 2000),
        "the old one is let go",
    );
    ui.run(move |cx| {
        ruya(cx).update(cx, |r, cx| {
            let mut back = r.settings.clone();
            back.hotkeys.draw = old_draw.clone();
            back.zoom.level = 2.0;
            r.save_settings(back, cx);
        })
    });
    check(wait(|| !ruya_win::input::is_taken(fresh), 2000), "and back");

    // --- moving the panel remembers the spot (F1)
    let full = rect(panel);
    let spot = (wa.left + 100, wa.top + 100);
    move_and_drop(panel, spot.0, spot.1);
    let saved = ui.run(|cx| ruya(cx).read(cx).settings.panel_position);
    check(saved == Some(PointI::new(spot.0, spot.1)), &format!("a moved panel saves its spot ({saved:?})"));
    check(wait(|| rect(panel).top_left() == PointI::new(spot.0, spot.1), 2000), "and stays there");

    // --- the strip (F5) and Win+Alt+Q (F6)
    ui.run(|cx| crate::panel::set_mode(PanelMode::Strip, cx)); // ✕ while sharing
    let monitor_right = |h: HWND| unsafe {
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
        mi.rcWork.right
    };
    check(
        wait(|| rect(panel).width < full.width / 3, 2000),
        &format!("✕ while sharing shrinks the panel to the strip ({:?})", rect(panel)),
    );
    check(rect(panel).right() == monitor_right(panel), "the strip is flush with the right edge");
    check(!ui.run(|cx| ruya(cx).read(cx).session.preview_enabled()), "the strip stops the audience preview");
    check(info::foreground() != panel, "the strip left the foreground alone");
    pause("strip");
    let strip = rect(panel);
    move_and_drop(panel, strip.x - 200, strip.y - 120);
    let top = ui.run(|cx| ruya(cx).read(cx).settings.strip_top);
    check(top == Some(strip.y - 120), &format!("a dragged strip saves its height ({top:?})"));
    check(wait(|| rect(panel).right() == monitor_right(panel) && rect(panel).y == strip.y - 120, 2000), "and snaps back to the edge");

    // --- the strip's menu (C#: "Hide Ruya"), and the state toast while the panel is tucked away
    let front = info::foreground();
    ui.run(|cx| crate::menu::open_here(crate::menu::Source::Strip, cx));
    check(wait(|| crate::menu::hwnd().is_some_and(visible), 3000), "the strip's menu opens");
    let rows: Vec<String> = crate::menu::rows().into_iter().map(|(l, _)| l).collect();
    check(rows == ["Hide Ruya"], &format!("it offers Hide Ruya ({rows:?})"));
    check(info::foreground() == front || front.is_invalid(), "the strip's menu left the foreground alone");
    let strip_menu = crate::menu::hwnd().unwrap_or_default();
    ui.run(crate::menu::close);
    check(wait(|| !visible(strip_menu), 2000), "and closes");
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.toggle(StateToggle::Freeze, cx)));
    check(wait(|| crate::osd::hwnd().is_some_and(visible), 3000), "freezing with the panel tucked away shows a toast");
    let toast = crate::osd::hwnd().unwrap_or_default();
    check(excluded(toast), &format!("the toast is kept from the audience (affinity {:#x})", exclusion::affinity(toast)));
    check(info::foreground() == front || front.is_invalid(), "the toast left the foreground alone");
    check(wait(|| !visible(toast), 3000), "and goes by itself");
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.toggle(StateToggle::Freeze, cx)));
    check(wait(|| ui.run(|cx| ruya(cx).read(cx).state()) == PresentationState::Live, 2000), "live again");
    ui.run(crate::panel::toggle);
    check(wait(|| rect(panel).width == full.width, 2000), "Win+Alt+Q opens the strip in full");
    check(rect(panel).top_left() == PointI::new(spot.0, spot.1), "where the panel was");
    ui.run(crate::panel::toggle);
    check(wait(|| rect(panel).width < full.width / 3, 2000), "Win+Alt+Q tucks it back to the strip while sharing");
    ui.run(crate::panel::show);
    check(wait(|| rect(panel).width == full.width, 2000), "the panel opens in full again");

    // --- hiding and showing the panel (F6)
    ui.run(crate::panel::hide);
    check(wait(|| !visible(panel), 2000), "the panel hides");
    let preview_off = ui.run(|cx| !ruya(cx).read(cx).session.preview_enabled());
    check(preview_off, "a hidden panel stops the audience preview");
    ui.run(crate::panel::show);
    check(wait(|| visible(panel), 2000), "the panel shows again");
    check(info::foreground() != panel, "showing it again left the foreground alone");
    ui.run(|cx| crate::panel::set_mode(PanelMode::Strip, cx));
    check(wait(|| rect(panel).width < full.width / 3, 2000), "back to the strip before stopping");

    // --- tiling (A7)
    ui.run(|cx| crate::panel::set_mode(PanelMode::Full, cx)); // the full panel gets previews
    let probes = ProbeWindows::open(&[
        (0x0000AA, RectI::new(wa.left + 60, wa.top + 60, 320, 240)),
        (0x00AA00, RectI::new(wa.left + 420, wa.top + 60, 320, 240)),
    ]);
    check(probes.is_ok(), &format!("two probe windows open ({:?})", probes.as_ref().err()));
    if let Ok(p) = &probes {
        let (a, b) = (p.windows()[0], p.windows()[1]);
        let front = info::foreground();
        check(front != hwnd_of(a) && front != hwnd_of(b), "the probe windows didn't take the foreground");
        ui.run(move |cx| {
            ruya(cx).update(cx, |r, cx| {
                r.toggle_quick(SwitchItem::Window(a), cx);
                r.toggle_quick(SwitchItem::Window(b), cx);
            })
        });
        let button = ui.run(|cx| TilePicks::button(TilePicks::windows(ruya(cx).read(cx).quick.items()).len()));
        check(button == TileButton::Enabled, &format!("two ticked windows offer Tile ({button:?})"));
        ui.run(|cx| ruya(cx).update(cx, |r, cx| r.tile_ticked(cx)));
        let (tiled, line, same_output, chip) = ui.run(move |cx| {
            let r = ruya(cx).read(cx);
            (r.is_tiled_share(), r.sharing_line(), r.session.output_id() == output, r.tiles.windows() == [a, b])
        });
        check(tiled, "Tile shares them side by side");
        check(line.as_deref() == Some("Tiled · 2 windows"), &format!("the sharing line says so ({line:?})"));
        check(same_output, "on the same sharing window");
        check(chip, "the Tiled chip holds them");
        let cells = TileLayout::cells(2, TileLayout::CANVAS, TileLayout::GAP);
        let cells = [cells[0], cells[1]]; // Copy: read again on each try
        let seen = || {
            ui.run(move |cx| {
                ruya(cx).read(cx).preview.as_ref().map(|f| {
                    let at = |c: RectI| {
                        let x = (c.x + c.width / 2) as u64 * f.width as u64 / TileLayout::CANVAS.width as u64;
                        let y = (c.y + c.height / 2) as u64 * f.height as u64 / TileLayout::CANVAS.height as u64;
                        f.pixel(x as u32, y as u32)
                    };
                    [at(cells[0]), at(cells[1])]
                })
            })
        };
        check(
            wait(|| seen() == Some([0xFF0000AA, 0xFF00AA00]), 3000),
            &format!("the audience sees each window in its cell ({:08X?})", seen()),
        );
        // As arranged (A8): the windows where they sit, 1:1; the picture is their union on screen.
        ui.run(|cx| ruya(cx).update(cx, |r, cx| r.set_tile_layout(TileLayoutMode::Arranged, cx)));
        let (arranged, line, canvas) = ui.run(|cx| {
            let r = ruya(cx).read(cx);
            (r.session.is_arranged(), r.sharing_line(), r.session.arrangement().map(|a| a.canvas))
        });
        check(arranged, &format!("As arranged arranges them ({canvas:?})"));
        check(line.as_deref() == Some("Arranged · 2 windows"), &format!("the sharing line says so ({line:?})"));
        let probe = |x: f32| {
            ui.run(move |cx| {
                let r = ruya(cx).read(cx);
                let (f, c) = (r.preview.as_ref()?, r.session.arrangement()?.canvas);
                Some(f.pixel((x * f.width as f32 / c.width as f32) as u32, f.height / 2))
            })
        };
        // Blue on the left of the picture, green on the right, the placeholder's background between.
        let gap = |p: Option<u32>| p.is_some_and(|p| p != 0xFF0000AA && p != 0xFF00AA00);
        check(
            wait(|| probe(160.0) == Some(0xFF0000AA) && probe(520.0) == Some(0xFF00AA00) && gap(probe(340.0)), 3000),
            &format!("each window shows where it sits ({:08X?} {:08X?} {:08X?})", probe(160.0), probe(340.0), probe(520.0)),
        );
        ui.run(|cx| ruya(cx).update(cx, |r, cx| r.set_tile_layout(TileLayoutMode::Grid, cx)));
        check(!ui.run(|cx| ruya(cx).read(cx).session.is_arranged()), "Grid puts them back in cells");
        check(wait(|| seen() == Some([0xFF0000AA, 0xFF00AA00]), 3000), "in their cells again");
        let frames = || {
            let raw = ui.run(|cx| {
                let r = ruya(cx).read(cx);
                [0, 1].map(|i| r.tile_overlays(i).frame.map_or(0, |f| f.0))
            });
            raw.map(|h| HWND(h as *mut _))
        };
        check(wait(|| frames().iter().all(|h| visible(*h)) && frames()[0] != frames()[1], 2000), "each tiled window gets its own frame");
        ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.toggle_quick(SwitchItem::Window(b), cx)));
        check(wait(|| !visible(frames()[1]), 2000), "unticking one takes its frame away");
        let (tiled, target, same_output) = ui.run(move |cx| {
            let r = ruya(cx).read(cx);
            (r.is_tiled_share(), r.session.target().and_then(|t| t.hwnd()), r.session.output_id() == output)
        });
        check(!tiled && target == Some(a), &format!("unticking one shares the other alone ({target:?})"));
        check(same_output, "still on the same sharing window");
        // Add front app (A9), as its hotkey does with the window in front.
        ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.add_front_app(b, true, cx)));
        let (target, ticked) = ui.run(move |cx| {
            let r = ruya(cx).read(cx);
            (r.session.target().cloned(), r.quick.contains(&SwitchItem::Window(b)))
        });
        let windows: Vec<_> = match &target {
            Some(ruya_session::CaptureTarget::Tiled(t)) => t.windows().iter().map(|w| w.hwnd).collect(),
            _ => Vec::new(),
        };
        check(windows == [a, b] && ticked, &format!("Add front app tiles it with the shared window, ticked ({windows:?})"));
        ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.add_front_app(b, true, cx)));
        let notice = ui.run(|cx| ruya(cx).read(cx).notice.clone().map(|n| n.text));
        check(notice.as_deref() == Some("Already in the share"), &format!("a second time says it is in already ({notice:?})"));
        ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.toggle_quick(SwitchItem::Window(b), cx)));
        check(ui.run(move |cx| ruya(cx).read(cx).session.target().and_then(|t| t.hwnd())) == Some(a), "unticked: alone again");
        // Follow app ⚓ (A10): back to a fixed region over the same area, then following the window again.
        let area = ui.run(|cx| ruya(cx).read(cx).session.target_screen_rect());
        ui.run(|cx| ruya(cx).update(cx, |r, cx| r.toggle_follow_app(cx)));
        let now = ui.run(|cx| ruya(cx).read(cx).session.target().cloned());
        check(
            matches!(&now, Some(ruya_session::CaptureTarget::Region(t)) if Some(t.region) == area),
            &format!("⚓ off: a fixed region over the same area ({now:?})"),
        );
        ui.run(|cx| ruya(cx).update(cx, |r, cx| r.toggle_follow_app(cx)));
        let (follows, same_output) = ui.run(move |cx| {
            let r = ruya(cx).read(cx);
            (r.session.target().and_then(|t| t.hwnd()), r.session.output_id() == output)
        });
        check(follows == Some(a) && same_output, &format!("⚓ on: it follows the window again, same output ({follows:?})"));
        ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.toggle_quick(SwitchItem::Window(a), cx)));
        // Down to one window, Ruya switches to it and brings it to the front (C#: a chip does);
        // Windows lets it once the presenter has been idle past the foreground lock (200 s).
        let fg = info::foreground();
        check(
            fg == before || before.is_invalid() || fg == ruya_win::windowing::enumerator::hwnd(a),
            &format!("tiling left the foreground alone, but for the window it switched to (now {})", info::class_name(fg)),
        );
    }
    drop(probes);
    ui.run(|cx| crate::panel::set_mode(PanelMode::Strip, cx));
    check(wait(|| rect(panel).width < full.width / 3, 2000), "back to the strip");

    // --- stopping
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.stop(cx)));
    check(!ui.run(|cx| ruya(cx).read(cx).is_sharing()), "Stop sharing stops");
    check(wait(|| !visible(frame), 2000), "the frame goes with it");
    check(wait(|| !unsafe { IsWindow(Some(out)).as_bool() }, 3000), "the sharing window is gone");
    check(wait(|| rect(panel).width == idle_width, 3000), &format!("stopping reopens the full panel, idle ({:?})", rect(panel)));
    check(
        wait(|| height(panel) < sharing_height, 3000),
        &format!("the panel drops its sharing rows ({sharing_height} → {})", height(panel)),
    );
    ui.run(crate::panel::toggle);
    check(wait(|| !visible(panel), 2000), "Win+Alt+Q hides the idle panel");
    ui.run(crate::panel::toggle);
    check(wait(|| visible(panel), 2000), "and shows it again");
    check(info::foreground() == before || before.is_invalid(), "the foreground window is unchanged");

    if input {
        crate::selftest_input::run(&ui, &mut check);
    }
    println!("RESULT: {}", if fails == 0 { "ALL PASS".to_string() } else { format!("{fails} FAIL") });
    if let Some(t) = crate::tray() {
        t.remove();
    }
    std::process::exit(if fails == 0 { 0 } else { 1 });
}

/// DWM rounds the window (`DWMWA_WINDOW_CORNER_PREFERENCE` = round).
fn round_corners(h: HWND) -> bool {
    use windows::Win32::Graphics::Dwm::{
        DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmGetWindowAttribute,
    };
    let mut v = DWM_WINDOW_CORNER_PREFERENCE(0);
    let ok = unsafe { DwmGetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &mut v as *mut _ as *mut _, 4) }.is_ok();
    ok && v == DWMWCP_ROUND
}

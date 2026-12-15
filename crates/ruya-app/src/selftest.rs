//! `Ruya --self-test`: starts the app, drives it the way the panel's buttons do (through the
//! model, never with injected input), checks the windows it makes, prints PASS/FAIL lines and
//! exits. It never takes the foreground, so it is safe to run while someone is typing; the
//! pickers and the tray menu, which do, are left to `make test-input`.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use ruya_core::geometry::RectI;
use ruya_core::presentation::PresentationState;
use ruya_core::scenes::SwitchItem;
use ruya_session::Backend as _;
use ruya_win::windowing::{exclusion, info, presenter};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::model::ruya;

type Job = Box<dyn FnOnce(&mut App) + Send>;

/// Runs `f` on the UI thread and waits for its answer.
struct Ui(async_channel::Sender<Job>);

impl Ui {
    fn run<R: Send + 'static>(&self, f: impl FnOnce(&mut App) -> R + Send + 'static) -> R {
        let (tx, rx) = mpsc::channel();
        self.0
            .send_blocking(Box::new(move |cx| {
                let _ = tx.send(f(cx));
            }))
            .expect("UI thread gone");
        rx.recv_timeout(Duration::from_secs(20)).expect("UI thread answers")
    }
}

pub fn start(demo: bool, cx: &mut App) {
    let (tx, rx) = async_channel::unbounded::<Job>();
    cx.spawn(async move |cx| {
        while let Ok(job) = rx.recv().await {
            cx.update(job);
        }
    })
    .detach();
    std::thread::spawn(move || run(demo, Ui(tx)));
}

fn visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() }
}

fn wait(what: impl Fn() -> bool, ms: u64) -> bool {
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

fn height(h: HWND) -> i32 {
    let r = info::rect(h);
    r.bottom - r.top
}

fn run(demo: bool, ui: Ui) {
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
    let r = info::rect(panel);
    let mut wa = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    check(r.right <= wa.right && r.bottom <= wa.bottom && r.right > wa.right - 500, "panel sits bottom-right in the work area");
    check(crate::tray().is_some(), "tray icon created");
    let log_ok = std::fs::read_dir(crate::logging::log_dir()).map(|d| d.count() > 0).unwrap_or(false);
    check(log_ok, "log file written");
    let idle_height = height(panel);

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
    check(!out.is_invalid() && visible(out), "the Sharing Region window exists");
    check(
        wait(|| height(panel) > idle_height, 3000),
        &format!("the panel grows for the sharing controls ({idle_height} → {})", height(panel)),
    );
    let preview = wait(|| ui.run(|cx| ruya(cx).read(cx).preview_seq) > 0, 3000);
    check(preview, "the panel gets audience previews");
    check(info::foreground() == before || before.is_invalid(), "starting a share left the foreground alone");

    // --- presentation states (A3)
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.set_state(PresentationState::Frozen, cx)));
    check(ui.run(|cx| ruya(cx).read(cx).state()) == PresentationState::Frozen, "Frozen");
    let tip = ui.run(|cx| crate::tray::tooltip(ruya(cx).read(cx)));
    check(tip == "Ruya – Frozen", &format!("the tray tooltip follows ({tip:?})"));
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.set_state(PresentationState::Live, cx)));
    check(ui.run(|cx| ruya(cx).read(cx).state()) == PresentationState::Live, "back to Live");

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

    // --- hiding and showing the panel (F6)
    ui.run(crate::panel::hide);
    check(wait(|| !visible(panel), 2000), "the panel hides");
    let preview_off = ui.run(|cx| !ruya(cx).read(cx).session.preview_enabled());
    check(preview_off, "a hidden panel stops the audience preview");
    ui.run(crate::panel::show);
    check(wait(|| visible(panel), 2000), "the panel shows again");
    check(info::foreground() != panel, "showing it again left the foreground alone");

    // --- stopping
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.stop(cx)));
    check(!ui.run(|cx| ruya(cx).read(cx).is_sharing()), "Stop sharing stops");
    check(wait(|| !unsafe { IsWindow(Some(out)).as_bool() }, 3000), "the Sharing Region window is gone");
    check(wait(|| height(panel) == idle_height, 3000), "the panel shrinks back");
    check(info::foreground() == before || before.is_invalid(), "the foreground window is unchanged");

    println!("RESULT: {}", if fails == 0 { "ALL PASS".to_string() } else { format!("{fails} FAIL") });
    if let Some(t) = crate::tray() {
        t.remove();
    }
    std::process::exit(if fails == 0 { 0 } else { 1 });
}

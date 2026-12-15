//! The control panel (M0: a "hello" panel). Never takes focus, topmost, excluded from capture.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::*;
use ruya_win::windowing::{exclusion, info, presenter};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::args::Args;

const SIZE: (f32, f32) = (320.0, 120.0);
/// Gap between the panel and the work area's edges, in DIPs.
const MARGIN: f32 = 16.0;

static PANEL: AtomicIsize = AtomicIsize::new(0);

pub fn hwnd() -> Option<HWND> {
    let h = PANEL.load(Ordering::SeqCst);
    (h != 0).then_some(HWND(h as *mut _))
}

struct Panel;

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_3()
            .gap_2()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(Label::new("Ruya").text_lg())
            .child(Label::new(format!("v{} · nothing shared yet", env!("CARGO_PKG_VERSION"))).text_sm())
            .child(h_flex().justify_end().child(Button::new("quit").ghost().label("Quit").on_click(|_, _, cx| crate::quit(cx))))
    }
}

pub fn open(args: Args, cx: &mut App) {
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        focus: false,
        show: true,
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(SIZE.0), px(SIZE.1))))),
        ..Default::default()
    };
    let demo = args.demo;
    let opened = gpui_kit::open_window(options, cx, move |window, cx| {
        if let Some(h) = crate::hwnd::hwnd_of(window) {
            PANEL.store(h.0 as isize, Ordering::SeqCst);
            if let Err(e) = presenter::make_non_activating(h) {
                tracing::error!("panel stays activating: {e}");
            }
            if !demo && let Err(e) = exclusion::exclude(h) {
                tracing::error!("panel not excluded from capture: {e}");
            }
            place_bottom_right(h, window.scale_factor());
            tracing::info!(panel = %info::describe(h), "panel open");
        }
        cx.new(|cx| {
            cx.observe_window_appearance(window, |_, window, cx| {
                gpui_kit::component::theme::Theme::sync_system_appearance(Some(window), cx);
            })
            .detach();
            Panel
        })
    });
    cx.spawn(async move |_| {
        if let Err(e) = opened.await {
            tracing::error!("panel window failed: {e:#}");
        }
    })
    .detach();
    if args.self_test {
        std::thread::spawn(move || self_test(demo));
    }
}

/// First-run place (C#: `PanelPlacement`): bottom-right of the primary work area.
fn place_bottom_right(h: HWND, scale: f32) {
    let mut wa = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let r = info::rect(h);
        let (w, hh) = (r.right - r.left, r.bottom - r.top);
        let m = (MARGIN * scale) as i32;
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), wa.right - w - m, wa.bottom - hh - m, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

pub fn toggle(_: &mut App) {
    let Some(h) = hwnd() else { return };
    unsafe {
        let visible = IsWindowVisible(h).as_bool();
        let _ = ShowWindow(h, if visible { SW_HIDE } else { SW_SHOWNOACTIVATE });
    }
}

/// `Ruya --self-test`: the M0 exit check. Prints PASS/FAIL lines and exits.
fn self_test(demo: bool) {
    let mut fails = 0;
    let mut check = |ok: bool, what: &str| {
        println!("{} {what}", if ok { "PASS" } else { "FAIL" });
        tracing::info!(ok, "self-test: {what}");
        fails += usize::from(!ok);
    };
    let before = info::foreground();
    let t = Instant::now();
    while hwnd().is_none_or(|h| unsafe { !IsWindowVisible(h).as_bool() }) && t.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(500));
    let h = hwnd().unwrap_or_default();
    check(unsafe { IsWindowVisible(h).as_bool() }, "panel window is shown");
    check(presenter::is_non_activating(h), "panel is non-activating");
    check(info::foreground() != h, "showing the panel left the foreground alone");
    check(info::foreground() == before || before.is_invalid(), "the foreground window is unchanged");
    let affinity = exclusion::affinity(h);
    check(
        if demo { affinity == 0 } else { affinity == exclusion::EXCLUDED },
        &format!("capture exclusion as expected (affinity {affinity:#x}, demo {demo})"),
    );
    let r = info::rect(h);
    let mut wa = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    check(r.right <= wa.right && r.bottom <= wa.bottom && r.right > wa.right - 200, "panel sits bottom-right in the work area");
    check(crate::tray().is_some(), "tray icon created");
    let log_ok = std::fs::read_dir(crate::logging::log_dir()).map(|d| d.count() > 0).unwrap_or(false);
    check(log_ok, "log file written");
    println!("RESULT: {}", if fails == 0 { "ALL PASS".to_string() } else { format!("{fails} FAIL") });
    if let Some(t) = crate::tray() {
        t.remove();
    }
    std::process::exit(if fails == 0 { 0 } else { 1 });
}

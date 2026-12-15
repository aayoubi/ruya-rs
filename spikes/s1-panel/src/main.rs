//! Spikes S1 (non-activating panel), S2 (capture exclusion) and S3 (separate popup window).
//!
//! Run:   s1-panel.exe --auto           self-test: clicks the panel with SendInput and reports PASS/FAIL
//!        s1-panel.exe                  manual: click the buttons while typing in Notepad
//! Baselines (the self-test must FAIL with these, proving it detects the problem):
//!        s1-panel.exe --auto --activate     GPUI's default activation
//!        s1-panel.exe --auto --no-exclude   no capture exclusion
//!
//! Log: %TEMP%\ruya-spikes\s1-panel.log (and stdout).

mod win;

use std::io::Write as _;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::v_flex;
use gpui_kit::*;
use windows::Win32::Foundation::HWND;

const MAGENTA: u32 = 0xFF00FF;
const PANEL_W: f32 = 320.0;
const PANEL_H: f32 = 220.0;
const PAD: f32 = 12.0;
const ROW_H: f32 = 36.0;
const GAP: f32 = 8.0;

static PANEL: AtomicIsize = AtomicIsize::new(0);
static POPUP: AtomicIsize = AtomicIsize::new(0);
static CLICKS: AtomicU32 = AtomicU32::new(0);
static POPUP_CLICKS: AtomicU32 = AtomicU32::new(0);
static ACTIVATE: AtomicBool = AtomicBool::new(false);
static NO_EXCLUDE: AtomicBool = AtomicBool::new(false);

fn log(msg: impl AsRef<str>) {
    let msg = msg.as_ref();
    println!("{msg}");
    let dir = std::env::temp_dir().join("ruya-spikes");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("s1-panel.log")) {
        let _ = writeln!(f, "{msg}");
    }
}

fn hwnd(a: &AtomicIsize) -> HWND {
    HWND(a.load(Ordering::SeqCst) as *mut _)
}

struct Panel;

impl Render for Panel {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let clicks = CLICKS.load(Ordering::SeqCst);
        v_flex()
            .size_full()
            .bg(rgb(MAGENTA))
            .p(px(PAD))
            .gap(px(GAP))
            .child(
                Button::new("count")
                    .primary()
                    .h(px(ROW_H))
                    .w_full()
                    .label(format!("Click me ({clicks})"))
                    .on_click(|_, window, cx| {
                        let n = CLICKS.fetch_add(1, Ordering::SeqCst) + 1;
                        log(format!(
                            "click #{n}: panel active = {}, foreground = {}",
                            window.is_window_active(),
                            win::describe(win::foreground())
                        ));
                        window.refresh();
                        let _ = cx;
                    }),
            )
            .child(
                Button::new("open")
                    .h(px(ROW_H))
                    .w_full()
                    .label("Open list")
                    .on_click(|_, _, cx| open_popup(cx)),
            )
            .child(
                Button::new("hover")
                    .h(px(ROW_H))
                    .w_full()
                    .label("Hover for a tooltip")
                    .tooltip("Win+Alt+S"),
            )
            .child(Label::new(format!(
                "active: {}  clicks: {clicks}",
                window.is_window_active()
            )))
    }
}

struct Popup;

impl Render for Popup {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .bg(rgb(MAGENTA))
            .p(px(PAD))
            .gap(px(GAP))
            .child(Button::new("row").h(px(ROW_H)).w_full().label("Notepad").on_click(|_, _, _| {
                POPUP_CLICKS.fetch_add(1, Ordering::SeqCst);
                log(format!("popup row clicked, foreground = {}", win::describe(win::foreground())));
            }))
            .child(Label::new("Window list (separate window)"))
    }
}

fn popup_options() -> WindowOptions {
    WindowOptions {
        kind: WindowKind::PopUp,
        focus: false,
        show: true,
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.), px(0.)),
            size(px(260.), px(140.)),
        ))),
        ..Default::default()
    }
}

fn open_popup(cx: &mut App) {
    if POPUP.load(Ordering::SeqCst) != 0 {
        return;
    }
    gpui_kit::open_window(popup_options(), cx, |window, cx| {
        if let Some(h) = win::hwnd_of(window) {
            POPUP.store(h.0 as isize, Ordering::SeqCst);
            if !ACTIVATE.load(Ordering::SeqCst) {
                win::make_non_activating(h);
            }
            // Deliberately NOT excluded here: the process-wide net must catch it.
            let p = win::rect(hwnd(&PANEL));
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::*;
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), p.right + 8, p.top, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE);
            }
            log(format!("popup opened: {}", win::describe(h)));
        }
        cx.new(|_| Popup)
    })
    .detach();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let auto = args.iter().any(|a| a == "--auto");
    ACTIVATE.store(args.iter().any(|a| a == "--activate"), Ordering::SeqCst);
    NO_EXCLUDE.store(args.iter().any(|a| a == "--no-exclude"), Ordering::SeqCst);
    log(format!(
        "--- s1-panel start: auto={auto} activate={} no_exclude={}",
        ACTIVATE.load(Ordering::SeqCst),
        NO_EXCLUDE.load(Ordering::SeqCst)
    ));

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            if !NO_EXCLUDE.load(Ordering::SeqCst) {
                log(format!("exclusion net installed: {}", win::install_exclusion_net()));
            }
            let options = WindowOptions {
                kind: WindowKind::PopUp,
                focus: false,
                show: true,
                titlebar: None,
                is_resizable: false,
                is_minimizable: false,
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(PANEL_W), px(PANEL_H)),
                    cx,
                ))),
                ..Default::default()
            };
            log("opening panel");
            let opened = ();
            let task = gpui_kit::open_window(options, cx, |window, cx| {
                log(format!("panel build: hwnd = {:?}", win::hwnd_of(window).map(|h| h.0 as usize)));
                if let Some(h) = win::hwnd_of(window) {
                    PANEL.store(h.0 as isize, Ordering::SeqCst);
                    if !ACTIVATE.load(Ordering::SeqCst) {
                        win::make_non_activating(h);
                    }
                    if !NO_EXCLUDE.load(Ordering::SeqCst) {
                        log(format!("panel excluded: {}", win::exclude(h)));
                    }
                    win::make_topmost(h);
                    log(format!("panel opened: {}", win::describe(h)));
                }
                cx.new(|_| Panel)
            });
            let _ = opened;
            cx.spawn(async move |_| match task.await {
                Ok(_) => log("panel open task: ok"),
                Err(e) => log(format!("panel open task: ERROR {e:#}")),
            })
            .detach();

            if auto {
                std::thread::spawn(self_test);
            }
        });
}

// ---------------------------------------------------------------- self-test

fn click_at(x: i32, y: i32) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;
    unsafe {
        let _ = SetCursorPos(x, y);
        std::thread::sleep(Duration::from_millis(150));
        let mk = |flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, ..Default::default() } },
        };
        SendInput(&[mk(MOUSEEVENTF_LEFTDOWN), mk(MOUSEEVENTF_LEFTUP)], size_of::<INPUT>() as i32);
    }
}

/// Screen point (physical px) at the centre of button row `row` of the panel.
fn row_center(row: usize) -> (i32, i32) {
    let h = hwnd(&PANEL);
    let r = win::rect(h);
    let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(h) } as f32 / 96.0;
    let y = PAD + ROW_H / 2.0 + row as f32 * (ROW_H + GAP);
    ((r.left + r.right) / 2, r.top + (y * scale).round() as i32)
}

fn self_test() {
    let mut fails: Vec<String> = Vec::new();
    let mut check = |ok: bool, what: String| {
        log(format!("{} {what}", if ok { "PASS" } else { "FAIL" }));
        if !ok {
            fails.push(what);
        }
    };

    for _ in 0..150 {
        if PANEL.load(Ordering::SeqCst) != 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(1000));
    let panel = hwnd(&PANEL);
    check(!panel.is_invalid(), "panel window exists".into());
    if panel.is_invalid() {
        std::process::exit(2);
    }
    let fg0 = win::foreground();
    log(format!("foreground before: {}", win::describe(fg0)));
    check(fg0 != panel, "S1 opening the panel did not take the foreground".into());

    // S2: the panel is absent from a screen grab.
    let share = win::screen_color_share(win::rect(panel), MAGENTA);
    log(format!("panel affinity = {:#x}, magenta share in screen grab = {share:.2}", win::affinity(panel)));
    check(share < 0.05, format!("S2 panel absent from screen capture (magenta share {share:.2})"));

    // S1: clicking a button runs its handler without activating the panel.
    click_at(row_center(0).0, row_center(0).1);
    std::thread::sleep(Duration::from_millis(600));
    let fg1 = win::foreground();
    check(CLICKS.load(Ordering::SeqCst) == 1, format!("S1 click reached the button (clicks = {})", CLICKS.load(Ordering::SeqCst)));
    check(fg1 == fg0, format!("S1 foreground unchanged after click (now {})", win::describe(fg1)));

    // S3: a second GPUI window opens beside the panel, without focus, excluded by the net.
    click_at(row_center(1).0, row_center(1).1);
    std::thread::sleep(Duration::from_millis(1500));
    let popup = hwnd(&POPUP);
    check(!popup.is_invalid(), "S3 popup window opened".into());
    if !popup.is_invalid() {
        let fg2 = win::foreground();
        check(fg2 == fg0, format!("S3 foreground unchanged after opening popup (now {})", win::describe(fg2)));
        let pr = win::rect(popup);
        let r = win::rect(panel);
        check(pr.left >= r.right && pr.top == r.top, format!("S3 popup placed beside panel in physical px ({},{})", pr.left, pr.top));
        check(win::affinity(popup) == 0x11, format!("S2 popup excluded by the process-wide net (affinity {:#x})", win::affinity(popup)));
        let share = win::screen_color_share(pr, MAGENTA);
        check(share < 0.05, format!("S2 popup absent from screen capture (magenta share {share:.2})"));
        let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(popup) } as f32 / 96.0;
        let (x, y) = ((pr.left + pr.right) / 2, pr.top + ((PAD + ROW_H / 2.0) * scale).round() as i32);
        click_at(x, y);
        std::thread::sleep(Duration::from_millis(500));
        check(POPUP_CLICKS.load(Ordering::SeqCst) == 1, "S3 click reached the popup's button".into());
        check(win::foreground() == fg0, "S3 clicking inside the popup keeps the foreground".into());
    }

    // Hover the tooltip button; report which windows exist (is the tooltip a separate HWND?).
    let (x, y) = row_center(2);
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetCursorPos(x, y);
    }
    std::thread::sleep(Duration::from_millis(1500));
    for h in win::own_windows() {
        log(format!("own window {} affinity {:#x}", win::describe(h), win::affinity(h)));
    }

    log(if fails.is_empty() { "RESULT: ALL PASS".to_string() } else { format!("RESULT: {} FAIL", fails.len()) });
    std::process::exit(if fails.is_empty() { 0 } else { 1 });
}

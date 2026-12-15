//! Spike S4: the colour picker's focus exception, plus the open points of S1 and S3.
//!
//! - S4: the panel never takes focus, but the colour picker does while it is open (the hex box
//!   needs keys), and gives the keyboard back to the presented app when it closes by Enter or
//!   Escape. Closed by a click elsewhere, it leaves the keyboard where that click put it.
//! - S3: a non-activating popup (the window list) closes on a click outside it and the panel,
//!   seen by a low-level mouse hook, because it never gets a "deactivated" to react to.
//! - S1: tooltips show on the never-active panel; typing in the presented app goes on after
//!   panel clicks.
//!
//! The "presented app" is an EDIT window of our own (standing in for PowerPoint), so the test
//! types only into it.
//!
//! Run:  s4-picker.exe --auto     self-test with real clicks and keys (~20 s; leave the mouse alone)
//!       add --no-take: baseline, the picker doesn't take the keyboard (hex checks must fail)
//!       s4-picker.exe            manual
//! Log: %TEMP%\ruya-spikes\s4-picker.log (and stdout).

#[path = "../../s1-panel/src/win.rs"]
#[allow(dead_code)]
mod win;

use std::io::Write as _;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

const PANEL_X: i32 = 120;
const PANEL_Y: i32 = 120;
const PANEL_W: f32 = 300.0;
const PANEL_H: f32 = 240.0;
const PAD: f32 = 10.0;
const ROW: f32 = 32.0;
const GAP: f32 = 8.0;

static PANEL: AtomicIsize = AtomicIsize::new(0);
static PICKER: AtomicIsize = AtomicIsize::new(0);
static LIST: AtomicIsize = AtomicIsize::new(0);
/// The window that had the keyboard when the picker took it.
static BEFORE: AtomicIsize = AtomicIsize::new(0);
static COLOR: AtomicU32 = AtomicU32::new(0xE5484D);
static TIPS: AtomicU32 = AtomicU32::new(0);
static LIST_PICKS: AtomicU32 = AtomicU32::new(0);
static AUTO: AtomicBool = AtomicBool::new(false);

fn log(msg: impl AsRef<str>) {
    let msg = msg.as_ref();
    println!("{msg}");
    let dir = std::env::temp_dir().join("ruya-spikes");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("s4-picker.log")) {
        let _ = writeln!(f, "{msg}");
    }
}

fn h(a: &AtomicIsize) -> HWND {
    HWND(a.load(Ordering::SeqCst) as *mut _)
}

fn visible(hwnd: HWND) -> bool {
    !hwnd.is_invalid() && unsafe { IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool() }
}

fn contains(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

// ---------------------------------------------------------------- panel

struct Panel;

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = COLOR.load(Ordering::SeqCst);
        v_flex()
            .size_full()
            .p(px(PAD))
            .gap(px(GAP))
            .bg(cx.theme().background)
            .child(
                h_flex().h(px(ROW)).gap_2().child(div().size(px(22.)).rounded_full().bg(rgb(c))).child(
                    Button::new("ball").h(px(ROW)).flex_1().label("Colour…").on_click(|_, _, cx| open_picker(cx)),
                ),
            )
            .child(Button::new("list").h(px(ROW)).w_full().label("Windows…").on_click(|_, _, cx| open_list(cx)))
            .child(
                div()
                    .id("tip")
                    .h(px(ROW))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child("Hover me (tooltip)")
                    .tooltip(|window, cx| {
                        TIPS.fetch_add(1, Ordering::SeqCst);
                        Tooltip::new("Live: the audience sees this region as it changes").build(window, cx)
                    }),
            )
            .child(Label::new(format!("colour #{c:06X}")))
    }
}

// ---------------------------------------------------------------- colour picker (takes the keyboard)

struct Picker {
    input: Entity<InputState>,
    closed: bool,
    _subs: Vec<Subscription>,
}

impl Picker {
    /// `give_back`: return the keyboard to the window that had it (Enter, Escape). After a click
    /// elsewhere the keyboard is already where the presenter wants it.
    fn close(&mut self, give_back: bool, why: &str, window: &mut Window) {
        if self.closed {
            return;
        }
        self.closed = true;
        let before = h(&BEFORE);
        let gave = give_back && unsafe { IsWindow(Some(before)).as_bool() && SetForegroundWindow(before).as_bool() };
        log(format!("picker closed ({why}); keyboard given back: {gave}"));
        window.remove_window();
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_3()
            .gap_2()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            // Capture phase: before the input's own Escape binding.
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close(true, "Escape", window);
                }
            }))
            .child(Label::new("Hex colour"))
            .child(Input::new(&self.input))
    }
}

fn open_picker(cx: &mut App) {
    if visible(h(&PICKER)) {
        return;
    }
    // The panel never activates, so the foreground window is still the presented app.
    BEFORE.store(win::foreground().0 as isize, Ordering::SeqCst);
    let pr = win::rect(h(&PANEL));
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        focus: true,
        show: true,
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(240.), px(110.))))),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        if let Some(hwnd) = win::hwnd_of(window) {
            PICKER.store(hwnd.0 as isize, Ordering::SeqCst);
            win::exclude(hwnd);
            unsafe {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), pr.right + 8, pr.top, 0, 0, SWP_NOSIZE);
            }
            // Allowed: the presenter just clicked our panel. Never `activate_window()` (Alt injection).
            let ok = !std::env::args().any(|a| a == "--no-take") && unsafe { SetForegroundWindow(hwnd).as_bool() };
            log(format!("picker opened; took the keyboard: {ok}"));
        }
        cx.new(|cx| {
            let hex = format!("{:06X}", COLOR.load(Ordering::SeqCst));
            let input = cx.new(|cx| InputState::new(window, cx).default_value(hex));
            input.update(cx, |s, cx| s.focus(window, cx));
            let enter = cx.subscribe_in(&input, window, |this: &mut Picker, input, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    let text = input.read(cx).value().trim().trim_start_matches('#').to_string();
                    match u32::from_str_radix(&text, 16) {
                        Ok(v) if text.len() == 6 => {
                            COLOR.store(v, Ordering::SeqCst);
                            log(format!("colour set to #{v:06X}"));
                        }
                        _ => log(format!("ignored hex {text:?}")),
                    }
                    cx.refresh_windows();
                    this.close(true, "Enter", window);
                }
            });
            let deact = cx.observe_window_activation(window, |this: &mut Picker, window, _| {
                if !window.is_window_active() {
                    this.close(false, "lost activation", window);
                }
            });
            Picker { input, closed: false, _subs: vec![enter, deact] }
        })
    })
    .detach();
}

// ---------------------------------------------------------------- window list (never takes focus)

struct List;

impl Render for List {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_2()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .children(["PowerPoint", "Edge", "Notepad"].iter().enumerate().map(|(i, name)| {
                Button::new(("item", i)).ghost().h(px(ROW)).w_full().label(*name).on_click(move |_, _, _| {
                    let n = LIST_PICKS.fetch_add(1, Ordering::SeqCst) + 1;
                    log(format!("list item ticked: {name} (#{n})"));
                })
            }))
    }
}

fn open_list(cx: &mut App) {
    if visible(h(&LIST)) {
        return;
    }
    let pr = win::rect(h(&PANEL));
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        focus: false,
        show: true,
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(PANEL_W), px(3.0 * ROW + 20.0))))),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        if let Some(hwnd) = win::hwnd_of(window) {
            LIST.store(hwnd.0 as isize, Ordering::SeqCst);
            win::make_non_activating(hwnd);
            win::exclude(hwnd);
            unsafe {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), pr.left, pr.bottom + 8, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
            }
            log("list opened");
        }
        cx.new(|_| List)
    })
    .detach();
}

/// The list never becomes active, so it can't close on deactivation. A low-level mouse hook (on
/// the platform thread in Ruya) sees every press; one outside the list and the panel closes it.
fn start_outside_click_watch() {
    unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if code >= 0 && matches!(wp.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
            let p = unsafe { (*(lp.0 as *const MSLLHOOKSTRUCT)).pt };
            let list = h(&LIST);
            if visible(list) && !contains(&win::rect(list), p) && !contains(&win::rect(h(&PANEL)), p) {
                // Post, return at once (hooks must be quick).
                unsafe {
                    let _ = PostMessageW(Some(list), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
        unsafe { CallNextHookEx(None, code, wp, lp) }
    }
    std::thread::spawn(|| unsafe {
        let _hook = SetWindowsHookExW(WH_MOUSE_LL, Some(hook), None, 0).expect("mouse hook");
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
    });
}

// ---------------------------------------------------------------- app

fn main() {
    let auto = std::env::args().any(|a| a == "--auto");
    AUTO.store(auto, Ordering::SeqCst);
    log(format!("--- s4-picker start: auto={auto}"));
    start_outside_click_watch();
    let app = if auto { Some(presented_app()) } else { None };

    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::component::theme::Theme::sync_system_appearance(None, cx);
        if !auto {
            win::install_exclusion_net(); // --auto leaves the panel capturable, to see its tooltip
        }
        let options = WindowOptions {
            kind: WindowKind::PopUp,
            focus: false,
            show: true,
            titlebar: None,
            is_resizable: false,
            is_minimizable: false,
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(PANEL_W), px(PANEL_H))))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            if let Some(hwnd) = win::hwnd_of(window) {
                PANEL.store(hwnd.0 as isize, Ordering::SeqCst);
                win::make_non_activating(hwnd);
                unsafe {
                    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), PANEL_X, PANEL_Y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
            cx.new(|_| Panel)
        })
        .detach();
        if let Some(app) = app {
            let app = app.0 as isize;
            std::thread::spawn(move || self_test(HWND(app as *mut _)));
        }
    });
}

// ---------------------------------------------------------------- self-test

/// The presented app: a plain EDIT window on its own thread (stands in for PowerPoint).
fn presented_app() -> HWND {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        use windows::core::w;
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            w!("EDIT"),
            w!(""),
            WS_POPUP | WS_BORDER | WS_VISIBLE | WINDOW_STYLE(0x0004), // ES_MULTILINE
            700,
            300,
            520,
            300,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        tx.send(hwnd.0 as isize).unwrap();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
    HWND(rx.recv().unwrap() as *mut _)
}

fn wait(cond: impl Fn() -> bool, ms: u64) -> bool {
    let t = Instant::now();
    while !cond() && t.elapsed() < Duration::from_millis(ms) {
        std::thread::sleep(Duration::from_millis(20));
    }
    cond()
}

fn move_to(x: i32, y: i32) {
    unsafe {
        let _ = SetCursorPos(x, y);
    }
}

fn click_at(x: i32, y: i32) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    move_to(x, y);
    std::thread::sleep(Duration::from_millis(150));
    let mk = |f| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: f, ..Default::default() } } };
    unsafe { SendInput(&[mk(MOUSEEVENTF_LEFTDOWN), mk(MOUSEEVENTF_LEFTUP)], size_of::<INPUT>() as i32) };
    std::thread::sleep(Duration::from_millis(250));
}

fn press(vks: &[u16]) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    for &vk in vks {
        let mk = |up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
        };
        unsafe { SendInput(&[mk(false), mk(true)], size_of::<INPUT>() as i32) };
        std::thread::sleep(Duration::from_millis(40));
    }
    std::thread::sleep(Duration::from_millis(250));
}

fn chord(modifier: u16, vk: u16) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let mk = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
    };
    unsafe { SendInput(&[mk(modifier, false), mk(vk, false), mk(vk, true), mk(modifier, true)], size_of::<INPUT>() as i32) };
    std::thread::sleep(Duration::from_millis(150));
}

/// Samples of the screen inside `r` (a 16×16 grid), as a screen grab sees them.
fn grab(r: RECT) -> Vec<u32> {
    use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    let mut v = Vec::new();
    unsafe {
        let dc = GetDC(None);
        for iy in 0..16 {
            for ix in 0..16 {
                v.push(GetPixel(dc, r.left + (r.right - r.left) * ix / 16, r.top + (r.bottom - r.top) * iy / 16).0);
            }
        }
        ReleaseDC(None, dc);
    }
    v
}

fn self_test(app: HWND) {
    let mut fails = Vec::<String>::new();
    let mut check = |ok: bool, what: String| {
        log(format!("{} {what}", if ok { "PASS" } else { "FAIL" }));
        if !ok {
            fails.push(what);
        }
    };
    let text = || win::window_text(app);
    let ready = wait(|| visible(h(&PANEL)), 15000);
    check(ready, "panel open".into());
    if !ready {
        std::process::exit(2);
    }
    std::thread::sleep(Duration::from_millis(700));
    let panel = h(&PANEL);
    let pr = win::rect(panel);
    let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(panel) } as f32 / 96.0;
    let row_y = |i: f32| pr.top + ((PAD + i * (ROW + GAP) + ROW / 2.0) * scale) as i32;
    let cx_ = (pr.left + pr.right) / 2;
    let ball = (pr.left + ((PAD + 22.0 + 8.0 + 60.0) * scale) as i32, row_y(0.0));
    let ar = win::rect(app);
    let app_pt = ((ar.left + ar.right) / 2, (ar.top + ar.bottom) / 2);

    // The presented app has the keyboard.
    click_at(app_pt.0, app_pt.1);
    press(&[0x41, 0x42]); // a b
    check(text() == "ab", format!("typing reaches the presented app ({:?})", text()));

    // --- S1: tooltip on the never-active panel, and panel clicks don't take the keyboard.
    let tip_area = RECT { left: pr.left, top: row_y(2.0), right: pr.right, bottom: pr.bottom };
    move_to(cx_, row_y(1.0) - 4);
    std::thread::sleep(Duration::from_millis(300));
    let before = grab(tip_area);
    move_to(cx_, row_y(2.0));
    let shown = wait(|| TIPS.load(Ordering::SeqCst) > 0, 3000);
    std::thread::sleep(Duration::from_millis(400));
    let changed = grab(tip_area).iter().zip(&before).filter(|(a, b)| a != b).count();
    check(shown, "hovering the panel builds the tooltip (panel never active)".into());
    check(changed > 8, format!("the tooltip is drawn on screen ({changed}/256 samples changed)"));
    check(win::foreground() == app, format!("hover left the keyboard alone ({})", win::describe(win::foreground())));

    // --- S4: the picker takes the keyboard, Enter applies the hex and gives it back.
    click_at(ball.0, ball.1);
    let opened = wait(|| visible(h(&PICKER)), 3000);
    check(opened, "clicking the colour ball opens the picker".into());
    let picker = h(&PICKER);
    check(wait(|| win::foreground() == picker, 2000), format!("the picker takes the keyboard (front: {})", win::describe(win::foreground())));
    check(win::affinity(picker) == 0x11, format!("the picker is excluded from capture ({:#x})", win::affinity(picker)));
    std::thread::sleep(Duration::from_millis(300));
    chord(0x11, 0x41); // Ctrl+A in the hex box
    press(&[0x33, 0x45, 0x38, 0x45, 0x45, 0x44]); // 3E8EED
    press(&[0x0D]); // Enter
    check(wait(|| COLOR.load(Ordering::SeqCst) == 0x3E8EED, 2000), format!("typed hex applies (#{:06X})", COLOR.load(Ordering::SeqCst)));
    check(wait(|| !visible(picker), 2000), "Enter closes the picker".into());
    check(wait(|| win::foreground() == app, 2000), format!("Enter gives the keyboard back (front: {})", win::describe(win::foreground())));
    press(&[0x43, 0x44]); // c d
    check(text() == "abcd", format!("the presented app gets keys again after Enter ({:?})", text()));
    check(!text().to_lowercase().contains("3e8eed"), "no hex typing leaked into the presented app".into());

    // Escape: closes without applying, keyboard back.
    click_at(ball.0, ball.1);
    let picker_open = wait(|| visible(h(&PICKER)) && win::foreground() == h(&PICKER), 3000);
    check(picker_open, "picker reopens with the keyboard".into());
    press(&[0x46, 0x46]); // typing "ff" into the box…
    press(&[0x1B]); // Escape
    check(wait(|| !visible(h(&PICKER)), 2000), "Escape closes the picker".into());
    check(COLOR.load(Ordering::SeqCst) == 0x3E8EED, "Escape doesn't apply the colour".into());
    check(wait(|| win::foreground() == app, 2000), format!("Escape gives the keyboard back (front: {})", win::describe(win::foreground())));
    press(&[0x45]); // e
    check(text() == "abcde", format!("keys reach the app after Escape ({:?})", text()));

    // A click elsewhere closes it; the keyboard is wherever that click put it.
    click_at(ball.0, ball.1);
    check(wait(|| visible(h(&PICKER)), 3000), "picker opens a third time".into());
    std::thread::sleep(Duration::from_millis(300));
    click_at(app_pt.0, app_pt.1 + 40);
    check(wait(|| !visible(h(&PICKER)), 2000), "a click on the app closes the picker".into());
    check(win::foreground() == app, "the clicked app has the keyboard".into());
    press(&[0x46]); // f
    check(text() == "abcdef", format!("keys reach the app after an outside click ({:?})", text()));

    // --- S3: the window list never takes the keyboard and closes on an outside click.
    click_at(cx_, row_y(1.0));
    let list_open = wait(|| visible(h(&LIST)), 3000);
    check(list_open, "the Windows… button opens the list".into());
    let list = h(&LIST);
    check(win::foreground() == app, "opening the list leaves the keyboard with the app".into());
    let lr = win::rect(list);
    let lscale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(list) } as f32 / 96.0;
    click_at((lr.left + lr.right) / 2, lr.top + ((8.0 + ROW / 2.0) * lscale) as i32);
    check(wait(|| LIST_PICKS.load(Ordering::SeqCst) == 1, 1500), "clicking a list item ticks it".into());
    check(visible(list), "the list stays open while ticking".into());
    check(win::foreground() == app, "ticking leaves the keyboard with the app".into());
    click_at(cx_, row_y(3.0)); // on the panel, not on a control
    check(visible(list), "a click on the panel keeps the list open".into());
    press(&[0x47]); // g
    check(text() == "abcdefg", format!("typing continues while the list is open ({:?})", text()));
    click_at(app_pt.0, app_pt.1 + 40);
    check(wait(|| !visible(list), 2000), "a click outside closes the list".into());
    check(win::foreground() == app, "and the keyboard is still the app's".into());

    log(if fails.is_empty() { "RESULT: ALL PASS".to_string() } else { format!("RESULT: {} FAIL", fails.len()) });
    std::process::exit(if fails.is_empty() { 0 } else { 1 });
}

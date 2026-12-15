//! Spike S7: tray icon (raw Shell_NotifyIconW) + gpui-kit panel + gpui-kit tray menu.
//!
//! - Left click on the icon shows/hides the panel (Win+Alt+Q behaviour), never activating it.
//! - Right click opens Ruya's own menu window: themed, excluded from capture by the S1 net,
//!   activated like a normal tray menu (the taskbar holds focus then), closed when it loses
//!   activation, on Escape, or when an item is picked.
//!
//! Run:  s7-tray.exe --auto     self-test with real clicks (taskbar or overflow flyout);
//!                              add --simulate to post the shell's callbacks instead
//!       s7-tray.exe            manual
//! Log: %TEMP%\ruya-spikes\s7-tray.log (and stdout).

#[path = "../../s1-panel/src/win.rs"]
#[allow(dead_code)]
mod win;
mod tray;

use std::io::Write as _;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::*;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::UI::WindowsAndMessaging::*;

use tray::{Tray, TrayEvent};

const MAGENTA: u32 = 0xFF00FF;
const ITEMS: [&str; 8] = ["Show Ruya", "Share region…", "Share window…", "Live", "Frozen", "Covered", "Settings…", "Quit"];
const MENU_W: f32 = 220.0;
const PAD: f32 = 6.0;
const ROW_H: f32 = 30.0;

static PANEL: AtomicIsize = AtomicIsize::new(0);
static MENU: AtomicIsize = AtomicIsize::new(0);
static TRAY: AtomicIsize = AtomicIsize::new(0);
static MENU_PICKS: AtomicU32 = AtomicU32::new(0);
static TRAY_EVENTS: AtomicU32 = AtomicU32::new(0);
static TEST: AtomicBool = AtomicBool::new(false);

fn log(msg: impl AsRef<str>) {
    let msg = msg.as_ref();
    println!("{msg}");
    let dir = std::env::temp_dir().join("ruya-spikes");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("s7-tray.log")) {
        let _ = writeln!(f, "{msg}");
    }
}

fn h(a: &AtomicIsize) -> HWND {
    HWND(a.load(Ordering::SeqCst) as *mut _)
}

fn visible(hwnd: HWND) -> bool {
    !hwnd.is_invalid() && unsafe { IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool() }
}

// ---------------------------------------------------------------- panel

struct Panel;

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_3()
            .bg(cx.theme().background)
            .child(Label::new("Ruya panel (left-click the tray icon to hide)"))
    }
}

fn toggle_panel() {
    let p = h(&PANEL);
    unsafe {
        let _ = ShowWindow(p, if visible(p) { SW_HIDE } else { SW_SHOWNOACTIVATE });
    }
    log(format!("panel toggled: visible = {}", visible(p)));
}

// ---------------------------------------------------------------- menu

struct Menu {
    focus: FocusHandle,
    _deactivated: Subscription,
}

impl Drop for Menu {
    fn drop(&mut self) {
        log("menu closed");
    }
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = if TEST.load(Ordering::SeqCst) { rgb(MAGENTA).into() } else { cx.theme().popover };
        v_flex()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, ev: &KeyDownEvent, window, _| {
                if ev.keystroke.key == "escape" {
                    window.remove_window();
                }
            }))
            .size_full()
            .p(px(PAD))
            .bg(bg)
            .border_1()
            .border_color(cx.theme().border)
            .children(ITEMS.iter().enumerate().map(|(i, label)| {
                Button::new(("item", i))
                    .ghost()
                    .h(px(ROW_H))
                    .w_full()
                    .label(*label)
                    .on_click(move |_, window, cx| {
                        let n = MENU_PICKS.fetch_add(1, Ordering::SeqCst) + 1;
                        log(format!("menu pick #{n}: {}", ITEMS[i]));
                        window.remove_window();
                        if ITEMS[i] == "Quit" {
                            Tray::from_hwnd(h(&TRAY)).remove();
                            cx.quit();
                        }
                    })
            }))
    }
}

fn open_menu(x: i32, y: i32, cx: &mut App) {
    let old = h(&MENU);
    if visible(old) {
        unsafe {
            let _ = PostMessageW(Some(old), WM_CLOSE, Default::default(), Default::default());
        }
    }
    let height = PAD * 2.0 + ROW_H * ITEMS.len() as f32;
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        focus: true,
        show: true,
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(MENU_W), px(height))))),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        if let Some(hwnd) = win::hwnd_of(window) {
            MENU.store(hwnd.0 as isize, Ordering::SeqCst);
            place_menu(hwnd, x, y);
            // Foreground rights come from the shell's click on our icon. Never
            // `window.activate_window()`: it injects an Alt press (see docs/spikes.md).
            let ok = unsafe { SetForegroundWindow(hwnd).as_bool() };
            log(format!("menu opened at anchor {x},{y}: {} foreground set = {ok}", win::describe(hwnd)));
        }
        cx.new(|cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let sub = cx.observe_window_activation(window, |_, window, _| {
                if !window.is_window_active() {
                    window.remove_window();
                }
            });
            Menu { focus, _deactivated: sub }
        })
    })
    .detach();
}

/// Like a native tray menu: bottom-left corner at the anchor, kept inside the work area.
fn place_menu(hwnd: HWND, x: i32, y: i32) {
    let r = win::rect(hwnd);
    let (w, hgt) = (r.right - r.left, r.bottom - r.top);
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let wa: RECT = mi.rcWork;
        let nx = x.min(wa.right - w).max(wa.left);
        let ny = if y - hgt >= wa.top { y - hgt } else { y.min(wa.bottom - hgt) };
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), nx, ny, 0, 0, SWP_NOSIZE);
    }
}

// ---------------------------------------------------------------- app

fn main() {
    let auto = std::env::args().any(|a| a == "--auto");
    TEST.store(auto, Ordering::SeqCst);
    log(format!("--- s7-tray start: auto={auto}"));

    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        log(format!("exclusion net installed: {}", win::install_exclusion_net()));

        let (tray, events) = Tray::new("Ruya").expect("tray icon");
        TRAY.store(tray.hwnd.0 as isize, Ordering::SeqCst);
        std::mem::forget(tray); // lives for the process; removed explicitly on Quit
        cx.spawn(async move |cx| {
            while let Ok(ev) = events.recv().await {
                TRAY_EVENTS.fetch_add(1, Ordering::SeqCst);
                log(format!("tray event: {ev:?}"));
                cx.update(|cx| match ev {
                    TrayEvent::Select { .. } => toggle_panel(),
                    TrayEvent::Context { x, y } => open_menu(x, y, cx),
                });
            }
        })
        .detach();

        let options = WindowOptions {
            kind: WindowKind::PopUp,
            focus: false,
            show: true,
            titlebar: None,
            is_resizable: false,
            is_minimizable: false,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(340.), px(90.)), cx))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            if let Some(hwnd) = win::hwnd_of(window) {
                PANEL.store(hwnd.0 as isize, Ordering::SeqCst);
                win::make_non_activating(hwnd);
                win::exclude(hwnd);
            }
            cx.new(|_| Panel)
        })
        .detach();

        if auto {
            std::thread::spawn(self_test);
        }
    });
}

// ---------------------------------------------------------------- self-test

fn mouse(x: i32, y: i32, right: bool) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    unsafe {
        let _ = SetCursorPos(x, y);
        std::thread::sleep(Duration::from_millis(150));
        let (d, u) = if right { (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP) } else { (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) };
        let mk = |f| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: f, ..Default::default() } } };
        SendInput(&[mk(d), mk(u)], size_of::<INPUT>() as i32);
    }
}

fn wait(cond: impl Fn() -> bool, ms: u64) -> bool {
    let t = Instant::now();
    while !cond() && t.elapsed() < Duration::from_millis(ms) {
        std::thread::sleep(Duration::from_millis(20));
    }
    cond()
}

/// An ordinary app window the test clicks to take activation away from the menu.
fn other_app() -> HWND {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        use windows::core::w;
        let hwnd = CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!("S7 other app"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            120,
            120,
            360,
            220,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        tx.send(hwnd.0 as isize).unwrap();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
    });
    HWND(rx.recv().unwrap() as *mut _)
}

fn self_test() {
    let mut fails = Vec::<String>::new();
    let mut check = |ok: bool, what: String| {
        log(format!("{} {what}", if ok { "PASS" } else { "FAIL" }));
        if !ok {
            fails.push(what);
        }
    };
    let ready = wait(|| visible(h(&PANEL)) && TRAY.load(Ordering::SeqCst) != 0, 15000);
    check(ready, "tray icon and panel created".into());
    if !ready {
        std::process::exit(2);
    }
    std::thread::sleep(Duration::from_millis(800));
    let tray = Tray::from_hwnd(h(&TRAY));
    let panel = h(&PANEL);

    // Real clicks, wherever the icon is: on the taskbar, or in the Windows 11 overflow flyout.
    // For an icon in the overflow, Shell_NotifyIconGetRect returns the overflow ("^") button;
    // clicking it opens the flyout, after which the rect is the icon's place in the flyout.
    let simulate = std::env::args().any(|a| a == "--simulate");
    let center = |r: &RECT| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let events = || TRAY_EVENTS.load(Ordering::SeqCst);

    // Probe once: is the reported rect the icon (on the taskbar) or the overflow button?
    let chevron: Option<RECT> = if simulate {
        None
    } else {
        let r0 = tray.icon_rect().unwrap_or_default();
        let n = events();
        mouse(center(&r0).0, center(&r0).1, false);
        if wait(|| events() > n, 700) {
            log(format!("icon is on the taskbar at {:?}", center(&r0)));
            let n = events();
            mouse(center(&r0).0, center(&r0).1, false); // undo the panel toggle
            wait(|| events() > n, 700);
            None
        } else {
            log(format!("icon is in the overflow; overflow button at {:?}", center(&r0)));
            Some(r0)
        }
    };

    // Clicks the icon itself, opening the overflow flyout first when needed (never right-clicks the
    // overflow button: that opens the taskbar's own menu).
    let click = |right: bool| -> bool {
        for attempt in 1..=3 {
            let n = events();
            let mut r = tray.icon_rect().unwrap_or_default();
            if simulate {
                let (x, y) = center(&r);
                tray.simulate(if right { TrayEvent::Context { x, y } } else { TrayEvent::Select { x, y } });
                return wait(|| events() > n, 1000);
            }
            if Some(r) == chevron {
                mouse(center(&r).0, center(&r).1, false); // open the flyout
                std::thread::sleep(Duration::from_millis(600));
                r = tray.icon_rect().unwrap_or_default();
                if Some(r) == chevron {
                    log(format!("attempt {attempt}: flyout did not open"));
                    continue;
                }
            }
            mouse(center(&r).0, center(&r).1, right);
            if wait(|| events() > n, 1200) {
                return true;
            }
            log(format!("attempt {attempt}: no event from a click at {:?} (stale rect?)", center(&r)));
            if let Some(c) = chevron {
                mouse(center(&c).0, center(&c).1, false);
                std::thread::sleep(Duration::from_millis(600));
            }
        }
        false
    };

    check(click(false), "left click on the icon reaches Ruya".into());
    check(wait(|| !visible(panel), 2000), "left click hides the panel".into());
    check(click(false), "second left click reaches Ruya".into());
    check(wait(|| visible(panel), 2000), "left click shows it again".into());
    check(win::foreground() != panel, "showing the panel does not activate it".into());

    // Right click: Ruya's menu, beside the icon, activated, excluded from capture.
    check(click(true), "right click on the icon reaches Ruya".into());
    let opened = wait(|| visible(h(&MENU)), 3000);
    check(opened, "right click opens the menu window".into());
    if opened {
        std::thread::sleep(Duration::from_millis(400));
        let menu = h(&MENU);
        let mr = win::rect(menu);
        log(format!("menu rect {},{} → {},{}", mr.left, mr.top, mr.right, mr.bottom));
        check(win::affinity(menu) == 0x11, format!("menu excluded from capture (affinity {:#x})", win::affinity(menu)));
        let share = win::screen_color_share(mr, MAGENTA);
        check(share < 0.05, format!("menu absent from a screen grab (magenta share {share:.2})"));
        if !simulate {
            let (ix, iy) = tray.icon_rect().map(|r| center(&r)).unwrap_or((0, 0));
            let near = (mr.left - ix).abs() < 400 && (mr.bottom - iy).abs() < 400;
            check(near, "menu opens next to the tray icon".into());
            check(win::foreground() == menu, format!("menu is the foreground window (now {})", win::describe(win::foreground())));

            // Pick the first item with a real click.
            let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(menu) } as f32 / 96.0;
            let y = mr.top + ((PAD + ROW_H / 2.0) * scale) as i32;
            mouse((mr.left + mr.right) / 2, y, false);
            check(wait(|| MENU_PICKS.load(Ordering::SeqCst) == 1, 2000), "clicking an item runs it".into());
            check(wait(|| !visible(menu), 2000), "picking an item closes the menu".into());

            // Clicking another app closes the menu (it lost activation).
            let other = other_app();
            std::thread::sleep(Duration::from_millis(400));
            click(true);
            if wait(|| visible(h(&MENU)) && h(&MENU) != menu, 3000) {
                std::thread::sleep(Duration::from_millis(300));
                let m2 = h(&MENU);
                let or = win::rect(other);
                mouse((or.left + or.right) / 2, (or.top + or.bottom) / 2, false);
                check(wait(|| !visible(m2), 2000), "clicking another app closes the menu".into());

                // Escape closes it.
                click(true);
                if wait(|| visible(h(&MENU)) && h(&MENU) != m2, 3000) {
                    std::thread::sleep(Duration::from_millis(300));
                    let m3 = h(&MENU);
                    unsafe {
                        use windows::Win32::UI::Input::KeyboardAndMouse::*;
                        let k = |f| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_ESCAPE, dwFlags: f, ..Default::default() } } };
                        SendInput(&[k(KEYBD_EVENT_FLAGS(0)), k(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
                    }
                    check(wait(|| !visible(m3), 2000), "Escape closes the menu".into());
                }
            } else {
                check(false, "right click opens the menu a second time".into());
            }
            unsafe {
                let _ = PostMessageW(Some(other), WM_CLOSE, Default::default(), Default::default());
            }
        } else {
            unsafe {
                let _ = PostMessageW(Some(menu), WM_CLOSE, Default::default(), Default::default());
            }
        }
    }

    check(tray.set_tip("Ruya – Live"), "tooltip can change (\"Ruya – {state}\")".into());
    check(tray.notify("Ruya", "S7 spike: a notice (Ctrl+3 is taken by another app)"), "balloon notice shown".into());
    std::thread::sleep(Duration::from_millis(500));
    check(tray.remove(), "icon removed on exit".into());

    log(if fails.is_empty() {
        "RESULT: ALL PASS".to_string()
    } else {
        format!("RESULT: {} FAIL", fails.len())
    });
    std::process::exit(if fails.is_empty() { 0 } else { 1 });
}

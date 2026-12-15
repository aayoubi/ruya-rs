//! `Ruya --self-test --input` (`make test-input`): the checks that drag, click and press keys, and
//! so take the foreground. Real input: run them yourself, never while you are typing. Clicks land
//! only on Ruya's own windows (panel, popups, the frame and the ink overlay) and on a throwaway
//! window this test makes.

use std::time::Duration;

use ruya_core::geometry::{PointI, RectI};
use ruya_core::presentation::PresentationState;
use ruya_win::shell::tray::TrayEvent;
use ruya_win::windowing::info;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use ruya_session::Backend as _;

use crate::model::ruya;
use crate::panel::PanelMode;
use crate::pickers::{self, Kind};
use crate::selftest::{Ui, rect, visible, wait};

fn to_absolute(x: i32, y: i32) -> (i32, i32) {
    let (vx, vy, vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    (((x - vx) as i64 * 65535 / (vw - 1).max(1) as i64) as i32, ((y - vy) as i64 * 65535 / (vh - 1).max(1) as i64) as i32)
}

fn mouse(x: i32, y: i32, flags: MOUSE_EVENT_FLAGS) {
    let (ax, ay) = to_absolute(x, y);
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: ax,
                dy: ay,
                dwFlags: flags | MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                ..Default::default()
            },
        },
    };
    unsafe {
        SendInput(&[input], size_of::<INPUT>() as i32);
    }
}

fn click(p: PointI) {
    mouse(p.x, p.y, MOUSE_EVENT_FLAGS(0));
    std::thread::sleep(Duration::from_millis(60));
    mouse(p.x, p.y, MOUSEEVENTF_LEFTDOWN);
    std::thread::sleep(Duration::from_millis(40));
    mouse(p.x, p.y, MOUSEEVENTF_LEFTUP);
    std::thread::sleep(Duration::from_millis(200));
}

fn drag(from: PointI, to: PointI) {
    mouse(from.x, from.y, MOUSE_EVENT_FLAGS(0));
    std::thread::sleep(Duration::from_millis(80));
    mouse(from.x, from.y, MOUSEEVENTF_LEFTDOWN);
    for i in 1..=10 {
        std::thread::sleep(Duration::from_millis(25));
        mouse(from.x + (to.x - from.x) * i / 10, from.y + (to.y - from.y) * i / 10, MOUSE_EVENT_FLAGS(0));
    }
    std::thread::sleep(Duration::from_millis(80));
    mouse(to.x, to.y, MOUSEEVENTF_LEFTUP);
    std::thread::sleep(Duration::from_millis(300));
}

fn key(vk: VIRTUAL_KEY) {
    let k = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() },
        },
    };
    unsafe {
        SendInput(&[k(false), k(true)], size_of::<INPUT>() as i32);
    }
    std::thread::sleep(Duration::from_millis(200));
}

/// A plain window of this process, somewhere harmless to click; closed on drop.
struct Target {
    hwnd: isize,
    thread: u32,
}

impl Target {
    fn new(r: RectI) -> Target {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let h = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Ruya self-test target"),
                WS_POPUP | WS_VISIBLE | WS_BORDER,
                r.x,
                r.y,
                r.width,
                r.height,
                None,
                None,
                None,
                None,
            )
            .unwrap_or_default();
            let _ = tx.send((h.0 as isize, GetCurrentThreadId()));
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = DestroyWindow(h);
        });
        let (hwnd, thread) = rx.recv().expect("target window");
        std::thread::sleep(Duration::from_millis(200));
        Target { hwnd, thread }
    }

    fn center(&self) -> PointI {
        rect(HWND(self.hwnd as *mut _)).center()
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn run(ui: &Ui, check: &mut dyn FnMut(bool, &str)) {
    println!("--- input checks: hands off the mouse and keyboard");
    let primary = ui.run(|cx| {
        let monitors = ruya(cx).read(cx).session.backend().monitors();
        monitors.iter().find(|m| m.bounds.contains(PointI::new(0, 0))).copied().unwrap_or(monitors[0])
    });
    let wa = primary.work_area;
    let panel = crate::panel::hwnd().unwrap_or_default();

    // --- the region picker (A1, F9): drag a region
    ui.run(|cx| pickers::open(Kind::Region, cx));
    check(wait(|| !visible(panel), 2000), "the panel hides while picking");
    std::thread::sleep(Duration::from_millis(500));
    let (a, b) = (PointI::new(wa.x + 200, wa.y + 150), PointI::new(wa.x + 840, wa.y + 510));
    drag(a, b);
    let picked = ui.run(|cx| {
        let r = ruya(cx).read(cx);
        (r.picking, r.session.target().cloned())
    });
    check(!picked.0, "the picker closes after a drag");
    check(
        matches!(&picked.1, Some(ruya_session::CaptureTarget::Region(t)) if t.region == RectI::new(a.x, a.y, b.x - a.x, b.y - a.y)),
        &format!("the dragged region is shared ({:?})", picked.1),
    );
    check(wait(|| visible(panel), 2000), "the panel returns after the pick");

    // --- Esc cancels a pick
    ui.run(|cx| pickers::open(Kind::Region, cx));
    std::thread::sleep(Duration::from_millis(600));
    key(VK_ESCAPE);
    check(wait(|| !ui.run(|cx| ruya(cx).read(cx).picking), 2000), "Esc closes the picker");
    let after = ui.run(|cx| ruya(cx).read(cx).session.target().cloned());
    check(after == picked.1, "and changes nothing");
    check(wait(|| visible(panel), 2000), "the panel returns after a cancel");

    // --- the tray menu (F7)
    if let Some(t) = crate::tray() {
        t.simulate(TrayEvent::Context { x: wa.right() - 60, y: wa.bottom() });
    }
    check(wait(|| crate::menu::hwnd().is_some_and(visible), 3000), "the tray menu opens");
    let menu = crate::menu::hwnd().unwrap_or_default();
    let m = rect(menu);
    let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(menu) } as f32 / 96.0;
    // Rows: Show/Hide panel, Share region, Share window, Live, Frozen, Covered, Stop, Quit.
    let frozen = PointI::new(m.x + m.width / 2, m.y + ((crate::menu::PAD + crate::menu::ROW * 4.5) * scale) as i32);
    click(frozen);
    check(wait(|| ui.run(|cx| ruya(cx).read(cx).state()) == PresentationState::Frozen, 2000), "picking Frozen in the menu freezes");
    check(wait(|| !visible(menu), 2000), "and closes the menu");

    // --- clicking the strip never takes the foreground (F5)
    let target = Target::new(RectI::new(wa.x + 60, wa.y + 60, 240, 120));
    click(target.center()); // something else of ours in front, as an app would be
    let front = info::foreground();
    ui.run(|cx| crate::panel::set_mode(PanelMode::Strip, cx));
    check(wait(|| rect(panel).width < 100, 2000), "the strip shows");
    std::thread::sleep(Duration::from_millis(300));
    let s = rect(panel);
    let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(panel) } as f32 / 96.0;
    use crate::panel::{STRIP_BUTTON, STRIP_DOT, STRIP_PAD};
    let cover = PointI::new(s.x + s.width / 2, s.y + ((STRIP_PAD + STRIP_DOT + STRIP_BUTTON * 1.5) * scale) as i32);
    click(cover);
    check(wait(|| ui.run(|cx| ruya(cx).read(cx).state()) == PresentationState::Covered, 2000), "the strip's Cover covers");
    check(info::foreground() == front, "clicking the strip left the foreground alone");
    click(cover);
    check(wait(|| ui.run(|cx| ruya(cx).read(cx).state()) != PresentationState::Covered, 2000), "clicking it again uncovers");
    ui.run(crate::panel::show);
    check(wait(|| rect(panel).width > 100, 2000), "the full panel is back");

    // --- a click outside closes the window list (A6)
    ui.run(crate::list::open);
    check(wait(|| crate::list::hwnd().is_some_and(visible), 2000), "the window list opens");
    let list = crate::list::hwnd().unwrap_or_default();
    click(target.center());
    check(wait(|| !visible(list), 2000), "a click outside closes it");
    drop(target);

    // --- the frame (E2): drag its top edge with the real mouse. Snapping may pull it a few px.
    let region = RectI::new(wa.x + 300, wa.y + 200, 480, 270);
    ui.run(move |cx| ruya(cx).update(cx, |r, cx| r.share_region(region, cx)));
    std::thread::sleep(Duration::from_millis(700));
    drag(PointI::new(region.x + 240, region.y), PointI::new(region.x + 300, region.y + 40));
    let near = |r: Option<RectI>| {
        r.is_some_and(|r| (r.x - region.x - 60).abs() <= 12 && (r.y - region.y - 40).abs() <= 12 && r.size() == region.size())
    };
    check(
        wait(|| near(ui.run(|cx| ruya(cx).read(cx).session.target_screen_rect())), 2000),
        "dragging the frame's top edge moves the share",
    );
    let region = ui.run(|cx| ruya(cx).read(cx).session.target_screen_rect()).unwrap_or(region);

    // --- draw mode (D1, D3): a drag draws; Ctrl at the press makes a rectangle
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.tool("draw", cx)));
    std::thread::sleep(Duration::from_millis(300));
    let inside = |x: i32, y: i32| PointI::new(region.x + x, region.y + y);
    drag(inside(60, 60), inside(220, 140));
    let strokes = || ui.run(|cx| ruya(cx).read(cx).session.ink().snapshot());
    check(strokes().len() == 1, "a drag in draw mode draws a stroke");
    hold(VK_CONTROL, true);
    drag(inside(250, 60), inside(400, 200));
    hold(VK_CONTROL, false);
    check(strokes().last().map(|s| s.tool()) == Some(ruya_core::ink::InkTool::Rectangle), "Ctrl at the press draws a rectangle");
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.tool("clearInk", cx)));
    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.tool("draw", cx)));
    check(strokes().is_empty(), "Clear ink");

    // --- Settings (G2): a hotkey box takes the chord pressed in it (Settings takes the foreground)
    ui.run(|cx| crate::settings::open(Some(1), cx));
    check(wait(|| crate::settings::hwnd().is_some_and(visible), 3000), "Settings opens on Shortcuts");
    let settings = crate::settings::hwnd().unwrap_or_default();
    std::thread::sleep(Duration::from_millis(600));
    let s = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(settings) } as f32 / 96.0;
    let r = rect(settings);
    // The first box (Freeze / unfreeze): 505, 194 DIPs from the window's top-left (title bar included).
    click(PointI::new(r.x + (505.0 * s) as i32, r.y + (194.0 * s) as i32));
    hold(VK_CONTROL, true);
    hold(VK_MENU, true);
    key(VK_F8);
    hold(VK_MENU, false);
    hold(VK_CONTROL, false);
    let typed = ui.run(|cx| crate::settings::with_view(cx, |v, _| v.hotkey("toggleFreeze")));
    check(typed.as_deref() == Some("Ctrl+Alt+F8"), &format!("Ctrl+Alt+F8 in the box ({typed:?})"));
    let before = ui.run(|cx| ruya(cx).read(cx).settings.hotkeys.toggle_freeze.clone());
    ui.run(|cx| crate::settings::with_window(cx, |v, window, _| v.cancel(window)));
    check(wait(|| !unsafe { IsWindow(Some(settings)).as_bool() }, 2000), "Cancel closes Settings");
    check(ui.run(|cx| ruya(cx).read(cx).settings.hotkeys.toggle_freeze.clone()) == before, "and keeps the settings");

    ui.run(|cx| ruya(cx).update(cx, |r, cx| r.stop(cx)));
}

/// Presses or releases one key.
fn hold(vk: VIRTUAL_KEY, down: bool) {
    let k = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, dwFlags: if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP }, ..Default::default() },
        },
    };
    unsafe {
        SendInput(&[k], size_of::<INPUT>() as i32);
    }
    std::thread::sleep(Duration::from_millis(80));
}

//! Win32 patches that turn a GPUI window into a Ruya presenter window:
//! never activated by a click, topmost, excluded from every capture.
//! Candidate code for `ruya-app` once the spike passes.

use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetPixel,
    ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, GA_ROOT, GWL_EXSTYLE, GetAncestor,
    GetClassNameW, GetForegroundWindow, GetWindowDisplayAffinity, GetWindowLongPtrW,
    GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, HWND_TOPMOST, IsWindowVisible,
    MA_NOACTIVATE, OBJID_WINDOW, SWP_NOACTIVATE, SWP_NOSIZE, SetWindowDisplayAffinity,
    SetWindowLongPtrW, SetWindowPos, WDA_EXCLUDEFROMCAPTURE, WINEVENT_OUTOFCONTEXT,
    WM_MOUSEACTIVATE, WS_EX_NOACTIVATE, EnumWindows,
};
use windows::core::BOOL;

const SUBCLASS_ID: usize = 0x5255_5941; // "RUYA"

/// The HWND behind a GPUI window.
pub fn hwnd_of(window: &gpui_kit::Window) -> Option<HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// Clicks never activate it: `WS_EX_NOACTIVATE`, plus a subclass that answers `WM_MOUSEACTIVATE`
/// before GPUI does (GPUI answers `MA_ACTIVATE`).
pub fn make_non_activating(hwnd: HWND) {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE.0 as isize);
        let _ = SetWindowSubclass(hwnd, Some(no_activate_proc), SUBCLASS_ID, 0);
    }
}

unsafe extern "system" fn no_activate_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

pub fn make_topmost(hwnd: HWND) {
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE);
    }
}

/// `WDA_EXCLUDEFROMCAPTURE`. Never `WDA_MONITOR`.
pub fn exclude(hwnd: HWND) -> bool {
    unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_ok() }
}

pub fn affinity(hwnd: HWND) -> u32 {
    let mut a = 0u32;
    unsafe {
        let _ = GetWindowDisplayAffinity(hwnd, &mut a);
    }
    a
}

/// The one window of ours that must stay capturable (the output window); 0 = none.
pub static CAPTURABLE: AtomicIsize = AtomicIsize::new(0);

/// Safety net: every top-level window this process creates or shows is excluded from capture
/// (tooltips, popups, GPUI Fast's popup host windows…), except [`CAPTURABLE`]. Out-of-context
/// events arrive through the installing thread's message queue: install on the GPUI main thread.
pub fn install_exclusion_net() -> bool {
    unsafe {
        let hook = SetWinEventHook(
            EVENT_OBJECT_CREATE,
            EVENT_OBJECT_SHOW,
            None,
            Some(on_window_event),
            GetCurrentProcessId(),
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        !hook.is_invalid()
    }
}

unsafe extern "system" fn on_window_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if event == windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_DESTROY
        || id_object != OBJID_WINDOW.0
        || id_child != 0
        || hwnd.is_invalid()
    {
        return;
    }
    unsafe {
        if GetAncestor(hwnd, GA_ROOT) != hwnd || hwnd.0 as isize == CAPTURABLE.load(Ordering::Relaxed) {
            return;
        }
    }
    exclude(hwnd);
}

pub fn window_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn foreground() -> HWND {
    unsafe { GetForegroundWindow() }
}

pub fn describe(hwnd: HWND) -> String {
    format!("{:#x} [{}] \"{}\"", hwnd.0 as usize, class_name(hwnd), window_text(hwnd))
}

pub fn rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    r
}

/// Visible top-level windows of this process.
pub fn own_windows() -> Vec<HWND> {
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == GetCurrentProcessId() && IsWindowVisible(hwnd).as_bool() {
                (*(lparam.0 as *mut Vec<HWND>)).push(hwnd);
            }
        }
        true.into()
    }
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

/// Share of sampled screen pixels inside `r` that are exactly `rgb` (0xRRGGBB), as a screen grab sees
/// them. A window excluded from capture is absent from the grab, so its colour isn't found.
pub fn screen_color_share(r: RECT, rgb: u32) -> f32 {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 {
        return 0.0;
    }
    let want = ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF); // COLORREF is BGR
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        let _ = BitBlt(mem, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY);
        let (mut hits, mut total) = (0, 0);
        for iy in 1..10 {
            for ix in 1..10 {
                let c = GetPixel(mem, w * ix / 10, h * iy / 10);
                total += 1;
                if c.0 == want {
                    hits += 1;
                }
            }
        }
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        hits as f32 / total as f32
    }
}

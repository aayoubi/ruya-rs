//! Patches that make a window a presenter window: never activated by a click, topmost (S1).
//!
//! GPUI answers `WM_MOUSEACTIVATE` with `MA_ACTIVATE`; a subclass answers `MA_NOACTIVATE` first.
//! Never call GPUI's `Window::activate_window()` on these windows: it injects an Alt key press.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos,
    WM_MOUSEACTIVATE, WS_EX_NOACTIVATE,
};

const SUBCLASS_ID: usize = 0x5255_5941; // "RUYA"

/// Clicks never activate `hwnd`: `WS_EX_NOACTIVATE` plus a subclass answering `MA_NOACTIVATE`.
/// Call on the window's own thread (subclassing is per thread).
pub fn make_non_activating(hwnd: HWND) -> windows::core::Result<()> {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE.0 as isize);
        SetWindowSubclass(hwnd, Some(no_activate_proc), SUBCLASS_ID, 0).ok()
    }
}

unsafe extern "system" fn no_activate_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Into the topmost band, without moving, sizing or activating it.
pub fn make_topmost(hwnd: HWND) -> windows::core::Result<()> {
    unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE) }
}

/// Whether `hwnd` has `WS_EX_NOACTIVATE`.
pub fn is_non_activating(hwnd: HWND) -> bool {
    unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_NOACTIVATE.0 as isize != 0 }
}

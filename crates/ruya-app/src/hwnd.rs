//! The Win32 window behind a GPUI window.

use windows::Win32::Foundation::HWND;

/// The HWND of a GPUI window. Uses the trait path on purpose: `Window` also has an inherent
/// `window_handle()` that returns GPUI's own handle type.
pub fn hwnd_of(window: &gpui_kit::Window) -> Option<HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// Runs `f` on the UI thread, but outside GPUI's App borrow: from a foreground task's poll.
///
/// Win32 calls that change a GPUI window (`SetWindowPos`, `ShowWindow`, `SetForegroundWindow`)
/// send it messages synchronously; GPUI handles them by borrowing the App, so made from inside an
/// update or `cx.defer` they are dropped ("RefCell already borrowed") with the frame they ask for.
pub fn outside_app(cx: &gpui_kit::App, f: impl FnOnce() + 'static) {
    cx.spawn(async move |_| f()).detach();
}

/// Sends on `tx` each time the presenter finishes dragging `hwnd` (`WM_EXITSIZEMOVE`). Call on
/// the window's own thread (subclassing is per thread).
pub fn on_move_end(hwnd: HWND, tx: async_channel::Sender<()>) {
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::WM_EXITSIZEMOVE;

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, data: usize) -> LRESULT {
        if msg == WM_EXITSIZEMOVE {
            let tx = unsafe { &*(data as *const async_channel::Sender<()>) };
            let _ = tx.try_send(());
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }
    // Lives as long as the window (the app's whole run).
    let data = Box::into_raw(Box::new(tx)) as usize;
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(proc), 0x5255_5942, data);
    }
}

/// The invisible resize border GPUI keeps around a popup's visible rectangle: left, top, right,
/// bottom (7 px a side at 100 %, none on top). Measured on a visible window; all popups share it.
pub fn invisible_border(visible: HWND) -> (i32, i32, i32, i32) {
    let w = ruya_win::windowing::info::rect(visible);
    let f = ruya_win::windowing::enumerator::frame_bounds(visible);
    if f.width <= 0 || f.height <= 0 {
        return (0, 0, 0, 0);
    }
    (f.x - w.left, f.y - w.top, w.right - f.right(), w.bottom - f.bottom())
}

/// Shows `hwnd` topmost, without activating it, with its visible rectangle at `(x, y, w, h)`.
pub fn place_visible(hwnd: HWND, (x, y, w, h): (i32, i32, i32, i32), (l, t, r, b): (i32, i32, i32, i32)) {
    use windows::Win32::UI::WindowsAndMessaging::{HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos};
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x - l, y - t, w + l + r, h + t + b, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

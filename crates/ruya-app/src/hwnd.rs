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

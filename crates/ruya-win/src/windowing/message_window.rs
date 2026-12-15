//! A message-only window on the calling thread (C#: `MessageWindow`). That thread must pump
//! messages for the handler to run. One window procedure for the class, routing by handle through
//! a thread-local map, so a window that outlives its owner never calls into freed state.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

const CLASS: PCWSTR = w!("RuyaMessageWindow");

/// `(message, wParam, lParam)` → `Some(result)` when handled; `None` passes it to `DefWindowProc`.
pub type Handler = Box<dyn FnMut(u32, usize, isize) -> Option<isize>>;

thread_local! {
    static LIVE: RefCell<HashMap<isize, Rc<RefCell<Handler>>>> = RefCell::new(HashMap::new());
}

pub struct MessageWindow {
    hwnd: HWND,
}

impl MessageWindow {
    /// `top_level`: a hidden top-level window instead of a message-only one, for broadcasts such
    /// as Explorer's "TaskbarCreated", which message-only windows never get. It is never shown.
    pub fn new(handler: Handler, top_level: bool, title: &str) -> Result<Self> {
        unsafe {
            let hinstance = GetModuleHandleW(None)?;
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(dispatch),
                hInstance: hinstance.into(),
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassExW(&wc); // fails harmlessly when already registered
            let title = HSTRING::from(title);
            let hwnd = if top_level {
                CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, &title, WS_POPUP, 0, 0, 0, 0, None, None, Some(hinstance.into()), None)?
            } else {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    CLASS,
                    &title,
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    Some(hinstance.into()),
                    None,
                )?
            };
            LIVE.with_borrow_mut(|m| m.insert(hwnd.0 as isize, Rc::new(RefCell::new(handler))));
            Ok(Self { hwnd })
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Posts a message to this window (any thread can do the same with its handle).
    pub fn post(&self, msg: u32, wp: usize, lp: isize) -> Result<()> {
        unsafe { PostMessageW(Some(self.hwnd), msg, WPARAM(wp), LPARAM(lp)) }
    }
}

impl Drop for MessageWindow {
    fn drop(&mut self) {
        LIVE.with_borrow_mut(|m| m.remove(&(self.hwnd.0 as isize)));
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn dispatch(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let handler = LIVE.with_borrow(|m| m.get(&(h.0 as isize)).cloned());
    // A handler that is already running (a nested pump inside it) lets nested messages through.
    if let Some(handler) = handler
        && let Ok(mut f) = handler.try_borrow_mut()
        && let Some(r) = f(msg, wp.0, lp.0)
    {
        return LRESULT(r);
    }
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

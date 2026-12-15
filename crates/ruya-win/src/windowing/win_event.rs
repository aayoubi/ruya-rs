//! Out-of-context WinEvent hooks with one static callback, dispatched by hook handle (C#:
//! `WinEventHooks`). Events arrive on the installing thread, which must pump messages; events for
//! a hook already removed (still queued when it unhooked) are dropped.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::WINEVENT_OUTOFCONTEXT;

/// `(event, hwnd, idObject, idChild)`
pub type Handler = Rc<dyn Fn(u32, HWND, i32, i32)>;

thread_local! {
    static HANDLERS: RefCell<HashMap<isize, Handler>> = RefCell::new(HashMap::new());
}

/// One hook; dropping it unhooks.
pub struct WinEventHook(HWINEVENTHOOK);

impl WinEventHook {
    /// Hooks events `min..=max` of process `pid` (0: all). `None` when Windows refuses.
    pub fn add(min: u32, max: u32, pid: u32, handler: Handler) -> Option<Self> {
        let h = unsafe { SetWinEventHook(min, max, None, Some(dispatch), pid, 0, WINEVENT_OUTOFCONTEXT) };
        if h.is_invalid() {
            return None;
        }
        HANDLERS.with_borrow_mut(|m| m.insert(h.0 as isize, handler));
        Some(Self(h))
    }
}

impl Drop for WinEventHook {
    fn drop(&mut self) {
        HANDLERS.with_borrow_mut(|m| m.remove(&(self.0.0 as isize)));
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
    }
}

unsafe extern "system" fn dispatch(hook: HWINEVENTHOOK, event: u32, hwnd: HWND, id_object: i32, id_child: i32, _: u32, _: u32) {
    // Cloned out first: the handler may add or remove hooks.
    if let Some(h) = HANDLERS.with_borrow(|m| m.get(&(hook.0 as isize)).cloned()) {
        h(event, hwnd, id_object, id_child);
    }
}

//! Reports each window that comes to the front (click, Alt+Tab, taskbar, or an app activating
//! itself) as its root owner: a dialog is reported as the app that owns it (C#: `ForegroundWatcher`).
//! One out-of-context WinEvent hook for the whole desktop. Create on a pumping thread; the
//! callback runs there.

use std::rc::Rc;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{EVENT_SYSTEM_FOREGROUND, GA_ROOTOWNER, GetAncestor, OBJID_WINDOW};

use super::win_event::WinEventHook;

pub struct ForegroundWatcher {
    _hook: Option<WinEventHook>,
}

impl ForegroundWatcher {
    pub fn new(on_activated: impl Fn(HWND) + 'static) -> Self {
        let hook = WinEventHook::add(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            0,
            Rc::new(move |_, h, id_object, _| {
                if h.is_invalid() || id_object != OBJID_WINDOW.0 {
                    return;
                }
                let root = unsafe { GetAncestor(h, GA_ROOTOWNER) };
                on_activated(if root.is_invalid() { h } else { root });
            }),
        );
        if hook.is_none() {
            tracing::warn!("foreground hook refused");
        }
        Self { _hook: hook }
    }
}

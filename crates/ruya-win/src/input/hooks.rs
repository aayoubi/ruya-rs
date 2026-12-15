//! `WH_KEYBOARD_LL` + `WH_MOUSE_LL` observers that never swallow input (C#: `LowLevelHooks`).
//!
//! Install on a pumping thread. The OS hooks are installed once per thread and shared by every
//! `LowLevelHooks` on it. Each event goes to the inline callbacks inside the hook (keep them
//! trivial: Windows silently removes slow hooks), then is queued and delivered to the posted
//! callbacks after the hook has returned, through the thread's message queue.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use ruya_core::geometry::PointI;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

use crate::windowing::message_window::MessageWindow;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InputEvent {
    Key {
        vk: u32,
        down: bool,
    },
    /// A button pressed (left, right, middle or X), screen position in physical pixels.
    MouseDown {
        at: PointI,
        button: MouseButton,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    X,
}

type Callback = Rc<RefCell<dyn FnMut(&InputEvent)>>;

struct Sink {
    id: u64,
    inline: Callback,
    posted: Callback,
}

struct Shared {
    key: HHOOK,
    mouse: HHOOK,
    poster: MessageWindow,
    sinks: Vec<Rc<Sink>>,
    queue: VecDeque<InputEvent>,
    next: u64,
}

thread_local! {
    static HOOKS: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

const WM_DELIVER: u32 = WM_APP + 0x31;

pub struct LowLevelHooks {
    id: u64,
}

impl LowLevelHooks {
    pub fn new(inline: impl FnMut(&InputEvent) + 'static, posted: impl FnMut(&InputEvent) + 'static) -> Result<Self> {
        HOOKS.with_borrow_mut(|h| {
            if h.is_none() {
                *h = Some(install()?);
            }
            let s = h.as_mut().expect("installed");
            let id = s.next;
            s.next += 1;
            s.sinks.push(Rc::new(Sink { id, inline: Rc::new(RefCell::new(inline)), posted: Rc::new(RefCell::new(posted)) }));
            Ok(Self { id })
        })
    }
}

impl Drop for LowLevelHooks {
    fn drop(&mut self) {
        // Taken out of the cell first: dropping the poster window must not happen while borrowed.
        let gone = HOOKS.with_borrow_mut(|h| {
            let s = h.as_mut()?;
            s.sinks.retain(|x| x.id != self.id);
            if s.sinks.is_empty() { h.take() } else { None }
        });
        if let Some(s) = gone {
            unsafe {
                let _ = UnhookWindowsHookEx(s.key);
                let _ = UnhookWindowsHookEx(s.mouse);
            }
        }
    }
}

fn install() -> Result<Shared> {
    let poster = MessageWindow::new(
        Box::new(|msg, _, _| {
            if msg != WM_DELIVER {
                return None;
            }
            deliver();
            Some(0)
        }),
        false,
        "Ruya input hooks",
    )?;
    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let key = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), Some(hinstance.into()), 0)?;
        let mouse = match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(hinstance.into()), 0) {
            Ok(m) => m,
            Err(e) => {
                let _ = UnhookWindowsHookEx(key);
                return Err(e);
            }
        };
        Ok(Shared { key, mouse, poster, sinks: Vec::new(), queue: VecDeque::new(), next: 1 })
    }
}

fn sinks() -> Vec<Rc<Sink>> {
    HOOKS.with_borrow(|h| h.as_ref().map(|s| s.sinks.clone()).unwrap_or_default())
}

/// Inside the hook: inline callbacks, then queue for the posted ones.
fn raise(e: InputEvent) {
    for s in sinks() {
        if let Ok(mut f) = s.inline.try_borrow_mut() {
            f(&e);
        }
    }
    HOOKS.with_borrow_mut(|h| {
        if let Some(s) = h.as_mut() {
            s.queue.push_back(e);
            let _ = s.poster.post(WM_DELIVER, 0, 0);
        }
    });
}

fn deliver() {
    while let Some(e) = HOOKS.with_borrow_mut(|h| h.as_mut().and_then(|s| s.queue.pop_front())) {
        for s in sinks() {
            if let Ok(mut f) = s.posted.try_borrow_mut() {
                f(&e);
            }
        }
    }
}

unsafe extern "system" fn key_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wp.0 as u32;
        let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        if down || msg == WM_KEYUP || msg == WM_SYSKEYUP {
            let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
            raise(InputEvent::Key { vk: k.vkCode, down });
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

unsafe extern "system" fn mouse_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let button = match wp.0 as u32 {
            WM_LBUTTONDOWN => Some(MouseButton::Left),
            WM_RBUTTONDOWN => Some(MouseButton::Right),
            WM_MBUTTONDOWN => Some(MouseButton::Middle),
            WM_XBUTTONDOWN => Some(MouseButton::X),
            _ => None,
        };
        if let Some(button) = button {
            let m = unsafe { &*(lp.0 as *const MSLLHOOKSTRUCT) };
            raise(InputEvent::MouseDown { at: PointI::new(m.pt.x, m.pt.y), button });
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

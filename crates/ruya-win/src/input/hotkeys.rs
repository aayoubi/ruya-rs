//! System-wide hotkeys through `RegisterHotKey` (C#: `GlobalHotkeys`). Create on a pumping
//! thread; the callback runs there.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use ruya_core::input::HotkeyChord;
use windows::Win32::Foundation::ERROR_HOTKEY_ALREADY_REGISTERED;
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::WindowsAndMessaging::WM_HOTKEY;

use crate::windowing::message_window::MessageWindow;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HotkeyRegistration {
    Ok,
    /// Another app (or another registration) holds the chord.
    Conflict,
    Invalid,
}

type Ids = Rc<RefCell<HashMap<String, i32>>>;

pub struct GlobalHotkeys {
    window: MessageWindow,
    ids: Ids,
    next: i32,
}

impl GlobalHotkeys {
    /// `on_pressed` gets the id a chord was registered under.
    pub fn new(mut on_pressed: impl FnMut(&str) + 'static) -> windows::core::Result<Self> {
        let ids: Ids = Rc::default();
        let lookup = ids.clone();
        let window = MessageWindow::new(
            Box::new(move |msg, wp, _| {
                if msg != WM_HOTKEY {
                    return None;
                }
                let id = lookup.borrow().iter().find(|(_, n)| **n as usize == wp).map(|(id, _)| id.clone());
                if let Some(id) = id {
                    on_pressed(&id);
                }
                Some(0)
            }),
            false,
            "Ruya hotkeys",
        )?;
        Ok(Self { window, ids, next: 1 })
    }

    pub fn register_text(&mut self, id: &str, text: &str) -> HotkeyRegistration {
        match HotkeyChord::parse(text) {
            Some(chord) => self.register(id, chord),
            None => HotkeyRegistration::Invalid,
        }
    }

    /// Registers `chord` under `id`, replacing what `id` had.
    pub fn register(&mut self, id: &str, chord: HotkeyChord) -> HotkeyRegistration {
        self.unregister(id);
        let n = self.next;
        self.next += 1;
        let mods = HOT_KEY_MODIFIERS(chord.modifiers.0) | MOD_NOREPEAT;
        match unsafe { RegisterHotKey(Some(self.window.hwnd()), n, mods, chord.virtual_key) } {
            Ok(()) => {
                self.ids.borrow_mut().insert(id.to_string(), n);
                HotkeyRegistration::Ok
            }
            Err(e) if e.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult() => HotkeyRegistration::Conflict,
            Err(_) => HotkeyRegistration::Invalid,
        }
    }

    pub fn unregister(&mut self, id: &str) {
        if let Some(n) = self.ids.borrow_mut().remove(id) {
            unsafe {
                let _ = UnregisterHotKey(Some(self.window.hwnd()), n);
            }
        }
    }

    pub fn unregister_all(&mut self) {
        for (_, n) in self.ids.borrow_mut().drain() {
            unsafe {
                let _ = UnregisterHotKey(Some(self.window.hwnd()), n);
            }
        }
    }

    /// Simulates a press of `id` (tests: no input injected).
    pub fn simulate(&self, id: &str) {
        if let Some(n) = self.ids.borrow().get(id) {
            let _ = self.window.post(WM_HOTKEY, *n as usize, 0);
        }
    }
}

impl Drop for GlobalHotkeys {
    fn drop(&mut self) {
        self.unregister_all();
    }
}

/// Whether another registration holds `chord` (C#: the Settings window's trial `GlobalHotkeys`):
/// registers it for a moment on this thread and lets it go again. Ruya's own registrations count
/// too, so ask only for chords Ruya doesn't hold.
pub fn is_taken(chord: HotkeyChord) -> bool {
    const PROBE: i32 = 0x7E02;
    let mods = HOT_KEY_MODIFIERS(chord.modifiers.0) | MOD_NOREPEAT;
    match unsafe { RegisterHotKey(None, PROBE, mods, chord.virtual_key) } {
        Ok(()) => {
            unsafe {
                let _ = UnregisterHotKey(None, PROBE);
            }
            false
        }
        Err(e) => e.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult(),
    }
}

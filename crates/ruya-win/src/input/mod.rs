//! Global hotkeys, low-level input hooks and the Alt-menu mask (C#: `Ruya.Windows/Input`).

pub mod hooks;
pub mod hotkeys;

pub use hooks::{InputEvent, LowLevelHooks, MouseButton};
pub use hotkeys::{GlobalHotkeys, HotkeyRegistration, is_taken};

use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Alt pressed and released with no key in between opens the focused app's menu bar. Alt+drag
/// draws an ellipse, so tap an unassigned key (VK 0xE8, the trick AutoHotkey uses) while Alt is
/// still down: the app sees Alt+key and leaves its menu alone. Nothing is swallowed
/// (C#: `AltMenuMask`).
pub fn mask_alt_menu() {
    let key = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0xE8),
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                ..Default::default()
            },
        },
    };
    unsafe {
        SendInput(&[key(false), key(true)], size_of::<INPUT>() as i32);
    }
}

//! Hotkeys: chords, virtual keys, draw-mode keys and the shortcut sheet (C#: `Ruya.Core/Input`).

mod chord;
mod draw_keys;
mod sheet;

pub use chord::{HotkeyChord, Modifiers, vk};
pub use draw_keys::DrawKeys;
pub use sheet::{ShortcutGroup, ShortcutRow, owned_hotkeys, shortcut_sheet};

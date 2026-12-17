//! The Ruya look (F10; C#: `Tokens.Light.xaml`, `Tokens.Dark.xaml`): gpui-kit's theme follows
//! Windows light/dark, then takes Ruya's surface, text and lavender accent colours.

use std::sync::Mutex;

use gpui_kit::component::theme::{Theme, ThemeMode, ThemeTokens};
use gpui_kit::*;

fn hex(rgb: u32) -> Hsla {
    gpui_kit::rgb(rgb).into()
}

fn hex_a(rgb: u32, alpha: f32) -> Hsla {
    hex(rgb).opacity(alpha)
}

/// Light or dark regardless of Windows (`--render-ui`); `None` follows Windows.
static FORCED: Mutex<Option<ThemeMode>> = Mutex::new(None);

/// Light or dark from now on, or `None` to follow Windows again; repaints every window.
pub fn force(mode: Option<ThemeMode>, cx: &mut App) {
    *FORCED.lock().unwrap_or_else(|e| e.into_inner()) = mode;
    apply(None, cx);
    cx.refresh_windows();
}

/// Light/dark from Windows (or as forced), then the Ruya tokens. Call at start-up and when the
/// appearance changes.
pub fn apply(window: Option<&mut Window>, cx: &mut App) {
    match *FORCED.lock().unwrap_or_else(|e| e.into_inner()) {
        Some(mode) => Theme::change(mode, window, cx),
        None => Theme::sync_system_appearance(window, cx),
    }
    let t = Theme::global_mut(cx);
    let dark = t.is_dark();
    // (surface, card, edge, text, muted, accent, on accent, hover, error)
    let (surface, card, edge, text, muted, accent, on_accent, hover, error) = if dark {
        (0x18161C, 0x221F28, 0x332E3B, 0xF3F0F7, 0xAEA7B8, 0xC4B5FD, 0x221640, hex_a(0xDCC8FF, 0.07), 0xFF6B7A)
    } else {
        (0xF8F6FB, 0xFFFFFF, 0xE6E0EE, 0x1F1B26, 0x6E6878, 0x6D4AD8, 0xFFFFFF, hex_a(0x5A3CA0, 0.07), 0xC4314B)
    };
    t.background = hex(surface);
    t.foreground = hex(text);
    t.border = hex(edge);
    t.popover = hex(card);
    t.popover_foreground = hex(text);
    t.muted = hex(card);
    t.muted_foreground = hex(muted);
    t.primary = hex(accent);
    t.primary_hover = hex(accent).opacity(0.9);
    t.primary_active = hex(accent).opacity(0.8);
    t.primary_foreground = hex(on_accent);
    t.ring = hex(accent);
    t.secondary = hex(card);
    t.secondary_hover = hover;
    t.secondary_active = hex_a(accent, 0.18);
    t.secondary_foreground = hex(text);
    t.accent = hex_a(accent, 0.18); // selected buttons and chips
    t.accent_foreground = hex(text);
    t.list_hover = hover;
    t.danger = hex(error);
    t.button_primary = hex(accent);
    t.button_primary_hover = hex(accent).opacity(0.9);
    t.button_primary_active = hex(accent).opacity(0.8);
    t.button_primary_foreground = hex(on_accent);
    t.slider_bar = hex(accent);
    t.slider_thumb = hex(card);
    // Components read the tokens, which gpui-kit derived from the colours before these edits.
    t.tokens = ThemeTokens::from(&t.colors);
}

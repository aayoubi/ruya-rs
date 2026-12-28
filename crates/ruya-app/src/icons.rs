//! Segoe Fluent Icons code points by what they mean in Ruya (C#: `Theme/Icons.cs`), and the
//! elements that show them. The font ships with Windows 11.

use gpui_kit::component::h_flex;
use gpui_kit::*;

pub const FONT: &str = "Segoe Fluent Icons";

pub const CLOSE: &str = "\u{E8BB}";
pub const HELP: &str = "\u{E897}";
pub const CHEVRON_DOWN: &str = "\u{E70D}";
pub const CHEVRON_UP: &str = "\u{E70E}";
pub const CHEVRON_LEFT: &str = "\u{E76B}";
pub const WINDOW: &str = "\u{E737}";
pub const WINDOWS: &str = "\u{E7C4}";
pub const TILES: &str = "\u{F0E2}";
/// Two overlapping windows (Copy): tiled windows as arranged on screen.
pub const ARRANGED: &str = "\u{E8C8}";
pub const MONITOR: &str = "\u{E7F4}";
pub const KEYBOARD: &str = "\u{E765}";
pub const PALETTE: &str = "\u{E790}";
pub const SCENES: &str = "\u{E8F1}";
pub const BELL: &str = "\u{EA8F}";
/// Hide (an eye struck through): hidden apps.
pub const HIDE: &str = "\u{ED1A}";
pub const PEOPLE: &str = "\u{E716}";
pub const PREVIEW: &str = "\u{E8A9}";
pub const PHOTO: &str = "\u{E91B}";
pub const MESSAGE: &str = "\u{E8BD}";
pub const BRIGHTNESS: &str = "\u{E706}";
pub const REGION: &str = "\u{E7A8}";
pub const ZOOM: &str = "\u{E71E}";
pub const DRAW: &str = "\u{EDC6}";
pub const SPOTLIGHT: &str = "\u{E706}";
pub const REDACT: &str = "\u{E72E}";
pub const FIT: &str = "\u{E740}";
pub const FOLLOW: &str = "\u{E718}";
pub const FOLLOW_ME: &str = "\u{E8AB}";
pub const LIVE: &str = "\u{E768}";
pub const FROZEN: &str = "\u{E769}";
pub const COVERED: &str = "\u{ED1A}";
pub const STOP: &str = "\u{E71A}";
pub const ADD: &str = "\u{E710}";
pub const CHECK: &str = "\u{E73E}";
pub const SETTINGS: &str = "\u{E713}";
pub const CLEAR_INK: &str = "\u{E75C}";
pub const SHOW_OUTPUT: &str = "\u{E890}";

/// One icon at `size` px, in the text colour around it.
pub fn sized(code: &'static str, size: f32) -> Div {
    div().flex_none().font_family(FONT).text_size(px(size)).line_height(px(size + 2.0)).child(code)
}

/// One icon at the usual 13 px (C#: the icon font size on buttons and menu rows).
pub fn icon(code: &'static str) -> Div {
    sized(code, 13.0)
}

/// An icon, then a label: a button's content.
pub fn labelled(code: &'static str, label: impl Into<SharedString>) -> Div {
    h_flex().gap(px(6.)).items_center().child(icon(code)).child(label.into())
}

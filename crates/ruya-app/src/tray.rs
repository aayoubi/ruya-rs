//! The tray icon's tooltip follows the share (F7: "Ruya – {state}").

use ruya_core::presentation::PresentationState;

use crate::model::Ruya;

pub fn tooltip(r: &Ruya) -> String {
    if !r.is_sharing() {
        return "Ruya".into();
    }
    let state = match r.state() {
        PresentationState::Live => "Live",
        PresentationState::Frozen => "Frozen",
        PresentationState::Covered => "Covered",
    };
    format!("Ruya – {state}")
}

pub fn sync(r: &Ruya) {
    if let Some(t) = crate::tray() {
        t.set_tip(&tooltip(r));
    }
}

//! The tray icon's tooltip follows the share (F7: "Ruya – {state}"; here also what is mirrored).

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
    // What is mirrored, then the state; the shell cuts tooltips at 127 characters.
    let line = r.sharing_line().unwrap_or_default();
    let tip = format!("Ruya – {line} · {state}");
    if tip.chars().count() <= 127 {
        return tip;
    }
    let keep = 127 - format!("Ruya – … · {state}").chars().count();
    format!("Ruya – {}… · {state}", line.chars().take(keep).collect::<String>())
}

pub fn sync(r: &Ruya) {
    if let Some(t) = crate::tray() {
        t.set_tip(&tooltip(r));
    }
}

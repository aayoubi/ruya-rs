use super::{AppSettings, HotkeySettings};
use crate::input::HotkeyChord;

/// Moves old hotkey settings onto the current ones.
pub struct HotkeyMigration;

const OLD_FROZEN: &str = "Ctrl+Alt+Shift+F";
const OLD_COVERED: &str = "Ctrl+Alt+Shift+C";
const OLD_CLEAR_INK: &str = "Ctrl+Alt+Shift+X";

const WIN_ALT_UPGRADE: [(&str, &str); 3] = [("Win+Alt+Space", "Win+Alt+S"), ("Win+Alt+H", "Win+Alt+C"), ("Win+Alt+X", "Win+Alt+E")];

impl HotkeyMigration {
    /// The hotkey defaults generation: 1 = Win+Alt+S / C / E (2026-12-02).
    pub const CURRENT_DEFAULTS_VERSION: i32 = 1;

    /// Maps the old Live/Frozen/Covered hotkeys onto the toggles. A chord the presenter customised
    /// carries over; old defaults, blanks and invalid chords become the new defaults. Live is dropped.
    pub fn from_legacy(_live: Option<&str>, frozen: Option<&str>, covered: Option<&str>, clear_ink: Option<&str>) -> HotkeySettings {
        let d = HotkeySettings::default();
        HotkeySettings {
            toggle_freeze: customised(frozen, OLD_FROZEN).unwrap_or(d.toggle_freeze),
            toggle_cover: customised(covered, OLD_COVERED).unwrap_or(d.toggle_cover),
            clear_ink: customised(clear_ink, OLD_CLEAR_INK).unwrap_or(d.clear_ink),
            ..HotkeySettings::default()
        }
    }

    /// Settings from before [`Self::CURRENT_DEFAULTS_VERSION`]: Freeze, Cover and Clear ink still on
    /// the previous defaults move to the new ones. A customised chord stays, and so does an old
    /// default whose new chord another hotkey already uses (no clash).
    pub fn upgrade_defaults(mut s: AppSettings) -> AppSettings {
        if s.hotkey_defaults_version >= Self::CURRENT_DEFAULTS_VERSION {
            return s;
        }
        let h = &s.hotkeys;
        let mut values = [h.toggle_freeze.clone(), h.toggle_cover.clone(), h.clear_ink.clone()];
        let rest = [&h.zoom, &h.draw, &h.spotlight, &h.fit_to_window, &h.redact];
        for i in 0..values.len() {
            let (old, next) = WIN_ALT_UPGRADE[i];
            if !same(&values[i], old) {
                continue;
            }
            let clash = values.iter().enumerate().filter(|&(j, _)| j != i).map(|(_, v)| v).chain(rest).any(|t| same(t, next));
            if !clash {
                values[i] = next.to_string();
            }
        }
        let [freeze, cover, clear] = values;
        s.hotkeys.toggle_freeze = freeze;
        s.hotkeys.toggle_cover = cover;
        s.hotkeys.clear_ink = clear;
        s.hotkey_defaults_version = Self::CURRENT_DEFAULTS_VERSION;
        s
    }
}

fn customised(text: Option<&str>, old_default: &str) -> Option<String> {
    let chord = HotkeyChord::parse(text?)?.to_string();
    (chord != HotkeyChord::canonical(old_default)).then_some(chord)
}

fn same(a: &str, b: &str) -> bool {
    matches!((HotkeyChord::parse(a), HotkeyChord::parse(b)), (Some(x), Some(y)) if x.to_string() == y.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const L: Option<&str> = Some("Ctrl+Alt+Shift+L");
    const F: Option<&str> = Some("Ctrl+Alt+Shift+F");
    const C: Option<&str> = Some("Ctrl+Alt+Shift+C");
    const X: Option<&str> = Some("Ctrl+Alt+Shift+X");

    fn with(f: impl FnOnce(&mut HotkeySettings)) -> HotkeySettings {
        let mut h = HotkeySettings::default();
        f(&mut h);
        h
    }

    #[test]
    fn old_defaults_become_new_defaults() {
        assert_eq!(HotkeySettings::default(), HotkeyMigration::from_legacy(L, F, C, X));
    }

    #[test]
    fn custom_frozen_becomes_freeze_toggle() {
        assert_eq!(with(|h| h.toggle_freeze = "Ctrl+Shift+F9".into()), HotkeyMigration::from_legacy(L, Some("Ctrl+Shift+F9"), C, X));
    }

    #[test]
    fn custom_covered_becomes_cover_toggle() {
        assert_eq!(with(|h| h.toggle_cover = "Ctrl+Shift+F10".into()), HotkeyMigration::from_legacy(L, F, Some("Ctrl+Shift+F10"), X));
    }

    #[test]
    fn custom_clear_ink_kept() {
        assert_eq!(with(|h| h.clear_ink = "Ctrl+Shift+F12".into()), HotkeyMigration::from_legacy(L, F, C, Some("Ctrl+Shift+F12")));
    }

    #[test]
    fn custom_live_dropped() {
        assert_eq!(HotkeySettings::default(), HotkeyMigration::from_legacy(Some("Ctrl+Shift+F8"), F, C, X));
    }

    #[test]
    fn old_default_written_differently_still_counts_as_default() {
        assert_eq!(HotkeySettings::default(), HotkeyMigration::from_legacy(L, Some("shift+ctrl+alt+f"), C, X));
    }

    #[test]
    fn empty_or_invalid_old_chords_become_new_defaults() {
        assert_eq!(HotkeySettings::default(), HotkeyMigration::from_legacy(None, Some(""), Some("   "), Some("NotAKey")));
    }
}

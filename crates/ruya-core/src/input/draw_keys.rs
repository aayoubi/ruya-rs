use crate::ink::InkPalette;

/// Keys Ruya holds only while draw mode is on: undo, redo and one bare letter per ink colour. The ink
/// overlay never has keyboard focus, so these are hotkeys; the one exception to "global hotkeys need
/// Ctrl, Alt or Win", and released as soon as draw mode is off.
pub struct DrawKeys;

const COLOUR_PREFIX: &str = "inkColour.";

impl DrawKeys {
    /// (id, chord) pairs: undo, redo (two chords), then one per palette colour.
    pub fn chords() -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = [("inkUndo", "Ctrl+Z"), ("inkRedo", "Ctrl+Y"), ("inkRedoShift", "Ctrl+Shift+Z")]
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        v.extend(InkPalette::COLOURS.iter().map(|c| (format!("{COLOUR_PREFIX}{}", c.key), c.key.to_string())));
        v
    }

    /// Whether Ruya holds these keys: in draw mode, unless something open needs them typed: a picker
    /// or Settings, or the ink colour picker (its hex box takes B, C and Ctrl+Z).
    pub fn held(draw_on: bool, modal_open: bool, colour_picker_open: bool) -> bool {
        draw_on && !modal_open && !colour_picker_open
    }

    /// The colour letter a draw-mode hotkey id stands for, or None.
    pub fn colour_key(id: &str) -> Option<char> {
        let rest = id.strip_prefix(COLOUR_PREFIX)?;
        let mut chars = rest.chars();
        let c = chars.next()?;
        chars.next().is_none().then_some(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::HotkeyChord;

    #[test]
    fn draw_keys_undo_redo_then_every_letter() {
        let chords = DrawKeys::chords();
        assert_eq!(13, chords.len());
        assert_eq!(("inkUndo".to_string(), "Ctrl+Z".to_string()), chords[0]);
        assert!(chords.contains(&("inkRedo".into(), "Ctrl+Y".into())));
        assert!(chords.contains(&("inkRedoShift".into(), "Ctrl+Shift+Z".into())));
        for (_, chord) in &chords {
            assert!(HotkeyChord::parse(chord).is_some(), "{chord}");
        }
        for c in InkPalette::COLOURS {
            assert!(chords.contains(&(format!("inkColour.{}", c.key), c.key.to_string())));
        }
        assert_eq!(Some('K'), DrawKeys::colour_key("inkColour.K"));
        assert_eq!(None, DrawKeys::colour_key("inkUndo"));
        assert_eq!(None, DrawKeys::colour_key("inkColour."));
    }

    #[rstest::rstest]
    #[case(true, false, false, true)]
    #[case(false, false, false, false)]
    #[case(true, true, false, false)]
    #[case(true, false, true, false)]
    fn draw_keys_held_only_while_drawing_with_nothing_to_type_into(
        #[case] draw_on: bool,
        #[case] modal: bool,
        #[case] picker: bool,
        #[case] held: bool,
    ) {
        assert_eq!(held, DrawKeys::held(draw_on, modal, picker));
    }
}

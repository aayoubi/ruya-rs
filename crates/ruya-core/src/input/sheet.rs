use std::collections::HashSet;

use super::HotkeyChord;
use crate::ink::InkPalette;
use crate::settings::HotkeySettings;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ShortcutRow {
    pub keys: String,
    pub does: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ShortcutGroup {
    pub title: &'static str,
    pub rows: Vec<ShortcutRow>,
}

fn row(keys: impl Into<String>, does: impl Into<String>) -> ShortcutRow {
    ShortcutRow { keys: keys.into(), does: does.into() }
}

/// The panel's cheatsheet: every shortcut, with the presenter's own hotkeys.
pub fn shortcut_sheet(h: &HotkeySettings) -> Vec<ShortcutGroup> {
    let letters: Vec<String> = InkPalette::COLOURS.iter().map(|c| c.key.to_string()).collect();
    let names: Vec<&str> = InkPalette::COLOURS.iter().map(|c| c.name).collect();
    vec![
        ShortcutGroup {
            title: "Panel",
            rows: vec![row(&h.show_panel, "Show / hide Ruya"), row(&h.add_front_app, "Add the app in front to the share")],
        },
        ShortcutGroup {
            title: "Audience",
            rows: vec![
                row(&h.toggle_freeze, "Freeze / unfreeze"),
                row(&h.toggle_cover, "Hide / unhide"),
                row("Alt+Shift+1…9", "Switch to scene"),
            ],
        },
        ShortcutGroup {
            title: "Tools",
            rows: vec![
                row(&h.zoom, "Zoom on / off"),
                row(&h.draw, "Draw on / off"),
                row(&h.spotlight, "Spotlight on / off"),
                row(&h.fit_to_window, "Fit to window"),
                row(&h.redact, "Redact on / off"),
            ],
        },
        ShortcutGroup {
            title: "Drawing",
            rows: vec![
                row("Ctrl+drag", "Rectangle"),
                row("Shift+drag", "Line"),
                row("Alt+drag", "Circle"),
                row(&h.clear_ink, "Clear ink"),
                row("Ctrl+Z", "Undo"),
                row("Ctrl+Y", "Redo"),
                row(letters.join(" "), format!("Ink colour ({})", names.join(", "))),
            ],
        },
        ShortcutGroup {
            title: "Frame",
            rows: vec![row("Shift+drag", "Fit to window under pointer"), row("Arrows", "Move (Ctrl: 1 px)"), row("Shift+Arrows", "Resize")],
        },
    ]
}

/// The chords Ruya holds right now, so Settings doesn't flag them as taken by another app: show/hide
/// panel always; the rest only while sharing. Matched by the chord itself (any spelling), case
/// insensitively.
pub fn owned_hotkeys(h: &HotkeySettings, sharing: bool) -> impl Fn(&str) -> bool + use<> {
    let mut texts = vec![&h.show_panel];
    if sharing {
        texts.extend([
            &h.toggle_freeze,
            &h.toggle_cover,
            &h.clear_ink,
            &h.zoom,
            &h.draw,
            &h.spotlight,
            &h.fit_to_window,
            &h.redact,
            &h.add_front_app,
        ]);
    }
    let held: HashSet<String> = texts.into_iter().map(|t| HotkeyChord::canonical(t).to_lowercase()).collect();
    move |text: &str| held.contains(&HotkeyChord::canonical(text).to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hk(f: impl FnOnce(&mut HotkeySettings)) -> HotkeySettings {
        let mut h = HotkeySettings::default();
        f(&mut h);
        h
    }

    #[test]
    fn defaults_list_every_hotkey_grouped() {
        let sheet = shortcut_sheet(&HotkeySettings::default());
        assert_eq!(vec!["Panel", "Audience", "Tools", "Drawing", "Frame"], sheet.iter().map(|g| g.title).collect::<Vec<_>>());
        let all: Vec<&ShortcutRow> = sheet.iter().flat_map(|g| &g.rows).collect();
        for keys in ["Win+Alt+S", "Win+Alt+C", "Win+Alt+E", "Ctrl+1", "Ctrl+2", "Ctrl+3", "Ctrl+4", "Ctrl+5", "Alt+Shift+1…9"] {
            assert!(all.iter().any(|r| r.keys == keys), "{keys}");
        }
        assert!(all.iter().any(|r| r.keys == "Ctrl+drag" && r.does == "Rectangle"));
    }

    #[test]
    fn custom_hotkeys_show_up() {
        let sheet = shortcut_sheet(&hk(|h| {
            h.zoom = "Ctrl+Alt+Z".into();
            h.toggle_freeze = "Ctrl+Shift+F9".into();
        }));
        let all: Vec<&ShortcutRow> = sheet.iter().flat_map(|g| &g.rows).collect();
        assert!(all.iter().any(|r| r.keys == "Ctrl+Alt+Z" && r.does == "Zoom on / off"));
        assert!(all.iter().any(|r| r.keys == "Ctrl+Shift+F9" && r.does == "Freeze / unfreeze"));
        assert!(!all.iter().any(|r| r.keys == "Ctrl+1"));
    }

    #[test]
    fn shortcut_sheet_lists_panel_and_add_app() {
        let panel = &shortcut_sheet(&hk(|h| {
            h.show_panel = "Ctrl+Alt+F7".into();
            h.add_front_app = "Ctrl+Alt+F8".into();
        }))[0];
        assert_eq!("Panel", panel.title);
        assert_eq!(vec![row("Ctrl+Alt+F7", "Show / hide Ruya"), row("Ctrl+Alt+F8", "Add the app in front to the share")], panel.rows);
    }

    #[test]
    fn shortcut_sheet_drawing_lists_undo_redo_and_colour_keys() {
        let sheet = shortcut_sheet(&HotkeySettings::default());
        let drawing = &sheet.iter().find(|g| g.title == "Drawing").unwrap().rows;
        assert!(drawing.contains(&row("Ctrl+Z", "Undo")));
        assert!(drawing.contains(&row("Ctrl+Y", "Redo")));
        assert!(drawing.contains(&row(
            "R O Y G C B P M W K",
            "Ink colour (red, orange, yellow, green, light blue, blue, purple, pink, white, black)"
        )));
    }

    #[test]
    fn idle_holds_only_show_panel_in_the_form_settings_looks_up() {
        let owned = owned_hotkeys(&HotkeySettings::default(), false);
        assert!(owned(&HotkeyChord::canonical("Win+Alt+Q")));
        assert!(!owned(&HotkeyChord::canonical("Win+Alt+S")));
        assert!(!owned(&HotkeyChord::canonical("Win+Alt+A")));
    }

    #[test]
    fn sharing_holds_every_configured_hotkey() {
        let owned = owned_hotkeys(&HotkeySettings::default(), true);
        for text in ["Win+Alt+S", "Win+Alt+C", "Win+Alt+E", "Ctrl+1", "Ctrl+2", "Ctrl+3", "Ctrl+4", "Ctrl+5", "Win+Alt+A", "Win+Alt+Q"] {
            assert!(owned(&HotkeyChord::canonical(text)), "{text}");
        }
    }
}

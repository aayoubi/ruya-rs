//! What the Settings window edits (C#: `SettingsWindow`'s state, `Validate` and `BuildResult`),
//! without the window: the hotkey boxes, the Covered choice, colours, sliders, toggles and scenes,
//! the checks that keep Save disabled, and the settings that Save produces.

use crate::input::{HotkeyChord, Modifiers, vk};
use crate::scenes::Scene;
use crate::settings::{AppSettings, FrameColors, HotkeySettings, PlaceholderKind, PlaceholderSettings, SpotlightSettings, ZoomSettings};

/// The sidebar sections, in order.
pub const SECTIONS: [&str; 8] =
    ["General", "Shortcuts", "Drawing", "Spotlight & zoom", "Covered", "Frame colours", "Scenes", "Hidden apps"];

/// The hotkey rows: id, label, hint.
pub const HOTKEY_ROWS: [(&str, &str, &str); 10] = [
    ("toggleFreeze", "Freeze / unfreeze", "Live ⇄ Frozen"),
    ("toggleCover", "Hide / unhide", "Covered ⇄ what you had before"),
    ("clearInk", "Clear ink", "Removes all drawings"),
    ("zoom", "Zoom", "Magnify around the pointer"),
    ("draw", "Draw", "Then drag; Ctrl, Shift, Alt for shapes"),
    ("spotlight", "Spotlight", "Dim everything but the pointer"),
    ("fitToWindow", "Fit to window", "Region takes the current window's size"),
    ("redact", "Redact", "Then drag over what must be blurred"),
    ("showPanel", "Show / hide Ruya", "Works any time, even when not sharing"),
    ("addFrontApp", "Add app in front", "Tiles the app you're in with the share"),
];

/// The Covered backgrounds: kind, label, hint.
pub const COVER_KINDS: [(PlaceholderKind, &str, &str); 10] = [
    (PlaceholderKind::Paused, "Pause", "Black with a calm pause animation and your message"),
    (PlaceholderKind::Aurora, "Aurora", "Soft colour glows drifting over black, with your message"),
    (PlaceholderKind::Constellation, "Constellation", "Drifting stars that link up as they pass, with your message"),
    (PlaceholderKind::Ripples, "Ripples", "Rings spreading out like drops on still water, with your message"),
    (PlaceholderKind::Gradient, "Gradient", "A calm dark gradient with your message"),
    (PlaceholderKind::Blurred, "Blurred", "What the audience last saw, blurred, with your message"),
    (PlaceholderKind::Black, "Black", "Plain black"),
    (PlaceholderKind::White, "White", "Plain white"),
    (PlaceholderKind::Image, "Image", "A picture of your choice"),
    (PlaceholderKind::Video, "Video", "A muted looping video"),
];

/// Spotlight radius slider range (px), dimming (percent), zoom (×).
pub const RADIUS_RANGE: (f32, f32) = (40.0, 600.0);
pub const DIM_RANGE: (f32, f32) = (20.0, 90.0);
pub const ZOOM_RANGE: (f32, f32) = (1.5, 4.0);

fn hotkey_text(h: &HotkeySettings, id: &str) -> String {
    match id {
        "toggleFreeze" => &h.toggle_freeze,
        "toggleCover" => &h.toggle_cover,
        "clearInk" => &h.clear_ink,
        "zoom" => &h.zoom,
        "draw" => &h.draw,
        "spotlight" => &h.spotlight,
        "fitToWindow" => &h.fit_to_window,
        "redact" => &h.redact,
        "showPanel" => &h.show_panel,
        "addFrontApp" => &h.add_front_app,
        _ => "",
    }
    .to_string()
}

/// The chord typed into a hotkey box, from a key name (a letter, digit, F-key or a named key such as
/// "Space", "PageUp", "escape") and the modifiers held. `None` for keys a hotkey can't use (a
/// modifier on its own, Tab, anything without a name that round-trips).
pub fn chord_from_key(key: &str, ctrl: bool, alt: bool, shift: bool, win: bool) -> Option<String> {
    let name = match key.to_ascii_lowercase().as_str() {
        "escape" => "Esc".to_string(),
        "printscreen" | "print" => "PrintScreen".to_string(),
        "control" | "ctrl" | "alt" | "shift" | "win" | "platform" | "super" | "cmd" | "function" | "fn" | "tab" => return None,
        _ => key.to_string(),
    };
    let virtual_key = vk::from_name(&name)?;
    if matches!(virtual_key, vk::TAB | vk::SHIFT | vk::CONTROL | vk::MENU | vk::LWIN | vk::RWIN)
        || (vk::LSHIFT..=vk::RMENU).contains(&virtual_key)
    {
        return None;
    }
    let mut m = Modifiers::NONE;
    for (on, flag) in [(ctrl, Modifiers::CTRL), (alt, Modifiers::ALT), (shift, Modifiers::SHIFT), (win, Modifiers::WIN)] {
        if on {
            m |= flag;
        }
    }
    Some(HotkeyChord::new(m, virtual_key).to_string())
}

/// Where the draft stands: the problem under each hotkey box ("" when fine), whether the file of an
/// Image or Video background exists, and whether Save is allowed.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Validation {
    pub hotkey_errors: Vec<(String, String)>,
    pub file_ok: bool,
    pub can_save: bool,
}

impl Validation {
    pub fn hotkey_error(&self, id: &str) -> &str {
        self.hotkey_errors.iter().find(|(i, _)| i == id).map_or("", |(_, e)| e.as_str())
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct SettingsDraft {
    original: AppSettings,
    /// Hotkey box texts, in [`HOTKEY_ROWS`] order.
    pub hotkeys: Vec<(String, String)>,
    pub kind: PlaceholderKind,
    pub path: String,
    pub message: String,
    pub live: String,
    pub frozen: String,
    pub covered: String,
    pub ink_color: String,
    pub ink_width: f32,
    pub radius: f32,
    /// Spotlight dimming, percent.
    pub dim: f32,
    pub zoom: f32,
    pub start_covered: bool,
    pub audience_preview: bool,
    pub follow_me: bool,
    pub share_reminder: bool,
    pub teams_suggestion: bool,
    pub compact_panel: bool,
    pub scenes: Vec<Scene>,
    /// Exe names, lower-case.
    pub hidden_apps: Vec<String>,
    pub hide_notifications: bool,
}

impl SettingsDraft {
    pub fn new(s: &AppSettings) -> Self {
        Self {
            original: s.clone(),
            hotkeys: HOTKEY_ROWS.iter().map(|(id, _, _)| (id.to_string(), hotkey_text(&s.hotkeys, id))).collect(),
            kind: s.placeholder.kind,
            path: s.placeholder.path.clone().unwrap_or_default(),
            message: s.placeholder.message.clone(),
            live: s.colors.live.clone(),
            frozen: s.colors.frozen.clone(),
            covered: s.colors.covered.clone(),
            ink_color: s.ink_color.clone(),
            ink_width: s.ink_width,
            radius: s.spotlight.radius,
            dim: (s.spotlight.dim * 100.0).round(),
            zoom: s.zoom.level,
            start_covered: s.start_covered,
            audience_preview: !s.hide_audience_preview,
            follow_me: s.follow_me,
            share_reminder: !s.hide_share_reminder,
            teams_suggestion: !s.hide_teams_suggestion,
            compact_panel: s.compact_panel,
            scenes: s.scenes.clone(),
            hidden_apps: s.hidden_apps.clone(),
            hide_notifications: s.hide_windows_notifications,
        }
    }

    /// Hides `exe` (once, lower-case).
    pub fn add_hidden_app(&mut self, exe: &str) {
        self.hidden_apps = AppSettings::normal_hidden_apps(self.hidden_apps.drain(..).chain([exe.to_string()]));
    }

    pub fn remove_hidden_app(&mut self, i: usize) {
        if i < self.hidden_apps.len() {
            self.hidden_apps.remove(i);
        }
    }

    pub fn hotkey(&self, id: &str) -> &str {
        self.hotkeys.iter().find(|(i, _)| i == id).map_or("", |(_, t)| t.as_str())
    }

    pub fn set_hotkey(&mut self, id: &str, text: impl Into<String>) {
        if let Some((_, t)) = self.hotkeys.iter_mut().find(|(i, _)| i == id) {
            *t = text.into();
        }
    }

    pub fn needs_file(&self) -> bool {
        matches!(self.kind, PlaceholderKind::Image | PlaceholderKind::Video)
    }

    pub fn rename_scene(&mut self, i: usize, name: impl Into<String>) {
        if let Some(s) = self.scenes.get_mut(i) {
            s.name = name.into();
        }
    }

    pub fn move_scene(&mut self, i: usize, delta: isize) {
        let j = i as isize + delta;
        if i < self.scenes.len() && j >= 0 && (j as usize) < self.scenes.len() {
            self.scenes.swap(i, j as usize);
        }
    }

    pub fn delete_scene(&mut self, i: usize) {
        if i < self.scenes.len() {
            self.scenes.remove(i);
        }
    }

    /// `owns`: Ruya itself holds this chord (so it is no conflict). `taken`: another app holds it
    /// (a trial registration fails). `exists`: the file is there.
    pub fn validate(
        &self,
        owns: impl Fn(&str) -> bool,
        mut taken: impl FnMut(&str, HotkeyChord) -> bool,
        exists: impl Fn(&str) -> bool,
    ) -> Validation {
        let mut ok = true;
        let mut seen: Vec<String> = Vec::new();
        let mut errors = Vec::new();
        for (id, text) in &self.hotkeys {
            let msg = match HotkeyChord::parse(text) {
                None => "Not a valid key combination",
                Some(c) if !c.is_usable_global() => "Add Ctrl, Alt or Win",
                Some(c) if seen.iter().any(|s| s.eq_ignore_ascii_case(&c.to_string())) => "Used twice",
                Some(c) => {
                    seen.push(c.to_string());
                    if !owns(&c.to_string()) && taken(id, c) { "In use by another app" } else { "" }
                }
            };
            ok &= msg.is_empty();
            errors.push((id.clone(), msg.to_string()));
        }
        let file_ok = !self.needs_file() || exists(&self.path);
        Validation { hotkey_errors: errors, file_ok, can_save: ok && file_ok }
    }

    /// The edited settings: the original with every field the window shows replaced.
    pub fn build(&self) -> AppSettings {
        let hk = |id: &str| {
            let t = self.hotkey(id);
            HotkeyChord::parse(t).map_or(t.to_string(), |c| c.to_string())
        };
        let message = self.message.trim();
        AppSettings {
            hotkeys: HotkeySettings {
                toggle_freeze: hk("toggleFreeze"),
                toggle_cover: hk("toggleCover"),
                clear_ink: hk("clearInk"),
                zoom: hk("zoom"),
                draw: hk("draw"),
                spotlight: hk("spotlight"),
                fit_to_window: hk("fitToWindow"),
                redact: hk("redact"),
                show_panel: hk("showPanel"),
                add_front_app: hk("addFrontApp"),
            },
            placeholder: PlaceholderSettings {
                kind: self.kind,
                path: self.needs_file().then(|| self.path.clone()),
                message: if self.message.trim().is_empty() { String::new() } else { message.to_string() },
            },
            colors: FrameColors { live: self.live.clone(), frozen: self.frozen.clone(), covered: self.covered.clone() },
            ink_color: self.ink_color.clone(),
            ink_width: self.ink_width.clamp(AppSettings::MIN_INK_WIDTH, AppSettings::MAX_INK_WIDTH),
            spotlight: SpotlightSettings { radius: self.radius, dim: self.dim / 100.0 },
            zoom: ZoomSettings { level: self.zoom },
            start_covered: self.start_covered,
            hide_audience_preview: !self.audience_preview,
            follow_me: self.follow_me,
            hide_share_reminder: !self.share_reminder,
            hide_teams_suggestion: !self.teams_suggestion,
            compact_panel: self.compact_panel,
            hidden_apps: self.hidden_apps.clone(),
            hide_windows_notifications: self.hide_notifications,
            scenes: self
                .scenes
                .iter()
                .map(|s| Scene { name: if s.name.trim().is_empty() { "Scene".into() } else { s.name.trim().to_string() }, ..s.clone() })
                .collect(),
            ..self.original.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{CropInsets, RectI};

    fn free(_: &str, _: HotkeyChord) -> bool {
        false
    }

    fn there(_: &str) -> bool {
        true
    }

    #[test]
    fn defaults_are_valid_and_there_are_eight_sections() {
        let s = AppSettings {
            scenes: vec![
                Scene::for_region("Slides", RectI::new(0, 0, 1280, 720)),
                Scene::for_window("Code", "Code.exe", "X", "main.rs", CropInsets::NONE),
            ],
            ..Default::default()
        };
        let v = SettingsDraft::new(&s).validate(|_| false, free, there);
        assert!(v.hotkey_errors.iter().all(|(_, e)| e.is_empty()), "{:?}", v.hotkey_errors);
        assert!(v.can_save);
        assert_eq!(SECTIONS.len(), 8);
    }

    #[test]
    fn draft_adds_hidden_apps_once_lower_case() {
        let mut d = SettingsDraft::new(&AppSettings::default());
        d.add_hidden_app("Teams.EXE");
        d.add_hidden_app("teams.exe");
        d.add_hidden_app("olk.exe");
        assert_eq!(d.hidden_apps, vec!["teams.exe".to_string(), "olk.exe".to_string()]);
        d.remove_hidden_app(0);
        d.hide_notifications = true;
        let r = d.build();
        assert_eq!(r.hidden_apps, vec!["olk.exe".to_string()]);
        assert!(r.hide_windows_notifications);
        assert!(SettingsDraft::new(&r).hide_notifications);
    }

    #[test]
    fn a_chord_ruya_holds_is_no_conflict() {
        // Ruya holds Win+Alt+Q for as long as it runs, so a trial registration of it fails: Settings
        // must not take that for another app's.
        let h = HotkeySettings::default();
        let show_panel = HotkeyChord::parse(&h.show_panel).unwrap();
        let taken = move |_: &str, c: HotkeyChord| c == show_panel;
        let v = SettingsDraft::new(&AppSettings::default()).validate(crate::input::owned_hotkeys(&h, false), taken, there);
        assert_eq!(v.hotkey_error("showPanel"), "");
        assert!(v.can_save);
        // Without knowing Ruya holds it, it would look taken.
        let v = SettingsDraft::new(&AppSettings::default()).validate(|_| false, taken, there);
        assert_eq!(v.hotkey_error("showPanel"), "In use by another app");
    }

    #[test]
    fn problems_under_the_boxes() {
        let mut d = SettingsDraft::new(&AppSettings::default());
        d.set_hotkey("zoom", "Shift+Z");
        d.set_hotkey("draw", "nonsense");
        d.set_hotkey("spotlight", "Ctrl+2"); // the same as draw's default, but draw is invalid now
        d.set_hotkey("redact", "ctrl+3"); // spotlight's old default: fine
        d.set_hotkey("fitToWindow", "Ctrl+2"); // twice
        let v = d.validate(|_| false, |id, _| id == "clearInk", there);
        assert_eq!(v.hotkey_error("zoom"), "Add Ctrl, Alt or Win");
        assert_eq!(v.hotkey_error("draw"), "Not a valid key combination");
        assert_eq!(v.hotkey_error("spotlight"), "");
        assert_eq!(v.hotkey_error("fitToWindow"), "Used twice");
        assert_eq!(v.hotkey_error("clearInk"), "In use by another app");
        assert!(!v.can_save);
    }

    #[test]
    fn reminders_round_trip_as_on_by_default() {
        let mut d = SettingsDraft::new(&AppSettings::default());
        assert!(d.share_reminder && d.teams_suggestion);
        d.share_reminder = false;
        let r = d.build();
        assert!(r.hide_share_reminder && !r.hide_teams_suggestion);
    }

    #[test]
    fn audience_preview_and_follow_me_round_trip() {
        let mut d = SettingsDraft::new(&AppSettings { hide_audience_preview: true, follow_me: false, ..Default::default() });
        assert!(!d.audience_preview);
        assert!(!d.follow_me);
        d.audience_preview = true;
        d.follow_me = true;
        let r = d.build();
        assert!(!r.hide_audience_preview);
        assert!(r.follow_me);
    }

    #[test]
    fn the_result_carries_scene_edits_and_keeps_everything_else() {
        let s = AppSettings {
            zoom: ZoomSettings { level: 3.0 },
            spotlight: SpotlightSettings { radius: 200.0, dim: 0.5 },
            placeholder: PlaceholderSettings { kind: PlaceholderKind::Blurred, path: None, message: "Back soon".into() },
            start_covered: true,
            follow_me: true,
            panel_position: Some(crate::geometry::PointI::new(5, 6)),
            scenes: vec![
                Scene::for_region("A", RectI::new(0, 0, 100, 100)),
                Scene::for_region("B", RectI::new(0, 0, 200, 100)),
                Scene::for_region("C", RectI::new(0, 0, 300, 100)),
            ],
            ..Default::default()
        };
        let mut d = SettingsDraft::new(&s);
        d.rename_scene(2, "  Charts ");
        d.move_scene(2, -1);
        d.delete_scene(0);
        let r = d.build();
        assert_eq!(r.scenes.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Charts", "B"]);
        assert_eq!(AppSettings { scenes: r.scenes.clone(), hotkeys: r.hotkeys.clone(), ..s.clone() }, r, "nothing else changed");
        let norm = |t: &str| HotkeyChord::parse(t).map_or(t.to_string(), |c| c.to_string());
        assert_eq!(r.hotkeys.zoom, norm(&s.hotkeys.zoom), "same chords, written canonically");
        assert_eq!(r.hotkeys.show_panel, norm(&s.hotkeys.show_panel));
    }

    #[test]
    fn a_missing_placeholder_file_disables_save() {
        let s = AppSettings {
            placeholder: PlaceholderSettings { kind: PlaceholderKind::Video, path: Some(r"C:\nope.mp4".into()), message: String::new() },
            ..Default::default()
        };
        let v = SettingsDraft::new(&s).validate(|_| false, free, |_| false);
        assert!(!v.file_ok);
        assert!(!v.can_save);
        // Another background needs no file.
        let mut d = SettingsDraft::new(&s);
        d.kind = PlaceholderKind::Paused;
        assert!(d.validate(|_| false, free, |_| false).can_save);
        assert_eq!(d.build().placeholder.path, None);
    }

    #[test]
    fn chords_from_keys() {
        assert_eq!(chord_from_key("s", false, true, false, true).as_deref(), Some("Alt+Win+S"));
        assert_eq!(chord_from_key("f5", true, false, false, false).as_deref(), Some("Ctrl+F5"));
        assert_eq!(chord_from_key("escape", true, false, false, false).as_deref(), Some("Ctrl+Esc"));
        assert_eq!(chord_from_key("pageup", true, false, true, false).as_deref(), Some("Ctrl+Shift+PageUp"));
        assert_eq!(chord_from_key("1", true, false, false, false).as_deref(), Some("Ctrl+1"));
        assert_eq!(chord_from_key("shift", true, false, true, false), None);
        assert_eq!(chord_from_key("tab", true, false, false, false), None);
        assert_eq!(chord_from_key("§", true, false, false, false), None);
    }
}

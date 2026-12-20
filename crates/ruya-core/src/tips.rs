//! Guidance for the presenter, beyond the C# app: the reminder to share Ruya's window in the
//! meeting app, the suggestion to mirror with Ruya when Teams starts, how long the hotkey hint
//! shows, and what a notice offers to do about itself.

/// Teams' executables: the new Teams, then classic Teams.
pub const TEAMS_EXES: [&str; 2] = ["ms-teams.exe", "teams.exe"];

/// Whether `exe` (a file name or a path) is Teams.
pub fn is_teams(exe: &str) -> bool {
    let name = exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_ascii_lowercase();
    TEAMS_EXES.contains(&name.as_str())
}

/// Notices when an app starts, from repeated looks at whether it runs. The first look only sets
/// the baseline: an app already running when Ruya starts is not "starting".
#[derive(Debug, Default)]
pub struct AppStartWatch {
    running: Option<bool>,
}

impl AppStartWatch {
    /// Records a look; true when the app was not running at the last look and is now.
    pub fn observe(&mut self, running: bool) -> bool {
        let started = self.running == Some(false) && running;
        self.running = Some(running);
        started
    }
}

/// The panel's hotkey hint ("Win+Alt+S freeze · Win+Alt+C hide") shows for this many shares.
pub const HINT_SHARES: i32 = 3;

/// How long Ruya has been mirroring, for the panel's badge: "0:42", "12:04", "1:02:03".
pub fn format_elapsed(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// The first-run tour on the idle panel: a title and a line per step.
pub const TOUR: [(&str, &str); 3] = [
    ("Mirror what you'll present", "A region, a window or a whole screen: Ruya copies it into one window, live."),
    (
        "Share Ruya's window in Teams",
        "In Teams choose Share, then “🟢\u{a0}Ruya\u{a0}Sharing\u{a0}Window”. Switch what Ruya mirrors any time; Teams never notices.",
    ),
    (
        "Freeze or cover in a keystroke",
        "Freeze holds the picture while you look something up; Cover shows a placeholder. The panel shows both hotkeys.",
    ),
];

/// What a notice's button does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoticeAction {
    /// The shared window or screen went away: mirror something else (the list).
    MirrorAnother,
    /// Settings, at this page (an index into `settings::draft::SECTIONS`).
    OpenSettings(usize),
    /// The output window overlaps what is shared: park it off-screen again.
    HideOutput,
}

impl NoticeAction {
    /// The button's label.
    pub fn label(self) -> &'static str {
        match self {
            NoticeAction::MirrorAnother => "Mirror another…",
            NoticeAction::OpenSettings(_) => "Open Settings",
            NoticeAction::HideOutput => "Hide output",
        }
    }

    /// What can be done about a notice, from its text (the session's and the app's wording).
    pub fn for_notice(text: &str) -> Option<NoticeAction> {
        use crate::settings::draft::SECTIONS;
        let page = |name: &str| SECTIONS.iter().position(|s| *s == name).unwrap_or(0);
        if (text.contains("was closed") && !text.contains("tile")) || text.contains("monitor was disconnected") {
            Some(NoticeAction::MirrorAnother)
        } else if text.contains("is in use by another app") {
            Some(NoticeAction::OpenSettings(page("Shortcuts")))
        } else if text.contains("Remove one in Settings") {
            Some(NoticeAction::OpenSettings(page("Scenes")))
        } else if text.contains("output window overlaps") {
            Some(NoticeAction::HideOutput)
        } else if text.starts_with("Placeholder file not found")
            || text.starts_with("Could not open image")
            || text.starts_with("Could not open video")
        {
            Some(NoticeAction::OpenSettings(page("Covered")))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_reads_like_a_clock() {
        assert_eq!(format_elapsed(0), "0:00");
        assert_eq!(format_elapsed(42), "0:42");
        assert_eq!(format_elapsed(12 * 60 + 4), "12:04");
        assert_eq!(format_elapsed(3600 + 2 * 60 + 3), "1:02:03");
    }

    #[test]
    fn teams_by_file_name_or_path() {
        assert!(is_teams("ms-teams.exe"));
        assert!(is_teams(r"C:\Program Files\WindowsApps\MSTeams_x64\MS-Teams.exe"));
        assert!(is_teams("Teams.exe"));
        assert!(!is_teams("steams.exe"));
        assert!(!is_teams("zoom.exe"));
    }

    #[test]
    fn a_start_is_a_change_from_not_running() {
        let mut w = AppStartWatch::default();
        assert!(!w.observe(true), "already running when Ruya starts");
        assert!(!w.observe(true));
        assert!(!w.observe(false));
        assert!(w.observe(true), "started");
        assert!(!w.observe(true), "once");
    }

    #[test]
    fn a_first_look_without_the_app_then_a_start() {
        let mut w = AppStartWatch::default();
        assert!(!w.observe(false));
        assert!(w.observe(true));
    }

    #[test]
    fn notices_offer_what_fixes_them() {
        use crate::settings::draft::SECTIONS;
        assert_eq!(NoticeAction::for_notice("The shared window was closed."), Some(NoticeAction::MirrorAnother));
        assert_eq!(NoticeAction::for_notice("The shared monitor was disconnected."), Some(NoticeAction::MirrorAnother));
        assert_eq!(NoticeAction::for_notice("“Deck” was closed. Its tile shows the placeholder."), None);
        let Some(NoticeAction::OpenSettings(i)) = NoticeAction::for_notice("Hotkey Win+Alt+S is in use by another app.") else {
            panic!("a taken hotkey opens Settings")
        };
        assert_eq!(SECTIONS[i], "Shortcuts");
        let Some(NoticeAction::OpenSettings(i)) = NoticeAction::for_notice("You already have 9 scenes. Remove one in Settings first.")
        else {
            panic!("full scenes open Settings")
        };
        assert_eq!(SECTIONS[i], "Scenes");
        assert_eq!(
            NoticeAction::for_notice("The output window overlaps the shared region. Move it to another monitor."),
            Some(NoticeAction::HideOutput)
        );
        let Some(NoticeAction::OpenSettings(i)) = NoticeAction::for_notice("Placeholder file not found: C:\\a.png") else {
            panic!("a missing placeholder file opens Settings")
        };
        assert_eq!(SECTIONS[i], "Covered");
        assert_eq!(NoticeAction::for_notice("Tile up to 4 windows."), None);
    }
}

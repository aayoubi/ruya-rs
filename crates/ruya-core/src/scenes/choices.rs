use super::WindowCandidate;
use crate::geometry::{PointI, RectI, area};
use crate::window::WindowId;

/// One entry of the panel's screen list: a whole monitor (physical pixels), how to name it, and
/// whether it is being shared.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ScreenChoice {
    pub bounds: RectI,
    pub name: String,
    pub detail: String,
    pub is_shared: bool,
}

/// The panel's screen list, numbered left to right (then top to bottom), the way they sit on the
/// desk. The primary monitor is the one holding (0,0). `shared` is the shared region; only an exact
/// whole screen marks one.
pub fn screen_choices(monitors: &[RectI], shared: Option<RectI>) -> Vec<ScreenChoice> {
    let mut sorted = monitors.to_vec();
    sorted.sort_by_key(|m| (m.x, m.y)); // stable, as LINQ OrderBy/ThenBy
    sorted
        .into_iter()
        .enumerate()
        .map(|(i, m)| ScreenChoice {
            bounds: m,
            name: format!("Screen {}", i + 1),
            detail: format!("{} × {}{}", m.width, m.height, if m.contains(PointI::new(0, 0)) { " · primary" } else { "" }),
            is_shared: Some(m) == shared,
        })
        .collect()
}

/// One entry of the panel's window list: the title to show, the app it belongs to, and whether it
/// is being shared.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WindowChoice {
    pub hwnd: WindowId,
    pub title: String,
    pub app: String,
    pub is_shared: bool,
}

/// The panel's window list: keeps the order (front-most first) and leaves out untitled windows,
/// which nobody can tell apart.
pub fn window_choices(candidates: &[WindowCandidate], shared: Option<WindowId>) -> Vec<WindowChoice> {
    candidates
        .iter()
        .filter(|c| !c.title.trim().is_empty())
        .map(|c| WindowChoice {
            hwnd: c.hwnd,
            title: c.title.trim().into(),
            app: app_name(&c.exe).into(),
            is_shared: Some(c.hwnd) == shared,
        })
        .collect()
}

/// "msedge.exe" → "msedge".
pub fn app_name(exe: &str) -> &str {
    let n = exe.len();
    if n >= 4 && exe.is_char_boundary(n - 4) && exe[n - 4..].eq_ignore_ascii_case(".exe") { &exe[..n - 4] } else { exe }
}

/// The panel's "Sharing …" line: says exactly what the audience is looking at.
pub struct NowSharing;

impl NowSharing {
    pub fn for_window(title: &str, app: &str, cropped: bool) -> String {
        let title = title.trim();
        let text = if title.is_empty() {
            app.to_string()
        } else if app.is_empty() {
            title.to_string()
        } else {
            format!("{title} · {app}")
        };
        if cropped { format!("{text} · cropped") } else { text }
    }

    /// A whole screen is named as in the screen list; part of one gives its size and the screen it is on.
    pub fn for_region(region: RectI, monitors: &[RectI]) -> String {
        let screens = screen_choices(monitors, Some(region));
        if let Some(whole) = screens.iter().find(|s| s.is_shared) {
            return format!("{} · {} × {}", whole.name, whole.bounds.width, whole.bounds.height);
        }
        // LINQ OrderByDescending(...).FirstOrDefault(): the first of the largest.
        let mut on: Option<(&ScreenChoice, i64)> = None;
        for s in &screens {
            let a = area(s.bounds.intersect(&region));
            if on.is_none_or(|(_, b)| a > b) {
                on = Some((s, a));
            }
        }
        match on {
            None => format!("Region {} × {}", region.width, region.height),
            Some((s, _)) => format!("Region {} × {} on {}", region.width, region.height, s.name),
        }
    }

    /// The panel's line while several windows are tiled (in a grid, or as arranged): their labels in
    /// order, each shortened to 24 characters.
    pub fn for_tiled(labels: &[&str], arranged: bool) -> String {
        const MAX_LABEL: usize = 24;
        let short: Vec<String> = labels
            .iter()
            .map(|l| if l.chars().count() > MAX_LABEL { format!("{}…", super::truncate_chars(l, MAX_LABEL - 1)) } else { l.to_string() })
            .collect();
        format!("{} · {} windows: {}", if arranged { "Arranged" } else { "Tiled" }, labels.len(), short.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_keep_order_skip_untitled_name_the_app_mark_the_shared_one() {
        let candidates = [
            WindowCandidate::new(WindowId(1), "msedge.exe", "Chrome_WidgetWin_1", "Docs – Edge"),
            WindowCandidate::new(WindowId(2), "explorer.exe", "SomeHelper", "   "),
            WindowCandidate::new(WindowId(3), "Code.exe", "Chrome_WidgetWin_1", "main.cs – VS Code"),
            WindowCandidate::new(WindowId(4), "", "Unknown", "Mystery"),
        ];
        let choice = |h, t: &str, a: &str, s| WindowChoice { hwnd: WindowId(h), title: t.into(), app: a.into(), is_shared: s };
        assert_eq!(
            vec![choice(1, "Docs – Edge", "msedge", false), choice(3, "main.cs – VS Code", "Code", true), choice(4, "Mystery", "", false)],
            window_choices(&candidates, Some(WindowId(3)))
        );
    }

    #[test]
    fn choices_nothing_shared_none_marked() {
        assert!(!window_choices(&[WindowCandidate::new(WindowId(1), "a.exe", "c", "A")], None).iter().any(|c| c.is_shared));
    }

    #[test]
    fn screens_numbered_left_to_right_sized_and_primary_marked_shared_one_marked() {
        let monitors = [RectI::new(0, 0, 2560, 1440), RectI::new(-1920, 200, 1920, 1080), RectI::new(2560, -300, 1080, 1920)];
        let sc = |b, n: &str, d: &str, s| ScreenChoice { bounds: b, name: n.into(), detail: d.into(), is_shared: s };
        assert_eq!(
            vec![
                sc(RectI::new(-1920, 200, 1920, 1080), "Screen 1", "1920 × 1080", false),
                sc(RectI::new(0, 0, 2560, 1440), "Screen 2", "2560 × 1440 · primary", false),
                sc(RectI::new(2560, -300, 1080, 1920), "Screen 3", "1080 × 1920", true),
            ],
            screen_choices(&monitors, Some(RectI::new(2560, -300, 1080, 1920)))
        );
    }

    #[test]
    fn screens_stacked_vertically_top_first() {
        let s = screen_choices(&[RectI::new(0, 0, 1920, 1080), RectI::new(0, -1080, 1920, 1080)], None);
        assert_eq!(vec![RectI::new(0, -1080, 1920, 1080), RectI::new(0, 0, 1920, 1080)], s.iter().map(|s| s.bounds).collect::<Vec<_>>());
    }

    #[test]
    fn screens_a_region_that_is_not_a_whole_screen_marks_none() {
        assert!(!screen_choices(&[RectI::new(0, 0, 1920, 1080)], Some(RectI::new(0, 0, 1920, 1000))).iter().any(|s| s.is_shared));
    }

    const MONITORS: [RectI; 2] = [RectI::new(0, 0, 2560, 1440), RectI::new(-1920, 0, 1920, 1080)];

    #[test]
    fn window_title_and_app_cropped_noted() {
        assert_eq!("Docs – Edge · msedge", NowSharing::for_window("Docs – Edge", "msedge", false));
        assert_eq!("Docs – Edge · msedge · cropped", NowSharing::for_window(" Docs – Edge ", "msedge", true));
        assert_eq!("msedge", NowSharing::for_window("", "msedge", false));
    }

    #[test]
    fn whole_screen_named_like_the_screen_list() {
        assert_eq!("Screen 2 · 2560 × 1440", NowSharing::for_region(RectI::new(0, 0, 2560, 1440), &MONITORS));
    }

    #[test]
    fn part_of_a_screen_size_and_which_screen() {
        assert_eq!("Region 800 × 600 on Screen 1", NowSharing::for_region(RectI::new(-1000, 100, 800, 600), &MONITORS));
    }

    #[test]
    fn for_tiled_lists_labels() {
        assert_eq!(
            "Tiled · 2 windows: Slides · PowerPoint, bash · Terminal",
            NowSharing::for_tiled(&["Slides · PowerPoint", "bash · Terminal"], false)
        );
    }

    #[test]
    fn for_tiled_shortens_long_labels() {
        let long = "x".repeat(40);
        assert_eq!(format!("Tiled · 2 windows: {}…, short", "x".repeat(23)), NowSharing::for_tiled(&[&long, "short"], false));
    }

    #[test]
    fn for_tiled_arranged_says_arranged() {
        assert_eq!("Arranged · 2 windows: PowerPoint, Excel", NowSharing::for_tiled(&["PowerPoint", "Excel"], true));
    }

    #[test]
    fn app_name_strips_exe_in_any_case() {
        assert_eq!("POWERPNT", app_name("POWERPNT.EXE"));
        assert_eq!("a", app_name("a.Exe"));
        assert_eq!(".exe", app_name(".exe.exe"));
        assert_eq!("€", app_name("€"));
    }
}

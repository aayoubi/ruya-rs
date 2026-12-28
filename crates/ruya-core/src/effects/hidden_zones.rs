//! Hidden apps: the parts of the screen that show a hidden app's windows (or, with the switch, a
//! Windows notification), as gray zones for the audience. Pure: the platform lists the desktop's
//! windows, this decides what to gray.

use std::collections::HashMap;
use std::time::Duration;

use crate::geometry::{PointI, RectI};
use crate::scenes::app_name;
use crate::settings::AppSettings;
use crate::window::WindowId;

/// Processes that draw Windows' notification pop-ups and the notification centre.
const NOTIFICATION_EXES: [&str; 2] = ["shellexperiencehost.exe", "shellhost.exe"];

/// What to hide.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct HiddenApps {
    /// Exe names (any case).
    pub exes: Vec<String>,
    /// Windows notification windows too.
    pub notifications: bool,
}

impl HiddenApps {
    /// None when nothing is hidden.
    pub fn from_settings(s: &AppSettings) -> Option<HiddenApps> {
        (!s.hidden_apps.is_empty() || s.hide_windows_notifications)
            .then(|| HiddenApps { exes: s.hidden_apps.clone(), notifications: s.hide_windows_notifications })
    }

    fn listed(&self, exe: &str) -> bool {
        !exe.is_empty() && self.exes.iter().any(|e| e.eq_ignore_ascii_case(exe))
    }

    fn notification(&self, w: &DesktopWindow) -> bool {
        let min = HiddenZones::MIN_NOTIFICATION;
        self.notifications
            && NOTIFICATION_EXES.iter().any(|e| e.eq_ignore_ascii_case(&w.exe))
            && w.bounds.width >= min
            && w.bounds.height >= min
    }

    /// Whether the window is grayed: its app (or its root owner's: a helper process's popup) is
    /// listed, or it is a notification and those are hidden.
    pub fn hides(&self, w: &DesktopWindow) -> bool {
        self.listed(&w.exe) || self.listed(&w.owner_exe) || self.notification(w)
    }

    fn label(&self, w: &DesktopWindow) -> String {
        if self.listed(&w.exe) {
            app_name(&w.exe).to_string()
        } else if self.listed(&w.owner_exe) {
            app_name(&w.owner_exe).to_string()
        } else {
            "Notification".into()
        }
    }
}

/// Hiding for one monitor capture: what to hide, where the captured frame's top-left is on screen
/// (texture → screen is `+origin`) and the zones' colour (straight RGBA, 0–1).
#[derive(Clone, PartialEq, Debug)]
pub struct Hiding {
    pub apps: HiddenApps,
    pub origin: PointI,
    pub color: [f32; 4],
}

/// A visible top-level window, as listed front to back.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DesktopWindow {
    pub id: WindowId,
    /// Its frame on screen (physical px).
    pub bounds: RectI,
    /// Its process's exe name, lower-case.
    pub exe: String,
    /// The exe of its root owner's process (equal to `exe` when unowned).
    pub owner_exe: String,
    /// An ordinary opaque window: what it covers can't be seen. When in doubt, false.
    pub occludes: bool,
}

/// A gray zone, in output pixels (relative to the shared region).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HiddenZone {
    pub rect: RectI,
    /// The app's name, shown in the zone when there is room.
    pub label: String,
}

/// The zones frame after frame (render thread).
#[derive(Default)]
pub struct HiddenZones {
    previous: Vec<HiddenZone>,
    first_seen: HashMap<WindowId, Duration>,
}

impl HiddenZones {
    /// Grows each zone past the window's frame (shadows, rounding, a frame of latency).
    pub const PAD: i32 = 4;
    /// The pad of a window that just appeared: pop-ups slide or fade in off their final frame.
    pub const NEW_PAD: i32 = 48;
    pub const NEW_FOR: Duration = Duration::from_millis(500);
    /// Smaller notification-process windows are never hidden (ShellHost keeps a 1×1 window up).
    pub const MIN_NOTIFICATION: i32 = 16;

    pub fn new() -> Self {
        Self::default()
    }

    /// The zones for a frame of `region` (screen px) with `windows` front first, at `now` (any
    /// monotonic clock). Also returns the previous frame's zones, so a window that moved between
    /// two frames stays covered at both places.
    pub fn update(&mut self, windows: &[DesktopWindow], apps: &HiddenApps, region: RectI, now: Duration) -> Vec<HiddenZone> {
        self.first_seen.retain(|id, _| windows.iter().any(|w| w.id == *id));
        let mut zones = Vec::new();
        for (i, w) in windows.iter().enumerate() {
            if !apps.hides(w) {
                continue;
            }
            let seen = *self.first_seen.entry(w.id).or_insert(now);
            let pad = if now.saturating_sub(seen) < Self::NEW_FOR { Self::NEW_PAD } else { Self::PAD };
            let mut parts = vec![w.bounds];
            for front in windows[..i].iter().filter(|f| f.occludes && !apps.hides(f)) {
                parts = parts.into_iter().flat_map(|p| subtract(p, front.bounds)).collect();
            }
            let label = apps.label(w);
            for p in parts {
                let r = RectI::new(p.x - pad, p.y - pad, p.width + 2 * pad, p.height + 2 * pad).intersect(&region);
                if !r.size().is_empty() {
                    zones.push(HiddenZone { rect: r.offset(PointI::new(-region.x, -region.y)), label: label.clone() });
                }
            }
        }
        let current = zones.clone();
        for z in std::mem::take(&mut self.previous) {
            if !zones.iter().any(|c| c.rect == z.rect) {
                zones.push(z);
            }
        }
        self.previous = current;
        zones
    }
}

/// `r` without `cut`: up to four bands (above, below, left, right of the overlap).
fn subtract(r: RectI, cut: RectI) -> Vec<RectI> {
    let o = r.intersect(&cut);
    if o.size().is_empty() {
        return vec![r];
    }
    [
        RectI::from_edges(r.x, r.y, r.right(), o.y),
        RectI::from_edges(r.x, o.bottom(), r.right(), r.bottom()),
        RectI::from_edges(r.x, o.y, o.x, o.bottom()),
        RectI::from_edges(o.right(), o.y, r.right(), o.bottom()),
    ]
    .into_iter()
    .filter(|b| !b.size().is_empty())
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RectI = RectI::new(0, 0, 1920, 1080);

    fn win(id: isize, exe: &str, bounds: RectI) -> DesktopWindow {
        DesktopWindow { id: WindowId(id), bounds, exe: exe.into(), owner_exe: exe.into(), occludes: true }
    }

    fn teams() -> HiddenApps {
        HiddenApps { exes: vec!["ms-teams.exe".into(), "olk.exe".into()], notifications: false }
    }

    fn rects(z: &[HiddenZone]) -> Vec<RectI> {
        z.iter().map(|z| z.rect).collect()
    }

    /// The zones once every window has been there a while (no wide pad, nothing kept from a move).
    fn settled(windows: &[DesktopWindow], apps: &HiddenApps, region: RectI) -> Vec<RectI> {
        let mut z = HiddenZones::new();
        z.update(windows, apps, region, Duration::ZERO);
        z.update(windows, apps, region, Duration::from_secs(1));
        rects(&z.update(windows, apps, region, Duration::from_secs(2)))
    }

    #[test]
    fn matches_exe_or_root_owner_case_insensitively() {
        let apps = teams();
        let popup = DesktopWindow { owner_exe: "ms-teams.exe".into(), ..win(1, "msedgewebview2.exe", SCREEN) };
        assert!(apps.hides(&popup));
        assert!(apps.hides(&win(2, "olk.exe", SCREEN)));
        assert!(!apps.hides(&win(3, "firefox.exe", SCREEN)));
        let upper = HiddenApps { exes: vec!["MS-Teams.EXE".into()], notifications: false };
        assert!(upper.hides(&win(4, "ms-teams.exe", SCREEN)));
    }

    #[test]
    fn notifications_only_with_the_switch_and_not_tiny() {
        let toast = win(1, "shellexperiencehost.exe", RectI::new(1500, 900, 360, 100));
        let dot = win(2, "shellhost.exe", RectI::new(0, 0, 1, 1));
        assert!(!teams().hides(&toast));
        let on = HiddenApps { notifications: true, ..teams() };
        assert!(on.hides(&toast));
        assert!(on.hides(&win(3, "shellhost.exe", RectI::new(1500, 900, 360, 100))));
        assert!(!on.hides(&dot));
    }

    #[test]
    fn from_settings_is_none_when_nothing_is_hidden() {
        assert_eq!(HiddenApps::from_settings(&AppSettings::default()), None);
        let s = AppSettings { hide_windows_notifications: true, ..Default::default() };
        assert_eq!(HiddenApps::from_settings(&s), Some(HiddenApps { exes: vec![], notifications: true }));
        let s = AppSettings { hidden_apps: vec!["olk.exe".into()], ..Default::default() };
        assert_eq!(HiddenApps::from_settings(&s), Some(HiddenApps { exes: vec!["olk.exe".into()], notifications: false }));
    }

    #[test]
    fn a_hidden_window_on_top_is_grayed_with_the_pad() {
        let w = [win(1, "ms-teams.exe", RectI::new(100, 100, 400, 300))];
        assert_eq!(settled(&w, &teams(), SCREEN), vec![RectI::new(96, 96, 408, 308)]);
    }

    #[test]
    fn fully_covered_window_has_no_zone() {
        let w = [win(1, "firefox.exe", SCREEN), win(2, "ms-teams.exe", RectI::new(100, 100, 400, 300))];
        assert_eq!(settled(&w, &teams(), SCREEN), Vec::<RectI>::new());
    }

    #[test]
    fn partly_covered_window_grays_what_sticks_out() {
        let w = [win(1, "firefox.exe", RectI::new(100, 0, 400, 300)), win(2, "ms-teams.exe", RectI::new(0, 0, 400, 300))];
        assert_eq!(settled(&w, &teams(), SCREEN), vec![RectI::new(0, 0, 104, 304)]);
    }

    #[test]
    fn non_occluding_window_in_front_does_not_cut_the_zone() {
        let overlay = DesktopWindow { occludes: false, ..win(1, "overlay.exe", SCREEN) };
        let w = [overlay, win(2, "ms-teams.exe", RectI::new(100, 100, 400, 300))];
        assert_eq!(settled(&w, &teams(), SCREEN), vec![RectI::new(96, 96, 408, 308)]);
    }

    #[test]
    fn hidden_window_in_front_is_not_an_occluder() {
        let w = [win(1, "olk.exe", RectI::new(100, 100, 400, 300)), win(2, "ms-teams.exe", RectI::new(100, 100, 400, 300))];
        assert_eq!(settled(&w, &teams(), SCREEN), vec![RectI::new(96, 96, 408, 308), RectI::new(96, 96, 408, 308)]);
    }

    #[test]
    fn zones_are_relative_to_the_region_and_clipped_to_it() {
        let region = RectI::new(2560, 0, 1920, 1080);
        let w = [win(1, "ms-teams.exe", RectI::new(2660, 100, 200, 100)), win(2, "olk.exe", RectI::new(2400, 500, 300, 100))];
        assert_eq!(settled(&w, &teams(), region), vec![RectI::new(96, 96, 208, 108), RectI::new(0, 496, 144, 108)]);
    }

    #[test]
    fn a_window_outside_the_region_has_no_zone() {
        let w = [win(1, "ms-teams.exe", RectI::new(2000, 100, 200, 100))];
        assert_eq!(settled(&w, &teams(), SCREEN), Vec::<RectI>::new());
    }

    #[test]
    fn new_window_gets_the_wide_pad_then_the_normal_one() {
        let w = [win(1, "ms-teams.exe", RectI::new(500, 500, 100, 100))];
        let mut z = HiddenZones::new();
        let wide = RectI::new(452, 452, 196, 196);
        let normal = RectI::new(496, 496, 108, 108);
        assert_eq!(rects(&z.update(&w, &teams(), SCREEN, Duration::ZERO)), vec![wide]);
        assert_eq!(rects(&z.update(&w, &teams(), SCREEN, Duration::from_millis(300))), vec![wide]);
        assert_eq!(rects(&z.update(&w, &teams(), SCREEN, Duration::from_millis(600))), vec![normal, wide]);
        assert_eq!(rects(&z.update(&w, &teams(), SCREEN, Duration::from_millis(700))), vec![normal]);
    }

    #[test]
    fn previous_frame_zones_are_kept_one_frame() {
        let at = |x| [win(1, "ms-teams.exe", RectI::new(x, 100, 200, 100))];
        let mut z = HiddenZones::new();
        z.update(&at(0), &teams(), SCREEN, Duration::ZERO);
        z.update(&at(0), &teams(), SCREEN, Duration::from_secs(1));
        let moved = rects(&z.update(&at(300), &teams(), SCREEN, Duration::from_secs(2)));
        assert_eq!(moved, vec![RectI::new(296, 96, 208, 108), RectI::new(0, 96, 204, 108)]);
        let next = rects(&z.update(&at(300), &teams(), SCREEN, Duration::from_secs(3)));
        assert_eq!(next, vec![RectI::new(296, 96, 208, 108)]);
    }

    #[test]
    fn closed_window_is_gray_one_more_frame() {
        let w = [win(1, "ms-teams.exe", RectI::new(100, 100, 200, 100))];
        let mut z = HiddenZones::new();
        z.update(&w, &teams(), SCREEN, Duration::ZERO);
        z.update(&w, &teams(), SCREEN, Duration::from_secs(1));
        assert_eq!(rects(&z.update(&[], &teams(), SCREEN, Duration::from_secs(2))), vec![RectI::new(96, 96, 208, 108)]);
        assert!(z.update(&[], &teams(), SCREEN, Duration::from_secs(3)).is_empty());
    }

    #[test]
    fn label_is_the_app_name() {
        let w = [win(1, "ms-teams.exe", RectI::new(100, 100, 400, 300))];
        let z = HiddenZones::new().update(&w, &teams(), SCREEN, Duration::ZERO);
        assert_eq!(z[0].label, "ms-teams");
        let popup = DesktopWindow { owner_exe: "olk.exe".into(), ..win(2, "msedgewebview2.exe", RectI::new(100, 100, 400, 300)) };
        assert_eq!(HiddenZones::new().update(&[popup], &teams(), SCREEN, Duration::ZERO)[0].label, "olk");
        let on = HiddenApps { notifications: true, ..teams() };
        let toast = win(3, "shellexperiencehost.exe", RectI::new(1500, 900, 360, 100));
        assert_eq!(HiddenZones::new().update(&[toast], &on, SCREEN, Duration::ZERO)[0].label, "Notification");
    }
}

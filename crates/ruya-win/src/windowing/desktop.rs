//! The desktop's visible top-level windows, front first, for hidden apps (`HiddenZones`). Sent no
//! window message, so a hung app can't stall the render thread that calls it.

use std::collections::HashMap;

use ruya_core::effects::DesktopWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::enumerator::{enum_windows, exe_name, frame_bounds, id, is_cloaked};
use super::info::{class_name, process_id};

/// Desktop windows that cover nothing anyone looks at.
const BACKGROUND_CLASSES: [&str; 2] = ["Progman", "WorkerW"];

/// Exe names by process id. Only processes with a window on the desktop now are kept, so a
/// process id reused by a hidden app is looked up again; a failed lookup is never kept.
#[derive(Default)]
struct ExeCache(HashMap<u32, String>);

impl ExeCache {
    fn get(&mut self, pid: u32, lookup: impl FnOnce(u32) -> String) -> String {
        if let Some(e) = self.0.get(&pid) {
            return e.clone();
        }
        let exe = lookup(pid);
        if !exe.is_empty() {
            self.0.insert(pid, exe.clone());
        }
        exe
    }

    fn keep_only(&mut self, pids: &[u32]) {
        self.0.retain(|pid, _| pids.contains(pid));
    }
}

/// Whether a window's pixels hide what is behind it in a capture. Not: Ruya's own windows
/// (excluded from capture, so what they cover is captured) except the self-test's probes, windows
/// another app excluded from capture, layered windows (they may be see-through), click-through
/// overlays and the desktop background. When in doubt, no: graying too much is safe.
fn occluder(own: bool, ex_style: u32, class: &str, excluded: bool) -> bool {
    if own && class != super::probe::CLASS {
        return false;
    }
    let see_through = ex_style & (WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) != 0;
    !see_through && !excluded && !BACKGROUND_CLASSES.contains(&class)
}

#[derive(Default)]
pub struct DesktopSampler {
    exes: ExeCache,
    own: u32,
}

impl DesktopSampler {
    pub fn new() -> Self {
        Self { exes: ExeCache::default(), own: unsafe { GetCurrentProcessId() } }
    }

    /// Visible, uncloaked, not minimised top-level windows with a frame, front first.
    pub fn windows(&mut self) -> Vec<DesktopWindow> {
        let mut found: Vec<(HWND, u32, u32)> = Vec::new();
        enum_windows(|h| {
            let shown = unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() } && !is_cloaked(h);
            if shown {
                let root = unsafe { GetAncestor(h, GA_ROOTOWNER) };
                let root_pid = if root.is_invalid() { process_id(h) } else { process_id(root) };
                found.push((h, process_id(h), root_pid));
            }
            true
        });
        let pids: Vec<u32> = found.iter().flat_map(|&(_, p, r)| [p, r]).collect();
        self.exes.keep_only(&pids);
        let mut out = Vec::with_capacity(found.len());
        for (h, pid, root_pid) in found {
            let bounds = frame_bounds(h);
            if bounds.size().is_empty() {
                continue;
            }
            let lookup = |p: u32| exe_name(p).to_lowercase();
            let exe = self.exes.get(pid, lookup);
            let owner_exe = if root_pid == pid { exe.clone() } else { self.exes.get(root_pid, lookup) };
            out.push(DesktopWindow { id: id(h), bounds, exe, owner_exe, occludes: self.occludes(h, pid) });
        }
        out
    }

    fn occludes(&self, h: HWND, pid: u32) -> bool {
        let ex = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32;
        let mut affinity = 0u32;
        let excluded = unsafe { GetWindowDisplayAffinity(h, &mut affinity) }.is_ok() && affinity != WDA_NONE.0;
        occluder(pid == self.own, ex, &class_name(h), excluded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exe_cache_forgets_processes_gone_from_the_desktop() {
        let mut c = ExeCache::default();
        assert_eq!(c.get(7, |_| "notepad.exe".into()), "notepad.exe");
        c.keep_only(&[8]); // notepad closed
        assert_eq!(c.get(7, |_| "olk.exe".into()), "olk.exe"); // the same pid, reused by Outlook
    }

    #[test]
    fn exe_cache_never_keeps_a_failed_lookup() {
        let mut c = ExeCache::default();
        assert_eq!(c.get(7, |_| String::new()), "");
        assert_eq!(c.get(7, |_| "ms-teams.exe".into()), "ms-teams.exe");
    }

    #[test]
    fn layered_and_click_through_windows_never_occlude() {
        assert!(occluder(false, 0, "Chrome_WidgetWin_1", false));
        assert!(!occluder(false, WS_EX_LAYERED.0, "CASCADIA_HOSTING_WINDOW_CLASS", false)); // a see-through terminal
        assert!(!occluder(false, WS_EX_TRANSPARENT.0, "Overlay", false));
        assert!(!occluder(false, 0, "WorkerW", false));
        assert!(!occluder(false, 0, "App", true)); // excluded from capture by its app
        assert!(!occluder(true, 0, "RuyaPanel", false));
        assert!(occluder(true, 0, super::super::probe::CLASS, false));
    }
}

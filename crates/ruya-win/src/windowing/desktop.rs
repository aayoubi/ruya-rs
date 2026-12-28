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
/// Exe names are cached by process id; the cache is dropped when it grows past this.
const CACHE_MAX: usize = 512;

#[derive(Default)]
pub struct DesktopSampler {
    exes: HashMap<u32, String>,
    own: u32,
}

impl DesktopSampler {
    pub fn new() -> Self {
        Self { exes: HashMap::new(), own: unsafe { GetCurrentProcessId() } }
    }

    fn exe(&mut self, pid: u32) -> String {
        if self.exes.len() > CACHE_MAX {
            self.exes.clear();
        }
        self.exes.entry(pid).or_insert_with(|| exe_name(pid).to_lowercase()).clone()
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
        let mut out = Vec::with_capacity(found.len());
        for (h, pid, root_pid) in found {
            let bounds = frame_bounds(h);
            if bounds.size().is_empty() {
                continue;
            }
            let exe = self.exe(pid);
            let owner_exe = if root_pid == pid { exe.clone() } else { self.exe(root_pid) };
            out.push(DesktopWindow { id: id(h), bounds, exe, owner_exe, occludes: self.occludes(h, pid) });
        }
        out
    }

    /// An ordinary opaque window whose pixels reach the capture. Not: Ruya's own windows (excluded
    /// from capture, so what they cover is captured) except the self-test's probes, windows another
    /// app excluded from capture, click-through overlays and the desktop background.
    fn occludes(&self, h: HWND, pid: u32) -> bool {
        let class = class_name(h);
        if pid == self.own && class != super::probe::CLASS {
            return false;
        }
        let ex = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32;
        if ex & WS_EX_TRANSPARENT.0 != 0 || BACKGROUND_CLASSES.contains(&class.as_str()) {
            return false;
        }
        let mut affinity = 0u32;
        let excluded = unsafe { GetWindowDisplayAffinity(h, &mut affinity) }.is_ok() && affinity != WDA_NONE.0;
        !excluded
    }
}

//! What is being shared (C#: `CaptureTarget`, `RegionTarget`, `WindowTarget`, `TiledTarget`).

use ruya_core::geometry::{CropInsets, RectI, TileLayout};
use ruya_core::window::WindowId;

/// A monitor as the session sees it (physical px). `handle` identifies it to the backend.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Monitor {
    pub handle: isize,
    pub bounds: RectI,
    pub work_area: RectI,
}

impl Monitor {
    /// The monitor `r` lies on most; the first one when it lies on none (C#: `MonitorInfoProvider.FromRect`).
    pub fn for_rect(monitors: &[Monitor], r: RectI) -> Monitor {
        let area = |m: &Monitor| {
            let i = m.bounds.intersect(&r);
            i.width.max(0) as i64 * i.height.max(0) as i64
        };
        let best = monitors.iter().max_by_key(|m| area(m)).copied();
        match best {
            Some(m) if area(&m) > 0 => m,
            _ => monitors[0],
        }
    }
}

/// A screen region (physical px), always on a single monitor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RegionTarget {
    pub region: RectI,
    pub monitor: Monitor,
}

/// A top-level window, cropped by insets from its edges.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WindowTarget {
    pub hwnd: WindowId,
    pub insets: CropInsets,
}

impl WindowTarget {
    pub const fn new(hwnd: WindowId, insets: CropInsets) -> Self {
        Self { hwnd, insets }
    }
}

/// 2–4 windows shared side by side in one output picture, in cell order. Each keeps its own crop;
/// the same window can't be tiled twice.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TiledTarget {
    windows: Vec<WindowTarget>,
}

impl TiledTarget {
    pub fn new(windows: Vec<WindowTarget>) -> Result<Self, String> {
        if windows.len() < 2 || windows.len() > TileLayout::MAX_TILES {
            return Err(format!("A tiled share holds 2 to {} windows, not {}.", TileLayout::MAX_TILES, windows.len()));
        }
        let mut seen: Vec<WindowId> = windows.iter().map(|w| w.hwnd).collect();
        seen.sort();
        seen.dedup();
        if seen.len() != windows.len() {
            return Err("A window can be tiled only once.".into());
        }
        Ok(Self { windows })
    }

    pub fn windows(&self) -> &[WindowTarget] {
        &self.windows
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CaptureTarget {
    Region(RegionTarget),
    Window(WindowTarget),
    Tiled(TiledTarget),
}

impl CaptureTarget {
    pub fn region(region: RectI, monitor: Monitor) -> Self {
        CaptureTarget::Region(RegionTarget { region, monitor })
    }

    pub fn window(hwnd: WindowId, insets: CropInsets) -> Self {
        CaptureTarget::Window(WindowTarget { hwnd, insets })
    }

    /// The shared window of a window share.
    pub fn hwnd(&self) -> Option<WindowId> {
        match self {
            CaptureTarget::Window(w) => Some(w.hwnd),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(n: isize) -> WindowTarget {
        WindowTarget::new(WindowId(n), CropInsets::NONE)
    }

    #[test]
    fn tiled_target_holds_two_to_four_distinct_windows() {
        assert!(TiledTarget::new(vec![w(1)]).is_err());
        assert!(TiledTarget::new(vec![w(1), w(2)]).is_ok());
        assert!(TiledTarget::new(vec![w(1), w(2), w(3), w(4), w(5)]).is_err());
        assert!(TiledTarget::new(vec![w(1), w(1)]).is_err());
    }

    #[test]
    fn monitor_for_rect_picks_the_one_it_lies_on_most() {
        let a = Monitor { handle: 1, bounds: RectI::new(0, 0, 1920, 1080), work_area: RectI::new(0, 0, 1920, 1040) };
        let b = Monitor { handle: 2, bounds: RectI::new(1920, 0, 1920, 1080), work_area: RectI::new(1920, 0, 1920, 1040) };
        assert_eq!(Monitor::for_rect(&[a, b], RectI::new(1800, 0, 400, 300)).handle, 2);
        assert_eq!(Monitor::for_rect(&[a, b], RectI::new(-9000, 0, 10, 10)).handle, 1);
    }
}

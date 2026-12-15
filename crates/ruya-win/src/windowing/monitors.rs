//! Monitor geometry in physical pixels (C#: `MonitorInfoProvider`). Needs a Per-Monitor-V2 process
//! for physical pixels; test executables without a manifest see scaled values on scaled monitors.

use ruya_core::geometry::RectI;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
};
use windows::core::BOOL;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MonitorInfo {
    /// The `HMONITOR`.
    pub handle: isize,
    pub bounds: RectI,
    pub work_area: RectI,
}

impl MonitorInfo {
    pub fn hmonitor(&self) -> HMONITOR {
        HMONITOR(self.handle as *mut _)
    }
}

pub fn to_rect(r: RECT) -> RectI {
    RectI::from_edges(r.left, r.top, r.right, r.bottom)
}

/// Every monitor, primary not necessarily first.
pub fn monitors() -> Vec<MonitorInfo> {
    unsafe extern "system" fn each(h: HMONITOR, _: HDC, _: *mut RECT, lparam: LPARAM) -> BOOL {
        let list = unsafe { &mut *(lparam.0 as *mut Vec<MonitorInfo>) };
        list.push(describe(h));
        true.into()
    }
    let mut list: Vec<MonitorInfo> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut list as *mut _ as isize));
    }
    list
}

/// The monitor a rectangle overlaps most (the nearest when none).
pub fn from_rect(r: RectI) -> MonitorInfo {
    let rc = RECT { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() };
    describe(unsafe { MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST) })
}

fn describe(h: HMONITOR) -> MonitorInfo {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(h, &mut mi);
    }
    MonitorInfo { handle: h.0 as isize, bounds: to_rect(mi.rcMonitor), work_area: to_rect(mi.rcWork) }
}

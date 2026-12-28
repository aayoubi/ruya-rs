//! Finds shareable top-level windows (C#: `WindowEnumerator`). Nothing here sends a message
//! without a timeout, so a hung app can't stall the calling thread: titles come from
//! `InternalGetWindowText` and icons from `SendMessageTimeout`.

use std::collections::HashSet;

use ruya_core::geometry::{PointI, RectI};
use ruya_core::scenes::WindowCandidate;
use ruya_core::window::WindowId;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PWSTR};

use super::info::{class_name, process_id};

const SHELL_CLASSES: [&str; 4] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

pub fn id(h: HWND) -> WindowId {
    WindowId(h.0 as isize)
}

pub fn hwnd(id: WindowId) -> HWND {
    HWND(id.0 as *mut _)
}

/// A window under a point.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WindowInfo {
    pub hwnd: WindowId,
    pub title: String,
    pub bounds: RectI,
}

/// Visible window bounds (DWM extended frame bounds, without the invisible resize borders).
pub fn frame_bounds(h: HWND) -> RectI {
    let mut r = RECT::default();
    let dwm = unsafe { DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, size_of::<RECT>() as u32) };
    if dwm.is_err() {
        unsafe {
            let _ = GetWindowRect(h, &mut r);
        }
    }
    RectI::from_edges(r.left, r.top, r.right, r.bottom)
}

pub(crate) fn is_cloaked(h: HWND) -> bool {
    let mut cloaked = 0u32;
    let ok = unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4) };
    ok.is_ok() && cloaked != 0
}

/// The window's current title ("" if none or gone). Never sends the window a message.
pub fn title_of(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { InternalGetWindowText(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// `notepad.exe` for a process id; "" when it exited or isn't ours to see.
pub fn exe_name(pid: u32) -> String {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(p);
        if ok.is_err() {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit(['\\', '/']).next().unwrap_or_default().to_string()
    }
}

pub(crate) fn enum_windows(mut f: impl FnMut(HWND) -> bool) {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let f = unsafe { &mut *(l.0 as *mut &mut dyn FnMut(HWND) -> bool) };
        f(h).into()
    }
    let mut f: &mut dyn FnMut(HWND) -> bool = &mut f;
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut f as *mut _ as isize));
    }
}

fn visible(h: HWND, include_minimized: bool) -> bool {
    unsafe { IsWindowVisible(h).as_bool() && (include_minimized || !IsIconic(h).as_bool()) && !is_cloaked(h) }
}

/// The top-most visible, non-cloaked, non-minimised top-level window containing the point,
/// skipping `exclude`, shell windows, click-through windows (overlays) and, by default, this
/// process's windows.
pub fn window_at(p: PointI, exclude: &HashSet<WindowId>, skip_own_process: bool) -> Option<WindowInfo> {
    let own = unsafe { GetCurrentProcessId() };
    let mut found = None;
    enum_windows(|h| {
        if exclude.contains(&id(h)) || !visible(h, false) {
            return true;
        }
        if (skip_own_process && process_id(h) == own) || SHELL_CLASSES.contains(&class_name(h).as_str()) {
            return true;
        }
        if unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32 & WS_EX_TRANSPARENT.0 != 0 {
            return true;
        }
        let b = frame_bounds(h);
        if b.size().is_empty() || !b.contains(p) {
            return true;
        }
        found = Some(WindowInfo { hwnd: id(h), title: title_of(h), bounds: b });
        false
    });
    found
}

fn shareable(skip_own_process: bool, include_minimized: bool) -> Vec<(HWND, String, RectI)> {
    let own = unsafe { GetCurrentProcessId() };
    let mut list = Vec::new();
    enum_windows(|h| {
        // The self-test's probe windows stand in for other apps' windows.
        let own_window = process_id(h) == own && class_name(h) != super::probe::CLASS;
        if !visible(h, include_minimized) || (skip_own_process && own_window) {
            return true;
        }
        let cls = class_name(h);
        let b = frame_bounds(h);
        if !SHELL_CLASSES.contains(&cls.as_str()) && !b.size().is_empty() {
            list.push((h, cls, b));
        }
        true
    });
    list
}

/// Shareable top-level windows in z-order (front first), described so a scene can find them
/// again. `include_minimized` also lists minimised windows (the window list restores them).
pub fn candidates(skip_own_process: bool, include_minimized: bool) -> Vec<WindowCandidate> {
    let mut names = std::collections::HashMap::new();
    shareable(skip_own_process, include_minimized)
        .into_iter()
        .map(|(h, cls, _)| {
            let exe = names.entry(process_id(h)).or_insert_with_key(|&pid| exe_name(pid)).clone();
            WindowCandidate::new(id(h), &exe, &cls, &title_of(h))
        })
        .collect()
}

/// The same windows as [`candidates`] with their frames, without app names: cheap enough to run
/// while the region moves (Follow app).
pub fn bounds(skip_own_process: bool) -> Vec<(WindowId, RectI)> {
    shareable(skip_own_process, false).into_iter().map(|(h, _, b)| (id(h), b)).collect()
}

/// How a scene remembers this window.
pub fn describe(h: HWND) -> WindowCandidate {
    WindowCandidate::new(id(h), &exe_name(process_id(h)), &class_name(h), &title_of(h))
}

/// Where each window stands in the z-order relative to the others given: 0 for the front one, 1
/// for the next, and so on; `i32::MAX` for one that isn't found (closed, or not top-level).
pub fn z_order_ranks(windows: &[WindowId]) -> Vec<i32> {
    let mut ranks = vec![i32::MAX; windows.len()];
    let (mut found, mut rank, mut steps) = (0, 0, 0);
    let mut h = unsafe { GetTopWindow(None) }.ok();
    // Bounded: the z-order may change during the walk, and GetWindow can then loop.
    while let Some(w) = h {
        if found >= windows.len() || steps >= 100_000 {
            break;
        }
        let mut matched = false;
        for (i, x) in windows.iter().enumerate() {
            if *x == id(w) && ranks[i] == i32::MAX {
                ranks[i] = rank;
                found += 1;
                matched = true;
            }
        }
        if matched {
            rank += 1;
        }
        steps += 1;
        h = unsafe { GetWindow(w, GW_HWNDNEXT) }.ok();
    }
    ranks
}

/// Restores the window if minimised and brings it to the front, ready to present. Allowed only
/// right after the presenter's own input (plan §2.4 rule 4).
pub fn bring_to_front(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}

/// The window's small icon (an `HICON` the caller doesn't own), or 0. Asks the window with a
/// timeout, so a hung app can't freeze the caller, then falls back to its class icon.
pub fn small_icon(h: HWND) -> isize {
    unsafe {
        if !IsWindow(Some(h)).as_bool() {
            return 0;
        }
        for kind in [ICON_SMALL2, ICON_SMALL, ICON_BIG] {
            let mut icon = 0usize;
            let r =
                SendMessageTimeoutW(h, WM_GETICON, WPARAM(kind as usize), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, 100, Some(&mut icon));
            if r.0 != 0 && icon != 0 {
                return icon as isize;
            }
        }
        for index in [GCLP_HICONSM, GCLP_HICON] {
            let c = GetClassLongPtrW(h, index);
            if c != 0 {
                return c as isize;
            }
        }
        0
    }
}

/// An icon as straight-alpha BGRA rows, for GPUI. `None` when it can't be read.
pub fn icon_bgra(icon: isize) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(HICON(icon as *mut _), &mut info).ok()?;
        let result = (|| {
            let mut bm = BITMAP::default();
            let source = if info.hbmColor.is_invalid() { info.hbmMask } else { info.hbmColor };
            if GetObjectW(source.into(), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) == 0 {
                return None;
            }
            let (w, mut h) = (bm.bmWidth as u32, bm.bmHeight as u32);
            if info.hbmColor.is_invalid() {
                h /= 2; // a monochrome icon stacks AND and XOR masks
            }
            let dc = GetDC(None);
            let read = |bmp: HBITMAP| -> Option<Vec<u8>> {
                let mut bi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w as i32,
                        biHeight: -(h as i32), // top-down
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut px = vec![0u8; (w * h * 4) as usize];
                let n = GetDIBits(dc, bmp, 0, h, Some(px.as_mut_ptr().cast()), &mut bi, DIB_RGB_COLORS);
                (n != 0).then_some(px)
            };
            let mut px = if info.hbmColor.is_invalid() { None } else { read(info.hbmColor) };
            let mask = read(info.hbmMask);
            ReleaseDC(None, dc);
            let mask = mask?;
            match px.as_mut() {
                Some(px) if px.chunks(4).any(|p| p[3] != 0) => {} // has alpha: keep it
                Some(px) => {
                    for (p, m) in px.chunks_mut(4).zip(mask.chunks(4)) {
                        p[3] = if m[0] == 0 { 255 } else { 0 }; // AND mask: black = opaque
                    }
                }
                None => {
                    let mut out = mask.clone();
                    for p in out.chunks_mut(4) {
                        let opaque = p[0] == 0;
                        p.copy_from_slice(if opaque { &[0, 0, 0, 255] } else { &[0, 0, 0, 0] });
                    }
                    px = Some(out);
                }
            }
            px.map(|p| (w, h, p))
        })();
        if !info.hbmColor.is_invalid() {
            let _ = DeleteObject(info.hbmColor.into());
        }
        let _ = DeleteObject(info.hbmMask.into());
        result
    }
}

//! `ruya-cli --snapshot EXE OUT.png`: a PNG of each visible top-level window of a process, through
//! Windows Graphics Capture (what a meeting app would see). For looking at Ruya's own UI.

use std::sync::Arc;
use std::time::Duration;

use ruya_win::graphics::Gpu;
use ruya_win::windowing::{enumerator, info};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};
use windows::core::{BOOL, PWSTR};

fn exe_of(pid: u32) -> String {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(p);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit('\\').next().unwrap_or_default().to_string()
    }
}

fn windows_of(exe: &str) -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let v = unsafe { &mut *(lp.0 as *mut Vec<HWND>) };
        if unsafe { IsWindowVisible(h) }.as_bool() {
            v.push(h);
        }
        BOOL(1)
    }
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
    }
    all.into_iter()
        .filter(|h| exe_of(info::process_id(*h)).eq_ignore_ascii_case(exe))
        .filter(|h| enumerator::frame_bounds(*h).width > 8)
        .collect()
}

/// Saves the windows (only those whose title contains `title`, when given); returns how many. A
/// window that can't be captured is skipped.
pub fn run(exe: &str, out: &str, title: Option<&str>) -> Result<usize, String> {
    let gpu = Arc::new(Gpu::new().map_err(|e| e.message().to_string())?);
    let stem = out.strip_suffix(".png").unwrap_or(out);
    let mut n = 0;
    for h in windows_of(exe) {
        if title.is_some_and(|t| !enumerator::title_of(h).contains(t)) {
            eprintln!("not {:?}: {}", title.unwrap_or_default(), info::describe(h));
            continue;
        }
        let shot = match ruya_win::capture::snapshot::window(&gpu, h, Duration::from_secs(3), &|| ()) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("skipped {:#x}: {e}", h.0 as usize);
                continue;
            }
        };
        let (w, hh, rgba) = (shot.width, shot.height, shot.rgba);
        n += 1;
        let path = format!("{stem}-{n}.png");
        image::save_buffer(&path, &rgba, w, hh, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
        eprintln!("{path}: {w} × {hh} ({})", info::describe(h));
    }
    Ok(n)
}

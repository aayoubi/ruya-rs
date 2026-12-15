//! `ruya-cli --snapshot EXE OUT.png`: a PNG of each visible top-level window of a process, through
//! Windows Graphics Capture (what a meeting app would see). For looking at Ruya's own UI.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use ruya_win::capture::{FrameSource, WgcFrameSource, item_for_window};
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
        let src = match item_for_window(h).and_then(|item| WgcFrameSource::new(gpu.clone(), item, false)) {
            Ok(src) => src,
            Err(e) => {
                eprintln!("skipped {:#x}: {}", h.0 as usize, e.message());
                continue;
            }
        };
        let (tx, rx) = mpsc::channel();
        let g = gpu.clone();
        let tx = std::sync::Mutex::new(tx);
        src.set_frame_sink(Some(Arc::new(move |f| {
            let (w, hh) = (f.content_size.width as u32, f.content_size.height as u32);
            if let Ok(px) = g.read_all(&f.texture) {
                let _ = tx.lock().unwrap().send((w, hh, ruya_win::graphics::gpu::texture_size(&f.texture).0, px));
            }
        })));
        if let Err(e) = src.start() {
            eprintln!("skipped {:#x}: {}", h.0 as usize, e.message());
            continue;
        }
        let Ok((w, hh, stride, px)) = rx.recv_timeout(Duration::from_secs(3)) else {
            eprintln!("no frame from {:#x}", h.0 as usize);
            continue;
        };
        let mut rgba = Vec::with_capacity((w * hh * 4) as usize);
        for y in 0..hh {
            for x in 0..w {
                let p = px[(y * stride + x) as usize]; // 0xAARRGGBB
                rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]);
            }
        }
        n += 1;
        let path = format!("{stem}-{n}.png");
        image::save_buffer(&path, &rgba, w, hh, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
        eprintln!("{path}: {w} × {hh} ({})", info::describe(h));
    }
    Ok(n)
}

//! Spike S9: Windows.Graphics.Capture → D3D11 crop copy → raw "Sharing Region" window parked
//! off-screen → captured live by a window capture (what Teams, Meet and Zoom do).
//!
//! Run:  s9-capture.exe --auto                 self-test (see `self_test`)
//!       s9-capture.exe --region X,Y,W,H       manual: share this screen region, then pick
//!                                             "Sharing Region" in Teams. Add --show to place the
//!                                             window on screen instead of off-screen.
//! Log: %TEMP%\ruya-spikes\s9-capture.log (and stdout).

mod capture;
mod gpu;
mod output;

use std::io::Write as _;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, w};

use capture::{FrameSource, Target};
use gpu::Gpu;
use output::Output;

const RED: u32 = 0xE5484D; // Ruya's Live red
const GREEN: u32 = 0x34C759;

static SOURCE_COLOR: AtomicU32 = AtomicU32::new(RED);
static SOURCE: AtomicIsize = AtomicIsize::new(0);

fn log(msg: impl AsRef<str>) {
    let msg = msg.as_ref();
    println!("{msg}");
    let dir = std::env::temp_dir().join("ruya-spikes");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("s9-capture.log")) {
        let _ = writeln!(f, "{msg}");
    }
}

fn monitors() -> Vec<(HMONITOR, RECT)> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, r: *mut RECT, l: LPARAM) -> BOOL {
        unsafe { (*(l.0 as *mut Vec<(HMONITOR, RECT)>)).push((m, *r)) };
        true.into()
    }
    let mut v = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

fn intersects(a: &RECT, b: &RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

fn window_rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    r
}

/// A topmost, never-activated window filled with `SOURCE_COLOR`: the "app" being shared.
fn create_source(x: i32, y: i32, w: i32, h: i32) -> HWND {
    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            match msg {
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(hwnd, &mut ps);
                    let c = SOURCE_COLOR.load(Ordering::SeqCst);
                    let brush = CreateSolidBrush(COLORREF(((c & 0xFF) << 16) | (c & 0xFF00) | (c >> 16)));
                    FillRect(dc, &ps.rcPaint, brush);
                    let _ = DeleteObject(brush.into());
                    let _ = EndPaint(hwnd, &ps);
                    LRESULT(0)
                }
                WM_ERASEBKGND => LRESULT(1),
                _ => DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
    }
    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: hinstance.into(),
            lpszClassName: w!("RuyaS9Source"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("RuyaS9Source"),
            w!("S9 source"),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
        .unwrap();
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(hwnd); // painted before capture starts
        hwnd
    }
}

fn parse_region(args: &[String]) -> Option<RECT> {
    let i = args.iter().position(|a| a == "--region")?;
    let v: Vec<i32> = args.get(i + 1)?.split(',').filter_map(|s| s.trim().parse().ok()).collect();
    (v.len() == 4 && v[2] > 0 && v[3] > 0).then(|| RECT { left: v[0], top: v[1], right: v[0] + v[2], bottom: v[1] + v[3] })
}

fn main() -> windows::core::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let auto = args.iter().any(|a| a == "--auto");
    let show = args.iter().any(|a| a == "--show");
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        RoInitialize(RO_INIT_MULTITHREADED)?;
    }
    log(format!("--- s9-capture start: auto={auto} show={show}"));

    let region = if auto {
        let h = create_source(200, 200, 480, 320);
        SOURCE.store(h.0 as isize, Ordering::SeqCst);
        window_rect(h)
    } else {
        parse_region(&args).unwrap_or(RECT { left: 100, top: 100, right: 740, bottom: 460 })
    };
    let mons = monitors();
    let (hmon, mrect) = *mons.iter().find(|(_, r)| intersects(r, &region)).unwrap_or(&mons[0]);
    let (w, h) = ((region.right - region.left) as u32, (region.bottom - region.top) as u32);
    let crop = ((region.left - mrect.left) as u32, (region.top - mrect.top) as u32);
    let biggest = mons.iter().fold((0, 0), |a, (_, r)| (a.0.max(r.right - r.left), a.1.max(r.bottom - r.top)));

    // Parked right of every monitor (C#: OutputPlacement.Offscreen), or beside the region with --show.
    let (ox, oy) = if show {
        (region.right + 16, region.top)
    } else {
        (mons.iter().map(|(_, r)| r.right).max().unwrap() + 100, mons.iter().map(|(_, r)| r.top).min().unwrap())
    };
    log(format!(
        "region {},{} {w}x{h} on monitor {:?}, crop at {crop:?}; output window at {ox},{oy}",
        region.left, region.top, mrect
    ));

    let gpu = Arc::new(Gpu::new()?);
    let out = Arc::new(Output::new(&gpu, ox, oy, w, h)?);
    let out2 = out.clone();
    let source = FrameSource::start(gpu.clone(), Target::Monitor(hmon), !auto, biggest, move |gpu, f| {
        if f.width >= crop.0 + w && f.height >= crop.1 + h {
            if let Err(e) = out2.present_crop(gpu, f.texture, crop.0, crop.1) {
                log(format!("present failed: {e}"));
            }
        }
    })?;
    log(format!("borderless: {}", source.try_borderless()));
    source.begin()?;

    if auto {
        let (gpu, out) = (gpu.clone(), out.clone());
        let hwnd = out.hwnd.0 as isize;
        std::thread::spawn(move || self_test(gpu, out, HWND(hwnd as *mut _), (w, h), biggest));
    }

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    drop(source);
    Ok(())
}

// ---------------------------------------------------------------- self-test

fn close_to(px: [u8; 4], rgb: u32) -> bool {
    let want = [(rgb & 0xFF) as u8, ((rgb >> 8) & 0xFF) as u8, (rgb >> 16) as u8]; // BGRA
    (0..3).all(|i| px[i].abs_diff(want[i]) <= 8)
}

struct Seen {
    px: [u8; 4],
    size: (u32, u32),
    frames: u32,
}

fn self_test(gpu: Arc<Gpu>, out: Arc<Output>, output_hwnd: HWND, crop: (u32, u32), biggest: (i32, i32)) {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let mut fails = Vec::<String>::new();
    let mut check = |ok: bool, what: String| {
        log(format!("{} {what}", if ok { "PASS" } else { "FAIL" }));
        if !ok {
            fails.push(what);
        }
    };
    let wait = |what: &dyn Fn() -> bool, ms: u64| {
        let t = Instant::now();
        while !what() && t.elapsed() < Duration::from_millis(ms) {
            std::thread::sleep(Duration::from_millis(10));
        }
        what()
    };

    check(wait(&|| out.presents.load(Ordering::SeqCst) > 0, 5000), "capture reaches the output window (first present)".into());

    // The output window: off-screen, visible, not minimized, not topmost, titled, in the taskbar.
    let r = window_rect(output_hwnd);
    let offscreen = monitors().iter().all(|(_, m)| !intersects(m, &r));
    check(offscreen, format!("output window parked off-screen ({},{} {}x{})", r.left, r.top, r.right - r.left, r.bottom - r.top));
    check(((r.right - r.left) as u32, (r.bottom - r.top) as u32) == crop, "output window is 1:1 with the crop".into());
    unsafe {
        let ex = GetWindowLongW(output_hwnd, GWL_EXSTYLE) as u32;
        let st = GetWindowLongW(output_hwnd, GWL_STYLE) as u32;
        check(IsWindowVisible(output_hwnd).as_bool() && !IsIconic(output_hwnd).as_bool(), "output window visible, not minimized".into());
        check(ex & WS_EX_TOPMOST.0 == 0 && ex & WS_EX_APPWINDOW.0 != 0, "output window not topmost, on the taskbar".into());
        check(st & WS_MINIMIZEBOX.0 == 0 && st & WS_CAPTION.0 != WS_CAPTION.0, "output window has no minimize box, no title bar".into());
        let mut buf = [0u16; 64];
        let n = GetWindowTextW(output_hwnd, &mut buf);
        check(String::from_utf16_lossy(&buf[..n as usize]) == output::TITLE, "output window titled \"Sharing Region\"".into());
    }

    // What a meeting app gets: a window capture of the off-screen output window.
    let seen = Arc::new(Mutex::new(None::<Seen>));
    let s2 = seen.clone();
    let verifier = FrameSource::start(gpu.clone(), Target::Window(output_hwnd), false, biggest, move |gpu, f| {
        if let Ok(px) = gpu.read_pixel(f.texture, f.width / 2, f.height / 2) {
            let mut s = s2.lock().unwrap();
            let frames = s.as_ref().map_or(0, |s| s.frames) + 1;
            *s = Some(Seen { px, size: (f.width, f.height), frames });
        }
    });
    let verifier = match verifier {
        Ok(v) => v,
        Err(e) => {
            check(false, format!("window capture of the output window starts ({e})"));
            std::process::exit(1);
        }
    };
    let _ = verifier.begin();
    let got_frame = wait(&|| seen.lock().unwrap().is_some(), 3000);
    check(got_frame, "window capture of the off-screen output window delivers frames".into());
    if got_frame {
        let (px, size) = {
            let s = seen.lock().unwrap();
            let s = s.as_ref().unwrap();
            (s.px, s.size)
        };
        check(size == crop, format!("captured size {size:?} equals the crop {crop:?}"));
        let _ = px;
        let red = wait(&|| seen.lock().unwrap().as_ref().is_some_and(|s| close_to(s.px, RED)), 2000);
        let px = seen.lock().unwrap().as_ref().unwrap().px;
        check(red, format!("audience sees the source (red), got BGRA {px:?}"));

        // Live: change the source and time until the audience sees it.
        SOURCE_COLOR.store(GREEN, Ordering::SeqCst);
        let src = HWND(SOURCE.load(Ordering::SeqCst) as *mut _);
        let t0 = Instant::now();
        unsafe {
            let _ = InvalidateRect(Some(src), None, true);
        }
        let live = wait(&|| seen.lock().unwrap().as_ref().is_some_and(|s| close_to(s.px, GREEN)), 3000);
        let ms = t0.elapsed().as_millis();
        check(live, format!("live update reaches the audience (source → green in {ms} ms)"));

        // Several updates in a row: no stall.
        let mut lat = Vec::new();
        for i in 0..10 {
            let c = if i % 2 == 0 { RED } else { GREEN };
            SOURCE_COLOR.store(c, Ordering::SeqCst);
            let t = Instant::now();
            unsafe {
                let _ = InvalidateRect(Some(src), None, true);
            }
            if wait(&|| seen.lock().unwrap().as_ref().is_some_and(|s| close_to(s.px, c)), 2000) {
                lat.push(t.elapsed().as_millis());
            }
        }
        lat.sort();
        check(lat.len() == 10, format!("10/10 colour flips seen; latency ms min {:?} median {:?} max {:?}", lat.first(), lat.get(lat.len() / 2), lat.last()));
    }
    let frames = seen.lock().unwrap().as_ref().map_or(0, |s| s.frames);
    log(format!("presents: {}, audience frames: {frames}", out.presents.load(Ordering::SeqCst)));
    drop(verifier);

    log(if fails.is_empty() { "RESULT: ALL PASS".to_string() } else { format!("RESULT: {} FAIL", fails.len()) });
    std::process::exit(if fails.is_empty() { 0 } else { 1 });
}

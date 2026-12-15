//! Spike S11: presenter overlays as raw Win32 layered windows, on a thread of their own (C#:
//! `OverlayWindowBase`, WPF). The frame overlay rides on a window of *another process*:
//!
//! - per-pixel alpha: alpha-0 pixels let clicks through to the app, the alpha-1 band catches them;
//! - excluded from capture;
//! - owned by the app (`GWLP_HWNDPARENT` across processes): just above it in z-order, covered by
//!   windows in front of it, hidden while it is minimised;
//! - follows the app when it moves (`EVENT_OBJECT_LOCATIONCHANGE`, out of context);
//! - owning the app's window doesn't tie our input to it: the overlay thread keeps running while
//!   the app hangs (`AttachThreadInput(.., false)`, C#'s DetachInput);
//! - cost of a full-screen `UpdateLayeredWindow` (the ink overlay redraws on every pen move).
//!
//! Run:  s11-overlay.exe --auto   self-test (~20 s; starts a second copy as the "foreign app")
//! Log: %TEMP%\ruya-spikes\s11-overlay.log (and stdout).

use std::io::Write as _;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const LAVENDER: u32 = 0xC4B5FD;
const EDGE: i32 = 4; // visible frame, px
const BAND: i32 = 10; // clickable alpha-1 band outside it, px
const MSG_HANG: u32 = WM_APP + 1;
const MSG_PING: u32 = WM_APP + 2;

static OVERLAY: AtomicIsize = AtomicIsize::new(0);
static FOLLOWED: AtomicIsize = AtomicIsize::new(0);
static OVERLAY_CLICKS: AtomicU32 = AtomicU32::new(0);
static PINGS: AtomicU32 = AtomicU32::new(0);
static FOLLOW_MOVES: AtomicU32 = AtomicU32::new(0);

fn log(msg: impl AsRef<str>) {
    let msg = msg.as_ref();
    println!("{msg}");
    let dir = std::env::temp_dir().join("ruya-spikes");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("s11-overlay.log")) {
        let _ = writeln!(f, "{msg}");
    }
}

fn h(a: &AtomicIsize) -> HWND {
    HWND(a.load(Ordering::SeqCst) as *mut _)
}

fn rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    r
}

// ---------------------------------------------------------------- the "foreign app" (child process)

unsafe extern "system" fn app_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    static CLICKS: AtomicU32 = AtomicU32::new(0);
    unsafe {
        match msg {
            WM_LBUTTONDOWN => {
                let n = CLICKS.fetch_add(1, Ordering::SeqCst) + 1;
                let _ = SetWindowTextW(hwnd, &windows::core::HSTRING::from(format!("S11 app clicks={n}")));
                LRESULT(0)
            }
            MSG_HANG => {
                std::thread::sleep(Duration::from_millis(wp.0 as u64));
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn run_app() {
    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(app_proc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap(),
            hbrBackground: CreateSolidBrush(COLORREF(0x00C0C0C0)),
            lpszClassName: w!("S11ForeignApp"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("S11ForeignApp"),
            w!("S11 app clicks=0"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            500,
            300,
            900,
            560,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
        .unwrap();
        // Test harness only: a background-launched process may not take the foreground; a
        // synthetic Alt press lifts that lock. (Ruya itself never does this.)
        let mk = |up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_MENU, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
        };
        SendInput(&[mk(false), mk(true)], size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(hwnd);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

// ---------------------------------------------------------------- overlay (layered, own thread)

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            OVERLAY_CLICKS.fetch_add(1, Ordering::SeqCst);
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        MSG_PING => {
            PINGS.fetch_add(1, Ordering::SeqCst);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Premultiplied BGRA for a frame of `w`×`h`: a visible lavender edge, an alpha-1 band around it
/// (invisible, but it takes clicks), alpha 0 inside.
fn frame_pixels(w: i32, h: i32) -> Vec<u32> {
    let mut px = vec![0u32; (w * h) as usize];
    let (r, g, b) = (LAVENDER >> 16, (LAVENDER >> 8) & 0xFF, LAVENDER & 0xFF);
    for y in 0..h {
        for x in 0..w {
            let d = x.min(y).min(w - 1 - x).min(h - 1 - y); // distance to the outer edge
            px[(y * w + x) as usize] = if d < BAND {
                0x0100_0000 // alpha 1, black: catches clicks, invisible
            } else if d < BAND + EDGE {
                0xFF00_0000 | (r << 16) | (g << 8) | b
            } else {
                0
            };
        }
    }
    px
}

/// Shows `pixels` (premultiplied BGRA, `w`×`h`) at (`x`, `y`). Returns the time it took.
fn update_layered(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, pixels: &[u32]) -> Duration {
    let t = Instant::now();
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
        let old = SelectObject(mem, dib.into());
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
        let _ = UpdateLayeredWindow(
            hwnd,
            Some(screen),
            Some(&POINT { x, y }),
            Some(&SIZE { cx: w, cy: h }),
            Some(mem),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        SelectObject(mem, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    }
    t.elapsed()
}

/// The frame around `r` (the app's window), outset so the band surrounds it.
fn frame_rect(r: RECT) -> (i32, i32, i32, i32) {
    let o = BAND + EDGE;
    (r.left - o, r.top - o, r.right - r.left + 2 * o, r.bottom - r.top + 2 * o)
}

fn place(over: RECT) {
    let (x, y, w, hh) = frame_rect(over);
    update_layered(h(&OVERLAY), x, y, w, hh, &frame_pixels(w, hh));
}

/// Owns `overlay` by `app` (another process), so it rides just above it. C#: `FollowWindow`.
fn follow(overlay: HWND, app: HWND) -> bool {
    unsafe {
        SetWindowLongPtrW(overlay, GWLP_HWNDPARENT, app.0 as isize);
        let owned = GetWindow(overlay, GW_OWNER).ok() == Some(app);
        // Owning a window of another thread attaches the input queues; undo it.
        let app_thread = GetWindowThreadProcessId(app, None);
        let _ = AttachThreadInput(GetCurrentThreadId(), app_thread, false);
        // Just above the app: below whatever is directly above it.
        let above = GetWindow(app, GW_HWNDPREV).unwrap_or_default();
        if above != overlay {
            let _ = SetWindowPos(overlay, Some(above), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        owned
    }
}

unsafe extern "system" fn location_changed(_: HWINEVENTHOOK, _: u32, hwnd: HWND, id_object: i32, _: i32, _: u32, _: u32) {
    if hwnd == h(&FOLLOWED) && id_object == OBJID_WINDOW.0 {
        FOLLOW_MOVES.fetch_add(1, Ordering::SeqCst);
        place(rect(hwnd));
    }
}

/// The overlay thread (Ruya's platform thread): creates the overlay, follows `app`, pumps.
fn start_overlay(app: HWND, exclude: bool) {
    let (tx, rx) = std::sync::mpsc::channel();
    let app = app.0 as isize;
    std::thread::spawn(move || unsafe {
        let app = HWND(app as *mut _);
        let hinstance = GetModuleHandleW(None).unwrap();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(overlay_proc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_SIZEALL).unwrap(),
            lpszClassName: w!("RuyaFrameOverlay"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("RuyaFrameOverlay"),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
        .unwrap();
        OVERLAY.store(hwnd.0 as isize, Ordering::SeqCst);
        if exclude {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
        place(rect(app));
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let owned = follow(hwnd, app);
        FOLLOWED.store(app.0 as isize, Ordering::SeqCst);
        let mut pid = 0;
        GetWindowThreadProcessId(app, Some(&mut pid));
        let _hook = SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(location_changed), pid, 0, WINEVENT_OUTOFCONTEXT);
        tx.send(owned).unwrap();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
    });
    let owned = rx.recv().unwrap();
    log(format!("overlay {:#x} owned by the app: {owned}", OVERLAY.load(Ordering::SeqCst) as usize));
}

// ---------------------------------------------------------------- self-test

fn wait(cond: impl Fn() -> bool, ms: u64) -> bool {
    let t = Instant::now();
    while !cond() && t.elapsed() < Duration::from_millis(ms) {
        std::thread::sleep(Duration::from_millis(10));
    }
    cond()
}

fn click(x: i32, y: i32) {
    unsafe {
        let _ = SetCursorPos(x, y);
        std::thread::sleep(Duration::from_millis(120));
        let mk = |f| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: f, ..Default::default() } } };
        SendInput(&[mk(MOUSEEVENTF_LEFTDOWN), mk(MOUSEEVENTF_LEFTUP)], size_of::<INPUT>() as i32);
    }
    std::thread::sleep(Duration::from_millis(250));
}

fn pixel(x: i32, y: i32) -> u32 {
    unsafe {
        let dc = GetDC(None);
        let c = GetPixel(dc, x, y).0;
        ReleaseDC(None, dc);
        ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
    }
}

fn title(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n as usize])
}

/// True when `a` is above `b` in z-order.
fn above(a: HWND, b: HWND) -> bool {
    let mut cur = unsafe { GetWindow(a, GW_HWNDNEXT) };
    while let Ok(c) = cur {
        if c == b {
            return true;
        }
        cur = unsafe { GetWindow(c, GW_HWNDNEXT) };
    }
    false
}

/// A plain window of ours that the test brings in front of the app.
fn cover_window() -> HWND {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("S11 cover"), WS_OVERLAPPEDWINDOW, 700, 400, 400, 300, None, None, None, None).unwrap();
        tx.send(hwnd.0 as isize).unwrap();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
    });
    HWND(rx.recv().unwrap() as *mut _)
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if std::env::args().any(|a| a == "--app") {
        run_app();
        return;
    }
    log("--- s11-overlay start");
    let mut fails = Vec::<String>::new();
    let mut check = |ok: bool, what: String| {
        log(format!("{} {what}", if ok { "PASS" } else { "FAIL" }));
        if !ok {
            fails.push(what);
        }
    };

    // The foreign app: a second copy of this exe.
    let mut child = std::process::Command::new(std::env::current_exe().unwrap()).arg("--app").spawn().expect("start app");
    let find = || unsafe { FindWindowW(w!("S11ForeignApp"), PCWSTR::null()).unwrap_or_default() };
    check(wait(|| !find().is_invalid(), 5000), "foreign app window up (another process)".into());
    let app = find();
    std::thread::sleep(Duration::from_millis(400));
    let ar = rect(app);
    let client_pt = |dx: i32, dy: i32| (ar.left + dx, ar.top + dy);

    // Visible first (not excluded) so a screen grab can see it; exclusion checked after.
    start_overlay(app, false);
    let ov = h(&OVERLAY);
    std::thread::sleep(Duration::from_millis(300));
    let edge = (ar.left - EDGE / 2 - 1, (ar.top + ar.bottom) / 2);
    check(pixel(edge.0, edge.1) == LAVENDER, format!("frame edge drawn ({:06X})", pixel(edge.0, edge.1)));
    check(unsafe { GetWindow(ov, GW_OWNER) }.ok() == Some(app), "owned by the other process's window".into());
    check(above(ov, app), "just above the app in z-order".into());

    // Clicks: inside (alpha 0) reach the app; the alpha-1 band is the overlay's.
    click(client_pt(450, 300).0, client_pt(450, 300).1);
    check(wait(|| title(app) == "S11 app clicks=1", 1000), format!("a click inside reaches the app ({:?})", title(app)));
    check(OVERLAY_CLICKS.load(Ordering::SeqCst) == 0, "…and not the overlay".into());
    let band = (ar.left - EDGE - BAND / 2, (ar.top + ar.bottom) / 2);
    click(band.0, band.1);
    check(wait(|| OVERLAY_CLICKS.load(Ordering::SeqCst) == 1, 1000), "a click on the invisible band reaches the overlay".into());
    check(title(app) == "S11 app clicks=1", "…and not the app".into());
    check(unsafe { GetForegroundWindow() } == app, "clicking the overlay doesn't take the foreground".into());

    // Excluded from capture.
    unsafe {
        let _ = SetWindowDisplayAffinity(ov, WDA_EXCLUDEFROMCAPTURE);
    }
    std::thread::sleep(Duration::from_millis(200));
    check(pixel(edge.0, edge.1) != LAVENDER, format!("excluded: absent from a screen grab ({:06X})", pixel(edge.0, edge.1)));

    // Another window in front of the app covers the overlay too.
    let cover = cover_window();
    unsafe {
        let _ = ShowWindow(cover, SW_SHOW);
        let _ = SetForegroundWindow(cover);
    }
    std::thread::sleep(Duration::from_millis(400));
    check(above(cover, ov), "a window brought in front of the app is in front of the overlay".into());
    check(above(ov, app), "the overlay is still above the app".into());
    click(client_pt(100, 100).0, client_pt(100, 100).1); // activate the app again
    std::thread::sleep(Duration::from_millis(300));
    check(above(ov, cover) && above(ov, app), "activating the app brings the overlay along".into());

    // Minimised app: the overlay hides with it, and comes back.
    unsafe {
        let _ = ShowWindow(app, SW_MINIMIZE);
    }
    check(wait(|| unsafe { !IsWindowVisible(ov).as_bool() }, 1500), "minimising the app hides the overlay".into());
    unsafe {
        let _ = ShowWindow(app, SW_RESTORE);
    }
    check(wait(|| unsafe { IsWindowVisible(ov).as_bool() }, 1500), "restoring the app shows it again".into());
    std::thread::sleep(Duration::from_millis(400));

    // The app moves: the overlay follows (location-change WinEvent, out of context).
    let t = Instant::now();
    unsafe {
        let _ = SetWindowPos(app, None, 300, 200, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
    let want = frame_rect(rect(app));
    let followed = wait(|| {
        let r = rect(ov);
        (r.left, r.top) == (want.0, want.1)
    }, 1000);
    check(followed, format!("the overlay follows the app's move in {} ms", t.elapsed().as_millis()));

    // The app hangs for 3 s: our overlay thread keeps working.
    unsafe {
        let _ = PostMessageW(Some(app), MSG_HANG, WPARAM(3000), LPARAM(0));
    }
    std::thread::sleep(Duration::from_millis(300));
    let mut worst = Duration::ZERO;
    for _ in 0..10 {
        let n = PINGS.load(Ordering::SeqCst);
        let t = Instant::now();
        unsafe {
            let _ = PostMessageW(Some(ov), MSG_PING, WPARAM(0), LPARAM(0));
        }
        wait(|| PINGS.load(Ordering::SeqCst) > n, 2000);
        worst = worst.max(t.elapsed());
        std::thread::sleep(Duration::from_millis(100));
    }
    check(worst < Duration::from_millis(100), format!("overlay thread responsive while the app hangs (worst {} ms)", worst.as_millis()));
    let t = Instant::now();
    let r = rect(app);
    let (x, y, w, hh) = frame_rect(r);
    unsafe {
        let _ = SetWindowPos(ov, None, x + 1, y, w, hh, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    check(t.elapsed() < Duration::from_millis(100), format!("moving the overlay doesn't wait for the hung app ({} ms)", t.elapsed().as_millis()));
    // Z-order changes of an owned window involve its owner's thread. Which forms block?
    let zorder = |flags: SET_WINDOW_POS_FLAGS| {
        let t = Instant::now();
        unsafe {
            let _ = SetWindowPos(ov, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | flags);
        }
        t.elapsed().as_millis()
    };
    let async_ms = zorder(SWP_ASYNCWINDOWPOS);
    let noowner_ms = zorder(SWP_NOOWNERZORDER);
    let plain_ms = zorder(SET_WINDOW_POS_FLAGS(0));
    log(format!("z-order change while the app hangs: plain {plain_ms} ms, NOOWNERZORDER {noowner_ms} ms, ASYNCWINDOWPOS {async_ms} ms"));
    check(async_ms < 50, format!("an async z-order change doesn't wait for the hung app ({async_ms} ms)"));
    std::thread::sleep(Duration::from_millis(3000));

    // Ink overlay cost: full-screen UpdateLayeredWindow, as on every pen move.
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let px = vec![0x0100_0000u32; (sw * sh) as usize];
    let mut times: Vec<f64> = (0..30).map(|_| update_layered(ov, 0, 0, sw, sh, &px).as_secs_f64() * 1000.0).collect();
    times.sort_by(f64::total_cmp);
    log(format!("full-screen ({sw}x{sh}) UpdateLayeredWindow: median {:.1} ms, max {:.1} ms", times[15], times[29]));
    check(times[15] < 12.0, format!("full-screen layered update fits a frame (median {:.1} ms)", times[15]));

    let _ = child.kill();
    log(if fails.is_empty() { "RESULT: ALL PASS".to_string() } else { format!("RESULT: {} FAIL", fails.len()) });
    std::process::exit(if fails.is_empty() { 0 } else { 1 });
}

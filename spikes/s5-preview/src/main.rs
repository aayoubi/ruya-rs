//! Spike S5 (audience preview in a gpui-kit panel) + Follow me (S5b).
//!
//! Three test apps (A, B ticked; C not; D = a dialog owned by A). The share starts on A, into the
//! "Sharing Region" window parked off-screen. A gpui-kit panel shows the audience preview. A window
//! capture of the output window (what Teams does) checks what the audience sees.
//!
//! Run:  s5-preview.exe --auto    self-test with real clicks and keys (~40 s; leave the mouse alone)
//!       s5-preview.exe           manual: click A/B/C and watch the panel's preview follow
//! Log: %TEMP%\ruya-spikes\s5-preview.log (and stdout).

#[path = "../../s9-capture/src/capture.rs"]
#[allow(dead_code)]
mod capture;
#[path = "../../s9-capture/src/gpu.rs"]
#[allow(dead_code)]
mod gpu;
#[path = "../../s9-capture/src/output.rs"]
#[allow(dead_code)]
mod output;
#[path = "../../s1-panel/src/win.rs"]
#[allow(dead_code)]
mod win;
mod apps;
mod platform;
mod preview;

use std::io::Write as _;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::*;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

use apps::{BLUE, GREEN, ORANGE, RED};
use preview::{PreviewFrame, PreviewTap};

const PREVIEW_W: f32 = 320.0;
const PREVIEW_H: f32 = 180.0;
const PAD: f32 = 10.0;

static PANEL: AtomicIsize = AtomicIsize::new(0);
static PREVIEW_UPDATES: AtomicU32 = AtomicU32::new(0);
/// `--leak` baseline: keep every old preview image alive (the leak the memory check must catch).
static NO_DROP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Centre pixel (0xRRGGBB) of the last picture handed to the panel.
static PREVIEW_CENTER: AtomicU32 = AtomicU32::new(0);

fn log(msg: &str) {
    println!("{msg}");
    let dir = std::env::temp_dir().join("ruya-spikes");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("s5-preview.log")) {
        let _ = writeln!(f, "{msg}");
    }
}

fn monitors() -> Vec<RECT> {
    unsafe extern "system" fn each(_: HMONITOR, _: HDC, r: *mut RECT, l: LPARAM) -> BOOL {
        unsafe { (*(l.0 as *mut Vec<RECT>)).push(*r) };
        true.into()
    }
    let mut v = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

// ---------------------------------------------------------------- panel

struct Panel {
    image: Option<Arc<RenderImage>>,
    leaked: Vec<Arc<RenderImage>>,
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let shared = platform::SHARED.load(Ordering::SeqCst);
        v_flex()
            .size_full()
            .p(px(PAD))
            .gap_2()
            .bg(t.popover)
            .text_color(t.foreground)
            .child(
                div().w(px(PREVIEW_W)).h(px(PREVIEW_H)).bg(gpui_kit::black()).children(self.image.clone().map(|i| {
                    img(ImageSource::Render(i)).w(px(PREVIEW_W)).h(px(PREVIEW_H)).object_fit(ObjectFit::Contain)
                })),
            )
            .child(Label::new(format!(
                "Sharing {:#x} · follow me {} · previews {}",
                shared,
                if platform::FOLLOW_ON.load(Ordering::SeqCst) { "on" } else { "off" },
                PREVIEW_UPDATES.load(Ordering::SeqCst)
            )))
    }
}

fn to_render_image(f: PreviewFrame) -> Arc<RenderImage> {
    let buf = image::RgbaImage::from_raw(f.width, f.height, f.bgra).expect("buffer size"); // BGRA, as GPUI expects
    Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
}

fn center_rgb(f: &PreviewFrame) -> u32 {
    let i = (((f.height / 2) * f.width + f.width / 2) * 4) as usize;
    let p = &f.bgra[i..i + 4];
    ((p[2] as u32) << 16) | ((p[1] as u32) << 8) | p[0] as u32
}

fn main() {
    let auto = std::env::args().any(|a| a == "--auto");
    NO_DROP.store(std::env::args().any(|a| a == "--leak"), Ordering::SeqCst);
    *platform::LOG.lock().unwrap() = Some(|m| log(m));
    log(&format!("--- s5-preview start: auto={auto}"));

    let apps = apps::spawn();
    *platform::TICKED.lock().unwrap() = vec![apps.a.0 as isize, apps.b.0 as isize];

    let mons = monitors();
    let parked = (mons.iter().map(|r| r.right).max().unwrap() + 100, mons.iter().map(|r| r.top).min().unwrap());
    let biggest = mons.iter().fold((0, 0), |a, r| (a.0.max(r.right - r.left), a.1.max(r.bottom - r.top)));
    let gpu = Arc::new(gpu::Gpu::new().expect("D3D11 device"));
    let tap = Arc::new(PreviewTap::default());
    let out = platform::start(gpu.clone(), tap.clone(), parked, biggest, apps.a);

    // Preview timer: at most every 200 ms, only after something was presented.
    let (tx, rx) = async_channel::unbounded::<PreviewFrame>();
    {
        let (gpu, tap) = (gpu.clone(), tap.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(200));
            if let Some(f) = tap.take(&gpu, PREVIEW_W as u32) {
                if tx.send_blocking(f).is_err() {
                    break;
                }
            }
        });
    }

    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::component::theme::Theme::sync_system_appearance(None, cx);
        if !auto {
            win::install_exclusion_net(); // --auto leaves the panel capturable, to check its pixels
        }
        let options = WindowOptions {
            kind: WindowKind::PopUp,
            focus: false,
            show: true,
            titlebar: None,
            is_resizable: false,
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(40.), px(40.)),
                size(px(PREVIEW_W + 2.0 * PAD), px(PREVIEW_H + 2.0 * PAD + 36.0)),
            ))),
            ..Default::default()
        };
        let opened = gpui_kit::open_window(options, cx, |window, cx| {
            if let Some(h) = win::hwnd_of(window) {
                PANEL.store(h.0 as isize, Ordering::SeqCst);
                win::make_non_activating(h);
            }
            cx.new(|_| Panel { image: None, leaked: Vec::new() })
        });
        cx.spawn(async move |cx| {
            let Ok((_, panel)) = opened.await else { return };
            while let Ok(frame) = rx.recv().await {
                let center = center_rgb(&frame);
                let image = to_render_image(frame);
                cx.update(|cx| {
                    panel.update(cx, |p, cx| {
                        if let Some(old) = p.image.replace(image) {
                            if NO_DROP.load(Ordering::SeqCst) {
                                p.leaked.push(old); // baseline: kept alive, so GPUI can't free its tile
                            } else {
                                // GPUI 0.3 frees a tile once no Arc holds the image; this frees it now.
                                cx.drop_image(old, None);
                            }
                        }
                        cx.notify();
                    })
                });
                PREVIEW_CENTER.store(center, Ordering::SeqCst);
                PREVIEW_UPDATES.fetch_add(1, Ordering::SeqCst);
            }
        })
        .detach();

        if auto {
            let out_hwnd = out.hwnd.0 as isize;
            let (gpu, apps) = (gpu.clone(), (apps.a.0 as isize, apps.b.0 as isize, apps.c.0 as isize, apps.d.0 as isize));
            std::thread::spawn(move || self_test(gpu, HWND(out_hwnd as *mut _), apps, biggest));
        }
    });
}

// ---------------------------------------------------------------- self-test

fn close(rgb: u32, want: u32) -> bool {
    (0..3).all(|i| ((rgb >> (i * 8)) & 0xFF).abs_diff((want >> (i * 8)) & 0xFF) <= 10)
}

fn wait(cond: impl Fn() -> bool, ms: u64) -> bool {
    let t = Instant::now();
    while !cond() && t.elapsed() < Duration::from_millis(ms) {
        std::thread::sleep(Duration::from_millis(15));
    }
    cond()
}

fn click(hwnd: HWND) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let r = win::rect(hwnd);
    unsafe {
        let _ = SetCursorPos((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        std::thread::sleep(Duration::from_millis(120));
        let mk = |f| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: f, ..Default::default() } } };
        SendInput(&[mk(MOUSEEVENTF_LEFTDOWN), mk(MOUSEEVENTF_LEFTUP)], size_of::<INPUT>() as i32);
    }
}

fn key(vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY, up: bool) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let i = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
    };
    unsafe { SendInput(&[i], size_of::<INPUT>() as i32) };
}

/// This process's GPU memory (all devices: Ruya's and GPUI's), in MB. GPUI's image atlas lives here.
fn gpu_mb() -> f64 {
    use windows::Win32::Graphics::Dxgi::*;
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory4>() else { return -1.0 };
        let Ok(a) = f.EnumAdapters1(0) else { return -1.0 };
        let Ok(a3) = windows::core::Interface::cast::<IDXGIAdapter3>(&a) else { return -1.0 };
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        if a3.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info).is_err() {
            return -1.0;
        }
        info.CurrentUsage as f64 / (1024.0 * 1024.0)
    }
}

fn private_mb() -> f64 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    unsafe {
        let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb);
    }
    c.PagefileUsage as f64 / (1024.0 * 1024.0)
}

fn self_test(gpu: Arc<gpu::Gpu>, out: HWND, (a, b, c, d): (isize, isize, isize, isize), biggest: (i32, i32)) {
    let (a, b, c, d) = (HWND(a as *mut _), HWND(b as *mut _), HWND(c as *mut _), HWND(d as *mut _));
    let mut fails = Vec::<String>::new();
    let mut check = |ok: bool, what: String| {
        log(&format!("{} {what}", if ok { "PASS" } else { "FAIL" }));
        if !ok {
            fails.push(what);
        }
    };

    // What the audience gets: a window capture of the off-screen output window.
    let seen = Arc::new(Mutex::new((0u32, (0u32, 0u32))));
    let s2 = seen.clone();
    let verifier = capture::FrameSource::start(gpu.clone(), capture::Target::Window(out), false, biggest, move |gpu, f| {
        if let Ok(p) = gpu.read_pixel(f.texture, f.width / 2, f.height / 2) {
            *s2.lock().unwrap() = (((p[2] as u32) << 16) | ((p[1] as u32) << 8) | p[0] as u32, (f.width, f.height));
        }
    })
    .expect("verifier");
    verifier.begin().expect("verifier start");
    let audience = || seen.lock().unwrap().0;
    let shared = || platform::SHARED.load(Ordering::SeqCst);
    let switches = || platform::SWITCHES.load(Ordering::SeqCst);
    let panel_px = || {
        let p = HWND(PANEL.load(Ordering::SeqCst) as *mut _);
        let r = win::rect(p);
        let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(p) } as f32 / 96.0;
        let (x, y) = (r.left + ((PAD + PREVIEW_W / 2.0) * scale) as i32, r.top + ((PAD + PREVIEW_H / 2.0) * scale) as i32);
        screen_pixel(x, y)
    };
    let sees = |want: u32, what: &str, check: &mut dyn FnMut(bool, String)| {
        check(wait(|| close(audience(), want), 3000), format!("{what}: audience sees {want:06X} (got {:06X})", audience()));
        check(wait(|| close(PREVIEW_CENTER.load(Ordering::SeqCst), want), 3000), format!("{what}: preview picture is {want:06X}"));
        check(wait(|| close(panel_px(), want), 3000), format!("{what}: the panel shows it on screen (got {:06X})", panel_px()));
    };

    // ---- S5: preview at start
    check(wait(|| PANEL.load(Ordering::SeqCst) != 0 && shared() == a.0 as isize, 15000), "sharing A, panel open".into());
    sees(RED, "start (A)", &mut check);
    // The yellow capture border: drawn by Windows around a captured window, outside it.
    std::thread::sleep(Duration::from_millis(500));
    let ring = yellow_ring(win::rect(a));
    log(&format!("capture border: {ring} of {} samples just outside A are yellow", RING_SAMPLES));
    let out_size = |h: HWND| {
        let r = win::rect(h);
        ((r.right - r.left) as u32, (r.bottom - r.top) as u32)
    };
    log(&format!("output window {:?}, audience frame {:?}", out_size(out), seen.lock().unwrap().1));

    // ---- Follow me: a click into ticked B switches, through the same output window
    let before = switches();
    click(b);
    check(wait(|| shared() == b.0 as isize, 3000), "Follow me: clicking ticked B switches the share to B".into());
    sees(GREEN, "after click on B", &mut check);
    check(wait(|| seen.lock().unwrap().1 == (560, 360) || seen.lock().unwrap().1.0 > 480, 3000), format!("output resized to B ({:?})", seen.lock().unwrap().1));
    check(switches() == before + 1, "exactly one switch for one click".into());

    // Clicking C (not ticked) changes nothing.
    let before = switches();
    click(c);
    std::thread::sleep(Duration::from_millis(1200));
    check(switches() == before && shared() == b.0 as isize, "Follow me: clicking unticked C keeps sharing B".into());
    check(close(audience(), GREEN), "audience still sees B".into());

    // Back to A by a click.
    let before = switches();
    click(a);
    check(wait(|| shared() == a.0 as isize && switches() == before + 1, 3000), "Follow me: clicking A switches back".into());
    sees(RED, "after click on A", &mut check);

    // A dialog of the shared app (owned by A) counts as A: no switch.
    apps::post(a, apps::MSG_SHOW_DIALOG, 1);
    std::thread::sleep(Duration::from_millis(400));
    let before = switches();
    click(d);
    std::thread::sleep(Duration::from_millis(1000));
    check(win::foreground() == d, format!("the dialog is in front ({})", win::describe(win::foreground())));
    check(switches() == before && shared() == a.0 as isize, "Follow me: the shared app's dialog doesn't switch".into());
    apps::post(a, apps::MSG_SHOW_DIALOG, 0);

    // An app that comes forward by itself (no click or key in the last 500 ms) doesn't switch.
    std::thread::sleep(Duration::from_millis(800));
    let before = switches();
    apps::post(b, apps::MSG_FOREGROUND, 0);
    let fg = wait(|| win::foreground() == b, 2000);
    std::thread::sleep(Duration::from_millis(800));
    check(fg, "B brought itself to the front".into());
    check(switches() == before && shared() == a.0 as isize, "Follow me: a self-activating ticked app doesn't switch".into());

    // Long Alt+Tab browse: Alt held ~1.5 s, then released on B → switch at release.
    click(c); // z-order now: C, B, A → Alt+Tab once lands on B
    std::thread::sleep(Duration::from_millis(700));
    let before = switches();
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_MENU, VK_TAB};
    key(VK_MENU, false);
    key(VK_TAB, false);
    key(VK_TAB, true);
    std::thread::sleep(Duration::from_millis(1500));
    key(VK_MENU, true);
    check(wait(|| shared() == b.0 as isize, 3000), format!("Follow me: a long Alt+Tab into B switches on release (front: {})", win::describe(win::foreground())));
    check(switches() == before + 1, "one switch for the Alt+Tab".into());
    sees(GREEN, "after Alt+Tab to B", &mut check);

    // Frozen pauses it.
    platform::FROZEN.store(true, Ordering::SeqCst);
    let before = switches();
    click(a);
    std::thread::sleep(Duration::from_millis(1000));
    check(switches() == before, "Follow me: paused while Frozen".into());
    platform::FROZEN.store(false, Ordering::SeqCst);

    // Turned off: no switch.
    click(b); // shared is B already; puts B in front, no switch
    std::thread::sleep(Duration::from_millis(600));
    platform::FOLLOW_ON.store(false, Ordering::SeqCst);
    let before = switches();
    click(a);
    std::thread::sleep(Duration::from_millis(1000));
    check(switches() == before && shared() == b.0 as isize, "Follow me: off means no switch".into());
    platform::FOLLOW_ON.store(true, Ordering::SeqCst);

    // ---- S5: live updates and memory over ~15 s of changing content.
    let mb0 = private_mb();
    let g0 = gpu_mb();
    let n0 = PREVIEW_UPDATES.load(Ordering::SeqCst);
    let t0 = Instant::now();
    let mut i = 0;
    while t0.elapsed() < Duration::from_secs(15) {
        apps::post(b, apps::MSG_COLOR, [GREEN, BLUE, ORANGE][i % 3] as usize);
        i += 1;
        std::thread::sleep(Duration::from_millis(100));
    }
    apps::post(b, apps::MSG_COLOR, BLUE as usize);
    std::thread::sleep(Duration::from_millis(600));
    let rate = (PREVIEW_UPDATES.load(Ordering::SeqCst) - n0) as f64 / t0.elapsed().as_secs_f64();
    let mb1 = private_mb();
    let g1 = gpu_mb();
    log(&format!("preview: {rate:.1} updates/s; private memory {mb0:.1} → {mb1:.1} MB; GPU memory {g0:.1} → {g1:.1} MB"));
    check((3.5..=5.5).contains(&rate), format!("preview refreshes at ~5 Hz while content changes ({rate:.1}/s)"));
    check(mb1 - mb0 < 25.0, format!("memory stable over {} preview updates (+{:.1} MB)", PREVIEW_UPDATES.load(Ordering::SeqCst) - n0, mb1 - mb0));
    check(g0 >= 0.0 && g1 - g0 < 8.0, format!("GPU memory stable (+{:.1} MB)", g1 - g0));
    sees(BLUE, "after the churn", &mut check);

    // A still screen: no new presents, so no new preview work.
    std::thread::sleep(Duration::from_millis(500));
    let n1 = PREVIEW_UPDATES.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(1500));
    check(PREVIEW_UPDATES.load(Ordering::SeqCst) == n1, "no preview work while nothing changes".into());

    drop(verifier);
    log(&format!("activations seen: {}", platform::ACTIVATIONS.load(Ordering::SeqCst)));
    log(&if fails.is_empty() { "RESULT: ALL PASS".to_string() } else { format!("RESULT: {} FAIL", fails.len()) });
    std::process::exit(if fails.is_empty() { 0 } else { 1 });
}

const RING_SAMPLES: usize = 4 * 40;

/// How many samples on a ring 1–3 px outside `r` look like the capture border's yellow.
fn yellow_ring(r: RECT) -> usize {
    let mut n = 0;
    for i in 0..40 {
        let fx = r.left + (r.right - r.left) * i / 40;
        let fy = r.top + (r.bottom - r.top) * i / 40;
        for (x, y, dx, dy) in [(fx, r.top, 0, 1), (fx, r.bottom - 1, 0, 1), (r.left, fy, 1, 0), (r.right - 1, fy, 1, 0)] {
            // Anywhere from 4 px outside to 4 px inside the edge.
            let hit = (-4..=4).any(|d| {
                let c = screen_pixel(x + d * dx, y + d * dy);
                let (rr, g, b) = (c >> 16, (c >> 8) & 0xFF, c & 0xFF);
                rr > 200 && g > 150 && b < 90
            });
            n += hit as usize;
        }
    }
    n
}

fn screen_pixel(x: i32, y: i32) -> u32 {
    use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    unsafe {
        let dc = GetDC(None);
        let c = GetPixel(dc, x, y).0;
        ReleaseDC(None, dc);
        ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
    }
}

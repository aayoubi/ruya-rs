//! Spike S6: the region and window pickers as gpui-kit windows.
//!
//! One transparent, topmost GPUI window per monitor (never one spanning monitors: a window
//! across mixed DPI gets `WM_DPICHANGED` and GPUI would resize it). They dim the screen, show a
//! hint pill, use a crosshair (region) or hand (window) cursor, and take the keyboard for Esc and
//! Enter. All geometry is physical pixels from `GetCursorPos`, as in C#; it is converted to the
//! window's DIPs only to draw.
//!
//! Region: drag a rectangle; release accepts, Esc cancels.
//! Window: hover highlights the window under the cursor; click picks it; drag to crop or Enter
//! for the whole window; Esc cancels.
//!
//! Run:  s6-pickers.exe --auto    self-test with real input (~15 s; leave the mouse alone)
//!       s6-pickers.exe           manual: a panel with "Share region…" and "Share window…"
//! Log: %TEMP%\ruya-spikes\s6-pickers.log (and stdout).

#[path = "../../s1-panel/src/win.rs"]
#[allow(dead_code)]
mod win;

use std::collections::HashSet;
use std::io::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::*;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

const MIN_SIZE: i32 = 16;
const DIM: f32 = 0.4;

static PANEL: AtomicIsize = AtomicIsize::new(0);
static AUTO: AtomicBool = AtomicBool::new(false);
/// Picker windows open now (to skip them when finding the window under the cursor).
static PICKERS: Mutex<Vec<isize>> = Mutex::new(Vec::new());
static RESULT: Mutex<Option<String>> = Mutex::new(None);
static OPENED_AT: Mutex<Option<Instant>> = Mutex::new(None);

fn log(msg: impl AsRef<str>) {
    let msg = msg.as_ref();
    println!("{msg}");
    let dir = std::env::temp_dir().join("ruya-spikes");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("s6-pickers.log")) {
        let _ = writeln!(f, "{msg}");
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct R {
    l: i32,
    t: i32,
    r: i32,
    b: i32,
}

impl R {
    fn from(r: RECT) -> Self {
        R { l: r.left, t: r.top, r: r.right, b: r.bottom }
    }
    fn w(&self) -> i32 {
        self.r - self.l
    }
    fn h(&self) -> i32 {
        self.b - self.t
    }
    fn contains(&self, p: POINT) -> bool {
        p.x >= self.l && p.x < self.r && p.y >= self.t && p.y < self.b
    }
    fn span(a: POINT, b: POINT) -> Self {
        R { l: a.x.min(b.x), t: a.y.min(b.y), r: a.x.max(b.x), b: a.y.max(b.y) }
    }
    fn intersect(&self, o: &R) -> R {
        let r = R { l: self.l.max(o.l), t: self.t.max(o.t), r: self.r.min(o.r), b: self.b.min(o.b) };
        if r.w() <= 0 || r.h() <= 0 { R::default() } else { r }
    }
}

fn cursor() -> POINT {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    p
}

fn monitors() -> Vec<R> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let _ = GetMonitorInfoW(m, &mut mi);
            (*(l.0 as *mut Vec<R>)).push(R::from(mi.rcMonitor));
        }
        true.into()
    }
    let mut v = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

/// Visible bounds of a window (without the invisible resize borders).
fn frame_bounds(hwnd: HWND) -> R {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(hwnd, &mut r);
        }
    }
    R::from(r)
}

/// The top-level window under `p` in z-order, skipping the pickers (C#: `WindowEnumerator.WindowAt`).
fn window_at(p: POINT) -> Option<(HWND, R)> {
    struct Ctx {
        p: POINT,
        skip: HashSet<isize>,
        found: Option<(HWND, R)>,
    }
    unsafe extern "system" fn each(hwnd: HWND, l: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(l.0 as *mut Ctx) };
        unsafe {
            if ctx.skip.contains(&(hwnd.0 as isize)) || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return true.into();
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if cloaked != 0 || ex & WS_EX_TRANSPARENT.0 != 0 {
                return true.into();
            }
        }
        let r = frame_bounds(hwnd);
        if r.w() > 0 && r.h() > 0 && r.contains(ctx.p) {
            ctx.found = Some((hwnd, r));
            return false.into();
        }
        true.into()
    }
    let mut ctx = Ctx { p, skip: PICKERS.lock().unwrap().iter().copied().collect(), found: None };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.found
}

// ---------------------------------------------------------------- shared picker state

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Region,
    Window,
}

struct Pick {
    kind: Kind,
    drag_from: Option<POINT>,
    selection: R,
    hover: Option<(HWND, R)>,
    picked: Option<(HWND, R)>,
    windows: Vec<AnyWindowHandle>,
    done: bool,
}

impl Pick {
    /// The undimmed hole and the outline, in physical pixels.
    fn hole(&self) -> Option<R> {
        match self.kind {
            Kind::Region => (self.selection.w() > 0).then_some(self.selection),
            Kind::Window => match self.picked {
                Some(_) if self.selection.w() > 0 => Some(self.selection),
                Some((_, w)) => Some(w),
                None => self.hover.map(|(_, r)| r),
            },
        }
    }

    fn hint(&self) -> String {
        match (self.kind, self.picked) {
            (Kind::Region, _) => "Drag to select the region to share  ·  Esc to cancel".into(),
            (Kind::Window, None) => "Click the window to share  ·  Esc to cancel".into(),
            (Kind::Window, Some((h, _))) => {
                let t = win::window_text(h);
                let t: String = if t.chars().count() > 40 { t.chars().take(39).chain(['…']).collect() } else { t };
                format!("Sharing “{t}”. Drag to crop, or press Enter for the whole window  ·  Esc to cancel")
            }
        }
    }

    fn finish(&mut self, result: Option<String>, cx: &mut App) {
        if self.done {
            return;
        }
        self.done = true;
        log(format!("picker result: {}", result.as_deref().unwrap_or("cancelled")));
        *RESULT.lock().unwrap() = Some(result.unwrap_or_else(|| "cancelled".into()));
        PICKERS.lock().unwrap().clear();
        // Deferred: this runs inside one of these windows' updates, and a window can't be
        // updated (removed) from within its own update.
        let windows: Vec<_> = self.windows.drain(..).collect();
        cx.defer(move |cx| {
            for w in windows {
                let _ = w.update(cx, |_, window, _| window.remove_window());
            }
        });
    }

    fn accept(&mut self, cx: &mut App) {
        let s = self.selection;
        match (self.kind, self.picked) {
            (Kind::Region, _) => {
                // Keep it on one monitor (C#: RegionMath.ClampToMonitor): the one holding its centre.
                let c = POINT { x: (s.l + s.r) / 2, y: (s.t + s.b) / 2 };
                let m = monitors().into_iter().find(|m| m.contains(c)).unwrap_or(s);
                let r = s.intersect(&m);
                self.finish(Some(format!("region {},{} {}x{}", r.l, r.t, r.w(), r.h())), cx);
            }
            (Kind::Window, Some((h, w))) => {
                let c = if s.w() > 0 { s } else { w };
                let insets = (c.l - w.l, c.t - w.t, w.r - c.r, w.b - c.b);
                self.finish(Some(format!("window {:#x} insets {},{},{},{}", h.0 as usize, insets.0, insets.1, insets.2, insets.3)), cx);
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- picker window (one per monitor)

struct PickerView {
    pick: Entity<Pick>,
    monitor: R,
    focus: FocusHandle,
    _obs: Subscription,
}

impl PickerView {
    fn dip(&self, x: i32, y: i32, scale: f32) -> (Pixels, Pixels) {
        (px((x - self.monitor.l) as f32 / scale), px((y - self.monitor.t) as f32 / scale))
    }

    fn on_down(&mut self, cx: &mut Context<Self>) {
        let p = cursor();
        self.pick.update(cx, |s, cx| {
            if s.kind == Kind::Window && s.picked.is_none() {
                s.picked = s.hover;
                s.selection = R::default();
            } else {
                s.drag_from = Some(p);
                s.selection = R::default();
            }
            cx.notify();
        });
    }

    fn on_move(&mut self, cx: &mut Context<Self>) {
        let p = cursor();
        self.pick.update(cx, |s, cx| {
            match (s.drag_from, s.kind, s.picked) {
                (Some(from), Kind::Region, _) => s.selection = R::span(from, p),
                (Some(from), Kind::Window, Some((_, w))) => s.selection = R::span(from, p).intersect(&w),
                (None, Kind::Window, None) => s.hover = window_at(p),
                _ => return,
            }
            cx.notify();
        });
    }

    fn on_up(&mut self, cx: &mut Context<Self>) {
        self.pick.update(cx, |s, cx| {
            if s.drag_from.take().is_some() && s.selection.w() >= MIN_SIZE && s.selection.h() >= MIN_SIZE {
                s.accept(cx);
            }
        });
    }
}

impl Render for PickerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        clear_root_background(window, cx);
        let scale = window.scale_factor();
        let s = self.pick.read(cx);
        let (mw, mh) = (self.monitor.w() as f32 / scale, self.monitor.h() as f32 / scale);
        let dim = hsla(0., 0., 0., DIM);
        let accent = cx.theme().primary;
        let mut root = div()
            .id("picker")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .cursor(if s.kind == Kind::Window && s.picked.is_none() { CursorStyle::PointingHand } else { CursorStyle::Crosshair })
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.on_down(cx)))
            .on_mouse_move(cx.listener(|this, _, _, cx| this.on_move(cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.on_up(cx)))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| match ev.keystroke.key.as_str() {
                "escape" => this.pick.update(cx, |s, cx| s.finish(None, cx)),
                "enter" => this.pick.update(cx, |s, cx| {
                    if s.picked.is_some() || s.selection.w() > 0 {
                        s.accept(cx)
                    }
                }),
                _ => {}
            }));
        // Dim everything except the hole: four bands around it, then its outline.
        let block = |l: f32, t: f32, w: f32, h: f32| div().absolute().left(px(l)).top(px(t)).w(px(w.max(0.))).h(px(h.max(0.))).bg(dim);
        match s.hole().map(|h| h.intersect(&self.monitor)).filter(|h| h.w() > 0) {
            None => root = root.child(block(0., 0., mw, mh)),
            Some(h) => {
                let (l, t) = self.dip(h.l, h.t, scale);
                let (r, b) = self.dip(h.r, h.b, scale);
                let (l, t, r, b) = (f32::from(l), f32::from(t), f32::from(r), f32::from(b));
                root = root
                    .child(block(0., 0., mw, t))
                    .child(block(0., b, mw, mh - b))
                    .child(block(0., t, l, b - t))
                    .child(block(r, t, mw - r, b - t))
                    .child(div().absolute().left(px(l)).top(px(t)).w(px(r - l)).h(px(b - t)).border_2().border_color(accent));
            }
        }
        root.child(
            div()
                .absolute()
                .left(px(24.))
                .top(px(24.))
                .px(px(16.))
                .py(px(7.))
                .rounded(px(18.))
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .text_color(cx.theme().foreground)
                .child(s.hint()),
        )
    }
}

/// gpui-kit's Root paints the theme background over the whole window; a transparent window needs
/// it cleared. Root's own style is applied after the theme's, so set it there.
fn clear_root_background(window: &mut Window, cx: &mut App) {
    if let Some(Some(root)) = window.root::<gpui_kit::base::Root>() {
        root.update(cx, |r, _| {
            if r.style().background.is_none() {
                r.style().background = Some(transparent_black().into());
            }
        });
    }
}

fn open_picker(kind: Kind, cx: &mut App) {
    *OPENED_AT.lock().unwrap() = Some(Instant::now());
    *RESULT.lock().unwrap() = None;
    let pick = cx.new(|_| Pick { kind, drag_from: None, selection: R::default(), hover: None, picked: None, windows: Vec::new(), done: false });
    let here = cursor();
    for m in monitors() {
        let pick2 = pick.clone();
        let options = WindowOptions {
            kind: WindowKind::PopUp,
            focus: true,
            show: true,
            titlebar: None,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(200.), px(200.))))),
            ..Default::default()
        };
        let opened = gpui_kit::open_window(options, cx, move |window, cx| {
            if let Some(hwnd) = win::hwnd_of(window) {
                PICKERS.lock().unwrap().push(hwnd.0 as isize);
                if !AUTO.load(Ordering::SeqCst) {
                    win::exclude(hwnd);
                }
                unsafe {
                    // Physical pixels, exactly the monitor.
                    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), m.l, m.t, m.w(), m.h(), SWP_SHOWWINDOW);
                    if m.contains(here) {
                        // The presenter just asked for it (button or hotkey): Esc and Enter need the keyboard.
                        let _ = SetForegroundWindow(hwnd);
                    }
                }
            }
            let handle = window.window_handle();
            pick2.update(cx, |s, _| s.windows.push(handle));
            cx.new(|cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                let obs = cx.observe(&pick2, |_, _, cx| cx.notify());
                PickerView { pick: pick2, monitor: m, focus, _obs: obs }
            })
        });
        opened.detach();
    }
    // A window under the cursor is highlighted at once, without waiting for a move.
    pick.update(cx, |s, cx| {
        if s.kind == Kind::Window {
            s.hover = window_at(here);
            cx.notify();
        }
    });
}

// ---------------------------------------------------------------- panel

struct Panel;

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_3()
            .gap_2()
            .bg(cx.theme().background)
            .child(Button::new("region").w_full().label("Share region…").on_click(|_, _, cx| open_picker(Kind::Region, cx)))
            .child(Button::new("window").w_full().label("Share window…").on_click(|_, _, cx| open_picker(Kind::Window, cx)))
    }
}

fn main() {
    let auto = std::env::args().any(|a| a == "--auto");
    AUTO.store(auto, Ordering::SeqCst);
    log(format!("--- s6-pickers start: auto={auto}; monitors {:?}", monitors()));
    let app = if auto { Some(target_app()) } else { None };
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::component::theme::Theme::sync_system_appearance(None, cx);
        let options = WindowOptions {
            kind: WindowKind::PopUp,
            focus: false,
            show: true,
            titlebar: None,
            is_resizable: false,
            is_minimizable: false,
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(220.), px(100.))))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            if let Some(hwnd) = win::hwnd_of(window) {
                PANEL.store(hwnd.0 as isize, Ordering::SeqCst);
                win::make_non_activating(hwnd);
                win::exclude(hwnd);
                unsafe {
                    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 60, 60, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
            cx.new(|_| Panel)
        })
        .detach();
        if let Some(app) = app {
            let app = app.0 as isize;
            std::thread::spawn(move || self_test(HWND(app as *mut _)));
        }
    });
}

// ---------------------------------------------------------------- self-test

const GRAY: u32 = 0xC0C0C0;

unsafe extern "system" fn def_proc(h: HWND, m: u32, w: windows::Win32::Foundation::WPARAM, l: LPARAM) -> windows::Win32::Foundation::LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}

/// A plain grey window to pick, on its own thread.
fn target_app() -> HWND {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        use windows::Win32::Graphics::Gdi::{CreateSolidBrush, HBRUSH};
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::core::w;
        let hinstance = GetModuleHandleW(None).unwrap();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(def_proc),
            hInstance: hinstance.into(),
            hbrBackground: HBRUSH(CreateSolidBrush(windows::Win32::Foundation::COLORREF(GRAY)).0),
            lpszClassName: w!("S6Target"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            w!("S6Target"),
            w!("S6 target app"),
            WS_POPUP | WS_VISIBLE,
            600,
            300,
            1000,
            700,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
        .unwrap();
        tx.send(hwnd.0 as isize).unwrap();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
    });
    HWND(rx.recv().unwrap() as *mut _)
}

fn wait(cond: impl Fn() -> bool, ms: u64) -> bool {
    let t = Instant::now();
    while !cond() && t.elapsed() < Duration::from_millis(ms) {
        std::thread::sleep(Duration::from_millis(10));
    }
    cond()
}

fn mouse(flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, ..Default::default() } } };
    unsafe { SendInput(&[i], size_of::<INPUT>() as i32) };
}

/// Moves like a hand: in steps, so the window sees mouse moves.
fn glide(x: i32, y: i32) {
    let from = cursor();
    for i in 1..=12 {
        unsafe {
            let _ = SetCursorPos(from.x + (x - from.x) * i / 12, from.y + (y - from.y) * i / 12);
        }
        mouse(windows::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_MOVE); // a zero move: WM_MOUSEMOVE
        std::thread::sleep(Duration::from_millis(15));
    }
    std::thread::sleep(Duration::from_millis(120));
}

fn click_at(x: i32, y: i32) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    glide(x, y);
    mouse(MOUSEEVENTF_LEFTDOWN);
    mouse(MOUSEEVENTF_LEFTUP);
    std::thread::sleep(Duration::from_millis(200));
}

fn drag(a: (i32, i32), b: (i32, i32), mid_check: impl FnOnce()) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    glide(a.0, a.1);
    mouse(MOUSEEVENTF_LEFTDOWN);
    std::thread::sleep(Duration::from_millis(80));
    glide(b.0, b.1);
    std::thread::sleep(Duration::from_millis(250));
    mid_check();
    mouse(MOUSEEVENTF_LEFTUP);
    std::thread::sleep(Duration::from_millis(200));
}

fn key(vk: u16) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let mk = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
    };
    unsafe { SendInput(&[mk(false), mk(true)], size_of::<INPUT>() as i32) };
    std::thread::sleep(Duration::from_millis(200));
}

fn pixel(x: i32, y: i32) -> u32 {
    use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    unsafe {
        let dc = GetDC(None);
        let c = GetPixel(dc, x, y).0;
        ReleaseDC(None, dc);
        ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
    }
}

fn near(a: u32, b: u32, tol: u32) -> bool {
    (0..3).all(|i| ((a >> (i * 8)) & 0xFF).abs_diff((b >> (i * 8)) & 0xFF) <= tol)
}

fn dimmed(c: u32) -> u32 {
    let f = |v: u32| ((v as f32) * (1.0 - DIM)).round() as u32;
    (f(c >> 16 & 0xFF) << 16) | (f(c >> 8 & 0xFF) << 8) | f(c & 0xFF)
}

fn cursor_is(id: windows::core::PCWSTR) -> bool {
    unsafe {
        let mut ci = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
        let _ = GetCursorInfo(&mut ci);
        ci.hCursor == LoadCursorW(None, id).unwrap_or_default()
    }
}

fn self_test(app: HWND) {
    let mut fails = Vec::<String>::new();
    let mut check = |ok: bool, what: String| {
        log(format!("{} {what}", if ok { "PASS" } else { "FAIL" }));
        if !ok {
            fails.push(what);
        }
    };
    let panel = || HWND(PANEL.load(Ordering::SeqCst) as *mut _);
    check(wait(|| !panel().is_invalid() && unsafe { IsWindowVisible(panel()).as_bool() }, 15000), "panel open".into());
    std::thread::sleep(Duration::from_millis(600));
    let pr = win::rect(panel());
    let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(panel()) } as f32 / 96.0;
    let button = |i: f32| ((pr.left + pr.right) / 2, pr.top + ((12.0 + 16.0 + i * 40.0) * scale) as i32);
    let ar = R::from(win::rect(app));
    let mon = monitors()[0];
    let result = || RESULT.lock().unwrap().clone();
    let picker = || PICKERS.lock().unwrap().first().map(|h| HWND(*h as *mut _));
    let probe = (ar.l + 40, ar.t + 40); // in the target app, outside any selection made below
    check(near(pixel(probe.0, probe.1), GRAY, 2), format!("target app is grey ({:06X})", pixel(probe.0, probe.1)));

    // ---- Region picker
    // Watch for a flash while it opens: every sample must be the app's grey or the dimmed grey.
    let (b0x, b0y) = button(0.0);
    glide(b0x, b0y);
    let watcher = std::thread::spawn(move || {
        let mut seen = Vec::new();
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(900) {
            seen.push(pixel(probe.0, probe.1));
            std::thread::sleep(Duration::from_millis(4));
        }
        seen
    });
    let t0 = Instant::now();
    mouse(windows::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_LEFTDOWN);
    mouse(windows::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_LEFTUP);
    let opened = wait(|| near(pixel(probe.0, probe.1), dimmed(GRAY), 6), 3000);
    let open_ms = t0.elapsed().as_millis();
    check(opened, format!("region picker dims the screen ({:06X}, want ≈{:06X}) after {open_ms} ms", pixel(probe.0, probe.1), dimmed(GRAY)));
    let seen = watcher.join().unwrap();
    let odd: Vec<_> = seen.iter().filter(|c| !near(**c, GRAY, 6) && !near(**c, dimmed(GRAY), 6)).collect();
    check(odd.is_empty(), format!("no flash while opening ({} samples, {} odd: {:06X?})", seen.len(), odd.len(), odd.iter().take(4).collect::<Vec<_>>()));
    let p = picker().unwrap_or_default();
    check(R::from(win::rect(p)) == mon, format!("picker covers the monitor exactly ({:?} vs {:?})", R::from(win::rect(p)), mon));
    check(win::foreground() == p, format!("picker has the keyboard ({})", win::describe(win::foreground())));
    glide(ar.l + 300, ar.t + 200);
    check(cursor_is(IDC_CROSS), "crosshair cursor".into());

    // Drag 300,200 → 700,500 inside the app (physical pixels).
    let (a, b) = ((ar.l + 300, ar.t + 200), (ar.l + 700, ar.t + 500));
    let mut mid = (0, 0);
    drag(a, b, || mid = (pixel(ar.l + 500, ar.t + 350), pixel(probe.0, probe.1)));
    check(near(mid.0, GRAY, 6), format!("the selection is undimmed while dragging ({:06X})", mid.0));
    check(near(mid.1, dimmed(GRAY), 6), format!("outside stays dimmed ({:06X})", mid.1));
    let want = format!("region {},{} 400x300", a.0, a.1);
    check(wait(|| result().is_some(), 2000) && result().as_deref() == Some(want.as_str()), format!("release accepts the exact physical rect ({:?}, want {want:?})", result()));
    check(wait(|| near(pixel(probe.0, probe.1), GRAY, 2), 2000), "picker gone after accepting".into());

    // Esc cancels.
    click_at(b0x, b0y);
    check(wait(|| picker().is_some() && win::foreground() == picker().unwrap(), 3000), "region picker reopens with the keyboard".into());
    std::thread::sleep(Duration::from_millis(300));
    key(0x1B);
    check(wait(|| result().as_deref() == Some("cancelled"), 2000), "Esc cancels".into());
    check(wait(|| near(pixel(probe.0, probe.1), GRAY, 2), 2000), "picker gone after Esc".into());

    // Exclusion works on a transparent full-screen GPUI window too.
    click_at(b0x, b0y);
    wait(|| near(pixel(probe.0, probe.1), dimmed(GRAY), 6), 3000);
    if let Some(p) = picker() {
        win::exclude(p);
        check(wait(|| near(pixel(probe.0, probe.1), GRAY, 2), 2000), format!("excluded picker is absent from a screen grab ({:06X})", pixel(probe.0, probe.1)));
    }
    key(0x1B);
    wait(|| result().as_deref() == Some("cancelled"), 2000);
    std::thread::sleep(Duration::from_millis(300));

    // ---- Window picker
    let (b1x, b1y) = button(1.0);
    glide(b1x, b1y);
    mouse(windows::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_LEFTDOWN);
    mouse(windows::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_LEFTUP);
    check(wait(|| picker().is_some(), 3000), "window picker opens".into());
    std::thread::sleep(Duration::from_millis(300));
    glide(ar.l + 500, ar.t + 350);
    check(cursor_is(IDC_HAND), "hand cursor while choosing".into());
    // Hovering the app: the app is undimmed (the hole), the desktop around it dimmed.
    let inside = pixel(probe.0, probe.1);
    check(near(inside, GRAY, 6), format!("hovered window is highlighted, undimmed ({inside:06X})"));
    let outside = (ar.l - 30, ar.b + 30);
    let o1 = pixel(outside.0, outside.1);
    glide(ar.l + 520, ar.t + 360);
    click_at(ar.l + 500, ar.t + 350); // pick it
    glide(ar.l + 90, ar.t + 90); // the cursor shape follows on the next move
    check(cursor_is(IDC_CROSS), "crosshair after picking (crop step)".into());
    // Crop: drag 100,100 → 600,400 inside the window; insets are 100,100,400,300.
    drag((ar.l + 100, ar.t + 100), (ar.l + 600, ar.t + 400), || {});
    let want = format!("window {:#x} insets 100,100,{},{}", app.0 as usize, ar.w() - 600, ar.h() - 400);
    check(wait(|| result().is_some(), 2000) && result().as_deref() == Some(want.as_str()), format!("crop gives exact insets ({:?}, want {want:?})", result()));
    log(format!("desktop outside the app while hovering: {o1:06X}"));

    // Enter with no crop shares the whole window.
    click_at(b1x, b1y);
    wait(|| picker().is_some(), 3000);
    std::thread::sleep(Duration::from_millis(300));
    click_at(ar.l + 500, ar.t + 350);
    key(0x0D);
    let want = format!("window {:#x} insets 0,0,0,0", app.0 as usize);
    check(wait(|| result().is_some(), 2000) && result().as_deref() == Some(want.as_str()), format!("Enter shares the whole window ({:?})", result()));

    log(format!("region picker open latency: {open_ms} ms"));
    log(if fails.is_empty() { "RESULT: ALL PASS".to_string() } else { format!("RESULT: {} FAIL", fails.len()) });
    std::process::exit(if fails.is_empty() { 0 } else { 1 });
}

//! The window the presenter shares in the meeting app (C#: `OutputWindow`).
//!
//! Titled "🟢 Ruya Sharing Window" (shown in the taskbar and meeting-app pickers, not on screen: there is
//! no title bar), 1:1 with the crop, never topmost, no minimize box (meeting apps can't capture a
//! minimized window). Dragging its top strip moves it. A thin accent ring around it shows the
//! presenter its edges; the ring is a separate owned window excluded from capture, because
//! anything drawn on this window (even the Windows 11 frame border) reaches the audience. A caption
//! tab on the ring's top-left ("What your audience sees", Rust only) is another such window.
//!
//! Each window runs its own message-pump thread, so sizing it from the render thread never waits
//! on the UI thread. Drop the render loop before the window.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use ruya_core::geometry::{PointI, RectI, SizeI};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Shell::ExtractIconExW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, PCWSTR, Result, w};

use super::target::RenderTarget;
use crate::graphics::Gpu;
use crate::windowing::exclusion;

pub const TITLE: &str = "🟢 Ruya Sharing Window";
/// The output window's class; the capture-exclusion net leaves windows of this class alone.
pub const CLASS: &str = "RuyaOutput";
const CLASS_W: PCWSTR = w!("RuyaOutput");
const BORDER_CLASS_W: PCWSTR = w!("RuyaOutputBorder");
const LABEL_CLASS_W: PCWSTR = w!("RuyaOutputLabel");
/// The presenter-only caption on the ring's top-left: which window this is.
pub const LABEL_TEXT: &str = "What your audience sees";
/// The caption tab's size, DIPs.
pub const LABEL_DIP: (i32, i32) = (176, 22);
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_POPUP.0 | WS_SYSMENU.0); // Alt+F4 still reaches WM_CLOSE
const EX_STYLE: WINDOW_EX_STYLE = WS_EX_APPWINDOW; // a popup needs this to be on the taskbar
const DRAG_STRIP_DIP: i32 = 32;
/// Thickness of the presenter-only ring around the window, in DIPs.
pub const BORDER_DIP: i32 = 2;
const WM_DESTROY_SELF: u32 = WM_APP + 1;

/// Called when the user closes the window (Alt+F4, taskbar). The owner decides what happens.
pub type ClosedSink = Arc<dyn Fn() + Send + Sync>;

struct Entry {
    border: isize,
    label: isize,
    closed: Mutex<Option<ClosedSink>>,
}

/// Open output windows by `HWND`: the class's window procedure is shared, so it routes by handle.
static LIVE: LazyLock<Mutex<HashMap<isize, Arc<Entry>>>> = LazyLock::new(Default::default);

struct Ring {
    color: u32,
    brush: isize,
    rings: HashSet<isize>,
}

/// Ruya's accent (dark) until the app sets it from the theme.
static RING: LazyLock<Mutex<Ring>> = LazyLock::new(|| Mutex::new(Ring { color: 0xC4B5FD, brush: 0, rings: HashSet::new() }));

/// The presenter-only ring's colour (0xRRGGBB).
pub fn ring_color() -> u32 {
    RING.lock().unwrap().color
}

/// Sets the ring colour (Ruya's accent, which follows Windows' light/dark mode) and repaints every
/// open ring. Any thread.
pub fn set_ring_color(rgb: u32) {
    let (old, rings) = {
        let mut r = RING.lock().unwrap();
        if r.color == rgb && r.brush != 0 {
            return;
        }
        let old = r.brush;
        r.color = rgb;
        r.brush = ring_brush_for(rgb);
        (old, r.rings.iter().copied().collect::<Vec<_>>())
    };
    for ring in rings {
        unsafe {
            let _ = InvalidateRect(Some(hwnd(ring)), None, true);
        }
    }
    if old != 0 {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(old as *mut _));
        }
    }
}

fn ring_brush_for(rgb: u32) -> isize {
    // COLORREF is 0x00BBGGRR.
    let bgr = ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF);
    unsafe { CreateSolidBrush(COLORREF(bgr)).0 as isize }
}

fn ring_brush() -> HBRUSH {
    let mut r = RING.lock().unwrap();
    if r.brush == 0 {
        r.brush = ring_brush_for(r.color);
    }
    HBRUSH(r.brush as *mut _)
}

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

/// The exe's own icon; the stock icon when there is none (test executables).
fn icons() -> (isize, isize) {
    static ICONS: OnceLock<(isize, isize)> = OnceLock::new();
    *ICONS.get_or_init(|| unsafe {
        let (mut large, mut small) = (HICON::default(), HICON::default());
        if let Ok(exe) = std::env::current_exe() {
            ExtractIconExW(&HSTRING::from(exe.as_os_str()), 0, Some(&mut large), Some(&mut small), 1);
        }
        let fallback = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        let pick = |i: HICON| if i.is_invalid() { fallback.0 as isize } else { i.0 as isize };
        (pick(large), pick(small))
    })
}

pub struct OutputWindow {
    hwnd: isize,
    border: isize,
    entry: Arc<Entry>,
    gpu: Arc<Gpu>,
    swapchain: Mutex<Option<IDXGISwapChain1>>,
    size: Mutex<SizeI>,
    thread: Option<JoinHandle<()>>,
}

// The swap chain is free-threaded; buffer changes happen under the device context lock.
unsafe impl Send for OutputWindow {}
unsafe impl Sync for OutputWindow {}

impl OutputWindow {
    /// `at`: the top-left before the window first shows (e.g. off-screen), so it never flashes elsewhere.
    pub fn new(gpu: Arc<Gpu>, client: SizeI, at: Option<PointI>) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::Builder::new().name("OutputWindow".into()).spawn(move || run(tx)).expect("spawn output window thread");
        let created =
            rx.recv_timeout(Duration::from_secs(10)).map_err(|_| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
        let (h, border, entry) = match created {
            Ok(c) => c,
            Err(e) => {
                let _ = thread.join();
                return Err(e);
            }
        };
        let mut window = Self { hwnd: h, border, entry, gpu, swapchain: Mutex::new(None), size: Mutex::new(client), thread: Some(thread) };
        window.set_client_size(client);
        window.create_swapchain(client)?;
        if let Some(p) = at {
            window.move_to(p, false);
        }
        unsafe {
            let _ = ShowWindow(hwnd(h), SW_SHOWNOACTIVATE);
            if border != 0 {
                let _ = ShowWindow(hwnd(border), SW_SHOWNOACTIVATE);
            }
            if window.entry.label != 0 {
                let _ = ShowWindow(hwnd(window.entry.label), SW_SHOWNOACTIVATE);
            }
        }
        Ok(window)
    }

    fn create_swapchain(&mut self, client: SizeI) -> Result<()> {
        unsafe {
            let dxgi: IDXGIDevice = self.gpu.device.cast()?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: client.width as u32,
                Height: client.height as u32,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT | DXGI_USAGE_SHADER_INPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                Scaling: DXGI_SCALING_NONE,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let sc = factory.CreateSwapChainForHwnd(&self.gpu.device, hwnd(self.hwnd), &desc, None, None)?;
            factory
                .MakeWindowAssociation(hwnd(self.hwnd), DXGI_MWA_NO_WINDOW_CHANGES | DXGI_MWA_NO_ALT_ENTER | DXGI_MWA_NO_PRINT_SCREEN)?;
            *self.swapchain.lock().unwrap() = Some(sc);
        }
        Ok(())
    }

    pub fn hwnd(&self) -> HWND {
        hwnd(self.hwnd)
    }

    /// The presenter-only ring (null if it could not be made: sharing works without it).
    pub fn border_hwnd(&self) -> HWND {
        hwnd(self.border)
    }

    /// The presenter-only caption above the ring's top-left (null if it could not be made).
    pub fn label_hwnd(&self) -> HWND {
        hwnd(self.entry.label)
    }

    /// Called when the user closes the window. Any thread.
    pub fn on_closed(&self, sink: Option<ClosedSink>) {
        *self.entry.closed.lock().unwrap() = sink;
    }

    /// The whole window on screen, in physical pixels.
    pub fn screen_bounds(&self) -> RectI {
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd(), &mut r);
        }
        RectI::from_edges(r.left, r.top, r.right, r.bottom)
    }

    /// The whole window's size (the same as the client area: there is no frame).
    pub fn outer_size(&self) -> SizeI {
        self.screen_bounds().size()
    }

    /// `to_front`: also raise it above other windows (without activating it).
    pub fn move_to(&self, p: PointI, to_front: bool) {
        let flags = SWP_NOSIZE | SWP_NOACTIVATE | if to_front { SET_WINDOW_POS_FLAGS(0) } else { SWP_NOZORDER };
        unsafe {
            let _ = SetWindowPos(self.hwnd(), None, p.x, p.y, 0, 0, flags);
        }
    }

    fn set_client_size(&self, client: SizeI) {
        unsafe {
            let mut rc = RECT { left: 0, top: 0, right: client.width, bottom: client.height };
            let _ = AdjustWindowRectExForDpi(&mut rc, STYLE, false, EX_STYLE, GetDpiForWindow(self.hwnd()));
            let _ =
                SetWindowPos(self.hwnd(), None, 0, 0, rc.right - rc.left, rc.bottom - rc.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

impl RenderTarget for OutputWindow {
    fn size(&self) -> SizeI {
        *self.size.lock().unwrap()
    }

    fn resize(&self, size: SizeI) -> Result<()> {
        if size == self.size() {
            return Ok(());
        }
        {
            // The context lock only around the buffers; never around the window resize, which
            // waits for the window's thread.
            let _ctx = self.gpu.context();
            if let Some(sc) = self.swapchain.lock().unwrap().as_ref() {
                unsafe { sc.ResizeBuffers(2, size.width as u32, size.height as u32, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(0))? };
            }
            *self.size.lock().unwrap() = size;
        }
        self.set_client_size(size);
        Ok(())
    }

    fn back_buffer(&self) -> Result<ID3D11Texture2D> {
        let sc = self.swapchain.lock().unwrap();
        unsafe { sc.as_ref().expect("swap chain lives as long as the window").GetBuffer(0) }
    }

    fn present(&self) -> Result<()> {
        let sc = self.swapchain.lock().unwrap().clone();
        match sc {
            Some(sc) => unsafe { sc.Present(1, DXGI_PRESENT(0)).ok() },
            None => Ok(()),
        }
    }
}

impl Drop for OutputWindow {
    fn drop(&mut self) {
        *self.entry.closed.lock().unwrap() = None;
        self.swapchain.lock().unwrap().take();
        unsafe {
            let _ = PostMessageW(Some(self.hwnd()), WM_DESTROY_SELF, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

type Created = Result<(isize, isize, Arc<Entry>)>;

/// The window's thread: create, report, pump until destroyed.
fn run(tx: mpsc::Sender<Created>) {
    let created = unsafe { create() };
    let ok = created.is_ok();
    let _ = tx.send(created);
    if !ok {
        return;
    }
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe fn create() -> Created {
    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let (large, small) = icons();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(output_proc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: HICON(large as *mut _),
            hIconSm: HICON(small as *mut _),
            lpszClassName: CLASS_W,
            ..Default::default()
        };
        RegisterClassExW(&class); // fails harmlessly when already registered
        let h = CreateWindowExW(
            EX_STYLE,
            CLASS_W,
            &HSTRING::from(TITLE),
            STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            100,
            100,
            None,
            None,
            Some(hinstance.into()),
            None,
        )?;
        let border = create_border(h, hinstance.into());
        let label = create_label(h, hinstance.into());
        let entry = Arc::new(Entry { border: border.0 as isize, label: label.0 as isize, closed: Mutex::new(None) });
        LIVE.lock().unwrap().insert(h.0 as isize, entry.clone());
        sync_border(h, border);
        sync_label(h, label);
        Ok((h.0 as isize, border.0 as isize, entry))
    }
}

/// The ring: owned by the output window, so it stays just above it (not above everything) and
/// leaves the taskbar and pickers alone; click-through, never activated, excluded from capture.
unsafe fn create_border(owner: HWND, hinstance: windows::Win32::Foundation::HINSTANCE) -> HWND {
    unsafe {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(border_proc),
            hInstance: hinstance,
            lpszClassName: BORDER_CLASS_W,
            ..Default::default()
        };
        RegisterClassExW(&class);
        let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let Ok(border) = CreateWindowExW(ex, BORDER_CLASS_W, None, WS_POPUP, 0, 0, 1, 1, Some(owner), None, Some(hinstance), None) else {
            tracing::warn!("output ring window not created (cosmetic)");
            return HWND::default();
        };
        RING.lock().unwrap().rings.insert(border.0 as isize);
        let _ = SetLayeredWindowAttributes(border, COLORREF(0), 255, LWA_ALPHA);
        exclusion::try_exclude(border);
        border
    }
}

/// The caption: like the ring, owned, click-through, never activated and excluded from capture.
unsafe fn create_label(owner: HWND, hinstance: windows::Win32::Foundation::HINSTANCE) -> HWND {
    unsafe {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(label_proc),
            hInstance: hinstance,
            lpszClassName: LABEL_CLASS_W,
            ..Default::default()
        };
        RegisterClassExW(&class);
        let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let Ok(label) = CreateWindowExW(ex, LABEL_CLASS_W, None, WS_POPUP, 0, 0, 1, 1, Some(owner), None, Some(hinstance), None) else {
            tracing::warn!("output caption window not created (cosmetic)");
            return HWND::default();
        };
        RING.lock().unwrap().rings.insert(label.0 as isize); // repainted with the ring's colour
        let _ = SetLayeredWindowAttributes(label, COLORREF(0), 255, LWA_ALPHA);
        exclusion::try_exclude(label);
        label
    }
}

/// Puts the caption on the ring's top-left, outside the window, with rounded top corners.
fn sync_label(h: HWND, label: HWND) {
    if label.is_invalid() {
        return;
    }
    unsafe {
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        let dpi = GetDpiForWindow(h) as i32;
        let t = BORDER_DIP * dpi / 96;
        let (w, ht) = (LABEL_DIP.0 * dpi / 96, LABEL_DIP.1 * dpi / 96);
        let radius = 8 * dpi / 96;
        let shape = CreateRoundRectRgn(0, 0, w + 1, ht + radius, radius, radius);
        if SetWindowRgn(label, Some(shape), true) == 0 {
            let _ = DeleteObject(shape.into());
        }
        let _ = SetWindowPos(label, None, r.left - t, r.top - t - ht, w, ht, SWP_NOACTIVATE | SWP_NOZORDER);
    }
}

/// Fits the ring around the window (on the window thread, after every move or resize).
fn sync_border(h: HWND, border: HWND) {
    if border.is_invalid() {
        return;
    }
    unsafe {
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        let t = BORDER_DIP * GetDpiForWindow(h) as i32 / 96;
        let (w, ht) = (r.right - r.left + 2 * t, r.bottom - r.top + 2 * t);
        let ring = CreateRectRgn(0, 0, w, ht);
        let inner = CreateRectRgn(t, t, w - t, ht - t);
        CombineRgn(Some(ring), Some(ring), Some(inner), RGN_DIFF);
        let _ = DeleteObject(inner.into());
        if SetWindowRgn(border, Some(ring), true) == 0 {
            let _ = DeleteObject(ring.into()); // on success the system owns it
        }
        let _ = SetWindowPos(border, None, r.left - t, r.top - t, w, ht, SWP_NOACTIVATE | SWP_NOZORDER);
    }
}

fn entry(h: HWND) -> Option<Arc<Entry>> {
    LIVE.lock().unwrap().get(&(h.0 as isize)).cloned()
}

unsafe extern "system" fn output_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CLOSE => {
                // The owner decides; see Drop.
                let sink = entry(h).and_then(|e| e.closed.lock().unwrap().clone());
                if let Some(sink) = sink {
                    sink();
                }
                LRESULT(0)
            }
            WM_DESTROY_SELF => {
                let _ = DestroyWindow(h);
                LRESULT(0)
            }
            WM_NCHITTEST => LRESULT(hit_test(h, lp)),
            WM_NCLBUTTONDBLCLK => LRESULT(0), // the drag strip is a caption to Windows: never maximize
            WM_WINDOWPOSCHANGED | WM_DPICHANGED => {
                if let Some(e) = entry(h) {
                    sync_border(h, hwnd(e.border)); // the ring follows drags, moves and resizes
                    sync_label(h, hwnd(e.label));
                }
                DefWindowProcW(h, msg, wp, lp)
            }
            WM_DESTROY => {
                LIVE.lock().unwrap().remove(&(h.0 as isize));
                PostQuitMessage(0); // each window has its own pump thread
                LRESULT(0)
            }
            _ => DefWindowProcW(h, msg, wp, lp),
        }
    }
}

/// The top strip acts as a title bar for dragging; everything else is content.
fn hit_test(h: HWND, lp: LPARAM) -> isize {
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
        let strip = DRAG_STRIP_DIP * GetDpiForWindow(h) as i32 / 96;
        if y >= r.top && y < r.top + strip { HTCAPTION as isize } else { HTCLIENT as isize }
    }
}

unsafe extern "system" fn label_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            WM_ERASEBKGND => {
                let dc = HDC(wp.0 as *mut _);
                let mut rc = RECT::default();
                let _ = GetClientRect(h, &mut rc);
                FillRect(dc, &rc, ring_brush());
                // Dark text on the light lavender (dark theme), white on the deep one (light theme).
                let c = ring_color();
                let luma = ((c >> 16) & 0xFF) * 299 + ((c >> 8) & 0xFF) * 587 + (c & 0xFF) * 114;
                let text = if luma > 140_000 { 0x00401622 } else { 0x00FFFFFF }; // COLORREF 0x00BBGGRR
                let dpi = GetDpiForWindow(h) as i32;
                let font = CreateFontW(
                    -12 * dpi / 96,
                    0,
                    0,
                    0,
                    FW_SEMIBOLD.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                    w!("Segoe UI"),
                );
                let old = SelectObject(dc, font.into());
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, COLORREF(text));
                let mut wide: Vec<u16> = LABEL_TEXT.encode_utf16().collect();
                DrawTextW(dc, &mut wide, &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                SelectObject(dc, old);
                let _ = DeleteObject(font.into());
                LRESULT(1)
            }
            WM_NCDESTROY => {
                RING.lock().unwrap().rings.remove(&(h.0 as isize));
                DefWindowProcW(h, msg, wp, lp)
            }
            _ => DefWindowProcW(h, msg, wp, lp),
        }
    }
}

unsafe extern "system" fn border_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            WM_ERASEBKGND => {
                // Painted with the current ring colour, so a theme switch repaints it.
                let mut rc = RECT::default();
                let _ = GetClientRect(h, &mut rc);
                FillRect(HDC(wp.0 as *mut _), &rc, ring_brush());
                LRESULT(1)
            }
            WM_NCDESTROY => {
                RING.lock().unwrap().rings.remove(&(h.0 as isize));
                DefWindowProcW(h, msg, wp, lp)
            }
            _ => DefWindowProcW(h, msg, wp, lp),
        }
    }
}

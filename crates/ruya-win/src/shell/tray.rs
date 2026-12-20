//! Notification-area icon on raw `Shell_NotifyIconW`, `NOTIFYICON_VERSION_4` (S7; C#: H.NotifyIcon
//! in `TrayIconHost`). A hidden top-level window receives the callbacks: not a message-only window,
//! which never gets the `TaskbarCreated` broadcast sent when Explorer restarts. Create the tray on
//! a thread that pumps messages (the GPUI main thread). Clicks arrive as [`TrayEvent`]s on a
//! channel; the menu is Ruya's own window (a native menu can't be themed or excluded from capture).

use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

const ICON_ID: u32 = 1;
const CALLBACK_MSG: u32 = WM_APP + 1;
// shellapi.h: NIN_SELECT = WM_USER, NIN_KEYSELECT = NIN_SELECT | NINF_KEY (not in the windows crate).
const NIN_SELECT: u32 = WM_USER;
const NIN_KEYSELECT: u32 = WM_USER | 1;
// shellapi.h: NIN_BALLOONUSERCLICK = WM_USER + 5.
const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;
/// Ruya's accent, the tray dot's colour.
pub const LAVENDER: u32 = 0xC4B5FD;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// Left click, or Enter/Space on the focused icon. Anchor in physical screen pixels.
    Select { x: i32, y: i32 },
    /// Right click, Shift+F10 or the menu key.
    Context { x: i32, y: i32 },
    /// The presenter clicked a notification (from [`Tray::notify`] or [`Tray::tip`]).
    NotificationClicked,
}

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

struct State {
    sender: async_channel::Sender<TrayEvent>,
    icon: HICON,
    tip: String,
}

/// The icon and its window. Dropping it removes the icon; drop it on the thread that created it.
pub struct Tray {
    handle: TrayHandle,
}

/// A `Send` handle for the calls that work from any thread.
#[derive(Debug, Clone, Copy)]
pub struct TrayHandle {
    hwnd: isize,
}

impl Tray {
    pub fn new(tip: &str) -> Result<(Self, async_channel::Receiver<TrayEvent>)> {
        let (sender, receiver) = async_channel::unbounded();
        unsafe {
            TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::SeqCst);
            let hinstance = GetModuleHandleW(None)?;
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: hinstance.into(),
                lpszClassName: w!("RuyaTray"),
                ..Default::default()
            };
            RegisterClassExW(&class); // 0 when already registered: fine
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("RuyaTray"),
                w!("Ruya tray"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance.into()),
                None,
            )?;
            let icon = match app_icon(hinstance.into()) {
                Some(i) => i,
                None => dot_icon(32)?,
            };
            let state = Box::new(State { sender, icon, tip: tip.to_string() });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            add(hwnd);
            Ok((Self { handle: TrayHandle { hwnd: hwnd.0 as isize } }, receiver))
        }
    }

    pub fn handle(&self) -> TrayHandle {
        self.handle
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.handle.remove();
        unsafe {
            let _ = DestroyWindow(self.handle.hwnd()); // WM_NCDESTROY frees the state
        }
    }
}

impl TrayHandle {
    /// From a value of [`TrayHandle::hwnd`] stored elsewhere (an atomic, say).
    pub fn from_raw(hwnd: isize) -> Self {
        Self { hwnd }
    }

    pub fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    /// Where the shell draws the icon. For an icon in the Windows 11 overflow this is the
    /// overflow ("^") button (S7).
    pub fn icon_rect(&self) -> Result<RECT> {
        let id = NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: self.hwnd(),
            uID: ICON_ID,
            ..Default::default()
        };
        unsafe { Shell_NotifyIconGetRect(&id) }
    }

    pub fn set_tip(&self, tip: &str) -> bool {
        let mut d = data(self.hwnd());
        d.uFlags = NIF_TIP | NIF_SHOWTIP;
        copy(&mut d.szTip, tip);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() }
    }

    /// A warning notification (C#: `ShowNotification(..., Warning)`).
    pub fn notify(&self, title: &str, text: &str) -> bool {
        let mut d = data(self.hwnd());
        d.uFlags = NIF_INFO;
        copy(&mut d.szInfoTitle, title);
        copy(&mut d.szInfo, text);
        d.dwInfoFlags = NIIF_WARNING;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() }
    }

    /// A quiet information notification (a tip, no sound: the presenter may be in a meeting).
    /// Clicking it sends [`TrayEvent::NotificationClicked`].
    pub fn tip(&self, title: &str, text: &str) -> bool {
        let mut d = data(self.hwnd());
        d.uFlags = NIF_INFO;
        copy(&mut d.szInfoTitle, title);
        copy(&mut d.szInfo, text);
        d.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() }
    }

    /// Removes the icon (else a dead icon stays until hovered).
    pub fn remove(&self) -> bool {
        let d = data(self.hwnd());
        unsafe { Shell_NotifyIconW(NIM_DELETE, &d).as_bool() }
    }

    /// Posts what the shell would send for a click (tests).
    pub fn simulate(&self, event: TrayEvent) {
        let (msg, x, y) = match event {
            TrayEvent::Select { x, y } => (NIN_SELECT, x, y),
            TrayEvent::Context { x, y } => (WM_CONTEXTMENU, x, y),
            TrayEvent::NotificationClicked => (NIN_BALLOONUSERCLICK, 0, 0),
        };
        let wparam = ((y as u16 as usize) << 16) | (x as u16 as usize);
        let lparam = ((ICON_ID as isize) << 16) | msg as isize;
        unsafe {
            let _ = PostMessageW(Some(self.hwnd()), CALLBACK_MSG, WPARAM(wparam), LPARAM(lparam));
        }
    }
}

fn copy<const N: usize>(dst: &mut [u16; N], s: &str) {
    let v: Vec<u16> = s.encode_utf16().take(N - 1).collect();
    dst[..v.len()].copy_from_slice(&v);
    dst[v.len()] = 0;
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: ICON_ID, ..Default::default() }
}

fn state<'a>(hwnd: HWND) -> Option<&'a State> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const State;
    unsafe { p.as_ref() }
}

fn add(hwnd: HWND) {
    let Some(s) = state(hwnd) else { return };
    let mut d = data(hwnd);
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    d.uCallbackMessage = CALLBACK_MSG;
    d.hIcon = s.icon;
    copy(&mut d.szTip, &s.tip);
    d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &d);
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
    }
}

/// Decodes a `NOTIFYICON_VERSION_4` callback: LOWORD(lParam) = event, wParam = anchor x/y.
fn decode(wparam: usize, lparam: isize) -> Option<TrayEvent> {
    let x = (wparam & 0xFFFF) as i16 as i32;
    let y = ((wparam >> 16) & 0xFFFF) as i16 as i32;
    match (lparam & 0xFFFF) as u32 {
        NIN_SELECT | NIN_KEYSELECT => Some(TrayEvent::Select { x, y }),
        WM_CONTEXTMENU => Some(TrayEvent::Context { x, y }),
        NIN_BALLOONUSERCLICK => Some(TrayEvent::NotificationClicked),
        _ => None,
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        CALLBACK_MSG => {
            if let (Some(ev), Some(s)) = (decode(wparam.0, lparam.0), state(hwnd)) {
                let _ = s.sender.try_send(ev);
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut State;
            if !p.is_null() {
                let s = unsafe { Box::from_raw(p) };
                unsafe {
                    let _ = DestroyIcon(s.icon);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::SeqCst) => {
            add(hwnd); // Explorer restarted: the icon is gone until re-added
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Premultiplied BGRA pixels of the tray dot: an anti-aliased lavender disc on transparent.
pub fn dot_pixels(size: i32) -> Vec<u32> {
    let (c, r) = (size as f32 / 2.0, size as f32 * 0.36);
    let (lr, lg, lb) = (LAVENDER >> 16, (LAVENDER >> 8) & 0xFF, LAVENDER & 0xFF);
    let mut px = vec![0u32; (size * size) as usize];
    for y in 0..size {
        for x in 0..size {
            let d = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2)).sqrt();
            let a = ((r + 0.5 - d).clamp(0.0, 1.0) * 255.0) as u32;
            px[(y * size + x) as usize] = (a << 24) | ((lr * a / 255) << 16) | ((lg * a / 255) << 8) | (lb * a / 255);
        }
    }
    px
}

/// The executable's own icon (resource 1) at the small-icon size, as C# showed `ruya.ico`; `None`
/// for executables without one (tests, the CLI), which get the dot.
fn app_icon(hinstance: HINSTANCE) -> Option<HICON> {
    unsafe {
        let (cx, cy) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        #[allow(clippy::manual_dangling_ptr)] // MAKEINTRESOURCE(1): an id in the pointer, never read
        let id = windows::core::PCWSTR(1 as *const u16);
        let h = LoadImageW(Some(hinstance), id, IMAGE_ICON, cx, cy, LR_DEFAULTCOLOR).ok()?;
        Some(HICON(h.0))
    }
}

fn dot_icon(size: i32) -> Result<HICON> {
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let px = dot_pixels(size);
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u32, px.len());
        let mask = CreateBitmap(size, size, 1, 1, None);
        let info = ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() };
        let icon = CreateIconIndirect(&info);
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_is_opaque_lavender_inside_and_clear_outside() {
        let px = dot_pixels(32);
        assert_eq!(px[16 * 32 + 16], 0xFF00_0000 | LAVENDER);
        assert_eq!(px[0], 0);
        assert_eq!(px[31 * 32 + 31], 0);
        // Premultiplied: no channel exceeds alpha.
        for p in px {
            let a = p >> 24;
            assert!((p >> 16 & 0xFF) <= a && (p >> 8 & 0xFF) <= a && (p & 0xFF) <= a);
        }
    }

    #[test]
    fn decodes_version_4_callbacks() {
        let wp = ((1400u16 as usize) << 16) | (2300u16 as usize);
        assert_eq!(decode(wp, NIN_SELECT as isize), Some(TrayEvent::Select { x: 2300, y: 1400 }));
        assert_eq!(decode(wp, NIN_KEYSELECT as isize), Some(TrayEvent::Select { x: 2300, y: 1400 }));
        assert_eq!(decode(wp, WM_CONTEXTMENU as isize), Some(TrayEvent::Context { x: 2300, y: 1400 }));
        assert_eq!(decode(wp, WM_MOUSEMOVE as isize), None);
        assert_eq!(decode(wp, NIN_BALLOONUSERCLICK as isize), Some(TrayEvent::NotificationClicked));
        // Negative coordinates (a monitor left of the primary).
        let wp = ((10u16 as usize) << 16) | ((-1200i16) as u16 as usize);
        assert_eq!(decode(wp, NIN_SELECT as isize), Some(TrayEvent::Select { x: -1200, y: 10 }));
    }

    /// Adds a real icon to the taskbar for a moment.
    #[test]
    #[ignore = "desktop: touches the notification area"]
    fn simulated_clicks_arrive_on_the_channel() {
        let (tray, rx) = Tray::new("Ruya test").unwrap();
        let h = tray.handle();
        h.simulate(TrayEvent::Select { x: 5, y: 6 });
        h.simulate(TrayEvent::Context { x: 7, y: 8 });
        pump_for(std::time::Duration::from_millis(200));
        assert_eq!(rx.try_recv(), Ok(TrayEvent::Select { x: 5, y: 6 }));
        assert_eq!(rx.try_recv(), Ok(TrayEvent::Context { x: 7, y: 8 }));
        assert!(h.set_tip("Ruya – Live"));
        drop(tray);
        assert!(!h.remove(), "dropping the tray removed the icon");
    }

    fn pump_for(d: std::time::Duration) {
        let t = std::time::Instant::now();
        let mut msg = MSG::default();
        while t.elapsed() < d {
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe {
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

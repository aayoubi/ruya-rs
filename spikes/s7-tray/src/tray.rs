//! Notification-area icon on raw `Shell_NotifyIconW` (C#: H.NotifyIcon in `TrayIconHost`).
//! A hidden top-level window receives the callbacks (not a message-only window: those never
//! get the `TaskbarCreated` broadcast sent when Explorer restarts). Create it on a thread that
//! pumps messages: here GPUI's main thread. Events go out through a channel.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const ICON_ID: u32 = 1;
const CALLBACK_MSG: u32 = WM_APP + 1;
// shellapi.h: NIN_SELECT = WM_USER, NIN_KEYSELECT = NIN_SELECT | NINF_KEY (not in the windows crate).
const NIN_SELECT_: u32 = WM_USER;
const NIN_KEYSELECT_: u32 = WM_USER | 1;

#[derive(Debug, Clone, Copy)]
pub enum TrayEvent {
    /// Left click (or Enter/Space on the focused icon): anchor point in screen pixels.
    Select { x: i32, y: i32 },
    /// Right click (or Shift+F10 / the menu key).
    Context { x: i32, y: i32 },
}

static SENDER: OnceLock<async_channel::Sender<TrayEvent>> = OnceLock::new();
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static ICON: OnceLock<isize> = OnceLock::new();
static TIP: OnceLock<String> = OnceLock::new();

pub struct Tray {
    pub hwnd: HWND,
}

impl Tray {
    pub fn new(tip: &str) -> windows::core::Result<(Self, async_channel::Receiver<TrayEvent>)> {
        let (tx, rx) = async_channel::unbounded();
        let _ = SENDER.set(tx);
        let _ = TIP.set(tip.to_string());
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
            RegisterClassExW(&class);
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
            let _ = ICON.set(lavender_dot(32).0 as isize);
            add(hwnd);
            Ok((Self { hwnd }, rx))
        }
    }

    /// Where the shell draws the icon, if it is on the taskbar; Err when it sits in the overflow.
    pub fn icon_rect(&self) -> windows::core::Result<RECT> {
        let id = NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: self.hwnd,
            uID: ICON_ID,
            ..Default::default()
        };
        unsafe { Shell_NotifyIconGetRect(&id) }
    }

    pub fn set_tip(&self, tip: &str) -> bool {
        let mut d = data(self.hwnd);
        d.uFlags = NIF_TIP | NIF_SHOWTIP;
        copy(&mut d.szTip, tip);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() }
    }

    /// A balloon/toast notice (C#: `ShowNotification(..., Warning)`).
    pub fn notify(&self, title: &str, text: &str) -> bool {
        let mut d = data(self.hwnd);
        d.uFlags = NIF_INFO;
        copy(&mut d.szInfoTitle, title);
        copy(&mut d.szInfo, text);
        d.dwInfoFlags = NIIF_WARNING;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() }
    }

    /// For tests: what the shell would send for a click.
    pub fn simulate(&self, event: TrayEvent) {
        let (msg, x, y) = match event {
            TrayEvent::Select { x, y } => (NIN_SELECT_, x, y),
            TrayEvent::Context { x, y } => (WM_CONTEXTMENU, x, y),
        };
        let wparam = ((y as u16 as usize) << 16) | (x as u16 as usize);
        let lparam = ((ICON_ID as isize) << 16) | msg as isize;
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), CALLBACK_MSG, WPARAM(wparam), LPARAM(lparam));
        }
    }
}

impl Tray {
    /// A handle to an existing tray (any thread). Shell_NotifyIconW is callable from any thread.
    pub fn from_hwnd(hwnd: HWND) -> Self {
        Self { hwnd }
    }

    /// Removes the icon. Call before quitting, or a dead icon stays until hovered.
    pub fn remove(&self) -> bool {
        let d = data(self.hwnd);
        unsafe { Shell_NotifyIconW(NIM_DELETE, &d).as_bool() }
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

fn add(hwnd: HWND) {
    let mut d = data(hwnd);
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    d.uCallbackMessage = CALLBACK_MSG;
    d.hIcon = HICON(*ICON.get().unwrap() as *mut _);
    copy(&mut d.szTip, TIP.get().map(String::as_str).unwrap_or("Ruya"));
    d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &d);
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == CALLBACK_MSG {
        // NOTIFYICON_VERSION_4: LOWORD(lParam) = event, wParam = anchor x/y.
        let event = (lparam.0 & 0xFFFF) as u32;
        let x = (wparam.0 & 0xFFFF) as i16 as i32;
        let y = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
        let ev = match event {
            NIN_SELECT_ | NIN_KEYSELECT_ => Some(TrayEvent::Select { x, y }),
            WM_CONTEXTMENU => Some(TrayEvent::Context { x, y }),
            _ => None,
        };
        if let (Some(ev), Some(tx)) = (ev, SENDER.get()) {
            let _ = tx.try_send(ev);
        }
        return LRESULT(0);
    }
    if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::SeqCst) {
        add(hwnd); // Explorer restarted: the icon is gone until re-added
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Ruya's tray icon: an anti-aliased lavender dot (#C4B5FD) on transparent.
fn lavender_dot(size: i32) -> HICON {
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
        let color = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
        let (c, r) = (size as f32 / 2.0, size as f32 * 0.36);
        for y in 0..size {
            for x in 0..size {
                let d = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2)).sqrt();
                let a = (r + 0.5 - d).clamp(0.0, 1.0);
                let a8 = (a * 255.0) as u32;
                // premultiplied BGRA
                let (rr, gg, bb) = (0xC4 * a8 / 255, 0xB5 * a8 / 255, 0xFD * a8 / 255);
                px[(y * size + x) as usize] = (a8 << 24) | (rr << 16) | (gg << 8) | bb;
            }
        }
        let mask = CreateBitmap(size, size, 1, 1, None);
        let info = ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() };
        let icon = CreateIconIndirect(&info).unwrap();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

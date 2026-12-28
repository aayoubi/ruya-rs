//! Desktop-lane helpers (C#: `SolidColorTestWindow`, `PumpThread`).
#![allow(dead_code)]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use ruya_core::geometry::RectI;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::CreateSolidBrush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

/// Physical pixels everywhere, as in the app (its manifest says Per-Monitor V2).
pub fn per_monitor_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

static CLASSES: AtomicU32 = AtomicU32::new(0);

/// A topmost, never-activated, solid-colour popup with its own message-pump thread.
pub struct SolidColorTestWindow {
    hwnd: isize,
    thread: Option<JoinHandle<()>>,
}

/// Posted to a test window: its thread stops answering for wParam milliseconds.
const WM_HANG: u32 = WM_APP + 5;

unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_DESTROY {
            PostQuitMessage(0);
        }
        if msg == WM_HANG {
            std::thread::sleep(Duration::from_millis(wp.0 as u64));
            return LRESULT(0);
        }
        DefWindowProcW(h, msg, wp, lp)
    }
}

impl SolidColorTestWindow {
    /// `argb`: 0xAARRGGBB fill colour.
    pub fn new(argb: u32, b: RectI) -> Self {
        Self::create(argb, b, None)
    }

    /// Like [`Self::new`], owned by `owner` (as an app's dialog is).
    pub fn owned(argb: u32, b: RectI, owner: HWND) -> Self {
        Self::create(argb, b, Some(owner.0 as isize))
    }

    fn create(argb: u32, b: RectI, owner: Option<isize>) -> Self {
        per_monitor_dpi();
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            let class = HSTRING::from(format!("RuyaTest{}", CLASSES.fetch_add(1, Ordering::SeqCst)));
            let hinstance = GetModuleHandleW(None).unwrap();
            let bgr = ((argb >> 16) & 0xFF) | (argb & 0xFF00) | ((argb & 0xFF) << 16);
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(proc_),
                hInstance: hinstance.into(),
                hbrBackground: CreateSolidBrush(COLORREF(bgr)),
                lpszClassName: windows::core::PCWSTR(class.as_ptr()),
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let h = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                &class,
                w!("Ruya test window"),
                WS_POPUP | WS_VISIBLE,
                b.x,
                b.y,
                b.width,
                b.height,
                owner.map(|o| HWND(o as *mut _)),
                None,
                Some(hinstance.into()),
                None,
            )
            .expect("CreateWindowEx");
            tx.send(h.0 as isize).unwrap();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        let hwnd = rx.recv_timeout(Duration::from_secs(5)).expect("test window created");
        Self { hwnd, thread: Some(thread) }
    }

    pub fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    pub fn move_to(&self, r: RectI) {
        unsafe {
            let _ = SetWindowPos(self.hwnd(), None, r.x, r.y, r.width, r.height, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    pub fn minimize(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd(), SW_MINIMIZE);
        }
    }

    /// The window's thread stops answering messages for `d` (a hung app).
    pub fn hang(&self, d: Duration) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd()), WM_HANG, WPARAM(d.as_millis() as usize), LPARAM(0));
        }
    }

    pub fn close(&mut self) {
        unsafe {
            if IsWindow(Some(self.hwnd())).as_bool() {
                let _ = PostMessageW(Some(self.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for SolidColorTestWindow {
    fn drop(&mut self) {
        self.close();
    }
}

type Work = Box<dyn FnOnce() + Send>;

/// A thread running a Win32 message loop, like the app's UI thread.
pub struct PumpThread {
    id: u32,
    work: mpsc::Sender<Work>,
    thread: Option<JoinHandle<()>>,
}

impl PumpThread {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<Work>();
        let (id_tx, id_rx) = mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE); // create the queue
            id_tx.send(GetCurrentThreadId()).unwrap();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.message == WM_APP {
                    while let Ok(w) = rx.try_recv() {
                        w();
                    }
                    continue;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        Self { id: id_rx.recv().unwrap(), work: tx, thread: Some(thread) }
    }

    pub fn invoke<T: Send + 'static>(&self, f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = mpsc::channel();
        self.work.send(Box::new(move || tx.send(f()).unwrap())).unwrap();
        for _ in 0..300 {
            unsafe {
                let _ = PostThreadMessageW(self.id, WM_APP, WPARAM(0), LPARAM(0));
            }
            if let Ok(v) = rx.recv_timeout(Duration::from_millis(100)) {
                return v;
            }
        }
        panic!("PumpThread::invoke timed out");
    }
}

thread_local! {
    static KEPT: std::cell::RefCell<Vec<Box<dyn std::any::Any>>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl PumpThread {
    /// Makes a thread-bound object (a hook, a watcher) on the pump thread and keeps it there.
    pub fn keep<T: 'static>(&self, make: impl FnOnce() -> T + Send + 'static) {
        self.invoke(move || KEPT.with_borrow_mut(|k| k.push(Box::new(make()))));
    }

    /// Drops everything kept on the pump thread.
    pub fn drop_kept(&self) {
        self.invoke(|| {
            let kept = KEPT.with_borrow_mut(std::mem::take);
            drop(kept);
        });
    }
}

impl Drop for PumpThread {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Presses the keys in order and releases them in reverse, in one `SendInput` call. Real input:
/// only from tests in an `interactive` module.
pub fn key_chord(vks: &[u16]) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let key = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() },
        },
    };
    let mut inputs: Vec<INPUT> = vks.iter().map(|&vk| key(vk, false)).collect();
    inputs.extend(vks.iter().rev().map(|&vk| key(vk, true)));
    unsafe {
        SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

/// Moves to a physical screen point and left-clicks. Real input: only from `interactive` tests.
pub fn click(x: i32, y: i32) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let (vx, vy, vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    let ax = ((x - vx) as i64 * 65535 / (vw - 1).max(1) as i64) as i32;
    let ay = ((y - vy) as i64 * 65535 / (vh - 1).max(1) as i64) as i32;
    let m = |flags: MOUSE_EVENT_FLAGS| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx: ax, dy: ay, dwFlags: flags | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, ..Default::default() },
        },
    };
    unsafe {
        SendInput(&[m(MOUSEEVENTF_MOVE), m(MOUSEEVENTF_LEFTDOWN), m(MOUSEEVENTF_LEFTUP)], size_of::<INPUT>() as i32);
    }
}

/// Raises a WinEvent as if Windows had (no input involved).
pub fn notify_win_event(event: u32, hwnd: HWND, id_object: i32) {
    unsafe { windows::Win32::UI::Accessibility::NotifyWinEvent(event, hwnd, id_object, 0) };
}

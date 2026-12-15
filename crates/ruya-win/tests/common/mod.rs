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

unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_DESTROY {
            PostQuitMessage(0);
        }
        DefWindowProcW(h, msg, wp, lp)
    }
}

impl SolidColorTestWindow {
    /// `argb`: 0xAARRGGBB fill colour.
    pub fn new(argb: u32, b: RectI) -> Self {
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
                None,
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

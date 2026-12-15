//! Solid-colour windows for the app's self-test to share (tiling needs real windows). They never
//! take the foreground, and the exclusion net leaves them capturable. Topmost, so they are the
//! front windows over their area (Follow app picks the front-most), without being activated.

use std::sync::mpsc;
use std::thread::JoinHandle;

use ruya_core::geometry::RectI;
use ruya_core::window::WindowId;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

/// The probe windows' class: the exclusion net spares it.
pub const CLASS: &str = "RuyaSelfTestProbe";

/// Probe windows on their own message thread; dropping them closes them.
pub struct ProbeWindows {
    windows: Vec<WindowId>,
    thread: u32,
    join: Option<JoinHandle<()>>,
}

impl ProbeWindows {
    /// One window per (colour 0xRRGGBB, bounds), shown without activation, titled "Ruya probe n".
    pub fn open(specs: &[(u32, RectI)]) -> windows::core::Result<Self> {
        let specs = specs.to_vec();
        let (tx, rx) = mpsc::channel();
        let join = std::thread::spawn(move || unsafe {
            let made = create(&specs);
            let ok = made.is_ok();
            let _ = tx.send(made.map(|w| (w, GetCurrentThreadId())));
            if !ok {
                return;
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        let (windows, thread) = rx.recv().map_err(|_| windows::core::Error::from_thread())??;
        Ok(Self { windows, thread, join: Some(join) })
    }

    pub fn windows(&self) -> &[WindowId] {
        &self.windows
    }
}

impl Drop for ProbeWindows {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(j) = self.join.take() {
            let _ = j.join(); // the windows die with their thread
        }
    }
}

unsafe fn create(specs: &[(u32, RectI)]) -> windows::core::Result<Vec<WindowId>> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            lpszClassName: w!("RuyaSelfTestProbe"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class); // again on a second run: already there, fine
        let mut out = Vec::new();
        for (i, (rgb, r)) in specs.iter().enumerate() {
            let title: Vec<u16> = format!("Ruya probe {}\0", i + 1).encode_utf16().collect();
            let h = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                w!("RuyaSelfTestProbe"),
                windows::core::PCWSTR(title.as_ptr()),
                WS_POPUP | WS_CAPTION,
                r.x,
                r.y,
                r.width,
                r.height,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            // COLORREF is 0x00BBGGRR.
            let bgr = ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF);
            SetWindowLongPtrW(h, GWLP_USERDATA, bgr as isize);
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            out.push(crate::windowing::enumerator::id(h));
        }
        Ok(out)
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                let brush = CreateSolidBrush(COLORREF(GetWindowLongPtrW(h, GWLP_USERDATA) as u32));
                FillRect(dc, &ps.rcPaint, brush);
                let _ = DeleteObject(brush.into());
                let _ = EndPaint(h, &ps);
                LRESULT(0)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            _ => DefWindowProcW(h, msg, wp, lp),
        }
    }
}

//! Stand-ins for the presenter's apps: ordinary activatable windows, each filled with one colour,
//! on their own message-pumping thread. A and B are ticked for quick switch, C is not; D is a
//! dialog owned by A (it must count as A).

use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

pub const RED: u32 = 0xE5484D;
pub const GREEN: u32 = 0x34C759;
pub const BLUE: u32 = 0x3E8EED;
pub const ORANGE: u32 = 0xFF9500;

/// Messages the test posts to any app window.
pub const MSG_COLOR: u32 = WM_APP + 1; // wParam = 0xRRGGBB
pub const MSG_SHOW_DIALOG: u32 = WM_APP + 2;
pub const MSG_FOREGROUND: u32 = WM_APP + 3; // the app brings itself to the front (no presenter input)

pub struct Apps {
    pub a: HWND,
    pub b: HWND,
    pub c: HWND,
    pub d: HWND,
}

static COLORS: [AtomicU32; 4] = [AtomicU32::new(RED), AtomicU32::new(GREEN), AtomicU32::new(BLUE), AtomicU32::new(ORANGE)];
static HWNDS: [AtomicIsize; 4] = [AtomicIsize::new(0), AtomicIsize::new(0), AtomicIsize::new(0), AtomicIsize::new(0)];

fn index_of(hwnd: HWND) -> Option<usize> {
    HWNDS.iter().position(|h| h.load(Ordering::SeqCst) == hwnd.0 as isize)
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let c = index_of(hwnd).map(|i| COLORS[i].load(Ordering::SeqCst)).unwrap_or(0);
                let brush = CreateSolidBrush(COLORREF(((c & 0xFF) << 16) | (c & 0xFF00) | (c >> 16)));
                let mut r = Default::default();
                let _ = GetClientRect(hwnd, &mut r);
                FillRect(dc, &r, brush);
                let _ = DeleteObject(brush.into());
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            MSG_COLOR => {
                if let Some(i) = index_of(hwnd) {
                    COLORS[i].store(wp.0 as u32, Ordering::SeqCst);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            MSG_SHOW_DIALOG => {
                let d = HWND(HWNDS[3].load(Ordering::SeqCst) as *mut _);
                let show = wp.0 != 0;
                let _ = ShowWindow(d, if show { SW_SHOWNA } else { SW_HIDE });
                LRESULT(0)
            }
            MSG_FOREGROUND => {
                let _ = SetForegroundWindow(hwnd);
                LRESULT(0)
            }
            WM_CLOSE => LRESULT(0), // the test closes them by exiting
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Creates the windows on a new thread and returns once they exist.
pub fn spawn() -> Apps {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let hinstance = GetModuleHandleW(None).unwrap();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap(),
            lpszClassName: w!("RuyaTestApp"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let make = |title: &str, x, y, w, h, owner: Option<HWND>, style: WINDOW_STYLE, show: bool| {
            // Topmost: a background process's new windows open behind the foreground app (the
            // terminal), and the test's clicks must land on them.
            let hwnd = CreateWindowExW(
                if owner.is_none() { WS_EX_TOPMOST } else { WINDOW_EX_STYLE(0) },
                w!("RuyaTestApp"),
                &HSTRING::from(title),
                style,
                x,
                y,
                w,
                h,
                owner,
                None,
                Some(hinstance.into()),
                None,
            )
            .unwrap();
            if show {
                let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            }
            hwnd
        };
        // Popup windows with a caption-free client area: the captured content is exactly the colour.
        let style = WS_POPUP | WS_BORDER;
        let a = make("Ruya test A", 360, 460, 480, 320, None, style, true);
        HWNDS[0].store(a.0 as isize, Ordering::SeqCst);
        let b = make("Ruya test B", 960, 460, 560, 360, None, style, true);
        HWNDS[1].store(b.0 as isize, Ordering::SeqCst);
        let c = make("Ruya test C", 1600, 460, 420, 260, None, style, true);
        HWNDS[2].store(c.0 as isize, Ordering::SeqCst);
        let d = make("Ruya test A · dialog", 420, 840, 260, 140, Some(a), style, false);
        HWNDS[3].store(d.0 as isize, Ordering::SeqCst);
        tx.send([a, b, c, d].map(|h| h.0 as isize)).unwrap();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
    let [a, b, c, d] = rx.recv().unwrap().map(|h| HWND(h as *mut _));
    Apps { a, b, c, d }
}

pub fn post(hwnd: HWND, msg: u32, wparam: usize) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), msg, WPARAM(wparam), LPARAM(0));
    }
}

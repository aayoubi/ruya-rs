//! The "Sharing Region" window (C#: `OutputWindow`): plain popup, capturable, never topmost, no
//! minimize box, client area 1:1 with the crop, parked off-screen, flip-model swap chain.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct3D11::{D3D11_BOX, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

use crate::gpu::Gpu;

pub const TITLE: &str = "Sharing Region";
const DRAG_STRIP_DIP: i32 = 32;

pub struct Output {
    pub hwnd: HWND,
    swapchain: IDXGISwapChain1,
    width: AtomicU32,
    height: AtomicU32,
    /// Called with the back buffer after the copy, before Present (the audience preview's tap).
    tap: Mutex<Option<Tap>>,
    pub presents: std::sync::atomic::AtomicU64,
    /// Serialises presents (the immediate context lock is taken inside as well).
    present_lock: Mutex<()>,
}

pub type Tap = Box<dyn Fn(&Gpu, &ID3D11Texture2D, u32, u32) + Send + Sync>;

// The swap chain is used only under the device context lock.
unsafe impl Send for Output {}
unsafe impl Sync for Output {}

impl Output {
    /// Create on a thread that pumps messages (the main thread here).
    pub fn new(gpu: &Gpu, x: i32, y: i32, width: u32, height: u32) -> Result<Self> {
        unsafe {
            let hinstance = GetModuleHandleW(None)?;
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: hinstance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: w!("RuyaOutput"),
                ..Default::default()
            };
            RegisterClassExW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_APPWINDOW, // a popup needs this to be on the taskbar and in meeting-app pickers
                w!("RuyaOutput"),
                &windows::core::HSTRING::from(TITLE),
                WS_POPUP | WS_SYSMENU, // no minimize box; Alt+F4 still reaches WM_CLOSE
                x,
                y,
                width as i32,
                height as i32,
                None,
                None,
                Some(hinstance.into()),
                None,
            )?;
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let swapchain = factory.CreateSwapChainForHwnd(&gpu.device, hwnd, &desc, None, None)?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(Self {
                hwnd,
                swapchain,
                width: AtomicU32::new(width),
                height: AtomicU32::new(height),
                tap: Mutex::new(None),
                presents: Default::default(),
                present_lock: Mutex::new(()),
            })
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width.load(Ordering::SeqCst), self.height.load(Ordering::SeqCst))
    }

    pub fn set_tap(&self, tap: Tap) {
        *self.tap.lock().unwrap() = Some(tap);
    }

    /// Resizes the window and its swap chain, keeping the same window (the meeting app keeps
    /// sharing it). Any thread: the window move is posted (`SWP_ASYNCWINDOWPOS`), so a render
    /// thread never waits on the window's thread.
    pub fn resize(&self, gpu: &Gpu, width: u32, height: u32) -> Result<()> {
        let _p = self.present_lock.lock().unwrap();
        {
            let _ctx = gpu.context.lock().unwrap();
            unsafe { self.swapchain.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))? };
        }
        self.width.store(width, Ordering::SeqCst);
        self.height.store(height, Ordering::SeqCst);
        unsafe {
            SetWindowPos(self.hwnd, None, 0, 0, width as i32, height as i32, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS)?;
        }
        Ok(())
    }

    /// Copies the output-sized rectangle at (`left`, `top`) of `source` into the back buffer and
    /// presents. Any thread.
    pub fn present_crop(&self, gpu: &Gpu, source: &ID3D11Texture2D, left: u32, top: u32) -> Result<()> {
        let _p = self.present_lock.lock().unwrap();
        let (w, h) = self.size();
        let back: ID3D11Texture2D = unsafe { self.swapchain.GetBuffer(0)? };
        {
            let ctx = gpu.context.lock().unwrap();
            let b = D3D11_BOX { left, top, front: 0, right: left + w, bottom: top + h, back: 1 };
            unsafe { ctx.CopySubresourceRegion(&back, 0, 0, 0, 0, source, 0, Some(&b)) };
        }
        if let Some(tap) = self.tap.lock().unwrap().as_ref() {
            tap(gpu, &back, w, h);
        }
        unsafe { self.swapchain.Present(0, DXGI_PRESENT(0)).ok()? };
        self.presents.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCHITTEST => {
                // The top strip drags the window; there is no title bar.
                let mut p = POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 };
                let _ = ScreenToClient(hwnd, &mut p);
                let strip = DRAG_STRIP_DIP * GetDpiForWindow(hwnd) as i32 / 96;
                LRESULT(if p.y < strip { HTCAPTION as isize } else { HTCLIENT as isize })
            }
            WM_NCLBUTTONDBLCLK => LRESULT(0), // double-click on the strip must not maximize
            WM_ERASEBKGND => LRESULT(1),
            WM_CLOSE => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

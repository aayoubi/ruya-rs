//! A presenter-only layered window (C#: `OverlayWindowBase`; spike S11): per-pixel alpha drawn with
//! Direct2D into a premultiplied DIB and shown with `UpdateLayeredWindow`. Alpha-0 pixels let
//! clicks through to the windows below; an alpha-1 band catches them invisibly. Excluded from
//! capture. Topmost, or riding just above one window that it follows (owned by it).
//!
//! Single-threaded: create, use and drop it on one thread that pumps messages.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use ruya_core::geometry::{RectI, SizeI};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::windowing::exclusion;

const CLASS: PCWSTR = w!("RuyaOverlay");

/// `(message, wParam, lParam)` → `Some(result)` when handled; `None` passes it on.
pub type Handler = Box<dyn FnMut(HWND, u32, WPARAM, LPARAM) -> Option<LRESULT>>;

thread_local! {
    static LIVE: RefCell<HashMap<isize, Rc<RefCell<Handler>>>> = RefCell::new(HashMap::new());
}

unsafe extern "system" fn dispatch(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let handler = LIVE.with_borrow(|m| m.get(&(hwnd.0 as isize)).cloned());
    if let Some(h) = handler
        && let Ok(mut h) = h.try_borrow_mut()
        && let Some(r) = h(hwnd, msg, wp, lp)
    {
        return r;
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// The DIB the window shows, and the Direct2D target bound to it.
struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    size: SizeI,
    target: ID2D1DCRenderTarget,
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

pub struct LayeredWindow {
    hwnd: HWND,
    factory: ID2D1Factory,
    surface: RefCell<Option<Surface>>,
    placed: Cell<RectI>,
    shown: Cell<bool>,
    /// The window this one rides on (its owner), when it took.
    following: Cell<isize>,
    /// Screen rectangles left out of the content (tiled windows in front).
    occluders: RefCell<Vec<RectI>>,
}

impl LayeredWindow {
    /// `activatable`: a click activates it (a frame that takes arrow keys); otherwise it never does.
    pub fn new(title: &str, activatable: bool, handler: Handler) -> Result<Self> {
        unsafe {
            let hinstance = GetModuleHandleW(None)?;
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(dispatch),
                hInstance: hinstance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassExW(&wc); // fails harmlessly when already registered
            let mut ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
            if !activatable {
                ex |= WS_EX_NOACTIVATE;
            }
            let hwnd = CreateWindowExW(ex, CLASS, &HSTRING::from(title), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinstance.into()), None)?;
            exclusion::try_exclude(hwnd);
            LIVE.with_borrow_mut(|m| m.insert(hwnd.0 as isize, Rc::new(RefCell::new(handler))));
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            Ok(Self {
                hwnd,
                factory,
                surface: RefCell::new(None),
                placed: Cell::new(RectI::default()),
                shown: Cell::new(false),
                following: Cell::new(0),
                occluders: RefCell::new(Vec::new()),
            })
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Where it was last shown (physical screen pixels).
    pub fn placed(&self) -> RectI {
        self.placed.get()
    }

    pub fn is_shown(&self) -> bool {
        self.shown.get()
    }

    /// The window it rides on, if following one took.
    pub fn following(&self) -> Option<HWND> {
        let f = self.following.get();
        (f != 0).then_some(HWND(f as *mut _))
    }

    fn surface(&self, size: SizeI) -> Result<std::cell::RefMut<'_, Surface>> {
        let mut s = self.surface.borrow_mut();
        if s.as_ref().is_none_or(|s| s.size != size) {
            *s = None;
            unsafe {
                let screen = GetDC(None);
                let dc = CreateCompatibleDC(Some(screen));
                ReleaseDC(None, screen);
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: size.width,
                        biHeight: -size.height, // top-down
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
                let old = SelectObject(dc, bitmap.into());
                let props = D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                    pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                    dpiX: 96.0, // drawing is in physical pixels
                    dpiY: 96.0,
                    usage: D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE,
                    minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
                };
                let target = self.factory.CreateDCRenderTarget(&props)?;
                let rect = RECT { left: 0, top: 0, right: size.width, bottom: size.height };
                target.BindDC(dc, &rect)?;
                *s = Some(Surface { dc, bitmap, old, size, target });
            }
        }
        Ok(std::cell::RefMut::map(s, |s| s.as_mut().expect("made above")))
    }

    /// Draws the content with `paint` (cleared to transparent first; physical pixels, origin at
    /// the window's top-left) and shows it over `screen`.
    /// Screen rectangles of tiled windows in front of the one under this overlay: the next `show`
    /// leaves them out (alpha 0), so the presenter sees what the audience sees there and clicks
    /// there reach the window in front.
    pub fn set_occluders(&self, screen: Vec<RectI>) {
        *self.occluders.borrow_mut() = screen;
    }

    /// The parts the last `show` left out (window coordinates; tests).
    pub fn holes(&self) -> Vec<RectI> {
        ruya_core::geometry::TileStacking::local_holes(self.placed.get(), &self.occluders.borrow())
    }

    pub fn show(&self, screen: RectI, paint: impl FnOnce(&ID2D1RenderTarget)) -> Result<()> {
        if screen.width <= 0 || screen.height <= 0 {
            self.hide();
            return Ok(());
        }
        let surface = self.surface(screen.size())?;
        unsafe {
            let rt: ID2D1RenderTarget = windows::core::Interface::cast(&surface.target)?;
            rt.BeginDraw();
            rt.Clear(None);
            paint(&rt);
            for h in ruya_core::geometry::TileStacking::local_holes(screen, &self.occluders.borrow()) {
                let r = Common::D2D_RECT_F { left: h.x as f32, top: h.y as f32, right: h.right() as f32, bottom: h.bottom() as f32 };
                rt.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED);
                rt.Clear(None);
                rt.PopAxisAlignedClip();
            }
            rt.EndDraw(None, None)?;
            let blend =
                BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&POINT { x: screen.x, y: screen.y }),
                Some(&SIZE { cx: screen.width, cy: screen.height }),
                Some(surface.dc),
                Some(&POINT { x: 0, y: 0 }),
                windows::Win32::Foundation::COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )?;
        }
        self.placed.set(screen);
        if !self.shown.get() {
            self.shown.set(true);
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            self.restack();
        }
        Ok(())
    }

    pub fn hide(&self) {
        if self.shown.replace(false) {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    /// Rides just above `owner` (owned by it: covered by windows in front of it, hidden while it
    /// is minimised), or topmost with `None`. If Windows refuses the owner (an elevated app), it
    /// stays topmost.
    pub fn follow(&self, owner: Option<HWND>) {
        unsafe {
            let want = owner.map_or(0, |h| h.0 as isize);
            SetWindowLongPtrW(self.hwnd, GWLP_HWNDPARENT, want);
            let took = want != 0 && GetWindow(self.hwnd, GW_OWNER).ok().is_some_and(|o| o.0 as isize == want);
            if want != 0 && !took {
                SetWindowLongPtrW(self.hwnd, GWLP_HWNDPARENT, 0);
            }
            self.following.set(if took { want } else { 0 });
        }
        self.restack();
    }

    /// Puts it in the right z-order band. A following overlay matches its owner's topmost band and
    /// sits just above it; it never waits for the owner's thread (a hung app would block a plain
    /// z-order change ~1.6 s, S11), and its input queue stays detached from the app's.
    fn restack(&self) {
        unsafe {
            match self.following() {
                None => {
                    let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                Some(owner) => {
                    let owner_topmost = GetWindowLongPtrW(owner, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as isize != 0;
                    let band = if owner_topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
                    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;
                    let _ = SetWindowPos(self.hwnd, Some(band), 0, 0, 0, 0, flags);
                    let above = GetWindow(owner, GW_HWNDPREV).unwrap_or_default();
                    if above != self.hwnd {
                        let _ = SetWindowPos(self.hwnd, Some(above), 0, 0, 0, 0, flags);
                    }
                    let app = GetWindowThreadProcessId(owner, None);
                    if app != 0 {
                        let _ = AttachThreadInput(GetCurrentThreadId(), app, false);
                    }
                }
            }
        }
    }

    /// All mouse input passes through to the windows below.
    pub fn set_click_through(&self, on: bool) {
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let next = if on { ex | WS_EX_TRANSPARENT.0 as isize } else { ex & !(WS_EX_TRANSPARENT.0 as isize) };
            if next != ex {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, next);
            }
        }
    }

    /// Physical pixels per DIP on the window's monitor.
    pub fn scale(&self) -> f32 {
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(self.hwnd) };
        if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
    }
}

impl Drop for LayeredWindow {
    fn drop(&mut self) {
        LIVE.with_borrow_mut(|m| m.remove(&(self.hwnd.0 as isize)));
        *self.surface.borrow_mut() = None;
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

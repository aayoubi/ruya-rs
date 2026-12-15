//! The D3D11 device shared by capture, compositor, output and preview (C#: `GraphicsDevice`).

use std::ops::Deref;
use std::sync::{Mutex, MutexGuard};

use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::core::{Interface, Result};

/// The two device contexts. Neither is thread-safe, so both live behind one lock
/// (C#: `GraphicsDevice.ContextLock`). Derefs to the D3D11 immediate context.
pub struct Contexts {
    pub d3d: ID3D11DeviceContext,
    pub d2d: ID2D1DeviceContext,
}

impl Deref for Contexts {
    type Target = ID3D11DeviceContext;
    fn deref(&self) -> &ID3D11DeviceContext {
        &self.d3d
    }
}

/// The locked contexts. Lock order: this lock first, then any other lock that is held with it.
pub type ContextGuard<'a> = MutexGuard<'a, Contexts>;

pub struct Gpu {
    pub device: ID3D11Device,
    pub d2d_factory: ID2D1Factory1,
    context: Mutex<Contexts>,
    /// The same device for WinRT (capture frame pools, MediaPlayer surfaces).
    pub winrt: IDirect3DDevice,
    warp: bool,
}

// D3D11 devices and multithreaded D2D factories are free-threaded; the contexts are only reached
// through the Mutex.
unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

const LEVELS: [D3D_FEATURE_LEVEL; 4] = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];

impl Gpu {
    /// The hardware device, or WARP when there is no usable GPU (as C#).
    pub fn new() -> Result<Self> {
        Self::create(D3D_DRIVER_TYPE_HARDWARE).or_else(|e| {
            tracing::warn!("no hardware D3D11 device ({e}); using WARP");
            Self::create(D3D_DRIVER_TYPE_WARP)
        })
    }

    /// The software rasteriser: headless tests.
    pub fn warp() -> Result<Self> {
        Self::create(D3D_DRIVER_TYPE_WARP)
    }

    pub fn is_warp(&self) -> bool {
        self.warp
    }

    fn create(driver: D3D_DRIVER_TYPE) -> Result<Self> {
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&LEVELS),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device: ID3D11Device = device.expect("D3D11CreateDevice succeeded without a device");
        let d3d: ID3D11DeviceContext = context.expect("D3D11CreateDevice succeeded without a context");
        unsafe {
            // Capture frame pools touch the device from WGC threads.
            let mt: ID3D11Multithread = d3d.cast()?;
            let _ = mt.SetMultithreadProtected(true);
        }
        let dxgi: IDXGIDevice = device.cast()?;
        let d2d_factory: ID2D1Factory1 = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)? };
        let d2d = unsafe { d2d_factory.CreateDevice(&dxgi)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)? };
        let winrt: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        Ok(Self { device, d2d_factory, context: Mutex::new(Contexts { d3d, d2d }), winrt, warp: driver == D3D_DRIVER_TYPE_WARP })
    }

    /// The device contexts, locked.
    pub fn context(&self) -> ContextGuard<'_> {
        self.context.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A BGRA texture usable as render target, shader resource and copy source, optionally filled
    /// with `pixels` (0xAARRGGBB, row by row, `width * height` entries).
    pub fn texture(&self, width: u32, height: u32, pixels: Option<&[u32]>) -> Result<ID3D11Texture2D> {
        let desc = texture_desc(width, height, D3D11_USAGE_DEFAULT, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, 0);
        if let Some(p) = pixels {
            assert_eq!(p.len(), (width * height) as usize, "pixel count must match the texture size");
        }
        let data = pixels.map(|p| D3D11_SUBRESOURCE_DATA { pSysMem: p.as_ptr().cast(), SysMemPitch: width * 4, SysMemSlicePitch: 0 });
        self.create_texture(&desc, data.as_ref())
    }

    /// A texture filled by `argb(x, y)` (0xAARRGGBB).
    pub fn texture_with(&self, width: u32, height: u32, argb: impl Fn(u32, u32) -> u32) -> Result<ID3D11Texture2D> {
        let px: Vec<u32> = (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| argb(x, y)).collect();
        self.texture(width, height, Some(&px))
    }

    /// A texture of one colour (0xAARRGGBB).
    pub fn solid(&self, width: u32, height: u32, argb: u32) -> Result<ID3D11Texture2D> {
        self.texture_with(width, height, |_, _| argb)
    }

    pub(crate) fn create_texture(&self, desc: &D3D11_TEXTURE2D_DESC, data: Option<&D3D11_SUBRESOURCE_DATA>) -> Result<ID3D11Texture2D> {
        let mut t = None;
        unsafe { self.device.CreateTexture2D(desc, data.map(|d| d as *const _), Some(&mut t))? };
        Ok(t.expect("CreateTexture2D succeeded without a texture"))
    }

    /// Reads one pixel back as 0xAARRGGBB. Slow: tests and diagnostics.
    pub fn read_pixel(&self, texture: &ID3D11Texture2D, x: u32, y: u32) -> Result<u32> {
        let staging = self.create_texture(&texture_desc(1, 1, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32), None)?;
        let ctx = self.context();
        unsafe {
            let b = D3D11_BOX { left: x, top: y, front: 0, right: x + 1, bottom: y + 1, back: 1 };
            ctx.CopySubresourceRegion(&staging, 0, 0, 0, 0, texture, 0, Some(&b));
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let px = *(mapped.pData as *const u32);
            ctx.Unmap(&staging, 0);
            Ok(px)
        }
    }

    /// Every pixel (0xAARRGGBB), row by row.
    pub fn read_all(&self, texture: &ID3D11Texture2D) -> Result<Vec<u32>> {
        let (w, h) = texture_size(texture);
        let staging = self.create_texture(&texture_desc(w, h, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32), None)?;
        let ctx = self.context();
        let mut out = Vec::with_capacity((w * h) as usize);
        unsafe {
            ctx.CopyResource(&staging, texture);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for y in 0..h {
                let row = (mapped.pData as *const u8).add((y * mapped.RowPitch) as usize) as *const u32;
                out.extend_from_slice(std::slice::from_raw_parts(row, w as usize));
            }
            ctx.Unmap(&staging, 0);
        }
        Ok(out)
    }
}

/// A BGRA 2D texture description.
pub(crate) fn texture_desc(width: u32, height: u32, usage: D3D11_USAGE, bind: u32, cpu: u32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: usage,
        BindFlags: bind,
        CPUAccessFlags: cpu,
        MiscFlags: 0,
    }
}

/// A texture's width and height.
pub fn texture_size(texture: &ID3D11Texture2D) -> (u32, u32) {
    let mut d = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut d) };
    (d.Width, d.Height)
}

/// How a D2D bitmap over a texture is used.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BitmapUse {
    /// Drawn into (premultiplied alpha).
    Target,
    /// Drawn from, opaque (captured content: alpha ignored).
    Opaque,
    /// Drawn from, premultiplied alpha.
    Source,
}

/// A D2D bitmap sharing `texture`'s memory. Needs the context lock (it is made on `dc`).
pub(crate) fn bitmap(dc: &ID2D1DeviceContext, texture: &ID3D11Texture2D, use_: BitmapUse) -> Result<ID2D1Bitmap1> {
    let alpha: D2D1_ALPHA_MODE = if use_ == BitmapUse::Opaque { D2D1_ALPHA_MODE_IGNORE } else { D2D1_ALPHA_MODE_PREMULTIPLIED };
    let options =
        if use_ == BitmapUse::Target { D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW } else { D2D1_BITMAP_OPTIONS_NONE };
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: alpha },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: options,
        colorContext: std::mem::ManuallyDrop::new(None),
    };
    let surface: IDXGISurface = texture.cast()?;
    unsafe { dc.CreateBitmapFromDxgiSurface(&surface, Some(&props)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warp_device_round_trips_a_texture() {
        let gpu = Gpu::warp().unwrap();
        let px = [0xFF11_2233u32, 0xFF44_5566, 0xFF77_8899, 0xFFAA_BBCC];
        let t = gpu.texture(2, 2, Some(&px)).unwrap();
        assert_eq!(gpu.read_pixel(&t, 0, 0).unwrap(), 0xFF11_2233);
        assert_eq!(gpu.read_pixel(&t, 1, 1).unwrap(), 0xFFAA_BBCC);
        assert_eq!(gpu.read_all(&t).unwrap(), px);
    }

    #[test]
    fn hardware_device_or_a_clear_error() {
        // CI machines may have no GPU; either way this must not panic.
        match Gpu::new() {
            Ok(gpu) => assert!(gpu.texture(4, 4, None).is_ok()),
            Err(e) => eprintln!("no device: {e}"),
        }
    }
}

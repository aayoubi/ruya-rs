//! The D3D11 device shared by capture, compositor, output and preview (C#: `GraphicsDevice`).

use std::sync::{Mutex, MutexGuard};

use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::core::{Interface, Result};

pub struct Gpu {
    pub device: ID3D11Device,
    /// The immediate context is not thread-safe: every use goes through [`Gpu::context`]
    /// (C#: `GraphicsDevice.ContextLock`). Direct2D on this device uses the same lock.
    context: Mutex<ID3D11DeviceContext>,
    /// The same device for WinRT (capture frame pools, MediaPlayer surfaces).
    pub winrt: IDirect3DDevice,
}

// D3D11 devices are free-threaded; the immediate context is only reached through the Mutex.
unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

impl Gpu {
    /// The hardware device.
    pub fn new() -> Result<Self> {
        Self::create(D3D_DRIVER_TYPE_HARDWARE)
    }

    /// The software rasteriser: headless tests, and machines without a usable GPU.
    pub fn warp() -> Result<Self> {
        Self::create(D3D_DRIVER_TYPE_WARP)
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
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device: ID3D11Device = device.expect("D3D11CreateDevice succeeded without a device");
        let dxgi: IDXGIDevice = device.cast()?;
        let winrt: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        Ok(Self { device, context: Mutex::new(context.expect("D3D11CreateDevice succeeded without a context")), winrt })
    }

    /// The immediate context, locked.
    pub fn context(&self) -> MutexGuard<'_, ID3D11DeviceContext> {
        self.context.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A BGRA texture usable as render target and shader resource, optionally filled with
    /// `pixels` (tightly packed BGRA, `width * height` entries).
    pub fn texture(&self, width: u32, height: u32, pixels: Option<&[u32]>) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        if let Some(p) = pixels {
            assert_eq!(p.len(), (width * height) as usize, "pixel count must match the texture size");
        }
        let data = pixels.map(|p| D3D11_SUBRESOURCE_DATA { pSysMem: p.as_ptr().cast(), SysMemPitch: width * 4, SysMemSlicePitch: 0 });
        let mut t = None;
        unsafe { self.device.CreateTexture2D(&desc, data.as_ref().map(|d| d as *const _), Some(&mut t))? };
        Ok(t.expect("CreateTexture2D succeeded without a texture"))
    }

    /// Reads one BGRA pixel of `texture` at (x, y) back to the CPU. Slow: tests and diagnostics.
    pub fn read_pixel(&self, texture: &ID3D11Texture2D, x: u32, y: u32) -> Result<[u8; 4]> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 1,
            Height: 1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut staging))? };
        let staging = staging.expect("CreateTexture2D succeeded without a texture");
        let ctx = self.context();
        unsafe {
            let b = D3D11_BOX { left: x, top: y, front: 0, right: x + 1, bottom: y + 1, back: 1 };
            ctx.CopySubresourceRegion(&staging, 0, 0, 0, 0, texture, 0, Some(&b));
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let p = std::slice::from_raw_parts(mapped.pData as *const u8, 4);
            let px = [p[0], p[1], p[2], p[3]];
            ctx.Unmap(&staging, 0);
            Ok(px)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warp_device_round_trips_a_texture() {
        let gpu = Gpu::warp().unwrap();
        // BGRA in memory: 0xAARRGGBB little-endian.
        let px = [0xFF11_2233u32, 0xFF44_5566, 0xFF77_8899, 0xFFAA_BBCC];
        let t = gpu.texture(2, 2, Some(&px)).unwrap();
        assert_eq!(gpu.read_pixel(&t, 0, 0).unwrap(), [0x33, 0x22, 0x11, 0xFF]);
        assert_eq!(gpu.read_pixel(&t, 1, 1).unwrap(), [0xCC, 0xBB, 0xAA, 0xFF]);
    }

    #[test]
    fn hardware_device_or_a_clear_error() {
        // CI machines may have no GPU; either way this must not panic.
        match Gpu::new() {
            Ok(gpu) => assert!(gpu.texture(4, 4, None).is_ok()),
            Err(e) => eprintln!("no hardware device: {e}"),
        }
    }
}

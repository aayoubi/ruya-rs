//! D3D11 device shared by capture and output, plus CPU readback for the self-test.

use std::sync::Mutex;

use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::core::{Interface, Result};

pub struct Gpu {
    pub device: ID3D11Device,
    /// The immediate context is not thread-safe: every use goes through this lock
    /// (C#: `GraphicsDevice.ContextLock`).
    pub context: Mutex<ID3D11DeviceContext>,
    pub winrt: IDirect3DDevice,
}

// D3D11 devices are free-threaded; the context is behind a Mutex.
unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

impl Gpu {
    pub fn new() -> Result<Self> {
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device: ID3D11Device = device.unwrap();
        let dxgi: IDXGIDevice = device.cast()?;
        let winrt: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        Ok(Self { device, context: Mutex::new(context.unwrap()), winrt })
    }

    /// Reads one BGRA pixel of `texture` at (x, y) back to the CPU. Slow; self-test only.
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
        let staging = staging.unwrap();
        let ctx = self.context.lock().unwrap();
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

//! The panel's audience preview (C#: `PreviewTapTarget`): a small picture of exactly what the
//! audience gets. On every present (render thread) the back buffer is copied into a mip-mapped
//! texture and the GPU downsizes it (`GenerateMips`): cheap, no readback. A timer reads back one
//! small mip level at most every 200 ms, and only when something was presented since, so the
//! render thread never waits for the CPU.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::core::Result;

use crate::gpu::Gpu;

pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    /// Tightly packed BGRA, opaque.
    pub bgra: Vec<u8>,
}

struct Mips {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    width: u32,
    height: u32,
    levels: u32,
}

unsafe impl Send for Mips {}

#[derive(Default)]
pub struct PreviewTap {
    mips: Mutex<Option<Mips>>,
    dirty: AtomicBool,
}

impl PreviewTap {
    /// Render thread, right after the frame was copied to the back buffer and before Present.
    pub fn on_present(&self, gpu: &Gpu, back: &ID3D11Texture2D, width: u32, height: u32) {
        let mut slot = self.mips.lock().unwrap();
        if slot.as_ref().is_none_or(|m| m.width != width || m.height != height) {
            *slot = Self::create(gpu, width, height).ok();
        }
        let Some(m) = slot.as_ref() else { return };
        let ctx = gpu.context.lock().unwrap();
        unsafe {
            ctx.CopySubresourceRegion(&m.texture, 0, 0, 0, 0, back, 0, None);
            ctx.GenerateMips(&m.srv);
        }
        self.dirty.store(true, Ordering::SeqCst);
    }

    fn create(gpu: &Gpu, width: u32, height: u32) -> Result<Mips> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 0, // full chain
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
        };
        let mut texture = None;
        unsafe { gpu.device.CreateTexture2D(&desc, None, Some(&mut texture))? };
        let texture = texture.unwrap();
        let mut srv = None;
        unsafe { gpu.device.CreateShaderResourceView(&texture, None, Some(&mut srv))? };
        let mut actual = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut actual) };
        Ok(Mips { texture, srv: srv.unwrap(), width, height, levels: actual.MipLevels })
    }

    /// Timer thread: the newest picture, no wider than `max_width` (at least half of it), or None
    /// when nothing was presented since the last call.
    pub fn take(&self, gpu: &Gpu, max_width: u32) -> Option<PreviewFrame> {
        if !self.dirty.swap(false, Ordering::SeqCst) {
            return None;
        }
        let slot = self.mips.lock().unwrap();
        let m = slot.as_ref()?;
        let mut level = 0;
        while level + 1 < m.levels && (m.width >> level) > max_width {
            level += 1;
        }
        let (w, h) = ((m.width >> level).max(1), (m.height >> level).max(1));
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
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
        unsafe { gpu.device.CreateTexture2D(&staging_desc, None, Some(&mut staging)).ok()? };
        let staging = staging?;
        let ctx = gpu.context.lock().unwrap();
        unsafe {
            ctx.CopySubresourceRegion(&staging, 0, 0, 0, 0, &m.texture, level, None);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).ok()?;
            let mut bgra = Vec::with_capacity((w * h * 4) as usize);
            for row in 0..h {
                let src = std::slice::from_raw_parts((mapped.pData as *const u8).add((row * mapped.RowPitch) as usize), (w * 4) as usize);
                bgra.extend_from_slice(src);
            }
            ctx.Unmap(&staging, 0);
            for px in bgra.chunks_exact_mut(4) {
                px[3] = 255;
            }
            Some(PreviewFrame { width: w, height: h, bgra })
        }
    }
}

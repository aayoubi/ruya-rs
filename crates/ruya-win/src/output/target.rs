//! Where the render loop draws (C#: `IRenderTarget`, `OffscreenTarget`).

use std::sync::{Arc, Mutex};

use ruya_core::geometry::SizeI;
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_USAGE_DEFAULT, ID3D11Texture2D};
use windows::core::Result;

use crate::graphics::Gpu;
use crate::graphics::gpu::texture_desc;

/// A render target. Methods take `&self`: the render thread draws while the owner reads its size.
pub trait RenderTarget: Send + Sync {
    fn size(&self) -> SizeI;
    fn resize(&self, size: SizeI) -> Result<()>;
    /// The texture to draw the next frame into. Don't keep it past `present`.
    fn back_buffer(&self) -> Result<ID3D11Texture2D>;
    fn present(&self) -> Result<()>;
}

/// A plain texture target (tests, readback).
pub struct OffscreenTarget {
    gpu: Arc<Gpu>,
    texture: Mutex<(ID3D11Texture2D, SizeI)>,
}

// The texture is only drawn under the device context lock.
unsafe impl Send for OffscreenTarget {}
unsafe impl Sync for OffscreenTarget {}

impl OffscreenTarget {
    pub fn new(gpu: Arc<Gpu>, size: SizeI) -> Result<Self> {
        let t = create(&gpu, size)?;
        Ok(Self { gpu, texture: Mutex::new((t, size)) })
    }

    pub fn texture(&self) -> ID3D11Texture2D {
        self.texture.lock().unwrap().0.clone()
    }
}

fn create(gpu: &Gpu, s: SizeI) -> Result<ID3D11Texture2D> {
    let bind = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
    gpu.create_texture(&texture_desc(s.width.max(1) as u32, s.height.max(1) as u32, D3D11_USAGE_DEFAULT, bind, 0), None)
}

impl RenderTarget for OffscreenTarget {
    fn size(&self) -> SizeI {
        self.texture.lock().unwrap().1
    }

    fn resize(&self, size: SizeI) -> Result<()> {
        let mut t = self.texture.lock().unwrap();
        if t.1 != size {
            *t = (create(&self.gpu, size)?, size);
        }
        Ok(())
    }

    fn back_buffer(&self) -> Result<ID3D11Texture2D> {
        Ok(self.texture())
    }

    fn present(&self) -> Result<()> {
        Ok(())
    }
}

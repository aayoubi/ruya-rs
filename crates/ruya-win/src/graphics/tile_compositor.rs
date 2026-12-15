//! Scales the tiles' textures into one output picture (C#: `TileCompositor`). Like [`Compositor`]
//! it keeps a copy of the last picture shown Live, which a Covered placeholder (Blurred) may draw
//! from; nothing else updates it.
//!
//! [`Compositor`]: super::Compositor

use std::sync::{Arc, Mutex, MutexGuard};

use ruya_core::geometry::{Arrangement, RectI, SizeI, TileLayout};
use ruya_core::presentation::{PresentationState, SpotlightFx, TiledOverlays};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_SHADER_RESOURCE, D3D11_USAGE_DEFAULT, ID3D11Texture2D};
use windows::core::Result;
use windows_numerics::Matrix3x2;

use super::compositor::{IDENTITY, apply, color, draw_spotlight, draw_view, rect, view_transform};
use super::gpu::{BitmapUse, Contexts, Gpu, bitmap, texture_desc, texture_size};
use super::placeholder::{Placeholder, SolidPlaceholder};
use crate::output::TileTarget;

/// #1E1E1E, between and around the cells.
const NEUTRAL: [f32; 4] = [0x1E as f32 / 255.0, 0x1E as f32 / 255.0, 0x1E as f32 / 255.0, 1.0];

struct State {
    placeholder: Box<dyn Placeholder>,
    background: Box<dyn Placeholder>,
    retained: Option<(ID3D11Texture2D, SizeI)>,
    scratch: Option<(ID3D11Texture2D, SizeI)>,
    /// The layout last drawn Live (`None` inside: the grid) and the tiles it indexes. Kept outside
    /// Live, so Frozen shows each window where it last was live even when the tiles change.
    live_layout: Option<(Option<Arrangement>, Vec<Arc<TileTarget>>)>,
}

pub struct TileCompositor {
    gpu: Arc<Gpu>,
    state: Mutex<State>,
}

// The D2D/D3D objects inside are only used under the device context lock.
unsafe impl Send for TileCompositor {}
unsafe impl Sync for TileCompositor {}

fn picture(gpu: &Gpu, slot: &mut Option<(ID3D11Texture2D, SizeI)>, size: SizeI) -> Result<ID3D11Texture2D> {
    if let Some((t, s)) = slot
        && *s == size
    {
        return Ok(t.clone());
    }
    let desc =
        texture_desc(size.width.max(1) as u32, size.height.max(1) as u32, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0);
    let t = gpu.create_texture(&desc, None)?;
    *slot = Some((t.clone(), size));
    Ok(t)
}

impl TileCompositor {
    pub fn new(gpu: Arc<Gpu>) -> Self {
        let neutral = SolidPlaceholder(NEUTRAL);
        Self {
            gpu,
            state: Mutex::new(State {
                placeholder: Box::new(SolidPlaceholder::BLACK),
                background: Box::new(neutral),
                retained: None,
                scratch: None,
                live_layout: None,
            }),
        }
    }

    fn st(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The Covered picture, and what an empty cell shows. Any thread.
    pub fn set_placeholder(&self, p: Box<dyn Placeholder>) {
        let _ctx = self.gpu.context();
        let old = std::mem::replace(&mut self.st().placeholder, p);
        drop(old);
    }

    /// What an arranged picture shows behind and between the windows. Any thread.
    pub fn set_background(&self, p: Box<dyn Placeholder>) {
        let _ctx = self.gpu.context();
        let old = std::mem::replace(&mut self.st().background, p);
        drop(old);
    }

    /// Renders the tiles (in cell order) into `target`. `ctx` is the locked device contexts.
    pub fn render(
        &self,
        ctx: &Contexts,
        target: &ID3D11Texture2D,
        state: PresentationState,
        tiles: &[Arc<TileTarget>],
        fx: &TiledOverlays,
    ) -> Result<()> {
        let (w, h) = texture_size(target);
        let size = SizeI::new(w as i32, h as i32);
        let live = state == PresentationState::Live;
        let covered = state == PresentationState::Covered;
        let mut st = self.st();
        if live {
            st.live_layout = Some((fx.arranged.clone(), tiles.to_vec()));
        }
        let (layout, layout_tiles) = match (&st.live_layout, live) {
            (Some((l, t)), false) => (l.clone(), t.clone()),
            _ => (fx.arranged.clone(), tiles.to_vec()),
        };
        let dc = &ctx.d2d;
        paint(dc, target, |dc| {
            if covered {
                cover(dc, &mut st, size)
            } else if let Some(a) = &layout {
                arranged(dc, &mut st, a, &layout_tiles, tiles)
            } else {
                grid(dc, &mut st, size, tiles)
            }
        })?;
        // The retained picture is taken before the audience-only effects: Blurred never shows them.
        if live {
            let retained = picture(&self.gpu, &mut st.retained, size)?;
            unsafe { ctx.CopyResource(&retained, target) };
        }
        if covered {
            return Ok(());
        }
        if layout.is_none() {
            if let Some(spot) = fx.spotlight_tile
                && fx.dim > 0.0
            {
                paint(dc, target, |dc| dim_others(dc, size, tiles.len(), spot, fx.dim))?;
            }
            return Ok(());
        }
        let mut view = IDENTITY;
        if let Some(z) = fx.zoom {
            let scratch = picture(&self.gpu, &mut st.scratch, size)?;
            unsafe { ctx.CopyResource(&scratch, target) };
            paint(dc, target, |dc| draw_view(dc, &scratch, z, size))?;
            view = view_transform(z, size);
        }
        if live && let Some(s) = fx.spotlight {
            let c = apply(&view, s.center);
            paint(dc, target, |dc| draw_spotlight(dc, size, SpotlightFx { center: ruya_core::geometry::Vec2::new(c.X, c.Y), ..s }))?;
        }
        Ok(())
    }
}

/// One D2D pass into `target`.
fn paint(dc: &ID2D1DeviceContext, target: &ID3D11Texture2D, f: impl FnOnce(&ID2D1DeviceContext) -> Result<()>) -> Result<()> {
    let bmp = bitmap(dc, target, BitmapUse::Target)?;
    unsafe {
        dc.SetTarget(&bmp);
        dc.BeginDraw();
    }
    let r = f(dc);
    let end = unsafe { dc.EndDraw(None, None) };
    unsafe {
        dc.SetTransform(&IDENTITY);
        dc.SetTarget(None::<&ID2D1Image>);
    }
    r.and(end)
}

fn cover(dc: &ID2D1DeviceContext, st: &mut State, size: SizeI) -> Result<()> {
    if !st.placeholder.wants_last_frame() || st.retained.is_none() {
        return st.placeholder.draw(dc, size, None);
    }
    // The retained picture only ever holds what the audience saw live.
    let last = bitmap(dc, &st.retained.as_ref().expect("checked").0, BitmapUse::Opaque)?;
    st.placeholder.draw(dc, size, Some(&last))
}

fn grid(dc: &ID2D1DeviceContext, st: &mut State, size: SizeI, tiles: &[Arc<TileTarget>]) -> Result<()> {
    unsafe { dc.Clear(Some(&color(NEUTRAL))) };
    if tiles.len() < 2 || tiles.len() > TileLayout::MAX_TILES {
        return Ok(());
    }
    let cells = TileLayout::cells(tiles.len(), size, TileLayout::GAP);
    for (tile, cell) in tiles.iter().zip(cells) {
        let drawn = tile.has_frame()
            && tile.read(|tex, tile_size| -> Result<bool> {
                if tile_size.is_empty() {
                    return Ok(false);
                }
                let dest = TileLayout::fit(tile_size, cell);
                let source = bitmap(dc, tex, BitmapUse::Opaque)?;
                let src = rect(0.0, 0.0, tile_size.width as f32, tile_size.height as f32);
                let to = rect(dest.x as f32, dest.y as f32, dest.width as f32, dest.height as f32);
                unsafe { dc.DrawBitmap(&source, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, Some(&src), None) };
                Ok(true)
            })?;
        if !drawn {
            cell_placeholder(dc, st, cell)?;
        }
    }
    Ok(())
}

/// As arranged: the background, then each window 1:1 at its place, back to front. `layout_tiles`
/// are the tiles `a` indexes; only those still shown (`current`) are read (one that joined while
/// Frozen was never seen live).
fn arranged(
    dc: &ID2D1DeviceContext,
    st: &mut State,
    a: &Arrangement,
    layout_tiles: &[Arc<TileTarget>],
    current: &[Arc<TileTarget>],
) -> Result<()> {
    st.background.draw(dc, a.canvas, None)?;
    for &i in &a.back_to_front {
        let (Some(tile), Some(&place)) = (layout_tiles.get(i), a.placed.get(i)) else { continue };
        if !current.iter().any(|t| Arc::ptr_eq(t, tile)) {
            continue;
        }
        let drawn = tile.has_frame()
            && tile.read(|tex, tile_size| -> Result<bool> {
                if tile_size.is_empty() {
                    return Ok(false);
                }
                let source = bitmap(dc, tex, BitmapUse::Opaque)?;
                let src = rect(0.0, 0.0, tile_size.width as f32, tile_size.height as f32);
                let to = rect(place.x as f32, place.y as f32, tile_size.width as f32, tile_size.height as f32);
                // 1:1, so nearest neighbour keeps text exactly as on screen.
                unsafe { dc.DrawBitmap(&source, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&src), None) };
                Ok(true)
            })?;
        if !drawn {
            cell_placeholder(dc, st, place)?;
        }
    }
    Ok(())
}

fn dim_others(dc: &ID2D1DeviceContext, size: SizeI, count: usize, spot: usize, dim: f32) -> Result<()> {
    if !(2..=TileLayout::MAX_TILES).contains(&count) {
        return Ok(());
    }
    let brush = unsafe { dc.CreateSolidColorBrush(&color([0.0, 0.0, 0.0, dim]), None)? };
    for (i, c) in TileLayout::cells(count, size, TileLayout::GAP).into_iter().enumerate() {
        if i != spot {
            unsafe { dc.FillRectangle(&rect(c.x as f32, c.y as f32, c.width as f32, c.height as f32), &brush) };
        }
    }
    Ok(())
}

fn cell_placeholder(dc: &ID2D1DeviceContext, st: &mut State, cell: RectI) -> Result<()> {
    unsafe {
        dc.PushAxisAlignedClip(&rect(cell.x as f32, cell.y as f32, cell.width as f32, cell.height as f32), D2D1_ANTIALIAS_MODE_ALIASED);
        dc.SetTransform(&Matrix3x2 { M31: cell.x as f32, M32: cell.y as f32, ..IDENTITY });
    }
    let r = st.placeholder.draw(dc, cell.size(), None);
    unsafe {
        dc.SetTransform(&IDENTITY);
        dc.PopAxisAlignedClip();
    }
    r
}

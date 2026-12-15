//! The draw-mode pointer (C#: `PenCursor`): a pen pointing down-left whose round nib is filled
//! with the ink colour, so the presenter sees what the next stroke will be. Hotspot at the nib.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject, GetDC, ReleaseDC,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HCURSOR, ICONINFO};

const OUTLINE: [u8; 3] = [0x20, 0x20, 0x24];
const HALO: [u8; 3] = [0xFF, 0xFF, 0xFF];
const BODY: [u8; 3] = [0xF4, 0xF4, 0xF6];

/// The pixel at the centre of the nib disc (top-down pixel coordinates).
pub fn tip_centre(size: i32) -> (i32, i32) {
    let off = (size as f64 / 6.0 / 2f64.sqrt()).floor() as i32;
    (1 + off, size - 2 - off)
}

fn segment(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let (vx, vy) = (bx - ax, by - ay);
    let t = (((px - ax) * vx + (py - ay) * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
    let (ex, ey) = (ax + t * vx - px, ay + t * vy - py);
    (ex * ex + ey * ey).sqrt()
}

/// Top-down BGRA pixels, straight alpha. `ink` is `[r, g, b]`.
pub fn render(ink: [u8; 3], size: i32) -> Vec<u8> {
    let (tx, ty) = tip_centre(size);
    let (cx, cy, nib) = (tx as f64 + 0.5, ty as f64 + 0.5, size as f64 / 6.0);
    let edge = (size as f64 / 32.0).max(1.0);
    let (dx, dy) = (0.5f64.sqrt(), -(0.5f64.sqrt()));
    let (ax, ay) = (cx + dx * nib * 0.9, cy + dy * nib * 0.9);
    let (bx, by) = (size as f64 - 1.0 - size as f64 * 0.12, size as f64 * 0.12 + 1.0);
    let shaft = size as f64 * 0.11;
    let mut px = vec![0u8; (size * size * 4) as usize];
    const N: i32 = 4; // 4×4 samples per pixel
    for y in 0..size {
        for x in 0..size {
            let (mut r, mut g, mut b, mut a) = (0.0, 0.0, 0.0, 0.0);
            for sy in 0..N {
                for sx in 0..N {
                    let qx = x as f64 + (sx as f64 + 0.5) / N as f64;
                    let qy = y as f64 + (sy as f64 + 0.5) / N as f64;
                    let d_nib = ((qx - cx).powi(2) + (qy - cy).powi(2)).sqrt();
                    let d_shaft = segment(qx, qy, ax, ay, bx, by);
                    let c = if d_nib <= nib - edge {
                        ink
                    } else if d_nib <= nib {
                        OUTLINE
                    } else if d_shaft <= shaft - edge {
                        BODY
                    } else if d_shaft <= shaft {
                        OUTLINE
                    } else if d_nib <= nib + edge || d_shaft <= shaft + edge {
                        HALO // readable on dark grounds too
                    } else {
                        continue;
                    };
                    r += c[0] as f64;
                    g += c[1] as f64;
                    b += c[2] as f64;
                    a += 1.0;
                }
            }
            if a == 0.0 {
                continue;
            }
            let i = ((y * size + x) * 4) as usize;
            px[i] = (b / a).round() as u8;
            px[i + 1] = (g / a).round() as u8;
            px[i + 2] = (r / a).round() as u8;
            px[i + 3] = (255.0 * a / (N * N) as f64).round() as u8;
        }
    }
    px
}

thread_local! {
    static CACHE: RefCell<HashMap<(u32, i32), HCURSOR>> = RefCell::new(HashMap::new());
}

/// The pen pointer for `ink` (`0xRRGGBB`) at a DPI scale; cached for the thread's life.
pub fn pen_cursor(ink: u32, scale: f32) -> Option<HCURSOR> {
    let size = ((32.0 * scale).round() as i32).clamp(32, 128);
    if let Some(c) = CACHE.with_borrow(|m| m.get(&(ink, size)).copied()) {
        return Some(c);
    }
    let rgb = [(ink >> 16) as u8, (ink >> 8) as u8, ink as u8];
    let pixels = render(rgb, size);
    let cursor = unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let screen = GetDC(None);
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        ReleaseDC(None, screen);
        let color = color.ok()?;
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
        let mask = CreateBitmap(size, size, 1, 1, None); // unused: alpha decides
        let (hx, hy) = (1, size - 2);
        let icon = ICONINFO { fIcon: false.into(), xHotspot: hx as u32, yHotspot: hy as u32, hbmMask: mask, hbmColor: color };
        let c = CreateIconIndirect(&icon);
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        HCURSOR(c.ok()?.0)
    };
    CACHE.with_borrow_mut(|m| m.insert((ink, size), cursor));
    Some(cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "desktop: Windows-only crate, run with make test-desktop"]
    fn the_nib_carries_the_ink_and_the_corner_is_clear() {
        let size = 32;
        let px = render([0xFF, 0x3B, 0x30], size);
        let (x, y) = tip_centre(size);
        let i = ((y * size + x) * 4) as usize;
        assert_eq!(&px[i..i + 4], &[0x30, 0x3B, 0xFF, 0xFF]);
        assert_eq!(px[3], 0, "top-left corner transparent");
        assert_eq!(px[((size * size - 1) * 4 + 3) as usize], 0, "bottom-right corner transparent");
    }

    #[test]
    #[ignore = "desktop: makes a GDI cursor"]
    fn a_cursor_is_made_and_cached() {
        let a = pen_cursor(0xFF3B30, 1.0).expect("cursor");
        assert_eq!(pen_cursor(0xFF3B30, 1.0), Some(a));
        assert_ne!(pen_cursor(0x2D7FF9, 1.0), Some(a));
    }
}

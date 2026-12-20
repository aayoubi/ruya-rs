//! Scene thumbnails (Rust only): the audience preview when the scene was saved, as a small PNG
//! beside the settings file, named by the scene's target (`Scene::thumbnail_key`).

use std::path::Path;
use std::sync::Arc;

use gpui_kit::RenderImage;
use image::imageops::{self, FilterType};
use image::{Frame, RgbaImage};
use ruya_win::output::PreviewFrame;

/// The largest thumbnail, pixels.
pub const MAX: (u32, u32) = (160, 90);

/// Writes the preview, scaled down to fit [`MAX`], as a PNG.
pub fn write(path: &Path, f: &PreviewFrame) -> Result<(), String> {
    let mut rgba = Vec::with_capacity(f.width as usize * f.height as usize * 4);
    for row in f.bgra.chunks(f.stride).take(f.height as usize) {
        for px in row[..f.width as usize * 4].as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    let full = RgbaImage::from_raw(f.width, f.height, rgba).ok_or("preview buffer size")?;
    let scale = (MAX.0 as f32 / f.width as f32).min(MAX.1 as f32 / f.height as f32).min(1.0);
    let (w, h) = (((f.width as f32 * scale).round() as u32).max(1), ((f.height as f32 * scale).round() as u32).max(1));
    let small = imageops::resize(&full, w, h, FilterType::Triangle);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    small.save(path).map_err(|e| e.to_string())
}

/// Removes thumbnails whose file name is not in `keep` (their scenes were removed or replaced).
pub fn prune(dir: &Path, keep: &[String]) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.ends_with(".png") && !keep.contains(&name) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The thumbnail as an image GPUI can paint (BGRA), or None when there is none.
pub fn load(path: &Path) -> Option<Arc<RenderImage>> {
    let mut img = image::open(path).ok()?.to_rgba8();
    for px in img.pixels_mut() {
        px.0.swap(0, 2); // GPUI paints BGRA
    }
    Some(Arc::new(RenderImage::new(vec![Frame::new(img)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thumbnail_is_scaled_down_written_and_read_back() {
        let dir = std::env::temp_dir().join(format!("ruya-thumbs-{}", std::process::id()));
        let path = dir.join("a.png");
        // 320×180 BGRA, a stride with padding, all one colour (B 0x10, G 0x20, R 0x30).
        let (w, h, stride) = (320u32, 180u32, 320 * 4 + 16);
        let bgra = (0..h).flat_map(|_| (0..stride).map(|i| if i < 320 * 4 { [0x10, 0x20, 0x30, 0xFF][i % 4] } else { 0 })).collect();
        write(&path, &PreviewFrame { width: w, height: h, stride, bgra }).unwrap();
        let back = image::open(&path).unwrap().to_rgba8();
        assert_eq!(back.dimensions(), MAX);
        assert_eq!(back.get_pixel(5, 5).0, [0x30, 0x20, 0x10, 255]);
        assert!(load(&path).is_some());
        std::fs::write(dir.join("old.png"), b"x").unwrap();
        prune(&dir, &["a.png".to_string()]);
        assert!(path.exists() && !dir.join("old.png").exists());
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }
}

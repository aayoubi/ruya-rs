//! One picture of a window through Windows Graphics Capture: what a meeting app would see. For
//! looking at Ruya's own UI (`ruya-cli --snapshot`, `Ruya.exe --render-ui`). A window excluded
//! from capture comes out black: turn the exclusion off first.

use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;

use super::{FrameSource, WgcFrameSource, item_for_window};
use crate::graphics::Gpu;
use crate::graphics::gpu::texture_size;

/// A picture: `width` × `height` RGBA pixels, row by row (straight from BGRA: alpha as captured).
pub struct Snapshot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The window's next frame, within `timeout`. A window that presents only when it changes (GPUI's)
/// gives no frame until it presents again: `nudge` asks it to, every 100 ms until one arrives.
pub fn window(gpu: &Arc<Gpu>, h: HWND, timeout: Duration, nudge: &dyn Fn()) -> Result<Snapshot, String> {
    let item = item_for_window(h).map_err(|e| e.message().to_string())?;
    let src = WgcFrameSource::new(gpu.clone(), item, false).map_err(|e| e.message().to_string())?;
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let g = gpu.clone();
    src.set_frame_sink(Some(Arc::new(move |f| {
        let (w, hh) = (f.content_size.width as u32, f.content_size.height as u32);
        let sent = g.read_all(&f.texture).map(|px| (w, hh, texture_size(&f.texture).0, px)).map_err(|e| e.message().to_string());
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(sent);
    })));
    src.start().map_err(|e| e.message().to_string())?;
    let end = Instant::now() + timeout;
    let got = loop {
        nudge();
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(got) => break got,
            Err(_) if Instant::now() < end => {}
            Err(_) => return Err("no frame".to_string()),
        }
    };
    let (w, hh, stride, px) = got.map_err(|e| format!("readback: {e}"))?;
    let mut rgba = Vec::with_capacity((w * hh * 4) as usize);
    for y in 0..hh {
        for x in 0..w {
            let p = px[(y * stride + x) as usize]; // 0xAARRGGBB
            rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]);
        }
    }
    Ok(Snapshot { width: w, height: hh, rgba })
}

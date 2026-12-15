//! Spike S12: the remaining WinRT/D2D paths of the compositor, from Rust.
//!
//! - Video placeholder (C#: `VideoPlaceholder`): MediaPlayer in frame-server mode, muted, looping,
//!   copying each frame into our D3D11 texture (`CopyFrameToVideoSurface`).
//! - Direct2D on the shared D3D11 device: a Gaussian blur effect (redaction blur) and a
//!   letterboxed bitmap draw, into a texture, read back.
//!
//! Run:  s12-video-d2d.exe --auto [video.mp4]
//!       (default video: Windows' own OOBE intro clip)
//! Log: %TEMP%\ruya-spikes\s12-video-d2d.log (and stdout).

#[path = "../../s9-capture/src/gpu.rs"]
mod gpu;

use std::io::Write as _;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Foundation::{TypedEventHandler, Uri};
use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
use windows::Media::Core::MediaSource;
use windows::Media::Playback::MediaPlayer;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{HSTRING, Interface, Result};

use gpu::Gpu;

const DEFAULT_VIDEO: &str = r"C:\Windows\SystemApps\Microsoft.Windows.CloudExperienceHost_cw5n1h2txyewy\media\oobe-intro.mp4";

fn log(msg: impl AsRef<str>) {
    let msg = msg.as_ref();
    println!("{msg}");
    let dir = std::env::temp_dir().join("ruya-spikes");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("s12-video-d2d.log")) {
        let _ = writeln!(f, "{msg}");
    }
}

fn texture(gpu: &Gpu, w: u32, h: u32, init: Option<&[u32]>) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let data = init.map(|p| D3D11_SUBRESOURCE_DATA { pSysMem: p.as_ptr() as *const _, SysMemPitch: w * 4, SysMemSlicePitch: 0 });
    let mut t = None;
    unsafe { gpu.device.CreateTexture2D(&desc, data.as_ref().map(|d| d as *const _), Some(&mut t))? };
    Ok(t.unwrap())
}

/// The WinRT surface MediaPlayer writes into, over our texture.
fn winrt_surface(t: &ID3D11Texture2D) -> Result<IDirect3DSurface> {
    let dxgi: IDXGISurface = t.cast()?;
    unsafe { CreateDirect3D11SurfaceFromDXGISurface(&dxgi)? }.cast()
}

struct D2d {
    dc: ID2D1DeviceContext,
}

impl D2d {
    fn new(gpu: &Gpu) -> Result<Self> {
        let factory: ID2D1Factory1 = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)? };
        let dxgi: IDXGIDevice = gpu.device.cast()?;
        let device = unsafe { factory.CreateDevice(&dxgi)? };
        let dc = unsafe { device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)? };
        Ok(Self { dc })
    }

    fn bitmap(&self, t: &ID3D11Texture2D, target: bool) -> Result<ID2D1Bitmap1> {
        let surface: IDXGISurface = t.cast()?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: if target { D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW } else { D2D1_BITMAP_OPTIONS_NONE },
            ..Default::default()
        };
        unsafe { self.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props)) }
    }
}

/// The frame-server target: our texture and its WinRT surface. D3D11 resources are free-threaded,
/// and the context they're used with is behind `Gpu::context`.
struct Target(ID3D11Texture2D, IDirect3DSurface);
unsafe impl Send for Target {}

fn rgb(p: [u8; 4]) -> u32 {
    ((p[2] as u32) << 16) | ((p[1] as u32) << 8) | p[0] as u32
}

fn main() {
    let _ = std::env::args().any(|a| a == "--auto");
    let video = std::env::args().skip(1).find(|a| !a.starts_with("--")).unwrap_or(DEFAULT_VIDEO.into());
    log(format!("--- s12-video-d2d start: {video}"));
    let mut fails = Vec::<String>::new();
    let mut check = |ok: bool, what: String| {
        log(format!("{} {what}", if ok { "PASS" } else { "FAIL" }));
        if !ok {
            fails.push(what);
        }
    };
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let gpu = Arc::new(Gpu::new().expect("D3D11"));
    let d2d = D2d::new(&gpu).expect("D2D on the D3D11 device");

    // ---- Direct2D: Gaussian blur of a hard black|white edge.
    let (w, h) = (256u32, 64u32);
    let pixels: Vec<u32> = (0..w * h).map(|i| if i % w < w / 2 { 0xFF00_0000 } else { 0xFFFF_FFFF }).collect();
    let src = texture(&gpu, w, h, Some(&pixels)).unwrap();
    let dst = texture(&gpu, w, h, None).unwrap();
    {
        let _ctx = gpu.context.lock().unwrap(); // D2D uses the immediate context too
        unsafe {
            let src_bmp = d2d.bitmap(&src, false).unwrap();
            let dst_bmp = d2d.bitmap(&dst, true).unwrap();
            let blur = d2d.dc.CreateEffect(&CLSID_D2D1GaussianBlur).unwrap();
            blur.SetInput(0, &src_bmp, true);
            let sd: f32 = 8.0;
            blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sd.to_le_bytes()).unwrap();
            let border = D2D1_BORDER_MODE_HARD.0 as u32;
            blur.SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &border.to_le_bytes()).unwrap();
            d2d.dc.SetTarget(&dst_bmp);
            d2d.dc.BeginDraw();
            d2d.dc.Clear(Some(&D2D1_COLOR_F { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }));
            d2d.dc.DrawImage(&blur.GetOutput().unwrap(), None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            d2d.dc.EndDraw(None, None).unwrap();
            d2d.dc.SetTarget(None);
        }
    }
    let edge = rgb(gpu.read_pixel(&dst, w / 2, h / 2).unwrap());
    let far_l = rgb(gpu.read_pixel(&dst, 8, h / 2).unwrap());
    let far_r = rgb(gpu.read_pixel(&dst, w - 8, h / 2).unwrap());
    log(format!("blur: left {far_l:06X}, edge {edge:06X}, right {far_r:06X}"));
    let grey = |c: u32| (c >> 16) as i32;
    check(far_l < 0x101010 && far_r > 0xF0F0F0, "D2D draws into our D3D11 texture (far from the edge unchanged)".into());
    check((60..=200).contains(&grey(edge)), format!("Gaussian blur softens the edge (grey {:#X})", grey(edge)));

    // ---- MediaPlayer frame server → our texture.
    let frames = Arc::new(AtomicU32::new(0));
    let target: Arc<Mutex<Option<Target>>> = Arc::new(Mutex::new(None));
    let player = MediaPlayer::new().unwrap();
    player.SetIsVideoFrameServerEnabled(true).unwrap();
    player.SetIsLoopingEnabled(true).unwrap();
    player.SetIsMuted(true).unwrap();
    player.SetAutoPlay(true).unwrap();
    let path = std::path::Path::new(&video);
    check(path.exists(), format!("video file present: {video}"));
    let uri = Uri::CreateUri(&HSTRING::from(format!("file:///{}", video.replace('\\', "/")))).unwrap();
    player.SetSource(&MediaSource::CreateFromUri(&uri).unwrap()).unwrap();
    let (gpu2, frames2, target2) = (gpu.clone(), frames.clone(), target.clone());
    let started = Instant::now();
    let first_ms = Arc::new(AtomicU32::new(0));
    let first2 = first_ms.clone();
    player
        .VideoFrameAvailable(&TypedEventHandler::new(move |sender: windows_core::Ref<MediaPlayer>, _| {
            let Some(p) = sender.as_ref() else { return Ok(()) };
            let s = p.PlaybackSession()?;
            let (vw, vh) = (s.NaturalVideoWidth()?, s.NaturalVideoHeight()?);
            if vw == 0 || vh == 0 {
                return Ok(());
            }
            let _ctx = gpu2.context.lock().unwrap();
            let mut t = target2.lock().unwrap();
            if t.is_none() {
                let tex = texture(&gpu2, vw, vh, None)?;
                let surf = winrt_surface(&tex)?;
                *t = Some(Target(tex, surf));
                log(format!("video {vw}x{vh}"));
            }
            p.CopyFrameToVideoSurface(&t.as_ref().unwrap().1)?;
            if frames2.fetch_add(1, Ordering::SeqCst) == 0 {
                first2.store(started.elapsed().as_millis() as u32, Ordering::SeqCst);
            }
            Ok(())
        }))
        .unwrap();

    // Sample the frame's centre and a corner over time.
    let mut over_time = std::collections::BTreeSet::new();
    for _ in 0..16 {
        std::thread::sleep(Duration::from_millis(250));
        let tex = target.lock().unwrap().as_ref().map(|t| t.0.clone());
        if let Some(tex) = tex {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            unsafe { tex.GetDesc(&mut d) };
            for (x, y) in [(d.Width / 2, d.Height / 2), (d.Width / 5, d.Height / 3), (d.Width * 4 / 5, d.Height * 2 / 3)] {
                over_time.insert(rgb(gpu.read_pixel(&tex, x, y).unwrap()));
            }
        }
    }
    log(format!("colours seen over 4 s: {:06X?}", over_time.iter().take(12).collect::<Vec<_>>()));
    check(over_time.len() > 3, format!("video frames have changing picture content ({} distinct colours)", over_time.len()));
    let n = frames.load(Ordering::SeqCst);
    log(format!("frames in 4 s: {n}, first after {} ms", first_ms.load(Ordering::SeqCst)));
    check(n >= 40, format!("frame server delivers frames ({n} in 4 s)"));
    // The clip is not one flat colour: sample a 5×5 grid of the current frame.
    let tex = target.lock().unwrap().as_ref().map(|t| t.0.clone());
    if let Some(tex) = tex {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe { tex.GetDesc(&mut d) };
        let mut seen = std::collections::HashSet::new();
        for iy in 1..6 {
            for ix in 1..6 {
                seen.insert(rgb(gpu.read_pixel(&tex, d.Width * ix / 6, d.Height * iy / 6).unwrap()) >> 4);
            }
        }
        log(format!("grid samples (>>4): {:05X?}", seen.iter().take(8).collect::<Vec<_>>()));

        // Letterboxed draw of the video frame into a 16:9 → 4:3 target with D2D.
        let out = texture(&gpu, 640, 480, None).unwrap();
        {
            let _ctx = gpu.context.lock().unwrap();
            unsafe {
                let bmp = d2d.bitmap(&tex, false).unwrap();
                let ob = d2d.bitmap(&out, true).unwrap();
                d2d.dc.SetTarget(&ob);
                d2d.dc.BeginDraw();
                d2d.dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
                let scale = (640.0 / d.Width as f32).min(480.0 / d.Height as f32);
                let (fw, fh) = (d.Width as f32 * scale, d.Height as f32 * scale);
                let r = D2D_RECT_F { left: (640.0 - fw) / 2.0, top: (480.0 - fh) / 2.0, right: (640.0 + fw) / 2.0, bottom: (480.0 + fh) / 2.0 };
                d2d.dc.DrawBitmap(&bmp, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                d2d.dc.EndDraw(None, None).unwrap();
                d2d.dc.SetTarget(None);
                log(format!("letterbox: {:.0}x{:.0} at y {:.0}", fw, fh, r.top));
            }
        }
        let bar = rgb(gpu.read_pixel(&out, 320, 2).unwrap());
        check(d.Width * 3 == d.Height * 4 || bar == 0, format!("letterbox bars stay black ({bar:06X})"));
    }

    player.Pause().ok();
    player.Close().ok();
    log(if fails.is_empty() { "RESULT: ALL PASS".to_string() } else { format!("RESULT: {} FAIL", fails.len()) });
    std::process::exit(if fails.is_empty() { 0 } else { 1 });
}

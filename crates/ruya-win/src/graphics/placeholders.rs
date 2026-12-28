//! The Covered backgrounds (C#: `PlaceholderFactory`, `MessagePlaceholders`, `ImagePlaceholder`,
//! `VideoPlaceholder`): a calm gradient, the last live frame blurred, four animated scenes, a still
//! image and a looping muted video, most with a short message.

use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ruya_core::geometry::SizeI;
use ruya_core::settings::{PlaceholderKind, PlaceholderSettings};
use windows::Foundation::{TypedEventHandler, Uri};
use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
use windows::Media::Core::MediaSource;
use windows::Media::Playback::MediaPlayer;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface;
use windows::core::{HSTRING, Interface, Result, w};
use windows_numerics::Vector2;

use super::gpu::{BitmapUse, Gpu, bitmap, texture_size};
use super::placeholder::{FrameReady, Placeholder, SolidPlaceholder};

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
/// #1E1E1E, the tiler's background.
const NEUTRAL: [f32; 4] = [0x1E as f32 / 255.0, 0x1E as f32 / 255.0, 0x1E as f32 / 255.0, 1.0];

/// The configured placeholder; on any problem black, and a message saying why.
pub fn create(gpu: &Arc<Gpu>, s: &PlaceholderSettings) -> (Box<dyn Placeholder>, Option<String>) {
    create_at(gpu, s, None)
}

/// [`create`], with the animated kinds frozen at `clock` seconds when given (tests).
pub fn create_at(gpu: &Arc<Gpu>, s: &PlaceholderSettings, clock: Option<f64>) -> (Box<dyn Placeholder>, Option<String>) {
    let msg = s.message.clone();
    let animated = |scene| -> Box<dyn Placeholder> {
        let mut a = Animated::new(msg.clone(), scene);
        a.clock = clock;
        Box::new(a)
    };
    let file = s.path.as_deref().filter(|p| !p.trim().is_empty() && std::path::Path::new(p).exists());
    match s.kind {
        PlaceholderKind::Paused => (animated(Scene::Pause), None),
        PlaceholderKind::Aurora => (animated(Scene::Aurora), None),
        PlaceholderKind::Constellation => (animated(Scene::Constellation), None),
        PlaceholderKind::Ripples => (animated(Scene::Ripples), None),
        PlaceholderKind::Gradient => (Box::new(Gradient(msg)), None),
        PlaceholderKind::Blurred => (Box::new(Blurred(msg)), None),
        PlaceholderKind::White => (Box::new(SolidPlaceholder([1.0; 4])), None),
        PlaceholderKind::Black => (Box::new(SolidPlaceholder(BLACK)), None),
        PlaceholderKind::Image | PlaceholderKind::Video if file.is_none() => {
            (Box::new(SolidPlaceholder(BLACK)), Some(format!("Placeholder file not found: {}", s.path.as_deref().unwrap_or(""))))
        }
        PlaceholderKind::Image => {
            let path = file.expect("checked");
            match ImagePlaceholder::new(gpu, path) {
                Ok(p) => (Box::new(p), None),
                Err(e) => (Box::new(SolidPlaceholder(BLACK)), Some(format!("Could not open image {path}: {}", e.message()))),
            }
        }
        PlaceholderKind::Video => {
            let path = file.expect("checked");
            match VideoPlaceholder::new(gpu.clone(), path) {
                Ok(p) => (Box::new(p), None),
                Err(e) => (Box::new(SolidPlaceholder(BLACK)), Some(format!("Could not open video {path}: {}", e.message()))),
            }
        }
    }
}

/// The background of an arranged share, behind the windows: the placeholder without its message
/// (half-covered text looks broken). Blurred has no single last frame there: #1E1E1E.
pub fn create_background(gpu: &Arc<Gpu>, s: &PlaceholderSettings) -> (Box<dyn Placeholder>, Option<String>) {
    create_background_at(gpu, s, None)
}

/// [`create_background`] with a fixed animation time (tests).
pub fn create_background_at(gpu: &Arc<Gpu>, s: &PlaceholderSettings, clock: Option<f64>) -> (Box<dyn Placeholder>, Option<String>) {
    if s.kind == PlaceholderKind::Blurred {
        return (Box::new(SolidPlaceholder(NEUTRAL)), None);
    }
    create_at(gpu, &PlaceholderSettings { message: String::new(), ..s.clone() }, clock)
}

// ---- drawing helpers ----

fn color([r, g, b, a]: [f32; 4]) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn rgba(hex: u32, a: f32) -> [f32; 4] {
    [((hex >> 16) & 0xFF) as f32 / 255.0, ((hex >> 8) & 0xFF) as f32 / 255.0, (hex & 0xFF) as f32 / 255.0, a]
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

fn full(size: SizeI) -> D2D_RECT_F {
    rect(0.0, 0.0, size.width as f32, size.height as f32)
}

fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn ellipse(c: Vector2, r: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE { point: c, radiusX: r, radiusY: r }
}

/// Where `content` sits in `size`, scaled to fit and centred (bars on the sides or top and bottom).
fn letterbox(content: (f32, f32), size: SizeI) -> D2D_RECT_F {
    let (w, h) = (size.width as f32, size.height as f32);
    let scale = (w / content.0).min(h / content.1);
    let (fw, fh) = (content.0 * scale, content.1 * scale);
    rect((w - fw) / 2.0, (h - fh) / 2.0, fw, fh)
}

unsafe fn stops(dc: &ID2D1DeviceContext, s: &[([f32; 4], f32)]) -> Result<ID2D1GradientStopCollection1> {
    let stops: Vec<D2D1_GRADIENT_STOP> = s.iter().map(|(c, p)| D2D1_GRADIENT_STOP { position: *p, color: color(*c) }).collect();
    unsafe {
        dc.CreateGradientStopCollection(
            &stops,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_BUFFER_PRECISION_8BPC_UNORM,
            D2D1_EXTEND_MODE_CLAMP,
            D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT,
        )
    }
}

unsafe fn radial(dc: &ID2D1DeviceContext, center: Vector2, rx: f32, ry: f32, c: [f32; 4]) -> Result<ID2D1RadialGradientBrush> {
    unsafe {
        let collection = stops(dc, &[(c, 0.0), ([c[0], c[1], c[2], 0.0], 1.0)])?;
        let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center, gradientOriginOffset: v2(0.0, 0.0), radiusX: rx, radiusY: ry };
        dc.CreateRadialGradientBrush(&props, None, &collection)
    }
}

/// A hidden app's name, centred in its gray zone.
pub(crate) fn draw_label(dc: &ID2D1DeviceContext, area: D2D_RECT_F, text: &str, em: f32) -> Result<()> {
    MessageText::draw_in(dc, area, text, em, DWRITE_FONT_WEIGHT_SEMI_BOLD, 0.85)
}

/// Centred message text for the Covered backgrounds (C#: `MessageText`).
struct MessageText;

impl MessageText {
    fn em_for(size: SizeI) -> f32 {
        (size.height as f32 * 0.07).clamp(14.0, 56.0)
    }

    fn draw(dc: &ID2D1DeviceContext, size: SizeI, message: &str) -> Result<()> {
        let (w, h) = (size.width as f32, size.height as f32);
        Self::draw_in(dc, rect(w * 0.08, 0.0, w * 0.84, h), message, Self::em_for(size), DWRITE_FONT_WEIGHT_SEMI_BOLD, 0.92)
    }

    fn draw_in(dc: &ID2D1DeviceContext, area: D2D_RECT_F, message: &str, em: f32, weight: DWRITE_FONT_WEIGHT, opacity: f32) -> Result<()> {
        if message.trim().is_empty() {
            return Ok(());
        }
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = factory.CreateTextFormat(
                w!("Segoe UI"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                em,
                w!("en-us"),
            )?;
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let brush = dc.CreateSolidColorBrush(&color([1.0, 1.0, 1.0, opacity]), None)?;
            let text: Vec<u16> = message.encode_utf16().collect();
            dc.DrawText(&text, &format, &area, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
        Ok(())
    }
}

// ---- gradient and blurred ----

/// A calm dark gradient with a short message.
struct Gradient(String);

impl Gradient {
    fn paint(dc: &ID2D1DeviceContext, size: SizeI, message: &str) -> Result<()> {
        let (w, h) = (size.width as f32, size.height as f32);
        unsafe {
            let top = rgba(0x1B1F3B, 1.0); // deep indigo
            let bottom = rgba(0x3B1D4E, 1.0); // plum
            let collection = stops(dc, &[(top, 0.0), (bottom, 1.0)])?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: v2(0.0, 0.0), endPoint: v2(w, h) };
            let linear = dc.CreateLinearGradientBrush(&props, None, &collection)?;
            dc.FillRectangle(&full(size), &linear);
            let glow = radial(dc, v2(w * 0.3, h * 0.25), w * 0.6, h * 0.7, rgba(0x6E5BFF, 0.22))?;
            dc.FillRectangle(&full(size), &glow);
        }
        MessageText::draw(dc, size, message)
    }
}

impl Placeholder for Gradient {
    fn draw(&mut self, dc: &ID2D1DeviceContext, size: SizeI, _last: Option<&ID2D1Bitmap1>) -> Result<()> {
        Gradient::paint(dc, size, &self.0)
    }
}

/// The last frame the audience saw live, heavily blurred and dimmed, with the message; the
/// gradient until something has been shown live.
struct Blurred(String);

impl Placeholder for Blurred {
    fn wants_last_frame(&self) -> bool {
        true
    }

    fn draw(&mut self, dc: &ID2D1DeviceContext, size: SizeI, last: Option<&ID2D1Bitmap1>) -> Result<()> {
        let Some(last) = last else { return Gradient::paint(dc, size, &self.0) };
        unsafe {
            let blur = dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
            blur.SetInput(0, last, true);
            let sd = size.width.max(size.height) as f32 / 40.0;
            blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sd.to_le_bytes())?;
            let hard = D2D1_BORDER_MODE_HARD.0 as u32;
            blur.SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &hard.to_le_bytes())?;
            dc.Clear(Some(&color(BLACK)));
            dc.DrawImage(&blur.GetOutput()?, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            let dim = dc.CreateSolidColorBrush(&color([0.0, 0.0, 0.0, 0.35]), None)?;
            dc.FillRectangle(&full(size), &dim);
        }
        MessageText::draw(dc, size, &self.0)
    }
}

// ---- animated ----

/// Asks for redraws (~30 fps) only while the placeholder is being drawn, so it costs nothing once
/// uncovered (C#: `AnimatedPlaceholder`).
#[derive(Default)]
struct Ticker {
    last_draw: Mutex<Option<Instant>>,
    ready: Mutex<Option<FrameReady>>,
    running: AtomicBool,
    stopped: AtomicBool,
}

const TICK: Duration = Duration::from_millis(33);
const IDLE: Duration = Duration::from_millis(300);

impl Ticker {
    fn drew(self: &Arc<Self>) {
        *self.last_draw.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        if self.stopped.load(Ordering::SeqCst) || self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("Ruya placeholder tick".into()).spawn(move || {
            loop {
                std::thread::sleep(TICK);
                let idle = me.last_draw.lock().unwrap_or_else(|e| e.into_inner()).is_none_or(|t| t.elapsed() > IDLE);
                if idle || me.stopped.load(Ordering::SeqCst) {
                    me.running.store(false, Ordering::SeqCst);
                    return;
                }
                let ready = me.ready.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some(r) = ready {
                    r();
                }
            }
        });
        if spawned.is_err() {
            self.running.store(false, Ordering::SeqCst);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Scene {
    Pause,
    Aurora,
    Constellation,
    Ripples,
}

struct Animated {
    message: String,
    scene: Scene,
    start: Instant,
    /// Animation time override (tests): seconds.
    clock: Option<f64>,
    ticker: Arc<Ticker>,
}

impl Animated {
    fn new(message: String, scene: Scene) -> Self {
        Self { message, scene, start: Instant::now(), clock: None, ticker: Arc::default() }
    }

    fn has_message(&self) -> bool {
        !self.message.trim().is_empty()
    }

    /// The message in a quieter style, centred on a line at `y`.
    fn caption(&self, dc: &ID2D1DeviceContext, size: SizeI, y: f32, em: f32) -> Result<()> {
        let w = size.width as f32;
        MessageText::draw_in(dc, rect(w * 0.08, y, w * 0.84, em * 2.0), &self.message, em, DWRITE_FONT_WEIGHT_NORMAL, 0.72)
    }

    /// Black, a pause sign that slowly breathes, a comet of light circling it, and the message.
    fn pause(&self, dc: &ID2D1DeviceContext, size: SizeI, t: f64) -> Result<()> {
        const DOTS: usize = 48;
        const REVOLUTIONS_PER_SECOND: f64 = 0.45;
        const BREATH_SECONDS: f64 = 2.8;
        let em = MessageText::em_for(size) * 0.6;
        let r = (size.width.min(size.height) as f32 * 0.15).clamp(18.0, 130.0);
        let c = v2(size.width as f32 / 2.0, size.height as f32 / 2.0 - if self.has_message() { em * 0.9 } else { 0.0 });
        unsafe {
            let brush = dc.CreateSolidColorBrush(&color([0.86, 0.86, 1.0, 1.0]), None)?; // soft lavender white
            // The comet: dots around the ring, brightest at the head, fading behind it.
            let head = (t * REVOLUTIONS_PER_SECOND) % 1.0;
            let dot = (r * 0.05).max(1.5);
            for i in 0..DOTS {
                let at = i as f64 / DOTS as f64;
                let behind = ((head - at) % 1.0 + 1.0) % 1.0;
                brush.SetOpacity((0.07 + 0.85 * (1.0 - behind).powi(3)) as f32);
                let a = at * 2.0 * PI - PI / 2.0;
                dc.FillEllipse(&ellipse(v2(c.X + a.cos() as f32 * r, c.Y + a.sin() as f32 * r), dot), &brush);
            }
            // The pause sign, breathing.
            brush.SetOpacity((0.55 + 0.35 * (0.5 + 0.5 * (t * 2.0 * PI / BREATH_SECONDS).sin())) as f32);
            let (bar_w, bar_h, gap) = (r * 0.18, r * 0.62, r * 0.18);
            let radius = bar_w / 2.0;
            for x in [c.X - gap / 2.0 - bar_w, c.X + gap / 2.0] {
                let rr = D2D1_ROUNDED_RECT { rect: rect(x, c.Y - bar_h / 2.0, bar_w, bar_h), radiusX: radius, radiusY: radius };
                dc.FillRoundedRectangle(&rr, &brush);
            }
        }
        if self.has_message() {
            self.caption(dc, size, c.Y + r + em * 0.6, em)?;
        }
        Ok(())
    }

    /// Soft coloured glows drifting slowly over black, like northern lights, with the message.
    fn aurora(&self, dc: &ID2D1DeviceContext, size: SizeI, t: f64) -> Result<()> {
        // Colour, then the drift: speeds and phases of a slow Lissajous path (radians per second).
        const GLOWS: [(u32, f32, f64, f64, f64, f64); 4] = [
            (0x6E5BFF, 0.42, 0.11, 0.07, 0.0, 1.3), // indigo
            (0x2EC4B6, 0.34, 0.08, 0.13, 2.1, 0.4), // teal
            (0xC23BFF, 0.30, 0.13, 0.09, 4.0, 2.6), // violet
            (0x3E8EED, 0.32, 0.06, 0.11, 5.2, 3.9), // blue
        ];
        let (w, h) = (size.width as f32, size.height as f32);
        let reach = w.max(h) * 0.55;
        for (hex, a, sx, sy, px, py) in GLOWS {
            let centre = v2(w * (0.5 + 0.38 * (t * sx + px).sin()) as f32, h * (0.5 + 0.34 * (t * sy + py).cos()) as f32);
            let breathe = (0.85 + 0.15 * (t * 0.5 + px).sin()) as f32;
            unsafe {
                let glow = radial(dc, centre, reach * breathe, reach * 0.7 * breathe, rgba(hex, a))?;
                dc.FillRectangle(&full(size), &glow);
            }
        }
        MessageText::draw(dc, size, &self.message)
    }

    /// Faint stars drifting slowly; thin lines link the ones that come close.
    fn constellation(&self, dc: &ID2D1DeviceContext, size: SizeI, t: f64) -> Result<()> {
        const LINK_DISTANCE: f32 = 0.16; // fraction of the larger side
        let seeds = stars();
        let (w, h) = (size.width as f32, size.height as f32);
        let side = w.max(h);
        let wrap = |v: f32| v - v.floor();
        let pts: Vec<Vector2> = seeds.iter().map(|s| v2(wrap(s.0 + s.2 * t as f32) * w, wrap(s.1 + s.3 * t as f32) * h)).collect();
        unsafe {
            let brush = dc.CreateSolidColorBrush(&color([0.8, 0.85, 1.0, 1.0]), None)?;
            let link = LINK_DISTANCE * side;
            for i in 0..pts.len() {
                for j in i + 1..pts.len() {
                    let d = ((pts[i].X - pts[j].X).powi(2) + (pts[i].Y - pts[j].Y).powi(2)).sqrt();
                    if d >= link {
                        continue;
                    }
                    brush.SetOpacity(0.35 * (1.0 - d / link));
                    dc.DrawLine(pts[i], pts[j], &brush, 1.0, None);
                }
            }
            let dot = (side * 0.0022).max(1.2);
            for (p, s) in pts.iter().zip(seeds.iter()) {
                brush.SetOpacity((0.55 + 0.4 * (t * 1.3 + s.4 as f64).sin()) as f32);
                dc.FillEllipse(&ellipse(*p, dot), &brush);
            }
        }
        MessageText::draw(dc, size, &self.message)
    }

    /// Rings spreading out from a softly pulsing centre and fading, like drops on still water.
    fn ripples(&self, dc: &ID2D1DeviceContext, size: SizeI, t: f64) -> Result<()> {
        const EVERY: f64 = 1.2;
        const LIFETIME: f64 = 4.2; // seconds
        let em = MessageText::em_for(size) * 0.6;
        let c = v2(size.width as f32 / 2.0, size.height as f32 / 2.0 - if self.has_message() { em * 0.9 } else { 0.0 });
        let max_r = size.width.max(size.height) as f32 * 0.6;
        let newest = (t / EVERY).floor() as i64;
        unsafe {
            let brush = dc.CreateSolidColorBrush(&color(rgba(0x7FC8FF, 1.0)), None)?;
            let mut k = newest;
            while k > newest - (LIFETIME / EVERY).ceil() as i64 - 1 {
                let age = t - k as f64 * EVERY;
                if (0.0..=LIFETIME).contains(&age) {
                    let p = age / LIFETIME;
                    let r = (max_r as f64 * (1.0 - (1.0 - p).powf(2.2))) as f32; // fast at first, then slowing like water
                    brush.SetOpacity((0.55 * (1.0 - p).powi(2)) as f32);
                    dc.DrawEllipse(&ellipse(c, r), &brush, (2.5 * (1.0 - p) + 0.6) as f32, None);
                }
                k -= 1;
            }
            // The centre swells as each ring leaves.
            let since = t - newest as f64 * EVERY;
            let pulse = (-since * 3.0).exp() as f32;
            let dot = (size.width.min(size.height) as f32 * 0.018).clamp(3.0, 12.0) * (1.0 + 0.6 * pulse);
            brush.SetOpacity(0.65 + 0.35 * pulse);
            dc.FillEllipse(&ellipse(c, dot), &brush);
        }
        if self.has_message() {
            self.caption(dc, size, c.Y + (em * 2.2).max(28.0), em)?;
        }
        Ok(())
    }
}

/// A star: position and velocity (sides per second), then its twinkle phase.
type Star = (f32, f32, f32, f32, f32);

/// 55 stars. The same sky every time.
fn stars() -> &'static [Star] {
    static STARS: std::sync::OnceLock<Vec<Star>> = std::sync::OnceLock::new();
    STARS.get_or_init(|| {
        let mut seed: u64 = 20261128;
        let mut next = move || {
            // SplitMix64: small, fixed, good enough for a starfield.
            seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = seed;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
        };
        (0..55)
            .map(|_| {
                let (x, y) = (next() as f32, next() as f32);
                let (angle, speed) = (next() * 2.0 * PI, 0.006 + next() * 0.012);
                (x, y, (angle.cos() * speed) as f32, (angle.sin() * speed) as f32, (next() * std::f64::consts::TAU) as f32)
            })
            .collect()
    })
}

impl Placeholder for Animated {
    fn draw(&mut self, dc: &ID2D1DeviceContext, size: SizeI, _last: Option<&ID2D1Bitmap1>) -> Result<()> {
        self.ticker.drew();
        unsafe { dc.Clear(Some(&color(BLACK))) };
        let t = self.clock.unwrap_or_else(|| self.start.elapsed().as_secs_f64());
        match self.scene {
            Scene::Pause => self.pause(dc, size, t),
            Scene::Aurora => self.aurora(dc, size, t),
            Scene::Constellation => self.constellation(dc, size, t),
            Scene::Ripples => self.ripples(dc, size, t),
        }
    }

    fn set_frame_ready(&mut self, ready: FrameReady) {
        *self.ticker.ready.lock().unwrap_or_else(|e| e.into_inner()) = Some(ready);
    }
}

impl Drop for Animated {
    fn drop(&mut self) {
        self.ticker.stopped.store(true, Ordering::SeqCst);
    }
}

// ---- image ----

/// A still image, letterboxed on black.
struct ImagePlaceholder {
    texture: ID3D11Texture2D,
}

// D3D11 textures are free-threaded; they are drawn under the context lock.
unsafe impl Send for ImagePlaceholder {}

impl ImagePlaceholder {
    fn new(gpu: &Gpu, path: &str) -> Result<Self> {
        let (w, h, pixels) = decode(path)?;
        Ok(Self { texture: gpu.texture(w, h, Some(&pixels))? })
    }
}

/// Decodes an image file with WIC into premultiplied BGRA (0xAARRGGBB per pixel).
fn decode(path: &str) -> Result<(u32, u32, Vec<u32>)> {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = wic.CreateDecoderFromFilename(
            &HSTRING::from(path),
            None,
            windows::Win32::Foundation::GENERIC_READ,
            WICDecodeMetadataCacheOnLoad,
        )?;
        let frame = decoder.GetFrame(0)?;
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut w, mut h) = (0, 0);
        converter.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 || w > 16384 || h > 16384 {
            return Err(windows::core::Error::new(windows::Win32::Foundation::E_INVALIDARG, format!("unsupported size {w}×{h}")));
        }
        let mut pixels = vec![0u32; (w * h) as usize];
        let bytes = std::slice::from_raw_parts_mut(pixels.as_mut_ptr() as *mut u8, pixels.len() * 4);
        converter.CopyPixels(std::ptr::null(), w * 4, bytes)?;
        Ok((w, h, pixels))
    }
}

impl Placeholder for ImagePlaceholder {
    fn draw(&mut self, dc: &ID2D1DeviceContext, size: SizeI, _last: Option<&ID2D1Bitmap1>) -> Result<()> {
        let (w, h) = texture_size(&self.texture);
        let bmp = bitmap(dc, &self.texture, BitmapUse::Source)?;
        unsafe {
            dc.Clear(Some(&color(BLACK)));
            dc.DrawBitmap(&bmp, Some(&letterbox((w as f32, h as f32), size)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        }
        Ok(())
    }
}

// ---- video ----

/// The frame-server target: our texture and its WinRT surface.
struct VideoTarget {
    texture: ID3D11Texture2D,
    surface: IDirect3DSurface,
}

#[derive(Default)]
struct VideoState {
    target: Option<VideoTarget>,
    has_frame: bool,
    ready: Option<FrameReady>,
    disposed: bool,
}

// D3D11 resources are free-threaded; they are used under the context lock.
unsafe impl Send for VideoState {}

/// A muted, looping video, through MediaPlayer's frame server (spike S12).
struct VideoPlaceholder {
    player: MediaPlayer,
    state: Arc<Mutex<VideoState>>,
}

unsafe impl Send for VideoPlaceholder {}

impl VideoPlaceholder {
    fn new(gpu: Arc<Gpu>, path: &str) -> Result<Self> {
        let full =
            std::path::absolute(path).map_err(|e| windows::core::Error::new(windows::Win32::Foundation::E_INVALIDARG, e.to_string()))?;
        let uri = Uri::CreateUri(&HSTRING::from(format!("file:///{}", full.to_string_lossy().replace('\\', "/"))))?;
        let player = MediaPlayer::new()?;
        player.SetIsVideoFrameServerEnabled(true)?;
        player.SetIsLoopingEnabled(true)?;
        player.SetIsMuted(true)?;
        player.SetAutoPlay(true)?;
        let state = Arc::new(Mutex::new(VideoState::default()));
        let st = state.clone();
        player.VideoFrameAvailable(&TypedEventHandler::new(move |sender: windows_core::Ref<MediaPlayer>, _| {
            let Some(p) = sender.as_ref() else { return Ok(()) };
            let s = p.PlaybackSession()?;
            let (vw, vh) = (s.NaturalVideoWidth()?, s.NaturalVideoHeight()?);
            if vw == 0 || vh == 0 {
                return Ok(());
            }
            let ready = {
                let _ctx = gpu.context(); // lock order: context, then the state
                let mut v = st.lock().unwrap_or_else(|e| e.into_inner());
                if v.disposed {
                    return Ok(());
                }
                if v.target.as_ref().is_none_or(|t| texture_size(&t.texture) != (vw, vh)) {
                    v.has_frame = false;
                    let texture = gpu.texture(vw, vh, None)?;
                    let dxgi: IDXGISurface = texture.cast()?;
                    let surface: IDirect3DSurface = unsafe { CreateDirect3D11SurfaceFromDXGISurface(&dxgi)? }.cast()?;
                    v.target = Some(VideoTarget { texture, surface });
                }
                p.CopyFrameToVideoSurface(&v.target.as_ref().expect("made above").surface)?;
                v.has_frame = true;
                v.ready.clone()
            };
            if let Some(r) = ready {
                r();
            }
            Ok(())
        }))?;
        player.SetSource(&MediaSource::CreateFromUri(&uri)?)?;
        Ok(Self { player, state })
    }
}

impl Placeholder for VideoPlaceholder {
    fn draw(&mut self, dc: &ID2D1DeviceContext, size: SizeI, _last: Option<&ID2D1Bitmap1>) -> Result<()> {
        unsafe { dc.Clear(Some(&color(BLACK))) };
        let v = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(t) = v.target.as_ref().filter(|_| v.has_frame) else { return Ok(()) };
        let (w, h) = texture_size(&t.texture);
        let bmp = bitmap(dc, &t.texture, BitmapUse::Opaque)?;
        unsafe { dc.DrawBitmap(&bmp, Some(&letterbox((w as f32, h as f32), size)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None) };
        Ok(())
    }

    fn set_frame_ready(&mut self, ready: FrameReady) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).ready = Some(ready);
    }
}

impl Drop for VideoPlaceholder {
    fn drop(&mut self) {
        // Dropped under the context lock (Compositor::set_placeholder): a frame callback waiting
        // for it sees `disposed` once it gets in.
        self.state.lock().unwrap_or_else(|e| e.into_inner()).disposed = true;
        // Closing may wait for a frame callback, which may be waiting for the context lock held
        // here: close it elsewhere.
        let player = self.player.clone();
        let _ = std::thread::Builder::new().name("Ruya video close".into()).spawn(move || {
            let _ = player.Pause();
            let _ = player.Close();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letterbox_centres_and_fits() {
        let r = letterbox((1600.0, 900.0), SizeI::new(800, 600));
        assert_eq!((r.left, r.top, r.right, r.bottom), (0.0, 75.0, 800.0, 525.0));
        let r = letterbox((600.0, 600.0), SizeI::new(800, 600));
        assert_eq!((r.left, r.right), (100.0, 700.0));
    }

    #[test]
    fn the_sky_is_the_same_every_time() {
        let a = stars();
        assert_eq!(a.len(), 55);
        assert!(a.iter().all(|s| (0.0..1.0).contains(&s.0) && (0.0..1.0).contains(&s.1)));
        assert_eq!(a[0], stars()[0]);
    }
}

//! One shared target and its pipeline (C#: `ShareTile`). The parts the render thread reads live in
//! [`TileShared`]; the rest is UI-thread state of the [`Tile`].

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ruya_core::effects::{Redactions, ZoomFollower};
use ruya_core::geometry::{CropInsets, PointI, RectI, SizeI, Vec2};
use ruya_core::ink::{InkModel, RippleModel};
use ruya_core::presentation::{InkStyle, PresentationState, RenderOverlays, SpotlightFx};
use ruya_core::settings::AppSettings;

use crate::backend::{Backend, CursorSource, Pipeline, WindowWatch};
use crate::colors;
use crate::target::CaptureTarget;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Session-wide state the render thread reads.
pub(crate) struct SessionShared {
    state: AtomicU8,
    spotlight: AtomicBool,
    settings: Mutex<Arc<AppSettings>>,
    pub(crate) cursor: CursorSource,
}

impl SessionShared {
    pub(crate) fn new(settings: Arc<AppSettings>, cursor: CursorSource) -> Self {
        Self { state: AtomicU8::new(0), spotlight: AtomicBool::new(false), settings: Mutex::new(settings), cursor }
    }

    pub(crate) fn state(&self) -> PresentationState {
        match self.state.load(Ordering::SeqCst) {
            1 => PresentationState::Frozen,
            2 => PresentationState::Covered,
            _ => PresentationState::Live,
        }
    }

    pub(crate) fn set_state(&self, s: PresentationState) {
        let n = match s {
            PresentationState::Live => 0,
            PresentationState::Frozen => 1,
            PresentationState::Covered => 2,
        };
        self.state.store(n, Ordering::SeqCst);
    }

    pub(crate) fn spotlight(&self) -> bool {
        self.spotlight.load(Ordering::SeqCst)
    }

    pub(crate) fn set_spotlight(&self, on: bool) {
        self.spotlight.store(on, Ordering::SeqCst);
    }

    pub(crate) fn settings(&self) -> Arc<AppSettings> {
        lock(&self.settings).clone()
    }

    pub(crate) fn set_settings(&self, s: Arc<AppSettings>) {
        *lock(&self.settings) = s;
    }
}

pub(crate) fn ink_style(s: &AppSettings) -> InkStyle {
    InkStyle::new(colors::to_rgba(&s.ink_color, InkStyle::DEFAULT.color_rgba), s.ink_width)
}

/// What a tile's overlays are built from, shared with the render thread.
pub(crate) struct TileShared {
    pub(crate) ink: Arc<InkModel>,
    pub(crate) ripples: Arc<RippleModel>,
    pub(crate) redactions: Arc<Redactions>,
    pub(crate) zoom: Arc<ZoomFollower>,
    rect: Mutex<Option<RectI>>,
    zoom_rect: Mutex<Option<RectI>>,
    last_tick: Mutex<Option<Instant>>,
    closed: AtomicBool,
    clock: Instant,
    session: Arc<SessionShared>,
}

impl TileShared {
    pub(crate) fn new(session: Arc<SessionShared>, redactions: Arc<Redactions>) -> Self {
        Self {
            ink: Arc::new(InkModel::new()),
            ripples: Arc::new(RippleModel::new()),
            redactions,
            zoom: Arc::new(ZoomFollower::new()),
            rect: Mutex::new(None),
            zoom_rect: Mutex::new(None),
            last_tick: Mutex::new(None),
            closed: AtomicBool::new(false),
            clock: Instant::now(),
            session,
        }
    }

    pub(crate) fn rect(&self) -> Option<RectI> {
        *lock(&self.rect)
    }

    pub(crate) fn set_rect(&self, r: Option<RectI>) {
        *lock(&self.rect) = r;
    }

    pub(crate) fn zoom_rect(&self) -> Option<RectI> {
        *lock(&self.zoom_rect)
    }

    pub(crate) fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) fn set_closed(&self, c: bool) {
        self.closed.store(c, Ordering::SeqCst);
    }

    pub(crate) fn now(&self) -> Duration {
        self.clock.elapsed()
    }

    /// Screen (physical px) → output space, or `None` outside the shared area.
    pub(crate) fn screen_to_output(&self, p: PointI) -> Option<Vec2> {
        let r = self.rect()?;
        r.contains(p).then(|| Vec2::new((p.x - r.x) as f32, (p.y - r.y) as f32))
    }

    /// The overlays for the next frame (render thread). A single share: the state is the session's.
    pub(crate) fn build_overlays(&self) -> RenderOverlays {
        let state = self.session.state();
        let settings = self.session.settings();
        let live = state == PresentationState::Live;
        let covered = state == PresentationState::Covered;
        let spotlight_on = self.session.spotlight();
        let pointer = if covered { None } else { (self.session.cursor)().and_then(|c| self.screen_to_output(c)) };
        let now = Instant::now();
        let dt = {
            let mut last = lock(&self.last_tick);
            let dt = last.map_or(Duration::from_millis(16), |t| now - t);
            *last = Some(now);
            dt
        };
        let area = self.rect();
        let view = match area {
            Some(a) if !covered => self.zoom.tick(dt, pointer, a.size(), true),
            _ => None,
        };
        *lock(&self.zoom_rect) = match (view, area) {
            (Some(v), Some(r)) => Some(RectI::new(r.x + v.x as i32, r.y + v.y as i32, v.width.round() as i32, v.height.round() as i32)),
            _ => None,
        };
        let spot = settings.spotlight;
        RenderOverlays {
            ink: self.ink.snapshot().into(),
            ripples: if live { self.ripples.active(self.now()) } else { Vec::new() },
            cursor: if live { pointer } else { None },
            show_ink: !covered,
            show_cursor_fx: live,
            style: ink_style(&settings),
            zoom: view,
            spotlight: match pointer {
                Some(p) if live && spotlight_on => Some(SpotlightFx { center: p, radius: spot.radius, dim: spot.dim }),
                _ => None,
            },
            animating: (!covered && self.zoom.animating()) || (live && spotlight_on),
            redactions: self.redactions.snapshot(),
            fx_scale: 1.0,
        }
    }
}

/// A started tile: its pipeline, what it shares, and the window it follows.
pub(crate) struct Tile<B: Backend> {
    pub(crate) shared: Arc<TileShared>,
    pub(crate) pipeline: B::Pipeline,
    pub(crate) target: CaptureTarget,
    pub(crate) watch: Option<B::Watch>,
    /// The shared window's title when it was shared (the notice can't read it once it is gone).
    pub(crate) title: String,
    /// Signals carrying another generation are from an earlier source or watch: ignored.
    pub(crate) source_gen: u64,
    pub(crate) watch_gen: u64,
}

impl<B: Backend> Tile<B> {
    /// The cropped part of a window on screen.
    pub(crate) fn window_screen_rect(&self, backend: &B, hwnd: ruya_core::window::WindowId, insets: CropInsets) -> RectI {
        let b = self.watch.as_ref().map_or_else(|| backend.frame_bounds(hwnd), |w| w.bounds());
        insets.resolve(b.size()).map_or(b, |r| r.offset(b.top_left()))
    }

    pub(crate) fn request_redraw(&self) {
        self.pipeline.request_redraw();
    }
}

/// The render target size for a target before its tile starts: the crop size, at least 1 × 1.
pub(crate) fn initial_size<B: Backend>(backend: &B, target: &CaptureTarget) -> SizeI {
    let size = match target {
        CaptureTarget::Region(r) => r.region.size(),
        CaptureTarget::Window(w) => {
            let b = backend.frame_bounds(w.hwnd);
            w.insets.resolve(b.size()).map_or(b.size(), |r| r.size())
        }
        CaptureTarget::Tiled(_) => ruya_core::geometry::TileLayout::CANVAS,
    };
    SizeI::new(size.width.max(1), size.height.max(1))
}

/// The notice for a closed shared window.
pub(crate) fn closed_notice(title: &str, tiled: bool) -> String {
    if tiled {
        format!("“{title}” was closed. Its tile shows the placeholder.")
    } else {
        "The shared window was closed. The audience sees the placeholder.".into()
    }
}

/// The state a tile renders in: the session's, except that a closed tiled window shows the placeholder.
#[allow(dead_code)] // tiled shares (M8)
pub(crate) fn effective_state(session: PresentationState, closed: bool, tiled: bool) -> PresentationState {
    if closed && tiled { PresentationState::Covered } else { session }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_state_closed_tiled_tile_is_covered() {
        assert_eq!(effective_state(PresentationState::Live, true, true), PresentationState::Covered);
        assert_eq!(effective_state(PresentationState::Frozen, true, false), PresentationState::Frozen);
        assert_eq!(effective_state(PresentationState::Live, false, true), PresentationState::Live);
    }

    #[test]
    fn closed_notice_names_the_tiled_window() {
        assert!(closed_notice("Deck", true).contains("“Deck”"));
        assert!(closed_notice("Deck", false).starts_with("The shared window was closed"));
    }
}

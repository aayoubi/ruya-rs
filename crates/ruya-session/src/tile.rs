//! One shared target and its pipeline (C#: `ShareTile`). The parts the render thread reads live in
//! [`TileShared`]; the rest is UI-thread state of the [`Tile`].

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use ruya_core::effects::{Redactions, ZoomFollower};
use ruya_core::geometry::{Arrangement, CropInsets, PointI, RectI, SizeI, TileLayout, Vec2};
use ruya_core::ink::{InkModel, RippleModel};
use ruya_core::presentation::{InkStyle, PresentationState, RenderOverlays, SpotlightFx, TiledOverlays};
use ruya_core::settings::AppSettings;

use ruya_core::window::WindowId;

use crate::backend::{Backend, CursorSource, Pipeline, WindowWatch, ZRanks};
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
    z_ranks: ZRanks,
    /// The session's tiles, in cell order (weak: each tile holds this).
    tiles: Mutex<Vec<Weak<TileShared>>>,
    /// As arranged: the picture the tiler draws (`None`: the grid). Indexed like the tiles.
    arrangement: Mutex<Option<Arrangement>>,
    /// As arranged, zoom belongs to the whole picture.
    pub(crate) arranged_zoom: ZoomFollower,
    arranged_tick: Mutex<Option<Instant>>,
    arranged_zoom_rect: Mutex<Option<RectI>>,
}

impl SessionShared {
    pub(crate) fn new(settings: Arc<AppSettings>, cursor: CursorSource, z_ranks: ZRanks) -> Self {
        Self {
            state: AtomicU8::new(0),
            spotlight: AtomicBool::new(false),
            settings: Mutex::new(settings),
            cursor,
            z_ranks,
            tiles: Mutex::new(Vec::new()),
            arrangement: Mutex::new(None),
            arranged_zoom: ZoomFollower::new(),
            arranged_tick: Mutex::new(None),
            arranged_zoom_rect: Mutex::new(None),
        }
    }

    pub(crate) fn set_tiles(&self, tiles: &[Arc<TileShared>]) {
        *lock(&self.tiles) = tiles.iter().map(Arc::downgrade).collect();
    }

    pub(crate) fn tiles(&self) -> Vec<Arc<TileShared>> {
        lock(&self.tiles).iter().filter_map(Weak::upgrade).collect()
    }

    /// As arranged: zoom and spotlight belong to the whole picture (the tiler), not to a tile.
    pub(crate) fn arranged(&self) -> bool {
        lock(&self.arrangement).is_some()
    }

    pub(crate) fn arrangement(&self) -> Option<Arrangement> {
        lock(&self.arrangement).clone()
    }

    pub(crate) fn set_arrangement(&self, a: Option<Arrangement>) {
        if a.is_none() {
            *lock(&self.arranged_zoom_rect) = None;
        }
        *lock(&self.arrangement) = a;
    }

    /// The whole-picture zoom view on screen while arranged.
    pub(crate) fn arranged_zoom_rect(&self) -> Option<RectI> {
        *lock(&self.arranged_zoom_rect)
    }

    /// Whole-picture effects of an arranged share (tiler thread; C#: `ArrangedFx`): spotlight and
    /// zoom in canvas coordinates.
    fn arranged_fx(&self, a: Arrangement) -> TiledOverlays {
        let now = Instant::now();
        let dt = {
            let mut last = lock(&self.arranged_tick);
            let dt = last.map_or(Duration::from_millis(16), |t| now - t);
            *last = Some(now);
            dt
        };
        let state = self.state();
        let (live, covered) = (state == PresentationState::Live, state == PresentationState::Covered);
        let canvas = RectI::new(0, 0, a.canvas.width, a.canvas.height);
        let pointer = (self.cursor)()
            .map(|c| PointI::new(c.x - a.origin.x, c.y - a.origin.y))
            .filter(|p| canvas.contains(*p))
            .map(|p| Vec2::new(p.x as f32, p.y as f32));
        let view = if covered { None } else { self.arranged_zoom.tick(dt, pointer, a.canvas, true) };
        *lock(&self.arranged_zoom_rect) =
            view.map(|v| RectI::new(a.origin.x + v.x as i32, a.origin.y + v.y as i32, v.width.round() as i32, v.height.round() as i32));
        let spot = self.settings().spotlight;
        let spotlight_on = self.spotlight();
        TiledOverlays {
            spotlight_tile: None,
            dim: spot.dim,
            spotlight: match pointer {
                Some(at) if live && spotlight_on => Some(SpotlightFx { center: at, radius: spot.radius, dim: spot.dim }),
                _ => None,
            },
            zoom: view,
            animating: (!covered && self.arranged_zoom.animating()) || (live && spotlight_on),
            arranged: Some(a),
        }
    }

    /// The tile under a point on screen (C#: `TileAt`): the front one where tiled windows overlap,
    /// never a closed one. A single share's tile when its area holds the point. Any thread.
    pub(crate) fn tile_at(&self, p: PointI) -> Option<(usize, Arc<TileShared>)> {
        let tiles = self.tiles();
        if tiles.len() == 1 {
            return tiles[0].rect().filter(|r| r.contains(p)).map(|_| (0, tiles[0].clone()));
        }
        let hits: Vec<(usize, RectI)> = tiles
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.closed())
            .filter_map(|(i, t)| t.rect().filter(|r| r.contains(p)).map(|r| (i, r)))
            .collect();
        let pick = match hits.len() {
            0 => return None,
            1 => hits[0].0,
            _ => {
                let windows: Vec<WindowId> = hits.iter().map(|(i, _)| tiles[*i].hwnd().unwrap_or(WindowId::NONE)).collect();
                let ranks = (self.z_ranks)(&windows);
                let rects: Vec<RectI> = hits.iter().map(|(_, r)| *r).collect();
                hits[TileLayout::pick(&rects, &ranks, p)?].0
            }
        };
        Some((pick, tiles[pick].clone()))
    }

    /// The tiler's effects for the next grid picture (C#: `TiledFx`): the tile under the pointer
    /// is spotlit, the others dimmed. Tiler thread.
    pub(crate) fn tiled_fx(&self) -> TiledOverlays {
        if let Some(a) = self.arrangement() {
            return self.arranged_fx(a);
        }
        let settings = self.settings();
        let spot = if self.state() == PresentationState::Live && self.spotlight() {
            (self.cursor)().and_then(|c| self.tile_at(c)).map(|(i, _)| i)
        } else {
            None
        };
        TiledOverlays { spotlight_tile: spot, dim: settings.spotlight.dim, ..Default::default() }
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
    /// Its cell in a tiled picture; `None` for a single share (so `Some` means tiled).
    cell: Mutex<Option<RectI>>,
    hwnd: Mutex<Option<WindowId>>,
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
            cell: Mutex::new(None),
            hwnd: Mutex::new(None),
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

    pub(crate) fn cell(&self) -> Option<RectI> {
        *lock(&self.cell)
    }

    pub(crate) fn set_cell(&self, c: Option<RectI>) {
        *lock(&self.cell) = c;
    }

    /// The shared window (`None` for a region).
    pub(crate) fn hwnd(&self) -> Option<WindowId> {
        *lock(&self.hwnd)
    }

    pub(crate) fn set_hwnd(&self, w: Option<WindowId>) {
        *lock(&self.hwnd) = w;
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

    /// The overlays for the next frame (render thread; C#: `ShareTile.BuildOverlays`).
    pub(crate) fn build_overlays(&self) -> RenderOverlays {
        let cell = self.cell();
        let tiled = cell.is_some();
        let state = effective_state(self.session.state(), self.closed(), tiled); // a closed tile is Covered: no ink, no cursor
        let settings = self.session.settings();
        let live = state == PresentationState::Live;
        let covered = state == PresentationState::Covered;
        let spotlight_on = self.session.spotlight();
        // Only the tile under the pointer (the front one where tiled windows overlap) shows it.
        let pointer = if covered {
            None
        } else {
            (self.session.cursor)()
                .filter(|&c| self.session.tile_at(c).is_some_and(|(_, t)| std::ptr::eq(Arc::as_ptr(&t), self)))
                .and_then(|c| self.screen_to_output(c))
        };
        let now = Instant::now();
        let dt = {
            let mut last = lock(&self.last_tick);
            let dt = last.map_or(Duration::from_millis(16), |t| now - t);
            *last = Some(now);
            dt
        };
        let area = self.rect();
        // Tiled: only the tile under the pointer zooms; the others ease back out.
        let focused = !tiled || pointer.is_some();
        let arranged = self.session.arranged();
        let view = match area {
            Some(a) if !covered && !arranged => self.zoom.tick(dt, pointer, a.size(), focused),
            _ => None,
        };
        *lock(&self.zoom_rect) = match (view, area) {
            (Some(v), Some(r)) => Some(RectI::new(r.x + v.x as i32, r.y + v.y as i32, v.width.round() as i32, v.height.round() as i32)),
            _ => None,
        };
        let fx_scale = fx_scale_for(area.map_or(SizeI::default(), |a| a.size()), cell);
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
                Some(p) if live && spotlight_on && !arranged => {
                    Some(SpotlightFx { center: p, radius: spot.radius * fx_scale, dim: spot.dim })
                }
                _ => None,
            },
            animating: !arranged && ((!covered && self.zoom.animating()) || (live && spotlight_on)),
            redactions: self.redactions.snapshot(),
            fx_scale,
            ..RenderOverlays::empty()
        }
    }
}

/// How much cursor effects grow so they look the same size once the tile is scaled into its cell;
/// 1 for a single share.
pub(crate) fn fx_scale_for(crop: SizeI, cell: Option<RectI>) -> f32 {
    match cell {
        Some(c) if !crop.is_empty() && !c.size().is_empty() => TileLayout::fx_scale(crop, c),
        _ => 1.0,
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
    fn fx_scale_is_one_for_a_single_share_or_an_empty_crop() {
        assert_eq!(1.0, fx_scale_for(SizeI::new(800, 600), None));
        assert_eq!(1.0, fx_scale_for(SizeI::default(), Some(RectI::new(0, 0, 956, 1080))));
    }

    #[test]
    fn fx_scale_follows_the_tile_layout_in_a_cell() {
        let cell = RectI::new(0, 0, 956, 1080);
        assert_eq!(TileLayout::fx_scale(SizeI::new(1912, 2160), cell), fx_scale_for(SizeI::new(1912, 2160), Some(cell)));
    }

    #[test]
    fn closed_notice_names_the_tiled_window() {
        assert!(closed_notice("Deck", true).contains("“Deck”"));
        assert!(closed_notice("Deck", false).starts_with("The shared window was closed"));
    }
}

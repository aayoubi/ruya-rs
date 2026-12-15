//! Starting and switching shares from UI handlers without letting a failure take the app down
//! (C#: `SessionStarter`). Each reports problems through `notify` and returns whether it worked.

use ruya_core::geometry::{CropInsets, FollowApp, RectI, RegionMath};
use ruya_core::presentation::PresentationState;
use ruya_core::scenes::{QuickSwitch, SwitchItem};
use ruya_core::window::WindowId;

use crate::backend::Backend;
use crate::session::Session;
use crate::target::{CaptureTarget, Monitor, TiledTarget, WindowTarget};
use ruya_core::geometry::TileLayout;

pub type Notify<'a> = &'a mut dyn FnMut(String);

pub fn try_start<B: Backend>(session: &mut Session<B>, target: CaptureTarget, notify: Notify) -> bool {
    match session.start(target) {
        Ok(()) => true,
        Err(e) => {
            session.stop(); // anything half-built
            notify(format!("Could not start sharing: {e}"));
            false
        }
    }
}

/// Switches what is shared while sharing (keeping the output window), or starts sharing.
pub fn try_switch<B: Backend>(session: &mut Session<B>, target: CaptureTarget, notify: Notify) -> bool {
    if !session.is_active() {
        return try_start(session, target, notify);
    }
    match session.switch_target(target) {
        Ok(()) => true,
        Err(e) => {
            notify(format!("Could not switch: {e}")); // the previous target is still shared
            false
        }
    }
}

/// A window chosen from the panel's list: restored, brought to the front and shared whole.
pub fn try_share_listed_window<B: Backend>(session: &mut Session<B>, hwnd: WindowId, notify: Notify) -> bool {
    if !session.backend().is_window(hwnd) {
        notify("That window has closed.".into());
        return false;
    }
    session.backend().bring_to_front(hwnd);
    try_switch(session, CaptureTarget::window(hwnd, CropInsets::NONE), notify)
}

/// A whole screen chosen from the panel's list (as listed: it may have been unplugged since).
pub fn try_share_screen<B: Backend>(session: &mut Session<B>, bounds: RectI, notify: Notify) -> bool {
    let Some(monitor) = session.backend().monitors().into_iter().find(|m| m.bounds == bounds) else {
        notify("That screen is no longer connected.".into());
        return false;
    };
    try_switch(session, CaptureTarget::region(monitor.bounds, monitor), notify)
}

/// A quick-switch chip: that window (with the crop it had when last shared) or that screen.
/// Remembers the current window's crop first, for switching back.
pub fn try_switch_to<B: Backend>(session: &mut Session<B>, quick: &mut QuickSwitch, item: SwitchItem, notify: Notify) -> bool {
    remember_crops(session, quick);
    let hwnd = match item {
        SwitchItem::Screen(screen) => return try_share_screen(session, screen, notify),
        SwitchItem::Window(w) => w,
    };
    if !session.backend().is_window(hwnd) {
        notify("That window has closed.".into());
        return false;
    }
    session.backend().bring_to_front(hwnd);
    try_switch(session, CaptureTarget::window(hwnd, quick.crop_for(hwnd)), notify)
}

/// The region chip: that region again, clamped to the screens as they are now.
pub fn try_switch_to_region<B: Backend>(session: &mut Session<B>, quick: &mut QuickSwitch, region: RectI, notify: Notify) -> bool {
    remember_crops(session, quick);
    let target = clamped_region(session.backend(), region);
    try_switch(session, target, notify)
}

/// Tile: these windows side by side, each with its remembered crop. Closed windows are dropped
/// with a notice; with one left it shares that window alone; with none it says so, and a tiled
/// share goes Covered.
pub fn try_tile<B: Backend>(session: &mut Session<B>, quick: &mut QuickSwitch, hwnds: &[WindowId], notify: Notify) -> bool {
    remember_crops(session, quick);
    let mut wanted: Vec<WindowId> = Vec::new();
    for h in hwnds {
        if !wanted.contains(h) {
            wanted.push(*h);
        }
    }
    let alive: Vec<WindowId> = wanted.iter().copied().filter(|h| session.backend().is_window(*h)).collect();
    if alive.is_empty() {
        notify("Those windows have closed.".into());
        if matches!(session.target(), Some(CaptureTarget::Tiled(_))) {
            session.set_state(PresentationState::Covered); // nothing left to show
        }
        return false;
    }
    let closed = wanted.len() - alive.len();
    match closed {
        0 => {}
        1 => notify("One of those windows has closed.".into()),
        n => notify(format!("{n} of those windows have closed.")),
    }
    if alive.len() == 1 {
        return try_switch_to(session, quick, SwitchItem::Window(alive[0]), notify);
    }
    for h in &alive {
        session.backend().restore_without_activating(*h); // a minimised window sends no frames
    }
    let tiles: Vec<WindowTarget> = alive.iter().take(TileLayout::MAX_TILES).map(|h| WindowTarget::new(*h, quick.crop_for(*h))).collect();
    match TiledTarget::new(tiles) {
        Ok(t) => try_switch(session, CaptureTarget::Tiled(t), notify),
        Err(e) => {
            notify(e);
            false
        }
    }
}

/// "Follow app": a region inside one window becomes a share of that window cropped alike; a
/// window share goes back to a fixed region over the same area. Keeps the output window.
pub fn try_toggle_follow<B: Backend>(session: &mut Session<B>, windows: &[(WindowId, RectI)], notify: Notify) -> bool {
    match session.target().cloned() {
        Some(CaptureTarget::Region(r)) => match FollowApp::suggest(windows, r.region) {
            Some((hwnd, insets)) => try_switch(session, CaptureTarget::window(hwnd, insets), notify),
            None => {
                notify("Follow app works when the shared region is inside a single window.".into());
                false
            }
        },
        Some(CaptureTarget::Window(_)) => match session.target_screen_rect() {
            Some(rect) => {
                let target = clamped_region(session.backend(), rect);
                try_switch(session, target, notify)
            }
            None => false,
        },
        _ => false,
    }
}

fn clamped_region<B: Backend>(backend: &B, region: RectI) -> CaptureTarget {
    let monitors = backend.monitors();
    let bounds: Vec<RectI> = monitors.iter().map(|m| m.bounds).collect();
    let clamped = RegionMath::clamp_to_monitor(region, &bounds);
    CaptureTarget::region(clamped, Monitor::for_rect(&monitors, clamped))
}

/// Remembers the crop of the shared window, or of each tiled window, for switching back to it.
fn remember_crops<B: Backend>(session: &Session<B>, quick: &mut QuickSwitch) {
    match session.target() {
        Some(CaptureTarget::Window(w)) => quick.remember_crop(w.hwnd, w.insets),
        Some(CaptureTarget::Tiled(t)) => {
            for w in t.windows() {
                quick.remember_crop(w.hwnd, w.insets);
            }
        }
        _ => {}
    }
}

//! Scenes ↔ capture targets (C#: `SceneResolver`).

use ruya_core::geometry::{CropInsets, RectI, RegionMath};
use ruya_core::scenes::{Scene, SceneKind, SceneMatcher, SceneNames};

use crate::backend::Backend;
use crate::target::{CaptureTarget, Monitor};

/// A scene for what is being shared now; `None` for a tiled share.
pub fn from_target<B: Backend>(backend: &B, target: &CaptureTarget) -> Option<Scene> {
    match target {
        CaptureTarget::Region(r) => Some(Scene::for_region(SceneNames::for_region(r.region), r.region)),
        CaptureTarget::Window(w) => {
            let d = backend.describe(w.hwnd);
            Some(Scene::for_window(SceneNames::for_window(&d.title), d.exe, d.window_class, d.title, w.insets))
        }
        CaptureTarget::Tiled(_) => None,
    }
}

/// What to share for a scene, or a message for the presenter.
pub fn resolve<B: Backend>(backend: &B, scene: &Scene) -> Result<CaptureTarget, String> {
    if scene.kind == SceneKind::Region
        && let Some(region) = scene.region
    {
        let monitors = backend.monitors();
        let bounds: Vec<RectI> = monitors.iter().map(|m| m.bounds).collect();
        let clamped = RegionMath::clamp_to_monitor(region, &bounds);
        return Ok(CaptureTarget::region(clamped, Monitor::for_rect(&monitors, clamped)));
    }
    match SceneMatcher::find(scene, &backend.candidates()) {
        Some(hwnd) => Ok(CaptureTarget::window(hwnd, scene.insets.unwrap_or(CropInsets::NONE))),
        None => Err(format!("Scene \"{}\": no open {} window was found.", scene.name, scene.exe.as_deref().unwrap_or("matching"))),
    }
}

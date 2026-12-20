use serde::Serialize;

use crate::geometry::{CropInsets, RectI};
use crate::window::WindowId;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize)]
pub enum SceneKind {
    #[default]
    Region,
    Window,
}

/// A saved target the presenter can switch to. A window scene stores how to find the window again
/// (executable, class, title), because window handles don't survive restarts.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scene {
    pub name: String,
    pub kind: SceneKind,
    pub region: Option<RectI>,
    pub exe: Option<String>,
    pub window_class: Option<String>,
    pub title: Option<String>,
    pub insets: Option<CropInsets>,
}

impl Scene {
    /// A file name for the scene's thumbnail, the same for as long as its target is: the kind and
    /// region, or the executable, class and title (FNV-1a, so it is stable across runs).
    pub fn thumbnail_key(&self) -> String {
        let text = format!("{:?}|{:?}|{:?}|{:?}|{:?}", self.kind, self.region, self.exe, self.window_class, self.title);
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in text.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        format!("{h:016x}")
    }

    pub fn for_region(name: impl Into<String>, region: RectI) -> Scene {
        Scene { name: name.into(), kind: SceneKind::Region, region: Some(region), exe: None, window_class: None, title: None, insets: None }
    }

    pub fn for_window(
        name: impl Into<String>,
        exe: impl Into<String>,
        window_class: impl Into<String>,
        title: impl Into<String>,
        insets: CropInsets,
    ) -> Scene {
        Scene {
            name: name.into(),
            kind: SceneKind::Window,
            region: None,
            exe: Some(exe.into()),
            window_class: Some(window_class.into()),
            title: Some(title.into()),
            insets: Some(insets),
        }
    }

    /// Same thing to share (ignores the name and window title).
    pub fn same_target(&self, other: &Scene) -> bool {
        self.kind == other.kind
            && match self.kind {
                SceneKind::Region => self.region == other.region,
                SceneKind::Window => {
                    eq_ignore_case(self.exe.as_deref(), other.exe.as_deref())
                        && self.window_class == other.window_class
                        && self.insets == other.insets
                }
            }
    }
}

/// C# `string.Equals(a, b, OrdinalIgnoreCase)`.
fn eq_ignore_case(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.to_uppercase() == b.to_uppercase(),
        (None, None) => true,
        _ => false,
    }
}

/// A visible top-level window that a window scene could match.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WindowCandidate {
    pub hwnd: WindowId,
    pub exe: String,
    pub window_class: String,
    pub title: String,
}

impl WindowCandidate {
    pub fn new(hwnd: WindowId, exe: &str, window_class: &str, title: &str) -> Self {
        Self { hwnd, exe: exe.into(), window_class: window_class.into(), title: title.into() }
    }
}

pub struct SceneMatcher;

impl SceneMatcher {
    /// The window a scene refers to: same executable and class, preferring the same title; None
    /// when the app has no such window. Candidates are in z-order, so the fallback is the app's
    /// front-most window.
    pub fn find(scene: &Scene, candidates: &[WindowCandidate]) -> Option<WindowId> {
        if scene.kind != SceneKind::Window {
            return None;
        }
        let same_app: Vec<&WindowCandidate> = candidates
            .iter()
            .filter(|c| eq_ignore_case(Some(&c.exe), scene.exe.as_deref()) && Some(&c.window_class) == scene.window_class.as_ref())
            .collect();
        let first = *same_app.first()?;
        Some(same_app.iter().find(|c| Some(&c.title) == scene.title.as_ref()).unwrap_or(&first).hwnd)
    }
}

pub struct SceneNames;

const MAX_NAME: usize = 36;

impl SceneNames {
    pub fn for_window(title: &str) -> String {
        let title = title.trim();
        if title.is_empty() {
            return "Window".into();
        }
        if title.chars().count() <= MAX_NAME {
            return title.into();
        }
        format!("{}…", super::truncate_chars(title, MAX_NAME - 1).trim_end())
    }

    pub fn for_region(r: RectI) -> String {
        format!("Region {}×{}", r.width, r.height)
    }
}

pub struct SceneList;

impl SceneList {
    pub const MAX: usize = 9;

    pub fn is_full(scenes: &[Scene]) -> bool {
        scenes.len() >= Self::MAX
    }

    /// The list with the scene at `from` moved to `to` (dragging a scene chip); its number, and its
    /// Alt+Shift hotkey, follow its new place.
    pub fn moved(scenes: &[Scene], from: usize, to: usize) -> Vec<Scene> {
        let mut list = scenes.to_vec();
        if from < list.len() && to < list.len() && from != to {
            let s = list.remove(from);
            list.insert(to, s);
        }
        list
    }

    /// Adds a scene; one with the same target is replaced in place so it keeps its number. A full
    /// list is returned unchanged.
    pub fn add(scenes: &[Scene], scene: Scene) -> Vec<Scene> {
        let mut list = scenes.to_vec();
        if let Some(i) = list.iter().position(|s| s.same_target(&scene)) {
            list[i] = scene;
        } else if list.len() < Self::MAX {
            list.push(scene);
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code_a() -> WindowCandidate {
        WindowCandidate::new(WindowId(1), "Code.exe", "Chrome_WidgetWin_1", "main.rs - proj - Visual Studio Code")
    }
    fn code_b() -> WindowCandidate {
        WindowCandidate::new(WindowId(2), "Code.exe", "Chrome_WidgetWin_1", "README.md - other - Visual Studio Code")
    }
    fn edge() -> WindowCandidate {
        WindowCandidate::new(WindowId(3), "msedge.exe", "Chrome_WidgetWin_1", "Docs - Edge")
    }
    fn window_scene(title: &str) -> Scene {
        Scene::for_window("Code", "Code.exe", "Chrome_WidgetWin_1", title, CropInsets::NONE)
    }

    #[test]
    fn match_prefers_same_title() {
        assert_eq!(
            Some(WindowId(2)),
            SceneMatcher::find(&window_scene("README.md - other - Visual Studio Code"), &[code_a(), code_b(), edge()])
        );
    }

    #[test]
    fn match_falls_back_to_same_app_and_class() {
        assert_eq!(Some(WindowId(1)), SceneMatcher::find(&window_scene("gone.txt - Visual Studio Code"), &[edge(), code_a(), code_b()]));
    }

    #[test]
    fn match_exe_is_case_insensitive() {
        let s = Scene::for_window("c", "code.EXE", "Chrome_WidgetWin_1", "x", CropInsets::NONE);
        assert_eq!(Some(WindowId(1)), SceneMatcher::find(&s, &[code_a()]));
    }

    #[test]
    fn match_no_same_app_returns_none() {
        assert_eq!(None, SceneMatcher::find(&window_scene("x"), &[edge()]));
    }

    #[test]
    fn match_region_scene_returns_none() {
        assert_eq!(None, SceneMatcher::find(&Scene::for_region("r", RectI::new(0, 0, 10, 10)), &[code_a()]));
    }

    #[rstest::rstest]
    #[case("main.rs - proj - Visual Studio Code", "main.rs - proj - Visual Studio Code")]
    #[case("", "Window")]
    #[case("A very long window title that keeps going and going", "A very long window title that keeps…")]
    fn default_window_name(#[case] title: &str, #[case] expected: &str) {
        assert_eq!(expected, SceneNames::for_window(title));
    }

    #[test]
    fn default_region_name() {
        assert_eq!("Region 640×360", SceneNames::for_region(RectI::new(5, 5, 640, 360)));
    }

    #[test]
    fn add_caps_at_nine_and_replaces_same_target() {
        let mut list = Vec::new();
        for i in 0..9 {
            list = SceneList::add(&list, Scene::for_region(format!("r{i}"), RectI::new(i, 0, 100, 100)));
        }
        assert_eq!(9, list.len());
        assert_eq!(9, SceneList::add(&list, Scene::for_region("new", RectI::new(50, 0, 100, 100))).len());
        assert!(SceneList::is_full(&list));
        let replaced = SceneList::add(&list, Scene::for_region("again", RectI::new(3, 0, 100, 100)));
        assert_eq!("again", replaced[3].name);
    }

    #[test]
    fn a_dragged_scene_moves_and_renumbers() {
        let s = |n: &str| Scene::for_region(n, RectI::new(0, 0, 10, 10));
        let list = vec![s("a"), s("b"), s("c")];
        let names = |l: &[Scene]| l.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&SceneList::moved(&list, 2, 0)), ["c", "a", "b"]);
        assert_eq!(names(&SceneList::moved(&list, 0, 5)), ["a", "b", "c"]);
    }

    #[test]
    fn thumbnail_keys_follow_the_target_not_the_name() {
        let a = Scene::for_region("One", RectI::new(0, 0, 10, 10));
        let renamed = Scene { name: "Two".into(), ..a.clone() };
        let other = Scene::for_region("One", RectI::new(0, 0, 11, 10));
        assert_eq!(a.thumbnail_key(), renamed.thumbnail_key());
        assert_ne!(a.thumbnail_key(), other.thumbnail_key());
        assert_eq!(a.thumbnail_key().len(), 16);
    }
}

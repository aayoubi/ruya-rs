//! Windows' own icons for the panel's Mirroring card, the quick-switch chips and the window list
//! (C#: `WindowIcon`). Asking a window for its icon can wait on that app, so it happens on a
//! background thread; until it arrives (or when there is none) callers show a glyph instead.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::*;
use ruya_core::window::WindowId;
use ruya_win::windowing::enumerator;

/// Past this many windows the cache starts again (closed windows' icons go with it).
const MAX: usize = 256;

enum Slot {
    Pending,
    Ready(Option<Arc<RenderImage>>),
}

thread_local! {
    static CACHE: RefCell<HashMap<WindowId, Slot>> = RefCell::new(HashMap::new());
}

/// The window's icon, if it has one and it has been read; asks for it the first time.
pub fn of(w: WindowId, cx: &App) -> Option<Arc<RenderImage>> {
    let known = CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > MAX {
            c.clear();
        }
        match c.get(&w) {
            Some(Slot::Ready(i)) => Some(i.clone()),
            Some(Slot::Pending) => Some(None),
            None => {
                c.insert(w, Slot::Pending);
                None
            }
        }
    });
    if let Some(icon) = known {
        return icon;
    }
    cx.spawn(async move |cx| {
        let pixels = cx
            .background_executor()
            .spawn(async move {
                let icon = enumerator::small_icon(enumerator::hwnd(w));
                if icon == 0 { None } else { enumerator::icon_bgra(icon) }
            })
            .await;
        let image = pixels.and_then(|(width, height, bgra)| {
            let buf = image::RgbaImage::from_raw(width, height, bgra)?; // BGRA, as GPUI expects
            Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
        });
        cx.update(|cx| {
            CACHE.with(|c| c.borrow_mut().insert(w, Slot::Ready(image)));
            cx.refresh_windows();
        });
    })
    .detach();
    None
}

/// The icon at `size` DIPs, or `fallback` (a Segoe Fluent glyph) without one.
pub fn element(w: Option<WindowId>, fallback: &'static str, size: f32, cx: &App) -> AnyElement {
    match w.and_then(|w| of(w, cx)) {
        Some(i) => img(ImageSource::Render(i)).size(px(size)).flex_none().into_any_element(),
        None => crate::icons::sized(fallback, size - 2.0).into_any_element(),
    }
}

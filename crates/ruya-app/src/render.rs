//! `Ruya --render-ui DIR` (C#: `make ui-renders`): a PNG of every surface, in light and dark, for
//! reviewing the look without clicking through the app. Drives the app the way the self-test does
//! (through the model, with a throwaway settings store, never taking the foreground), shares a
//! probe window instead of anything on screen, and exits.
//!
//! Every picture holds only Ruya's own windows, except `list-*.png`: the window list shows the
//! titles of the windows that are open.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::theme::ThemeMode;
use gpui_kit::*;
use ruya_core::geometry::{CropInsets, RectI};
use ruya_core::presentation::PresentationState;
use ruya_core::scenes::SwitchItem;
use ruya_win::capture::snapshot;
use ruya_win::graphics::Gpu;
use ruya_win::windowing::probe::ProbeWindows;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::model::ruya;
use crate::panel::PanelMode;
use crate::selftest::{Ui, visible, wait};

pub fn start(dir: String, cx: &mut App) {
    let ui = crate::selftest::runner(cx);
    std::thread::spawn(move || {
        let code = match run(&dir, &ui) {
            Ok(n) => {
                println!("RENDERED {n} pictures into {dir}");
                0
            }
            Err(e) => {
                println!("RENDER FAILED: {e}");
                1
            }
        };
        ui.run(|cx| crate::theme::force(None, cx));
        if let Some(t) = crate::tray() {
            t.remove();
        }
        std::process::exit(code);
    });
}

struct Shots<'a> {
    ui: &'a Ui,
    dir: PathBuf,
    gpu: Arc<Gpu>,
    count: usize,
}

impl Shots<'_> {
    /// Waits for `hwnd()` to show and settle, then saves it as `name.png`.
    fn take(&mut self, name: &str, hwnd: impl Fn() -> Option<HWND>) -> Result<(), String> {
        if !wait(|| hwnd().is_some_and(visible), 3000) {
            return Err(format!("{name}: the window did not show"));
        }
        std::thread::sleep(Duration::from_millis(500)); // laid out, painted, theme applied
        let h = hwnd().ok_or(format!("{name}: the window went away"))?;
        // GPUI presents only on change; a repaint gives the capture its first frame.
        let ui = self.ui;
        let nudge = || ui.run(|cx| cx.refresh_windows());
        let shot = snapshot::window(&self.gpu, h, Duration::from_secs(3), &nudge).map_err(|e| {
            format!("{name}: {e} (affinity {:#x}, {})", ruya_win::windowing::exclusion::affinity(h), ruya_win::windowing::info::describe(h))
        })?;
        let path = self.dir.join(format!("{name}.png"));
        image::save_buffer(&path, &shot.rgba, shot.width, shot.height, image::ExtendedColorType::Rgba8)
            .map_err(|e| format!("{name}: {e}"))?;
        println!("{}  {} × {}", path.display(), shot.width, shot.height);
        self.count += 1;
        Ok(())
    }
}

/// "Spotlight & zoom" → "spotlight-zoom".
fn slug(s: &str) -> String {
    s.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-")
}

fn close(h: Option<HWND>) {
    if let Some(h) = h {
        unsafe {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        wait(|| !visible(h), 2000);
    }
}

fn work_area() -> RECT {
    let mut wa = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    wa
}

fn run(dir: &str, ui: &Ui) -> Result<usize, String> {
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let gpu = Arc::new(Gpu::new().map_err(|e| e.message().to_string())?);
    let mut shots = Shots { ui, dir, gpu, count: 0 };
    if !wait(|| crate::panel::hwnd().is_some_and(visible), 5000) {
        return Err("the panel did not show".into());
    }
    let wa = work_area();
    // What gets shared: a probe window (a plain colour), never anything of the user's.
    let probes = ProbeWindows::open(&[(0x6D4AD8, RectI::new(wa.left + 60, wa.top + 60, 480, 270))]).map_err(|e| e.message().to_string())?;
    let probe = probes.windows()[0];

    for (mode, name) in [(ThemeMode::Light, "light"), (ThemeMode::Dark, "dark")] {
        ui.run(move |cx| crate::theme::force(Some(mode), cx));

        // --- idle
        ui.run(crate::panel::show);
        ui.run(|cx| ruya(cx).update(cx, |r, cx| r.restart_tour(cx)));
        shots.take(&format!("panel-tour-{name}"), crate::panel::hwnd)?;
        ui.run(|cx| ruya(cx).update(cx, |r, cx| r.end_tour(cx)));
        shots.take(&format!("panel-idle-{name}"), crate::panel::hwnd)?;
        let (ax, ay) = (wa.right - 60, wa.bottom);
        ui.run(move |cx| crate::menu::open_at(ax, ay, false, cx));
        shots.take(&format!("menu-idle-{name}"), crate::menu::hwnd)?;
        close(crate::menu::hwnd());
        ui.run(crate::help::open);
        shots.take(&format!("shortcuts-{name}"), crate::help::hwnd)?;
        ui.run(crate::help::close);
        for (i, section) in ruya_core::settings::draft::SECTIONS.iter().enumerate() {
            ui.run(move |cx| crate::settings::open_with(Some(i), false, cx));
            let slug = slug(section);
            shots.take(&format!("settings-{slug}-{name}"), crate::settings::hwnd)?;
        }
        close(crate::settings::hwnd());

        // --- sharing the probe, ticked for quick switch (chips and Follow me show)
        ui.run(move |cx| {
            ruya(cx).update(cx, |r, cx| {
                r.share_window(probe, CropInsets::NONE, cx);
                r.toggle_quick(SwitchItem::Window(probe), cx);
            })
        });
        if !wait(|| ui.run(|cx| ruya(cx).read(cx).is_sharing()), 3000) {
            return Err("the probe share did not start".into());
        }
        ui.run(|cx| crate::panel::set_mode(PanelMode::Full, cx));
        std::thread::sleep(Duration::from_millis(800)); // the preview's first frames
        shots.take(&format!("panel-tip-{name}"), crate::panel::hwnd)?; // the reminder to share Ruya's window
        ui.run(|cx| ruya(cx).update(cx, |r, cx| r.dismiss_share_tip(cx)));
        shots.take(&format!("panel-sharing-{name}"), crate::panel::hwnd)?;
        ui.run(|cx| ruya(cx).update(cx, |r, cx| r.notify("The shared monitor was disconnected.", cx)));
        shots.take(&format!("panel-notice-{name}"), crate::panel::hwnd)?;
        ui.run(|cx| ruya(cx).update(cx, |r, cx| r.dismiss_notice(cx)));
        ui.run(|cx| ruya(cx).update(cx, |r, cx| r.save_scene(cx))); // a scene, with its thumbnail
        shots.take(&format!("panel-scenes-{name}"), crate::panel::hwnd)?;
        ui.run(|cx| ruya(cx).update(cx, |r, cx| r.toggle_compact(cx)));
        shots.take(&format!("panel-compact-{name}"), crate::panel::hwnd)?;
        ui.run(|cx| ruya(cx).update(cx, |r, cx| r.toggle_compact(cx)));
        ui.run(|cx| crate::menu::open_here(crate::menu::Source::Screens, cx));
        shots.take(&format!("menu-screens-{name}"), crate::menu::hwnd)?;
        ui.run(crate::menu::close);
        ui.run(crate::colour::open);
        shots.take(&format!("colour-{name}"), crate::colour::hwnd)?;
        ui.run(crate::colour::close);
        ui.run(move |cx| crate::menu::open_at(ax, ay, false, cx));
        shots.take(&format!("menu-sharing-{name}"), crate::menu::hwnd)?;
        close(crate::menu::hwnd());
        ui.run(crate::list::open);
        shots.take(&format!("list-{name}"), crate::list::hwnd)?;
        ui.run(crate::list::close);
        ui.run(|cx| crate::panel::set_mode(PanelMode::Strip, cx));
        shots.take(&format!("strip-{name}"), crate::panel::hwnd)?;
        ui.run(|cx| crate::menu::open_here(crate::menu::Source::Strip, cx));
        shots.take(&format!("menu-strip-{name}"), crate::menu::hwnd)?;
        ui.run(crate::menu::close);
        ui.run(|cx| crate::osd::show_for(PresentationState::Frozen, Duration::from_secs(5), cx));
        shots.take(&format!("toast-{name}"), crate::osd::hwnd)?;
        ui.run(|_| crate::osd::close());
        ui.run(|cx| crate::panel::set_mode(PanelMode::Full, cx));
        ui.run(move |cx| {
            ruya(cx).update(cx, |r, cx| {
                r.stop(cx);
                r.toggle_quick(SwitchItem::Window(probe), cx);
            })
        });
        wait(|| !ui.run(|cx| ruya(cx).read(cx).is_sharing()), 3000);
    }
    drop(probes);
    Ok(shots.count)
}

#[cfg(test)]
mod tests {
    use super::slug;

    #[test]
    fn slugs_keep_letters_and_digits() {
        assert_eq!(slug("Spotlight & zoom"), "spotlight-zoom");
        assert_eq!(slug("Frame colours"), "frame-colours");
    }
}

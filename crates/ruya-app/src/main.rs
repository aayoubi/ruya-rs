//! Ruya: share part of your screen in a meeting, without the meeting app ever seeing the rest.
//!
//! M5 shell: the sharing session behind a control panel that never takes focus, pickers, hotkeys,
//! Follow me and the tray icon.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_icons;
mod args;
mod colour;
mod help;
mod hwnd;
mod icons;
mod list;
mod logging;
mod look;
mod menu;
mod model;
mod osd;
mod panel;
mod pickers;
mod render;
mod selftest;
mod selftest_input;
mod settings;
mod single;
mod theme;
mod thumbnails;
mod tray;

use std::sync::atomic::{AtomicIsize, Ordering};

use gpui_kit::*;
use ruya_win::shell::tray::{Tray, TrayEvent, TrayHandle};
use ruya_win::windowing::exclusion::ExclusionNet;

use crate::args::Args;

/// The tray icon's window, for removing the icon on quit from any thread.
static TRAY: AtomicIsize = AtomicIsize::new(0);

fn main() {
    let _log = logging::init();
    let args = Args::parse(std::env::args().skip(1));
    tracing::info!(?args, "arguments");
    // The self-test runs beside a real instance; it neither claims nor signals.
    let unattended = args.self_test || args.render_ui.is_some();
    let show_requests = if unattended {
        None
    } else {
        match single::claim() {
            single::Instance::First(rx) => Some(rx),
            single::Instance::Second => {
                tracing::info!("Ruya already runs: asked it to show its panel");
                return;
            }
        }
    };
    // Before any window exists (C#: CaptureExclusion.Disabled).
    ruya_win::windowing::exclusion::set_disabled(args.demo || args.render_ui.is_some());

    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        theme::apply(None, cx);

        if args.demo || args.render_ui.is_some() {
            tracing::warn!("demo or render mode: nothing is excluded from capture");
        } else {
            match ExclusionNet::install() {
                // Lives as long as the process: unhooking would let new popups into the share.
                Ok(net) => std::mem::forget(net),
                Err(e) => tracing::error!("exclusion net not installed: {e}"),
            }
        }

        match Tray::new("Ruya") {
            Ok((tray, events)) => {
                TRAY.store(tray.handle().hwnd().0 as isize, Ordering::SeqCst);
                std::mem::forget(tray); // removed explicitly on quit
                cx.spawn(async move |cx| {
                    while let Ok(ev) = events.recv().await {
                        tracing::debug!(?ev, "tray");
                        match ev {
                            TrayEvent::Select { .. } => cx.update(panel::toggle),
                            TrayEvent::Context { x, y } => cx.update(|cx| menu::open(x, y, cx)),
                            TrayEvent::NotificationClicked => cx.update(panel::show),
                        }
                    }
                })
                .detach();
            }
            Err(e) => tracing::error!("tray icon not created: {e}"),
        }

        let ruya = model::Ruya::init(unattended, cx);
        panel::open(args.clone(), cx);
        if let Some(rx) = show_requests {
            cx.spawn(async move |cx| {
                while rx.recv().await.is_ok() {
                    cx.update(panel::show);
                }
            })
            .detach();
        }
        if let Some(region) = args.share_region {
            // Once the event loop runs (C#: after the panel is shown).
            cx.spawn(async move |cx| cx.update(|cx| ruya.update(cx, |r, cx| r.share_region(region, cx)))).detach();
        }
    });
    tracing::info!("Ruya exiting");
}

/// Quits the app: removes the tray icon first (a dead icon would stay until hovered).
pub fn quit(cx: &mut App) {
    if let Some(t) = tray() {
        t.remove();
    }
    cx.quit();
}

pub fn tray() -> Option<TrayHandle> {
    let h = TRAY.load(Ordering::SeqCst);
    (h != 0).then(|| TrayHandle::from_raw(h))
}

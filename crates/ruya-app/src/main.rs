//! Ruya: share part of your screen in a meeting, without the meeting app ever seeing the rest.
//!
//! M0 shell: logging, exclusion net, tray icon and a "hello" control panel that never takes focus.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod args;
mod hwnd;
mod logging;
mod panel;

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
    // Before any window exists (C#: CaptureExclusion.Disabled).
    ruya_win::windowing::exclusion::set_disabled(args.demo);

    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::component::theme::Theme::sync_system_appearance(None, cx);

        if args.demo {
            tracing::warn!("demo mode: nothing is excluded from capture");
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
                            TrayEvent::Context { .. } => tracing::info!("tray menu arrives in M5"),
                        }
                    }
                })
                .detach();
            }
            Err(e) => tracing::error!("tray icon not created: {e}"),
        }

        panel::open(args.clone(), cx);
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

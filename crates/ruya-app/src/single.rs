//! One Ruya per session (C#: `SingleInstance`). The first instance owns the named mutex
//! `Local\Ruya.App`; a later one sets the event `Local\Ruya.App.Show`, which asks the first to show
//! its panel, and exits.

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject,
};
use windows::core::w;

pub enum Instance {
    /// This is the first: the receiver gets one message per "show yourself" request.
    First(async_channel::Receiver<()>),
    /// Another instance runs; it has been asked to show its panel.
    Second,
}

pub fn claim() -> Instance {
    unsafe {
        // Not owned: its existence marks the first instance. Leaked: it lives as long as the process.
        let mutex = CreateMutexW(None, false, w!("Local\\Ruya.App"));
        if mutex.is_err() || GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(show) = OpenEventW(EVENT_MODIFY_STATE, false, w!("Local\\Ruya.App.Show")) {
                let _ = SetEvent(show);
            }
            return Instance::Second;
        }
        let (tx, rx) = async_channel::unbounded();
        match CreateEventW(None, false, false, w!("Local\\Ruya.App.Show")) {
            Ok(show) => {
                let show = show.0 as isize;
                std::thread::Builder::new()
                    .name("SingleInstance".into())
                    .spawn(move || {
                        while WaitForSingleObject(HANDLE(show as *mut _), INFINITE) == WAIT_OBJECT_0 {
                            if tx.send_blocking(()).is_err() {
                                break;
                            }
                        }
                    })
                    .expect("spawn single-instance thread");
            }
            Err(e) => tracing::warn!("a second start will not show this panel: {e}"),
        }
        Instance::First(rx)
    }
}

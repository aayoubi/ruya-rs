//! Presenter-only overlays (C#: `Ruya.App.Overlays`; spike S11): raw layered windows on a thread
//! of their own, so a hung app or a busy UI thread never stalls them. The UI thread sends what to
//! show ([`OverlayCommand`]) and hears back what the presenter did ([`OverlayEvent`]).

mod frame;
pub mod layered;

use std::sync::mpsc;
use std::thread::JoinHandle;

pub use frame::{BAND, BORDER, FrameSpec, SNAP_DISTANCE};
use ruya_core::geometry::RectI;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::windowing::message_window::MessageWindow;

pub enum OverlayCommand {
    /// Shows the frame around the shared area, or hides it.
    Frame(Option<FrameSpec>),
    /// Runs on the overlay thread (tests).
    Run(Box<dyn FnOnce() + Send>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OverlayEvent {
    /// The presenter dragged, resized or nudged the frame: share this area.
    FrameRequested(RectI),
}

const WM_COMMAND_READY: u32 = WM_APP + 0x41;

/// The handle the UI thread keeps. Dropping it closes the overlays and stops the thread.
pub struct Overlays {
    window: isize,
    frame: isize,
    commands: mpsc::Sender<OverlayCommand>,
    thread: Option<JoinHandle<()>>,
}

impl Overlays {
    pub fn start() -> windows::core::Result<(Overlays, async_channel::Receiver<OverlayEvent>)> {
        let (events_tx, events_rx) = async_channel::unbounded();
        let (cmd_tx, cmd_rx) = mpsc::channel::<OverlayCommand>();
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("Ruya overlays".into())
            .spawn(move || {
                let ev = events_tx.clone();
                let frame = match frame::Frame::new(Box::new(move |r| {
                    let _ = ev.try_send(OverlayEvent::FrameRequested(r));
                })) {
                    Ok(f) => f,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let f = std::rc::Rc::downgrade(&frame);
                let window = MessageWindow::new(
                    Box::new(move |msg, _, _| match msg {
                        WM_COMMAND_READY => {
                            while let Ok(c) = cmd_rx.try_recv() {
                                match c {
                                    OverlayCommand::Frame(spec) => {
                                        if let Some(f) = f.upgrade() {
                                            f.set(spec);
                                        }
                                    }
                                    OverlayCommand::Run(job) => job(),
                                }
                            }
                            Some(0)
                        }
                        WM_CLOSE => {
                            unsafe { PostQuitMessage(0) };
                            Some(0)
                        }
                        _ => None,
                    }),
                    false,
                    "Ruya overlays",
                );
                let window = match window {
                    Ok(w) => w,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok((window.hwnd().0 as isize, frame.hwnd().0 as isize)));
                unsafe {
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                drop(frame);
                drop(window);
            })
            .expect("spawn overlay thread");
        let (window, frame) = ready_rx.recv().map_err(|_| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))??;
        Ok((Overlays { window, frame, commands: cmd_tx, thread: Some(thread) }, events_rx))
    }

    pub fn send(&self, command: OverlayCommand) {
        if self.commands.send(command).is_ok() {
            unsafe {
                let _ = PostMessageW(Some(HWND(self.window as *mut _)), WM_COMMAND_READY, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// The frame's window (tests look at it).
    pub fn frame_hwnd(&self) -> HWND {
        HWND(self.frame as *mut _)
    }
}

impl Drop for Overlays {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(Some(HWND(self.window as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

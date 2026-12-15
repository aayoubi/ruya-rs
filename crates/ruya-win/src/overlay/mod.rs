//! Presenter-only overlays (C#: `Ruya.App.Overlays`; spike S11): raw layered windows on a thread
//! of their own, so a hung app or a busy UI thread never stalls them. The UI thread sends what to
//! show ([`OverlayCommand`]) and hears back what the presenter did ([`OverlayEvent`]).

mod frame;
mod ink;
pub mod layered;
pub mod pen_cursor;

use std::rc::Rc;
use std::sync::mpsc;
use std::thread::JoinHandle;

pub use frame::{BAND, BORDER, FrameSpec, SNAP_DISTANCE};
pub use ink::InkSpec;
use ruya_core::geometry::{PointI, RectI};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::windowing::message_window::MessageWindow;

pub enum OverlayCommand {
    /// Shows the frame around the shared area, or hides it.
    Frame(Option<FrameSpec>),
    /// Shows the presenter's ink and redaction boxes over the shared area (catching the mouse in
    /// draw or redact mode), or hides them.
    Ink(Option<InkSpec>),
    /// Runs on the overlay thread (tests).
    Run(Box<dyn FnOnce() + Send>),
    /// Presenter input without the mouse (tests).
    #[doc(hidden)]
    Simulate(Simulated),
}

/// Presenter input for tests (screen points, physical px).
#[doc(hidden)]
#[derive(Clone, Debug)]
pub enum Simulated {
    /// A press on the frame at `from`, a move to `to`, then a release if `release`.
    FrameDrag { from: PointI, to: PointI, shift: bool, release: bool },
    /// A stroke through `points` with `(ctrl, shift, alt)` held at the press.
    InkStroke { points: Vec<PointI>, modifiers: (bool, bool, bool) },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OverlayEvent {
    /// The presenter dragged, resized or nudged the frame: share this area.
    FrameRequested(RectI),
}

const WM_COMMAND_READY: u32 = WM_APP + 0x41;

/// The overlay thread's windows (as integers: handles are not `Send`).
struct Handles {
    window: isize,
    frame: isize,
    ink: isize,
}

/// The handle the UI thread keeps. Dropping it closes the overlays and stops the thread.
pub struct Overlays {
    handles: Handles,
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
                let made = (|| -> windows::core::Result<_> {
                    let ink = ink::Ink::new()?;
                    let ev = events_tx.clone();
                    let frame = frame::Frame::new(Box::new(move |r| {
                        let _ = ev.try_send(OverlayEvent::FrameRequested(r));
                    }))?;
                    let (f, i) = (Rc::downgrade(&frame), Rc::downgrade(&ink));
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
                                        OverlayCommand::Ink(spec) => {
                                            if let Some(i) = i.upgrade() {
                                                i.set(spec);
                                            }
                                        }
                                        OverlayCommand::Run(job) => job(),
                                        OverlayCommand::Simulate(Simulated::FrameDrag { from, to, shift, release }) => {
                                            if let Some(f) = f.upgrade() {
                                                f.simulate_drag(from, to, shift, release);
                                            }
                                        }
                                        OverlayCommand::Simulate(Simulated::InkStroke { points, modifiers }) => {
                                            if let Some(i) = i.upgrade() {
                                                i.simulate(&points, modifiers);
                                            }
                                        }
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
                    )?;
                    Ok((window, frame, ink))
                })();
                let (window, frame, ink) = match made {
                    Ok(m) => m,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let handles = Handles { window: window.hwnd().0 as isize, frame: frame.hwnd().0 as isize, ink: ink.hwnd().0 as isize };
                let _ = ready_tx.send(Ok(handles));
                unsafe {
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                drop(frame);
                drop(ink);
                drop(window);
            })
            .expect("spawn overlay thread");
        let handles = ready_rx.recv().map_err(|_| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))??;
        Ok((Overlays { handles, commands: cmd_tx, thread: Some(thread) }, events_rx))
    }

    pub fn send(&self, command: OverlayCommand) {
        if self.commands.send(command).is_ok() {
            unsafe {
                let _ = PostMessageW(Some(HWND(self.handles.window as *mut _)), WM_COMMAND_READY, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// Waits (up to 2 s) until the overlay thread has handled everything sent so far.
    pub fn flush(&self) -> bool {
        let (tx, rx) = mpsc::channel();
        self.send(OverlayCommand::Run(Box::new(move || {
            let _ = tx.send(());
        })));
        rx.recv_timeout(std::time::Duration::from_secs(2)).is_ok()
    }

    /// The frame's window (tests look at it).
    pub fn frame_hwnd(&self) -> HWND {
        HWND(self.handles.frame as *mut _)
    }

    /// The ink overlay's window (tests look at it).
    pub fn ink_hwnd(&self) -> HWND {
        HWND(self.handles.ink as *mut _)
    }
}

impl Drop for Overlays {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(Some(HWND(self.handles.window as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

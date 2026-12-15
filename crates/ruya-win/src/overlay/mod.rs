//! Presenter-only overlays (C#: `Ruya.App.Overlays`; spike S11): raw layered windows on a thread
//! of their own, so a hung app or a busy UI thread never stalls them. The UI thread sends what to
//! show ([`OverlayCommand`]) and hears back what the presenter did ([`OverlayEvent`]).

mod frame;
mod ink;
pub mod layered;
pub mod pen_cursor;

use std::cell::RefCell;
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
    /// Shows the frame around the shared area, or hides it (a single share: tile 0; any other
    /// tile's frame hides).
    Frame(Option<FrameSpec>),
    /// Shows the presenter's ink and redaction boxes over the shared area (catching the mouse in
    /// draw or redact mode), or hides them (tile 0, as `Frame`).
    Ink(Option<InkSpec>),
    /// A frame per tile, in tile order (`None`: that tile has none, e.g. its window closed);
    /// tiles past the end have none.
    Frames(Vec<Option<FrameSpec>>),
    /// An ink overlay per tile, in tile order.
    Inks(Vec<Option<InkSpec>>),
    /// Runs on the overlay thread (tests).
    Run(Box<dyn FnOnce() + Send>),
    /// Presenter input without the mouse (tests).
    #[doc(hidden)]
    Simulate(Simulated),
    /// Tile `.0`'s overlays (tests).
    #[doc(hidden)]
    Inspect(usize, mpsc::Sender<TileOverlays>),
}

/// A tile's overlay windows and the parts they leave out (window coordinates), for tests.
#[derive(Clone, Debug, Default)]
pub struct TileOverlays {
    pub frame: Option<(isize, Vec<RectI>)>,
    pub ink: Option<(isize, Vec<RectI>)>,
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
    /// The presenter dragged, resized or nudged tile `.0`'s frame: share this area.
    FrameRequested(usize, RectI),
}

/// The overlays of every tile, made as tiles need them (C#: one frame and one ink overlay per
/// `ShareTile`). Overlay thread only.
struct Slots {
    frames: Vec<Rc<frame::Frame>>,
    inks: Vec<Rc<ink::Ink>>,
    events: async_channel::Sender<OverlayEvent>,
}

impl Slots {
    fn frame(&mut self, i: usize) -> Option<Rc<frame::Frame>> {
        while self.frames.len() <= i {
            let ev = self.events.clone();
            let tile = self.frames.len();
            let f = frame::Frame::new(Box::new(move |r| {
                let _ = ev.try_send(OverlayEvent::FrameRequested(tile, r));
            }))
            .inspect_err(|e| tracing::error!("no frame for tile {tile}: {e}"))
            .ok()?;
            self.frames.push(f);
        }
        Some(self.frames[i].clone())
    }

    fn ink(&mut self, i: usize) -> Option<Rc<ink::Ink>> {
        while self.inks.len() <= i {
            let tile = self.inks.len();
            self.inks.push(ink::Ink::new().inspect_err(|e| tracing::error!("no ink overlay for tile {tile}: {e}")).ok()?);
        }
        Some(self.inks[i].clone())
    }

    fn set_frames(&mut self, specs: Vec<Option<FrameSpec>>) {
        let n = specs.len();
        for (i, spec) in specs.into_iter().enumerate() {
            match spec {
                Some(spec) => {
                    if let Some(f) = self.frame(i) {
                        f.set(Some(spec));
                    }
                }
                None => {
                    if let Some(f) = self.frames.get(i) {
                        f.set(None);
                    }
                }
            }
        }
        for f in self.frames.iter().skip(n) {
            f.set(None);
        }
    }

    fn set_inks(&mut self, specs: Vec<Option<InkSpec>>) {
        let n = specs.len();
        for (i, spec) in specs.into_iter().enumerate() {
            match spec {
                Some(spec) => {
                    if let Some(k) = self.ink(i) {
                        k.set(Some(spec));
                    }
                }
                None => {
                    if let Some(k) = self.inks.get(i) {
                        k.set(None);
                    }
                }
            }
        }
        for k in self.inks.iter().skip(n) {
            k.set(None);
        }
    }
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
                    // Tile 0's overlays exist from the start (their handles are known up front).
                    let ink = ink::Ink::new()?;
                    let ev = events_tx.clone();
                    let frame = frame::Frame::new(Box::new(move |r| {
                        let _ = ev.try_send(OverlayEvent::FrameRequested(0, r));
                    }))?;
                    let slots = Rc::new(RefCell::new(Slots { frames: vec![frame], inks: vec![ink], events: events_tx.clone() }));
                    let s = Rc::downgrade(&slots);
                    let window = MessageWindow::new(
                        Box::new(move |msg, _, _| match msg {
                            WM_COMMAND_READY => {
                                let Some(slots) = s.upgrade() else { return Some(0) };
                                while let Ok(c) = cmd_rx.try_recv() {
                                    let mut sl = slots.borrow_mut();
                                    match c {
                                        OverlayCommand::Frame(spec) => sl.set_frames(vec![spec]),
                                        OverlayCommand::Ink(spec) => sl.set_inks(vec![spec]),
                                        OverlayCommand::Frames(specs) => sl.set_frames(specs),
                                        OverlayCommand::Inks(specs) => sl.set_inks(specs),
                                        OverlayCommand::Run(job) => {
                                            drop(sl);
                                            job();
                                        }
                                        OverlayCommand::Simulate(Simulated::FrameDrag { from, to, shift, release }) => {
                                            let f = sl.frames[0].clone();
                                            drop(sl);
                                            f.simulate_drag(from, to, shift, release);
                                        }
                                        OverlayCommand::Simulate(Simulated::InkStroke { points, modifiers }) => {
                                            // The tile whose ink overlay is under the first point (tile 0 if none).
                                            let first = points.first().copied().unwrap_or_default();
                                            let k =
                                                sl.inks.iter().find(|k| k.catches(first)).cloned().unwrap_or_else(|| sl.inks[0].clone());
                                            drop(sl);
                                            k.simulate(&points, modifiers);
                                        }
                                        OverlayCommand::Inspect(tile, reply) => {
                                            let _ = reply.send(TileOverlays {
                                                frame: sl.frames.get(tile).map(|f| (f.hwnd().0 as isize, f.holes())),
                                                ink: sl.inks.get(tile).map(|k| (k.hwnd().0 as isize, k.holes())),
                                            });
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
                    Ok((window, slots))
                })();
                let (window, slots) = match made {
                    Ok(m) => m,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let handles = {
                    let sl = slots.borrow();
                    Handles { window: window.hwnd().0 as isize, frame: sl.frames[0].hwnd().0 as isize, ink: sl.inks[0].hwnd().0 as isize }
                };
                let _ = ready_tx.send(Ok(handles));
                unsafe {
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                drop(slots); // the overlays close before the window that hands them commands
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

    /// Tile `tile`'s overlay windows and the parts they leave out for tiled windows in front (tests).
    pub fn inspect(&self, tile: usize) -> TileOverlays {
        let (tx, rx) = mpsc::channel();
        self.send(OverlayCommand::Inspect(tile, tx));
        rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or_default()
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

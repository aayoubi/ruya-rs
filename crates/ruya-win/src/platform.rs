//! The platform thread (plan §2.3): its own message pump hosting the global hotkeys, the
//! low-level input hooks, the foreground watcher, the tracker of the shared window and the
//! outside-click watch. The UI thread talks to it with [`PlatformCommand`]s and hears back through
//! [`PlatformEvent`]s on an `async-channel`, so GPUI can await them.
//!
//! Hook callbacks only note the input and return: nothing on this thread waits on another
//! process (no message without a timeout), so a hung app never delays them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ruya_core::geometry::PointI;
use ruya_core::input::HotkeyChord;
use ruya_core::scenes::FollowMe;
use ruya_core::window::WindowId;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::input::{GlobalHotkeys, HotkeyRegistration, InputEvent, LowLevelHooks};
use crate::windowing::enumerator::{hwnd, id};
use crate::windowing::foreground::ForegroundWatcher;
use crate::windowing::message_window::MessageWindow;
use crate::windowing::tracker::{TrackerEvent, WindowTracker};

/// Work for the platform thread.
pub enum PlatformCommand {
    /// Answered with [`PlatformEvent::HotkeyRegistered`].
    RegisterHotkey {
        id: String,
        chord: HotkeyChord,
    },
    UnregisterHotkey(String),
    UnregisterAllHotkeys,
    /// Follows one window (the shared one); replaces the previous tracker. `None` stops.
    Track(Option<WindowId>),
    /// Reports presses outside all of these windows as [`PlatformEvent::OutsideClick`] (a
    /// never-active popup closes on them, S4). Empty stops.
    WatchOutsideClicks(Vec<WindowId>),
    /// A switch used up the input that led to it (Follow me).
    ForgetInput,
    /// Runs on the platform thread (tests, one-off Win32 work that must run there).
    Run(Box<dyn FnOnce() + Send>),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PlatformEvent {
    HotkeyPressed(String),
    HotkeyRegistered {
        id: String,
        result: HotkeyRegistration,
    },
    /// A window came to the front (as its root owner). `ms_since_input`: how long ago the
    /// presenter last clicked or pressed an app-switching key, `None` if not since the last switch.
    Foreground {
        window: WindowId,
        ms_since_input: Option<u64>,
    },
    /// About the tracked window.
    Tracked {
        window: WindowId,
        event: TrackerEvent,
    },
    OutsideClick(PointI),
    /// A mouse button went down anywhere (C#: hooks' `MouseDown`, for click ripples).
    MouseDown(PointI),
}

const WM_COMMAND_READY: u32 = WM_APP + 0x40;

/// The handle the UI thread keeps. Dropping it stops the thread.
pub struct Platform {
    window: isize,
    commands: mpsc::Sender<PlatformCommand>,
    thread: Option<JoinHandle<()>>,
}

impl Platform {
    pub fn start() -> windows::core::Result<(Platform, async_channel::Receiver<PlatformEvent>)> {
        let (events_tx, events_rx) = async_channel::unbounded();
        let (cmd_tx, cmd_rx) = mpsc::channel::<PlatformCommand>();
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("Ruya platform".into())
            .spawn(move || match Host::new(events_tx, cmd_rx) {
                Ok(host) => {
                    let _ = ready_tx.send(Ok(host.window.hwnd().0 as isize));
                    host.pump();
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            })
            .expect("spawn platform thread");
        let window = ready_rx.recv().map_err(|_| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))??;
        Ok((Platform { window, commands: cmd_tx, thread: Some(thread) }, events_rx))
    }

    pub fn send(&self, command: PlatformCommand) {
        if self.commands.send(command).is_ok() {
            unsafe {
                let _ = PostMessageW(Some(HWND(self.window as *mut _)), WM_COMMAND_READY, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// Runs `f` on the platform thread and waits for its result. `None` if the thread is gone or
    /// doesn't answer within `timeout`.
    pub fn call<T: Send + 'static>(&self, timeout: Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (tx, rx) = mpsc::channel();
        self.send(PlatformCommand::Run(Box::new(move || {
            let _ = tx.send(f());
        })));
        rx.recv_timeout(timeout).ok()
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(Some(HWND(self.window as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Everything that lives on the platform thread.
struct Host {
    window: MessageWindow,
    state: Rc<State>,
    _hooks: LowLevelHooks,
    _foreground: ForegroundWatcher,
}

struct State {
    events: async_channel::Sender<PlatformEvent>,
    commands: mpsc::Receiver<PlatformCommand>,
    hotkeys: RefCell<Option<GlobalHotkeys>>,
    tracker: RefCell<Option<WindowTracker>>,
    outside: RefCell<Vec<WindowId>>,
    last_input: Cell<Option<Instant>>,
}

impl State {
    fn emit(&self, e: PlatformEvent) {
        let _ = self.events.try_send(e);
    }

    fn run(&self, c: PlatformCommand) {
        match c {
            PlatformCommand::RegisterHotkey { id, chord } => {
                let result = self.hotkeys.borrow_mut().as_mut().map_or(HotkeyRegistration::Invalid, |h| h.register(&id, chord));
                self.emit(PlatformEvent::HotkeyRegistered { id, result });
            }
            PlatformCommand::UnregisterHotkey(id) => {
                if let Some(h) = self.hotkeys.borrow_mut().as_mut() {
                    h.unregister(&id);
                }
            }
            PlatformCommand::UnregisterAllHotkeys => {
                if let Some(h) = self.hotkeys.borrow_mut().as_mut() {
                    h.unregister_all();
                }
            }
            PlatformCommand::Track(window) => {
                let old = self.tracker.borrow_mut().take();
                drop(old);
                if let Some(w) = window {
                    let events = self.events.clone();
                    let t = WindowTracker::new(hwnd(w), move |event| {
                        let _ = events.try_send(PlatformEvent::Tracked { window: w, event });
                    });
                    *self.tracker.borrow_mut() = Some(t);
                }
            }
            PlatformCommand::WatchOutsideClicks(windows) => *self.outside.borrow_mut() = windows,
            PlatformCommand::ForgetInput => self.last_input.set(None),
            PlatformCommand::Run(f) => f(),
        }
    }

    /// Inline in the hook: only notes the time.
    fn note_input(&self, e: &InputEvent) {
        let presenter = match *e {
            InputEvent::MouseDown { .. } => true,
            // Releases count too: a long Alt+Tab browse switches when Alt goes up.
            InputEvent::Key { vk, .. } => FollowMe::is_presenter_key(vk),
        };
        if presenter {
            self.last_input.set(Some(Instant::now()));
        }
    }

    fn after_input(&self, e: &InputEvent) {
        let InputEvent::MouseDown { at, .. } = *e else { return };
        self.emit(PlatformEvent::MouseDown(at));
        let watched = self.outside.borrow();
        if watched.is_empty() {
            return;
        }
        let inside = watched.iter().any(|w| {
            let mut r = RECT::default();
            unsafe { GetWindowRect(hwnd(*w), &mut r).is_ok() && at.x >= r.left && at.x < r.right && at.y >= r.top && at.y < r.bottom }
        });
        if !inside {
            self.emit(PlatformEvent::OutsideClick(at));
        }
    }
}

impl Host {
    fn new(events: async_channel::Sender<PlatformEvent>, commands: mpsc::Receiver<PlatformCommand>) -> windows::core::Result<Self> {
        let state = Rc::new(State {
            events,
            commands,
            hotkeys: RefCell::new(None),
            tracker: RefCell::new(None),
            outside: RefCell::new(Vec::new()),
            last_input: Cell::new(None),
        });
        let s = Rc::downgrade(&state);
        let window = MessageWindow::new(
            Box::new(move |msg, _, _| match msg {
                WM_COMMAND_READY => {
                    if let Some(s) = s.upgrade() {
                        while let Ok(c) = s.commands.try_recv() {
                            s.run(c);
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
            "Ruya platform",
        )?;
        let s = Rc::downgrade(&state);
        let hotkeys = GlobalHotkeys::new(move |id| {
            if let Some(s) = s.upgrade() {
                s.emit(PlatformEvent::HotkeyPressed(id.to_string()));
            }
        })?;
        *state.hotkeys.borrow_mut() = Some(hotkeys);
        let (a, b) = (Rc::downgrade(&state), Rc::downgrade(&state));
        let hooks = LowLevelHooks::new(
            move |e| {
                if let Some(s) = a.upgrade() {
                    s.note_input(e);
                }
            },
            move |e| {
                if let Some(s) = b.upgrade() {
                    s.after_input(e);
                }
            },
        )?;
        let s = Rc::downgrade(&state);
        let foreground = ForegroundWatcher::new(move |h| {
            if let Some(s) = s.upgrade() {
                let ms_since_input = s.last_input.get().map(|t| t.elapsed().as_millis() as u64);
                s.emit(PlatformEvent::Foreground { window: id(h), ms_since_input });
            }
        });
        Ok(Self { window, state, _hooks: hooks, _foreground: foreground })
    }

    fn pump(self) {
        let mut msg = MSG::default();
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        // Unregister and unhook on this thread, before it ends.
        self.state.tracker.borrow_mut().take();
        self.state.hotkeys.borrow_mut().take();
    }
}

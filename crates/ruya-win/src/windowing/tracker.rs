//! Follows a presented window's position, minimise state, title and lifetime with out-of-context
//! WinEvent hooks scoped to its process (C#: `WindowTracker`). Create on a pumping thread; the
//! callback runs there.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ruya_core::geometry::RectI;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::enumerator::{frame_bounds, title_of};
use super::info::process_id;
use super::win_event::WinEventHook;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WindowVisibility {
    Normal,
    Minimized,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TrackerEvent {
    Bounds(RectI),
    Visibility(WindowVisibility),
    Title(String),
    Destroyed,
}

struct State {
    hwnd: HWND,
    bounds: Cell<RectI>,
    minimized: Cell<bool>,
    destroyed: Cell<bool>,
    title: RefCell<String>,
    sink: RefCell<Box<dyn FnMut(TrackerEvent)>>,
}

pub struct WindowTracker {
    state: Rc<State>,
    _hooks: Vec<WinEventHook>,
}

impl WindowTracker {
    pub fn new(hwnd: HWND, on_event: impl FnMut(TrackerEvent) + 'static) -> Self {
        let state = Rc::new(State {
            hwnd,
            bounds: Cell::new(frame_bounds(hwnd)),
            minimized: Cell::new(unsafe { IsIconic(hwnd) }.as_bool()),
            destroyed: Cell::new(false),
            title: RefCell::new(title_of(hwnd)),
            sink: RefCell::new(Box::new(on_event)),
        });
        let pid = process_id(hwnd);
        let ranges = [
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_DESTROY),
            (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
        ];
        let hooks = ranges
            .into_iter()
            .filter_map(|(min, max)| {
                let s = Rc::downgrade(&state);
                WinEventHook::add(
                    min,
                    max,
                    pid,
                    Rc::new(move |e, h, o, c| {
                        if let Some(s) = s.upgrade() {
                            on_win_event(&s, e, h, o, c);
                        }
                    }),
                )
            })
            .collect();
        Self { state, _hooks: hooks }
    }

    pub fn hwnd(&self) -> HWND {
        self.state.hwnd
    }

    pub fn bounds(&self) -> RectI {
        self.state.bounds.get()
    }

    pub fn is_minimized(&self) -> bool {
        self.state.minimized.get()
    }
}

fn emit(s: &State, e: TrackerEvent) {
    if let Ok(mut sink) = s.sink.try_borrow_mut() {
        sink(e);
    }
}

fn on_win_event(s: &State, event: u32, h: HWND, id_object: i32, id_child: i32) {
    if h != s.hwnd || id_object != OBJID_WINDOW.0 || id_child != 0 || s.destroyed.get() {
        return;
    }
    if event == EVENT_OBJECT_DESTROY {
        s.destroyed.set(true);
        emit(s, TrackerEvent::Destroyed);
        return;
    }
    if event == EVENT_OBJECT_NAMECHANGE {
        let title = title_of(h);
        if *s.title.borrow() != title {
            *s.title.borrow_mut() = title.clone();
            emit(s, TrackerEvent::Title(title));
        }
        return;
    }
    let minimized = unsafe { IsIconic(h) }.as_bool();
    if minimized != s.minimized.get() {
        s.minimized.set(minimized);
        emit(s, TrackerEvent::Visibility(if minimized { WindowVisibility::Minimized } else { WindowVisibility::Normal }));
    }
    if minimized {
        return;
    }
    let b = frame_bounds(h);
    if b != s.bounds.get() {
        s.bounds.set(b);
        emit(s, TrackerEvent::Bounds(b));
    }
}

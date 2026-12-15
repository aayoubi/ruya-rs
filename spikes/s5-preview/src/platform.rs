//! The platform thread (port plan §5): its own message pump hosting the output window, the
//! low-level mouse/keyboard hooks and the foreground WinEvent hook, plus the share (one window
//! target, switched in place) and Follow me (C#: `FollowMe`, `FollowMeController`,
//! `ForegroundWatcher`, `LowLevelHooks`).

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::capture::{FrameSource, Target};
use crate::gpu::Gpu;
use crate::output::Output;
use crate::preview::PreviewTap;

// ---------------------------------------------------------------- Follow me rule (→ ruya-core)

/// How recent the presenter's click or key must be for an activation to count as theirs.
pub const INPUT_WINDOW_MS: u64 = 500;

/// Keys that move between apps: Tab, Alt (either side), Win (either side).
pub fn is_presenter_key(vk: u32) -> bool {
    matches!(vk, 0x09 | 0x12 | 0xA4 | 0xA5 | 0x5B | 0x5C)
}

/// The window to switch to, or None (C#: `FollowMe.Decide`). `activated` is the root owner of the
/// window that came to the front, so a dialog counts as its app.
pub fn decide(enabled: bool, live: bool, tiled: bool, shared: isize, activated: isize, ticked: &[isize], ms_since_input: u64) -> Option<isize> {
    if !enabled || !live || tiled {
        return None;
    }
    if activated == 0 || activated == shared || ms_since_input > INPUT_WINDOW_MS {
        return None;
    }
    ticked.contains(&activated).then_some(activated)
}

// ---------------------------------------------------------------- shared state (spike: statics)

pub static FOLLOW_ON: AtomicBool = AtomicBool::new(true);
pub static FROZEN: AtomicBool = AtomicBool::new(false);
pub static SHARED: AtomicIsize = AtomicIsize::new(0);
pub static SWITCHES: AtomicU32 = AtomicU32::new(0);
pub static ACTIVATIONS: AtomicU32 = AtomicU32::new(0);
/// GetTickCount64 of the presenter's last click or app-switching key; 0 = none since the last switch.
pub static LAST_INPUT_MS: AtomicU64 = AtomicU64::new(0);
pub static TICKED: Mutex<Vec<isize>> = Mutex::new(Vec::new());
pub static LOG: Mutex<Option<fn(&str)>> = Mutex::new(None);

fn log(msg: &str) {
    if let Some(f) = *LOG.lock().unwrap() {
        f(msg);
    }
}

fn now() -> u64 {
    unsafe { GetTickCount64() }
}

struct Session {
    gpu: Arc<Gpu>,
    out: Arc<Output>,
    source: Option<FrameSource>,
    biggest: (i32, i32),
}

/// Creating a capture pumps messages, so another foreground event (apps often send two per click)
/// can arrive mid-switch. Checked before the session is borrowed: a nested switch would panic on
/// the RefCell (C# hit the same re-entrancy as a crash; see FollowMeController).
static SWITCHING: AtomicBool = AtomicBool::new(false);

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

/// Switches the share to `hwnd`, keeping the output window (C#: `PresentationSession.SwitchTarget`).
fn switch_to(hwnd: HWND) {
    if SWITCHING.swap(true, Ordering::SeqCst) {
        log("switch ignored: another switch is in progress");
        return;
    }
    SESSION.with_borrow_mut(|s| {
        let Some(s) = s.as_mut() else { return };
        let out = s.out.clone();
        let source = FrameSource::start(s.gpu.clone(), Target::Window(hwnd), false, s.biggest, move |gpu, f| {
            if FROZEN.load(Ordering::SeqCst) {
                return; // the spike keeps it simple: Frozen shows the last presented frame
            }
            if out.size() != (f.width, f.height) {
                // Crop size changes apply only while Live (C# invariant); same window, new size.
                if let Err(e) = out.resize(gpu, f.width, f.height) {
                    log(&format!("resize failed: {e}"));
                    return;
                }
            }
            if let Err(e) = out.present_crop(gpu, f.texture, 0, 0) {
                log(&format!("present failed: {e}"));
            }
        });
        let source = source.inspect(|src| {
            if !std::env::args().any(|a| a == "--border") {
                log(&format!("borderless: {}", src.try_borderless()));
            }
        });
        match source.and_then(|src| src.begin().map(|_| src)) {
            Ok(src) => {
                s.source = Some(src); // the previous capture is closed here
                SHARED.store(hwnd.0 as isize, Ordering::SeqCst);
                SWITCHES.fetch_add(1, Ordering::SeqCst);
                LAST_INPUT_MS.store(0, Ordering::SeqCst); // a switch uses up the input that led to it
                log(&format!("share switched to {:#x}", hwnd.0 as usize));
            }
            Err(e) => log(&format!("switch to {:#x} failed: {e}", hwnd.0 as usize)),
        }
    });
    SWITCHING.store(false, Ordering::SeqCst);
}

// ---------------------------------------------------------------- hooks (copy, note, return at once)

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wparam.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN) {
        LAST_INPUT_MS.store(now(), Ordering::SeqCst);
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // Releases count too: a long Alt+Tab browse switches when Alt goes up.
        let k = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if is_presenter_key(k.vkCode) {
            LAST_INPUT_MS.store(now(), Ordering::SeqCst);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn foreground_event(_: HWINEVENTHOOK, _event: u32, hwnd: HWND, id_object: i32, _: i32, _: u32, _: u32) {
    if hwnd.is_invalid() || id_object != OBJID_WINDOW.0 {
        return;
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOTOWNER) };
    let root = if root.is_invalid() { hwnd } else { root };
    ACTIVATIONS.fetch_add(1, Ordering::SeqCst);
    let last = LAST_INPUT_MS.load(Ordering::SeqCst);
    let since = if last == 0 { u64::MAX } else { now().saturating_sub(last) };
    let ticked = TICKED.lock().unwrap().clone();
    let next = decide(
        FOLLOW_ON.load(Ordering::SeqCst),
        !FROZEN.load(Ordering::SeqCst),
        false,
        SHARED.load(Ordering::SeqCst),
        root.0 as isize,
        &ticked,
        since,
    );
    log(&format!(
        "foreground → {:#x} (root {:#x}), input {} ms ago → {}",
        hwnd.0 as usize,
        root.0 as usize,
        if since == u64::MAX { "never".to_string() } else { since.to_string() },
        if next.is_some() { "switch" } else { "stay" }
    ));
    if let Some(h) = next {
        switch_to(HWND(h as *mut _));
    }
}

/// Starts the platform thread: output window parked at (`x`, `y`), sharing `first`.
pub fn start(gpu: Arc<Gpu>, tap: Arc<PreviewTap>, at: (i32, i32), biggest: (i32, i32), first: HWND) -> Arc<Output> {
    let (tx, rx) = std::sync::mpsc::channel();
    let first = first.0 as isize;
    std::thread::Builder::new()
        .name("Ruya platform".into())
        .spawn(move || unsafe {
            let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
            let out = Arc::new(Output::new(&gpu, at.0, at.1, 64, 64).expect("output window"));
            let t = tap.clone();
            out.set_tap(Box::new(move |gpu, back, w, h| t.on_present(gpu, back, w, h)));
            SESSION.with_borrow_mut(|s| *s = Some(Session { gpu, out: out.clone(), source: None, biggest }));
            switch_to(HWND(first as *mut _));

            let hinstance = GetModuleHandleW(None).unwrap();
            let _m = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(hinstance.into()), 0).expect("mouse hook");
            let _k = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), Some(hinstance.into()), 0).expect("keyboard hook");
            let _f = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(foreground_event), 0, 0, WINEVENT_OUTOFCONTEXT);
            tx.send(out).unwrap();

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        })
        .unwrap();
    rx.recv().unwrap()
}

//! Capture exclusion (C#: `CaptureExclusion`). Every presenter window is excluded explicitly; a
//! process-wide WinEvent net also excludes windows that GPUI or gpui-kit create internally
//! (tooltips, popups), except the one window that must stay capturable: the output window (S1, S2).

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, GA_ROOT, GetAncestor, GetWindowDisplayAffinity, OBJID_WINDOW, SetWindowDisplayAffinity,
    WDA_EXCLUDEFROMCAPTURE, WINEVENT_OUTOFCONTEXT,
};

/// `GetWindowDisplayAffinity` value of an excluded window.
pub const EXCLUDED: u32 = WDA_EXCLUDEFROMCAPTURE.0;

static CAPTURABLE: AtomicIsize = AtomicIsize::new(0);
static DISABLED: AtomicBool = AtomicBool::new(false);

/// `--demo` (Ruya is shown to the audience on purpose) and `--render-ui`: [`try_exclude`], the
/// net and the panel leave every window capturable. Set once at startup, before any window exists.
pub fn set_disabled(disabled: bool) {
    DISABLED.store(disabled, Ordering::SeqCst);
}

pub fn disabled() -> bool {
    DISABLED.load(Ordering::SeqCst)
}

/// Excludes a presenter-only window unless exclusion is disabled; failures are logged, not fatal.
/// Returns whether the window is now excluded.
pub fn try_exclude(hwnd: HWND) -> bool {
    if disabled() {
        return false;
    }
    match exclude(hwnd) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("SetWindowDisplayAffinity failed for {:#x}: {e}", hwnd.0 as usize);
            false
        }
    }
}

/// `WDA_EXCLUDEFROMCAPTURE` (never `WDA_MONITOR`, which shows black instead of what is behind).
pub fn exclude(hwnd: HWND) -> windows::core::Result<()> {
    unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }
}

/// The window's display affinity (0 = captured normally).
pub fn affinity(hwnd: HWND) -> u32 {
    let mut a = 0u32;
    unsafe {
        let _ = GetWindowDisplayAffinity(hwnd, &mut a);
    }
    a
}

/// Marks the one window the net must leave capturable (the output window). `None` clears it.
pub fn set_capturable(hwnd: Option<HWND>) {
    CAPTURABLE.store(hwnd.map_or(0, |h| h.0 as isize), Ordering::SeqCst);
}

/// The process-wide net. Out-of-context events arrive through the installing thread's queue:
/// install it on a thread that pumps messages (the GPUI main thread). Dropping it unhooks.
pub struct ExclusionNet(HWINEVENTHOOK);

impl ExclusionNet {
    pub fn install() -> windows::core::Result<Self> {
        let hook = unsafe {
            SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, None, Some(on_event), GetCurrentProcessId(), 0, WINEVENT_OUTOFCONTEXT)
        };
        if hook.is_invalid() { Err(windows::core::Error::from_thread()) } else { Ok(Self(hook)) }
    }
}

impl Drop for ExclusionNet {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
    }
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, _event: u32, hwnd: HWND, id_object: i32, id_child: i32, _: u32, _: u32) {
    if id_object != OBJID_WINDOW.0 || id_child != 0 || hwnd.is_invalid() {
        return;
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if root != hwnd || hwnd.0 as isize == CAPTURABLE.load(Ordering::SeqCst) {
        return;
    }
    // The output window, and the self-test's probe windows (shared as if they were someone else's).
    let class = super::info::class_name(hwnd);
    if class == crate::output::window::CLASS || class == super::probe::CLASS {
        return;
    }
    try_exclude(hwnd);
}

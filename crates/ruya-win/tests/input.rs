//! C#: `GlobalHotkeysTests`, `LowLevelHooksTests`. Desktop lane; the tests in `interactive` send
//! real keyboard and mouse input (`make test-input`, never while you are typing).
#![cfg(windows)]

mod common;

use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::PumpThread;
use rstest::rstest;
use ruya_core::input::{HotkeyChord, Modifiers, vk};
use ruya_win::input::{GlobalHotkeys, HotkeyRegistration};

const F11: HotkeyChord = HotkeyChord::new(Modifiers(Modifiers::CTRL.0 | Modifiers::ALT.0 | Modifiers::SHIFT.0), vk::F1 + 10);

fn hotkeys() -> GlobalHotkeys {
    GlobalHotkeys::new(|_| {}).unwrap()
}

#[test]
#[ignore = "desktop"]
fn register_ok_then_second_instance_conflicts() {
    let (mut a, mut b) = (hotkeys(), hotkeys());
    assert_eq!(a.register("frozen", F11), HotkeyRegistration::Ok);
    assert_eq!(b.register("frozen", F11), HotkeyRegistration::Conflict);
}

#[test]
#[ignore = "desktop"]
fn unregister_all_frees_chord() {
    let (mut a, mut b) = (hotkeys(), hotkeys());
    assert_eq!(a.register("x", F11), HotkeyRegistration::Ok);
    a.unregister_all();
    assert_eq!(b.register("x", F11), HotkeyRegistration::Ok);
}

#[test]
#[ignore = "desktop"]
fn re_registering_same_id_replaces_chord() {
    let (mut a, mut b) = (hotkeys(), hotkeys());
    assert_eq!(a.register("live", F11), HotkeyRegistration::Ok);
    assert_eq!(a.register("live", HotkeyChord { virtual_key: vk::F12, ..F11 }), HotkeyRegistration::Ok);
    assert_eq!(b.register("other", F11), HotkeyRegistration::Ok); // old chord released
}

#[rstest]
#[case("")]
#[case("Ctrl+Alt")]
#[ignore = "desktop"]
fn register_unparsable_is_invalid(#[case] text: &str) {
    assert_eq!(hotkeys().register_text("live", text), HotkeyRegistration::Invalid);
}

#[test]
#[ignore = "desktop"]
fn dropping_frees_its_chords() {
    let mut a = hotkeys();
    assert_eq!(a.register("x", F11), HotkeyRegistration::Ok);
    drop(a);
    assert_eq!(hotkeys().register("x", F11), HotkeyRegistration::Ok);
}

#[test]
#[ignore = "desktop"]
fn pressed_reaches_the_callback_with_its_id() {
    // WM_HOTKEY as Windows sends it, without pressing anything.
    let pump = PumpThread::new();
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    pump.keep(move || {
        let mut hk = GlobalHotkeys::new(move |id| tx.lock().unwrap().send(id.to_string()).unwrap()).unwrap();
        assert_eq!(hk.register("covered", F11), HotkeyRegistration::Ok);
        hk.simulate("covered");
        hk
    });
    assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), "covered");
    pump.drop_kept();
}

/// Real keyboard and mouse input.
mod interactive {
    use super::*;
    use common::{SolidColorTestWindow, click, key_chord};
    use ruya_core::geometry::RectI;
    use ruya_win::input::{InputEvent, LowLevelHooks};
    use ruya_win::windowing::enumerator::frame_bounds;

    #[test]
    #[ignore = "desktop-input"]
    fn pressed_fires_on_injected_chord() {
        let pump = PumpThread::new();
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let (reg_tx, reg_rx) = channel();
        pump.keep(move || {
            let mut hk = GlobalHotkeys::new(move |id| tx.lock().unwrap().send(id.to_string()).unwrap()).unwrap();
            reg_tx.send(hk.register("covered", F11)).unwrap();
            hk
        });
        assert_eq!(reg_rx.recv().unwrap(), HotkeyRegistration::Ok);
        key_chord(&[vk::LCONTROL as u16, vk::LMENU as u16, vk::LSHIFT as u16, (vk::F1 + 10) as u16]);
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), "covered");
        pump.drop_kept();
    }

    const F13: u32 = 0x7C;

    #[test]
    #[ignore = "desktop-input"]
    fn key_hook_receives_injected_key() {
        let pump = PumpThread::new();
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        pump.keep(move || {
            LowLevelHooks::new(
                |_| {},
                move |e| {
                    if let InputEvent::Key { vk: F13, down } = *e {
                        tx.lock().unwrap().send(down).unwrap();
                    }
                },
            )
            .unwrap()
        });
        key_chord(&[F13 as u16]);
        assert!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), "down first");
        assert!(!rx.recv_timeout(Duration::from_secs(1)).unwrap(), "then up");
        pump.drop_kept();
    }

    /// Hooks on the pump thread that log "inline" and "posted" for the first matching event.
    fn order_of(pump: &PumpThread, matches: fn(&InputEvent) -> bool) -> Arc<Mutex<Vec<&'static str>>> {
        let order = Arc::new(Mutex::new(Vec::new()));
        let (a, b) = (order.clone(), order.clone());
        pump.keep(move || {
            LowLevelHooks::new(
                move |e| {
                    let mut o = a.lock().unwrap();
                    if matches(e) && o.is_empty() {
                        o.push("inline");
                    }
                },
                move |e| {
                    let mut o = b.lock().unwrap();
                    if matches(e) && o.len() == 1 {
                        o.push("posted");
                    }
                },
            )
            .unwrap()
        });
        order
    }

    fn wait_for_two(order: &Mutex<Vec<&'static str>>) -> Vec<&'static str> {
        for _ in 0..50 {
            if order.lock().unwrap().len() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        order.lock().unwrap().clone()
    }

    #[test]
    #[ignore = "desktop-input"]
    fn key_hook_raises_inline_before_the_posted_event() {
        // Follow me reads input time from the inline event: a posted one can arrive after the foreground WinEvent.
        let pump = PumpThread::new();
        let order = order_of(&pump, |e| matches!(e, InputEvent::Key { vk: F13, down: true }));
        key_chord(&[F13 as u16]);
        assert_eq!(wait_for_two(&order), ["inline", "posted"]);
        pump.drop_kept();
    }

    #[test]
    #[ignore = "desktop-input"]
    fn mouse_hook_raises_inline_before_the_posted_event() {
        // Follow me's main case: the click is recorded before the activation it causes is handled.
        let pump = PumpThread::new();
        let target = SolidColorTestWindow::new(0xFF00AA00, RectI::new(400, 400, 200, 150)); // a harmless place to click
        let order = order_of(&pump, |e| matches!(e, InputEvent::MouseDown { .. }));
        let r = frame_bounds(target.hwnd());
        click(r.x + r.width / 2, r.y + r.height / 2);
        assert_eq!(wait_for_two(&order), ["inline", "posted"]);
        pump.drop_kept();
    }
}

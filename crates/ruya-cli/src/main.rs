//! `ruya-cli`: a sharing session with no UI, for development and tests.
//!
//! `ruya-cli --share-region X,Y,W,H | --share-window TITLE [--show] [--no-cursor]`
//!
//! The "Sharing Region" window is parked off-screen (as in the app) unless `--show` places it on
//! screen beside what is shared. Commands on stdin, one per line:
//! `live`, `freeze`, `cover`, `region X,Y,W,H`, `window TITLE`, `follow`, `show`, `quit`
//! (end of input also quits). State changes and notices are echoed on stdout.

use std::cell::RefCell;
use std::io::BufRead;
use std::rc::Rc;
use std::sync::{Arc, mpsc};

use ruya_core::geometry::{CropInsets, RectI};
use ruya_core::presentation::PresentationState;
use ruya_core::settings::AppSettings;
use ruya_core::window::WindowId;
use ruya_session::win::WinBackend;
use ruya_session::{Backend, CaptureTarget, Monitor, Session, SessionEvent, starter};
use ruya_win::graphics::Gpu;
use ruya_win::windowing::enumerator;
use ruya_win::windowing::message_window::MessageWindow;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PostMessageW, PostQuitMessage, TranslateMessage, WM_APP,
};

const USAGE: &str = "usage: ruya-cli --share-region X,Y,W,H | --share-window TITLE [--show] [--no-cursor]
  then type on stdin: live | freeze | cover | region X,Y,W,H | window TITLE | follow | show | quit
       ruya-cli --snapshot EXE OUT.png [TITLE]
  saves each visible window of the process EXE (e.g. Ruya.exe) as OUT-1.png, OUT-2.png, …;
  with TITLE, only windows whose title contains it
  (run that app with --demo: windows excluded from capture come out black)";

#[derive(Clone, PartialEq, Eq, Debug)]
enum What {
    Region(RectI),
    /// The front-most window whose title contains this (case ignored).
    Window(String),
}

struct Args {
    what: What,
    show: bool,
    cursor: bool,
}

/// C#: `App.TryParseRegionArg`.
fn parse_region(s: &str) -> Option<RectI> {
    let n: Vec<i32> = s.split(',').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    let [x, y, w, h] = n[..] else { return None };
    (w > 0 && h > 0).then_some(RectI::new(x, y, w, h))
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut what = None;
    let (mut show, mut cursor) = (false, true);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--share-region" => {
                what = Some(What::Region(it.next().and_then(|v| parse_region(&v)).ok_or("--share-region needs X,Y,W,H with W,H > 0")?))
            }
            "--share-window" => {
                what = Some(What::Window(it.next().filter(|t| !t.trim().is_empty()).ok_or("--share-window needs a title")?))
            }
            "--show" => show = true,
            "--no-cursor" => cursor = false,
            "-h" | "--help" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    Ok(Args { what: what.ok_or(USAGE)?, show, cursor })
}

#[derive(Debug, PartialEq)]
enum Command {
    State(PresentationState),
    Share(What),
    Follow,
    Show,
    Quit(&'static str),
}

fn parse_command(line: &str) -> Option<Result<Command, String>> {
    let line = line.trim();
    let (verb, rest) = line.split_once(' ').map_or((line, ""), |(v, r)| (v, r.trim()));
    Some(Ok(match verb.to_ascii_lowercase().as_str() {
        "" => return None,
        "live" => Command::State(PresentationState::Live),
        "freeze" | "frozen" => Command::State(PresentationState::Frozen),
        "cover" | "covered" => Command::State(PresentationState::Covered),
        "region" => match parse_region(rest) {
            Some(r) => Command::Share(What::Region(r)),
            None => return Some(Err("region needs X,Y,W,H".into())),
        },
        "window" if !rest.is_empty() => Command::Share(What::Window(rest.into())),
        "follow" => Command::Follow,
        "show" => Command::Show,
        "quit" | "exit" => Command::Quit("quit"),
        other => {
            return Some(Err(format!(
                "unknown command {other:?}: live | freeze | cover | region X,Y,W,H | window TITLE | follow | show | quit"
            )));
        }
    }))
}

fn target_for(backend: &WinBackend, what: &What) -> Result<CaptureTarget, String> {
    match what {
        What::Region(r) => {
            let monitors = backend.monitors();
            let bounds: Vec<RectI> = monitors.iter().map(|m| m.bounds).collect();
            let region = ruya_core::geometry::RegionMath::clamp_to_monitor(*r, &bounds);
            Ok(CaptureTarget::region(region, Monitor::for_rect(&monitors, region)))
        }
        What::Window(title) => {
            let needle = title.to_lowercase();
            backend
                .candidates()
                .into_iter()
                .find(|c| c.title.to_lowercase().contains(&needle))
                .map(|c| CaptureTarget::window(c.hwnd, CropInsets::NONE))
                .ok_or_else(|| format!("no window titled like {title:?}"))
        }
    }
}

fn report(events: Vec<SessionEvent>) -> bool {
    let mut stopped = false;
    for e in events {
        match e {
            SessionEvent::StateChanged(s) => println!("state {}", format!("{s:?}").to_ascii_lowercase()),
            SessionEvent::Notice(n) => println!("notice {n}"),
            SessionEvent::TargetScreenRectChanged(r) => println!("area {},{},{},{}", r.x, r.y, r.width, r.height),
            SessionEvent::TargetSwitched => println!("switched"),
            SessionEvent::Stopped => stopped = true,
            _ => {}
        }
    }
    stopped
}

mod snapshot;

/// Posted to the message window: commands wait, or the session has signals to handle.
const WM_WORK: u32 = WM_APP + 1;

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.first().map(String::as_str) == Some("--snapshot") {
        let (Some(exe), Some(out)) = (raw.get(1), raw.get(2)) else {
            eprintln!("{USAGE}");
            std::process::exit(2);
        };
        match snapshot::run(exe, out, raw.get(3).map(String::as_str)) {
            Ok(0) => {
                eprintln!("no visible window of {exe}");
                std::process::exit(1);
            }
            Ok(n) => eprintln!("{n} window(s) saved"),
            Err(e) => {
                eprintln!("ruya-cli: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    let args = match parse_args(raw) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    if let Err(e) = run(args) {
        eprintln!("ruya-cli: {e}");
        std::process::exit(1);
    }
}

fn run(args: Args) -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let gpu = Arc::new(Gpu::new().map_err(|e| e.message().to_string())?);
    let backend = WinBackend::new(gpu).with_cursor(args.cursor);
    let target = target_for(&backend, &args.what)?;
    let session = Rc::new(RefCell::new(Session::new(backend, AppSettings::default())));
    let (tx, rx) = mpsc::channel::<Command>();

    let s = session.clone();
    let window = MessageWindow::new(
        Box::new(move |msg, _, _| {
            if msg != WM_WORK {
                return None;
            }
            let mut s = s.borrow_mut();
            s.process_inputs();
            while let Ok(c) = rx.try_recv() {
                match c {
                    Command::State(st) => s.set_state(st),
                    Command::Share(what) => match target_for(s.backend(), &what) {
                        Ok(t) => {
                            starter::try_switch(&mut s, t, &mut |m| println!("notice {m}"));
                        }
                        Err(e) => println!("notice {e}"),
                    },
                    Command::Follow => {
                        let windows = enumerator::bounds(true);
                        starter::try_toggle_follow(&mut s, &windows, &mut |m| println!("notice {m}"));
                    }
                    Command::Show => s.toggle_output_shown(),
                    Command::Quit(why) if s.is_active() => {
                        eprintln!("stopping: {why}");
                        s.stop();
                    }
                    Command::Quit(_) => {}
                }
            }
            if report(s.take_events()) {
                unsafe { PostQuitMessage(0) };
            }
            Some(0)
        }),
        false,
        "ruya-cli",
    )
    .map_err(|e| e.message().to_string())?;
    let wake_hwnd = window.hwnd().0 as isize;
    let wake = move || unsafe {
        let _ = PostMessageW(Some(HWND(wake_hwnd as *mut _)), WM_WORK, WPARAM(0), LPARAM(0));
    };
    session.borrow().set_waker(wake);

    {
        let mut s = session.borrow_mut();
        s.start(target)?;
        if args.show {
            s.toggle_output_shown();
        }
        report(s.take_events());
        let id: WindowId = s.output_id();
        eprintln!("sharing {:?}; output window {:#x}", s.target_screen_rect(), id.0);
    }

    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            match parse_command(&line) {
                None => continue,
                Some(Err(e)) => eprintln!("{e}"),
                Some(Ok(c)) => {
                    if tx.send(c).is_err() {
                        return;
                    }
                    wake();
                }
            }
        }
        let _ = tx.send(Command::Quit("end of input"));
        wake();
    });

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    session.borrow_mut().stop();
    drop(window);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_region_accepts_four_ints_with_positive_size() {
        assert_eq!(parse_region("10,20,300,200"), Some(RectI::new(10, 20, 300, 200)));
        assert_eq!(parse_region("-1920, 0, 640, 360"), Some(RectI::new(-1920, 0, 640, 360)));
        assert_eq!(parse_region("10,20,0,200"), None);
        assert_eq!(parse_region("10,20,300"), None);
        assert_eq!(parse_region("a,b,c,d"), None);
    }

    fn args(a: &[&str]) -> Result<Args, String> {
        parse_args(a.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parse_args_region_or_window() {
        assert_eq!(args(&["--share-region", "1,2,30,40"]).unwrap().what, What::Region(RectI::new(1, 2, 30, 40)));
        let a = args(&["--share-window", "Notepad", "--show", "--no-cursor"]).unwrap();
        assert_eq!((a.what, a.show, a.cursor), (What::Window("Notepad".into()), true, false));
        assert!(args(&[]).is_err());
        assert!(args(&["--share-window"]).is_err());
        assert!(args(&["--bogus"]).is_err());
    }

    #[test]
    fn parse_command_understands_states_and_switches() {
        assert_eq!(parse_command("  freeze "), Some(Ok(Command::State(PresentationState::Frozen))));
        assert_eq!(parse_command("region 0,0,640,360"), Some(Ok(Command::Share(What::Region(RectI::new(0, 0, 640, 360))))));
        assert_eq!(parse_command("window Quarterly review"), Some(Ok(Command::Share(What::Window("Quarterly review".into())))));
        assert_eq!(parse_command(""), None);
        assert!(matches!(parse_command("region nope"), Some(Err(_))));
        assert!(matches!(parse_command("dance"), Some(Err(_))));
    }
}

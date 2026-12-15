//! `ruya-cli --share-region X,Y,W,H [--show]`: shares a screen region with no UI.
//!
//! The "Sharing Region" window is parked off-screen (as in the app) unless `--show` places it on
//! screen beside the region. Commands on stdin, one per line: `live`, `freeze`, `cover`, `quit`
//! (end of input also quits). Each state change is echoed on stdout.

use std::io::BufRead;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use ruya_core::geometry::{OutputPlacement, PointI, RectI, RegionMath};
use ruya_core::presentation::{PresentationState, RenderOverlays};
use ruya_win::capture::{FrameSource, WgcFrameSource, item_for_monitor};
use ruya_win::graphics::{Compositor, Gpu};
use ruya_win::output::{OutputWindow, RenderLoop};
use ruya_win::windowing::monitors;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

const USAGE: &str = "usage: ruya-cli --share-region X,Y,W,H [--show] [--no-cursor]
  then type on stdin: live | freeze | cover | quit";

struct Args {
    region: RectI,
    show: bool,
    cursor: bool,
}

/// C#: `App.TryParseRegionArg`.
fn parse_region(s: &str) -> Option<RectI> {
    let n: Vec<i32> = s.split(',').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    let [x, y, w, h] = n[..] else { return None };
    (w > 0 && h > 0).then_some(RectI::new(x, y, w, h))
}

fn parse_args() -> Result<Args, String> {
    let mut region = None;
    let (mut show, mut cursor) = (false, true);
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--share-region" => region = Some(it.next().and_then(|v| parse_region(&v)).ok_or("--share-region needs X,Y,W,H with W,H > 0")?),
            "--show" => show = true,
            "--no-cursor" => cursor = false,
            "-h" | "--help" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    Ok(Args { region: region.ok_or(USAGE)?, show, cursor })
}

enum Event {
    State(PresentationState),
    Quit(&'static str),
}

fn main() {
    let args = match parse_args() {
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

fn run(args: Args) -> windows::core::Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let mons = monitors::monitors();
    let bounds: Vec<RectI> = mons.iter().map(|m| m.bounds).collect();
    let region = RegionMath::clamp_to_monitor(args.region, &bounds);
    let monitor = monitors::from_rect(region);
    let crop = region.offset(PointI::new(-monitor.bounds.x, -monitor.bounds.y));
    eprintln!("sharing {region:?} of monitor {:?} (crop {crop:?})", monitor.bounds);

    let gpu = Arc::new(Gpu::new()?);
    let at = if args.show {
        let work: Vec<RectI> = mons.iter().map(|m| m.work_area).collect();
        let p = OutputPlacement::choose(region, &work, region.size());
        if p.overlaps_region {
            eprintln!("warning: the output window overlaps the region (hall of mirrors); move it away");
        }
        p.position
    } else {
        OutputPlacement::offscreen(&bounds)
    };
    let output = Arc::new(OutputWindow::new(gpu.clone(), region.size(), Some(at))?);
    let compositor = Arc::new(Compositor::new(gpu.clone())?);
    let render = RenderLoop::new(gpu.clone(), compositor, output.clone(), Arc::new(RenderOverlays::empty), None)?;
    let source = Arc::new(WgcFrameSource::new(gpu.clone(), item_for_monitor(monitor.hmonitor())?, args.cursor)?);
    render.attach(source.clone(), Arc::new(move |_| Some(crop)));

    let (tx, rx) = mpsc::channel();
    let closed = Mutex::new(tx.clone());
    output.on_closed(Some(Arc::new(move || {
        let _ = closed.lock().unwrap().send(Event::Quit("output window closed"));
    })));
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let ev = match line.trim().to_ascii_lowercase().as_str() {
                "" => continue,
                "live" => Event::State(PresentationState::Live),
                "freeze" | "frozen" => Event::State(PresentationState::Frozen),
                "cover" | "covered" => Event::State(PresentationState::Covered),
                "quit" | "exit" => Event::Quit("quit"),
                other => {
                    eprintln!("unknown command {other:?}: live | freeze | cover | quit");
                    continue;
                }
            };
            if tx.send(ev).is_err() {
                return;
            }
        }
        let _ = tx.send(Event::Quit("end of input"));
    });

    source.start()?;
    println!("state live");
    for ev in rx {
        match ev {
            Event::State(s) => {
                render.set_state(s);
                println!("state {}", format!("{s:?}").to_ascii_lowercase());
            }
            Event::Quit(why) => {
                eprintln!("stopping: {why}");
                break;
            }
        }
    }
    // Render loop first (it presents into the window), then the source, then the window.
    drop(render);
    drop(source);
    drop(output);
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
}

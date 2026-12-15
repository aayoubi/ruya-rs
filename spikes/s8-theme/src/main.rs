//! Spike S8: Ruya follows Windows light/dark live, and the Settings window gets Mica + a title bar
//! that follows light/dark (C#: `RuyaTheme`, `SettingsWindow.ApplyChrome`).
//!
//! gpui-kit's theme starts Light; it follows the system only if the app syncs it at startup and on
//! every appearance change. GPUI itself re-applies the DWM dark title bar on `ImmersiveColorSet`.
//!
//! Run:  s8-theme.exe --auto                 checks theme, dark title bar and Mica against Windows' setting
//!       s8-theme.exe --auto --toggle        also flips Windows' app theme (HKCU …\Personalize\AppsUseLightTheme)
//!                                           and back, checking both windows follow live. Restores it always.
//!       s8-theme.exe                        manual: switch Windows' theme and watch both windows repaint
//! Log: %TEMP%\ruya-spikes\s8-theme.log (and stdout).

#[path = "../../s1-panel/src/win.rs"]
#[allow(dead_code)]
mod win;

use std::io::Write as _;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::component::label::Label;
use gpui_kit::component::theme::Theme;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::*;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmGetWindowAttribute};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

static SETTINGS: AtomicIsize = AtomicIsize::new(0);
static PANEL: AtomicIsize = AtomicIsize::new(0);
/// The gpui-kit theme mode after the last sync: 0 unknown, 1 light, 2 dark.
static THEME_MODE: AtomicU32 = AtomicU32::new(0);
static SYNCS: AtomicU32 = AtomicU32::new(0);
static PANEL_RENDERS_DARK: AtomicBool = AtomicBool::new(false);

fn log(msg: impl AsRef<str>) {
    let msg = msg.as_ref();
    println!("{msg}");
    let dir = std::env::temp_dir().join("ruya-spikes");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("s8-theme.log")) {
        let _ = writeln!(f, "{msg}");
    }
}

fn h(a: &AtomicIsize) -> HWND {
    HWND(a.load(Ordering::SeqCst) as *mut _)
}

fn sync_theme(window: Option<&mut Window>, cx: &mut App) {
    Theme::sync_system_appearance(window, cx);
    let dark = cx.theme().is_dark();
    THEME_MODE.store(if dark { 2 } else { 1 }, Ordering::SeqCst);
    let n = SYNCS.fetch_add(1, Ordering::SeqCst) + 1;
    log(format!("theme sync #{n}: {}", if dark { "dark" } else { "light" }));
}

// ---------------------------------------------------------------- windows

struct Settings {
    _appearance: Subscription,
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        h_flex()
            .size_full()
            .text_color(t.foreground)
            // The sidebar stays transparent so Mica shows through (C#: Mica behind the sidebar).
            .child(
                v_flex()
                    .w(px(200.))
                    .h_full()
                    .p_3()
                    .gap_2()
                    .child(Label::new("General"))
                    .child(Label::new("Shortcuts"))
                    .child(Label::new("Drawing"))
                    .child(Label::new("Covered")),
            )
            .child(
                v_flex().flex_1().h_full().p_4().bg(t.background).child(Label::new(format!(
                    "Settings · theme: {}",
                    if t.is_dark() { "dark" } else { "light" }
                ))),
            )
    }
}

struct Panel;

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        PANEL_RENDERS_DARK.store(t.is_dark(), Ordering::SeqCst);
        v_flex()
            .size_full()
            .p_3()
            .bg(t.popover)
            .text_color(t.foreground)
            .child(Label::new(format!("Panel · {}", if t.is_dark() { "dark" } else { "light" })))
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let auto = args.iter().any(|a| a == "--auto");
    let toggle = args.iter().any(|a| a == "--toggle");
    log(format!("--- s8-theme start: auto={auto} toggle={toggle}"));

    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        sync_theme(None, cx); // gpui-kit starts Light: follow Windows from the first frame

        let settings = WindowOptions {
            titlebar: Some(TitlebarOptions { title: Some("Ruya Settings".into()), appears_transparent: false, traffic_light_position: None }),
            window_background: WindowBackgroundAppearance::MicaBackdrop,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(720.), px(440.)), cx))),
            focus: true,
            show: true,
            ..Default::default()
        };
        gpui_kit::open_window(settings, cx, |window, cx| {
            if let Some(hwnd) = win::hwnd_of(window) {
                SETTINGS.store(hwnd.0 as isize, Ordering::SeqCst);
            }
            cx.new(|cx| Settings {
                // One observer is enough for the whole app: the theme is global and every window repaints.
                _appearance: cx.observe_window_appearance(window, |_, window, cx| sync_theme(Some(window), cx)),
            })
        })
        .detach();

        let panel = WindowOptions {
            kind: WindowKind::PopUp,
            focus: false,
            show: true,
            titlebar: None,
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(80.), px(80.)), size(px(260.), px(70.))))),
            ..Default::default()
        };
        gpui_kit::open_window(panel, cx, |window, cx| {
            if let Some(hwnd) = win::hwnd_of(window) {
                PANEL.store(hwnd.0 as isize, Ordering::SeqCst);
                win::make_non_activating(hwnd);
            }
            cx.new(|_| Panel)
        })
        .detach();

        if auto {
            std::thread::spawn(move || self_test(toggle));
        }
    });
}

// ---------------------------------------------------------------- Windows settings

const PERSONALIZE: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

fn apps_use_light() -> Option<bool> {
    let mut v = 0u32;
    let mut n = 4u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, PERSONALIZE, w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut n))
    };
    r.is_ok().then_some(v != 0)
}

fn set_apps_use_light(light: bool) -> bool {
    let v: u32 = light as u32;
    let r = unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, PERSONALIZE, w!("AppsUseLightTheme"), REG_DWORD.0, Some(&v as *const _ as *const _), 4)
    };
    // What Settings does after writing it: tell every top-level window.
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("ImmersiveColorSet").as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            2000,
            None,
        );
    }
    r.is_ok()
}

fn dwm_u32(hwnd: HWND, attr: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE) -> Option<u32> {
    let mut v = 0u32;
    unsafe { DwmGetWindowAttribute(hwnd, attr, &mut v as *mut _ as *mut _, 4) }.ok().map(|_| v)
}

// ---------------------------------------------------------------- self-test

fn wait(cond: impl Fn() -> bool, ms: u64) -> bool {
    let t = Instant::now();
    while !cond() && t.elapsed() < Duration::from_millis(ms) {
        std::thread::sleep(Duration::from_millis(20));
    }
    cond()
}

fn self_test(toggle: bool) {
    let mut fails = Vec::<String>::new();
    let mut check = |ok: bool, what: String| {
        log(format!("{} {what}", if ok { "PASS" } else { "FAIL" }));
        if !ok {
            fails.push(what);
        }
    };
    check(wait(|| SETTINGS.load(Ordering::SeqCst) != 0 && PANEL.load(Ordering::SeqCst) != 0, 15000), "windows created".into());
    std::thread::sleep(Duration::from_millis(800));
    let (settings, panel) = (h(&SETTINGS), h(&PANEL));

    let Some(light) = apps_use_light() else {
        check(false, "read Windows' AppsUseLightTheme".into());
        std::process::exit(1);
    };
    log(format!("Windows apps theme: {}", if light { "light" } else { "dark" }));

    let expect = |light: bool, check: &mut dyn FnMut(bool, String), when: &str| {
        let want_dark = !light;
        check(
            wait(|| THEME_MODE.load(Ordering::SeqCst) == if want_dark { 2 } else { 1 }, 3000),
            format!("{when}: gpui-kit theme is {}", if want_dark { "dark" } else { "light" }),
        );
        check(
            wait(|| PANEL_RENDERS_DARK.load(Ordering::SeqCst) == want_dark, 3000),
            format!("{when}: the panel repainted in the new theme"),
        );
        let dark_bar = wait(|| dwm_u32(settings, DWMWA_USE_IMMERSIVE_DARK_MODE) == Some(want_dark as u32), 3000);
        check(
            dark_bar,
            format!("{when}: Settings title bar dark = {want_dark} (DWMWA_USE_IMMERSIVE_DARK_MODE = {:?})", dwm_u32(settings, DWMWA_USE_IMMERSIVE_DARK_MODE)),
        );
    };

    expect(light, &mut check, "at start");
    let backdrop = dwm_u32(settings, DWMWA_SYSTEMBACKDROP_TYPE);
    check(backdrop == Some(2), format!("Settings has Mica (DWMWA_SYSTEMBACKDROP_TYPE = {backdrop:?}, 2 = Mica)"));
    check(win::foreground() != panel, "the panel never took the foreground".into());

    if toggle {
        let ok = set_apps_use_light(!light);
        check(ok, format!("switched Windows to {}", if light { "dark" } else { "light" }));
        if ok {
            expect(!light, &mut check, "after switching");
        }
        let restored = set_apps_use_light(light);
        check(restored && apps_use_light() == Some(light), "restored Windows' theme".into());
        expect(light, &mut check, "after restoring");
    } else {
        log("live switch not tested (add --toggle, or switch Windows' theme by hand in manual mode)");
    }

    log(if fails.is_empty() { "RESULT: ALL PASS".to_string() } else { format!("RESULT: {} FAIL", fails.len()) });
    std::process::exit(if fails.is_empty() { 0 } else { 1 });
}

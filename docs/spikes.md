# Phase 0 spikes — results

Decisions taken before Phase 0: **Windows 11 only** (22000+), **keep the name Ruya** (binary, settings path, mutex), **cross-compile from WSL** with cargo-xwin.

Toolchain (2026-12-14): rustc 1.100.1, cargo-xwin 0.25.0, clang/lld 18 (Ubuntu 24.04 in WSL2), target `x86_64-pc-windows-msvc`. Build output goes to `~/.cache/rsruya-target` (the Linux filesystem; `/mnt/d` is slow to build on).

| # | Question | Status | Result |
|---|---|---|---|
| S10 | Cross-build from WSL | **Pass (x64 runs; ARM64 builds)** | gpui-kit 1.0.0 builds and runs from WSL, with one workaround: GPUI's D3D11 shaders (see "GPUI shaders" below). The whole workspace also builds for `aarch64-pc-windows-msvc` (PE machine 0xAA64, DPI manifest embedded); running it needs an ARM64 device. Release builds work too (≈18 MB per GPUI exe) and pass S5/S6. |
| S1 | Non-activating gpui-kit panel | **Pass** | Click handlers run, the window never becomes active, the foreground app keeps focus. Baseline `--activate` fails as expected (GPUI activates on click). |
| S2 | Capture exclusion on GPUI windows | **Pass** | `WDA_EXCLUDEFROMCAPTURE` works on GPUI's DirectComposition windows: absent from a screen grab (0% vs 43–65% magenta without). The process-wide net excluded the popup by itself. Baseline `--no-exclude` fails as expected. |
| S3 | Separate popup windows | **Pass** | A second `WindowKind::PopUp` GPUI window opens beside the panel at exact physical-pixel coordinates via `SetWindowPos`, takes clicks, never takes the foreground. Closing on an outside click: done in S4 (a low-level mouse hook, since a never-active popup gets no "deactivated"). Mixed DPI: not testable here (one monitor). |
| S4 | Colour picker takes/returns keyboard | **Pass** | A gpui-kit `Input` in a PopUp picker takes the foreground on open (`SetForegroundWindow`, allowed after the panel click), applies the hex on Enter and gives the keyboard back to the presented app on Enter/Escape; a click elsewhere closes it and leaves the keyboard there. Also covers S1's tooltip on a never-active panel and S3's outside-click dismissal. 31 checks, 3/3 runs; a `--no-take` baseline fails 12. |
| S5 | Live preview image | **Pass** | GPU tap (copy + `GenerateMips`) on every present, 200 ms readback of one small mip level, shown with `img(ImageSource::Render)` in a gpui-kit panel. 4.8–4.9 updates/s while content changes, none when still; panel pixels match the audience; memory flat (+0 MB private, +1 MB GPU over 75 updates). A `--leak` baseline fails the memory checks (+33 / +21 MB). |
| S5b | Follow me (platform layer) | **Pass** | LL mouse/keyboard hooks + `EVENT_SYSTEM_FOREGROUND` on a platform thread, the C# rule ported as a pure `decide()`, switching the capture in place (same output window, resized). Real clicks and keys: all 10 Follow me behaviours from the QA checklist that a test can drive. |
| S6 | Pickers in GPUI | **Pass** | Region and window pickers as transparent gpui-kit windows, **one per monitor** (no window spans mixed DPI). Dim, hole, outline, hint pill, crosshair/hand cursor, Esc/Enter, exact physical-pixel results, window-under-cursor highlight and crop insets. Opens in ~94 ms with no flash. Needs gpui-kit's Root background cleared. 3/3 runs, debug and release. **Plan changes: pickers move to gpui-kit.** |
| S7 | Tray | **Pass** | Raw `Shell_NotifyIconW` + gpui-kit panel and menu. Every check passed once with real clicks through the Windows 11 overflow flyout (the menu takes the foreground, items run, it closes on an outside click and on Escape). Simulated mode passes every time. The real-click self-test is flaky (the overflow flyout, see below). |
| S8 | Theme + Mica | **Pass** | Live light ⇄ dark switch followed by the gpui-kit theme, the panel and the Settings title bar. Mica on Settings. No Win32 code needed beyond syncing the theme. |
| S9 | End-to-end WGC → output window → Teams | **Pass (automated); Teams by hand pending** | Region capture → D3D11 crop copy → raw "Sharing Region" window parked off-screen → a window capture of it (what meeting apps do) sees the source, 1:1, live: median 31–41 ms, max 72 ms from repaint to the audience. 5/5 runs pass. Borderless capture works: no yellow border with the request (0/160 edge samples yellow), border without it (160/160), even though `SetIsBorderRequired(false)` returns 0x80070490. |
| S11 | Overlays: raw Win32 layered windows on another thread, riding on another process's window | **Pass** | Per-pixel alpha hit-testing (alpha 0 passes clicks to the app, the alpha-1 band catches them, no foreground taken), excluded, owned across processes (just above the app, covered by windows in front, hidden while minimised), follows moves in ~20 ms, overlay thread unaffected by a hung app. Full-screen `UpdateLayeredWindow` 5.3 ms median. **A plain z-order change of an owned overlay blocks ~1.6 s while its app hangs; use `SWP_NOOWNERZORDER` or `SWP_ASYNCWINDOWPOS` (0 ms).** 3/3 runs. |
| S12 | Video placeholder + Direct2D | **Pass** | MediaPlayer frame server → our D3D11 texture (~28 fps, first frame ~300 ms); D2D device context on the shared device; Gaussian blur effect and letterboxed `DrawBitmap` into textures, read back. |

## Findings from reading the GPUI / gpui-kit source

1. **GPUI forces activation on click.** `gpui_platform_windows/src/events.rs` answers `WM_MOUSEACTIVATE` with `MA_ACTIVATE` ("let's eagerly activate the window"). A Ruya panel must subclass its HWND (`SetWindowSubclass`) and answer `MA_NOACTIVATE` first, plus `WS_EX_NOACTIVATE`. S1 tests that GPUI still runs click handlers then.
2. **Hover doesn't depend on activation on Windows** (`Window::is_window_hovered` uses its own hovered flag there), so hover effects and tooltips should work on a never-active panel.
3. **`Window::activate_window()` must never be called on Ruya windows.** On Windows it calls `SetActiveWindow`/`SetFocus` and then **injects an Alt key press** (`SendInput(VK_MENU)`) to win the foreground. That would open the presented app's menu bar. Inside gpui-kit it is only called when a *system* notification is clicked (`notification.rs`), plus in scroll/sheet tests. Ruya must not use gpui-kit system notifications.
4. **`WindowKind::PopUp`** = `WS_EX_TOOLWINDOW | WS_EX_TOPMOST`, no DWM border, kept out of the taskbar: a good base for the panel, strip and popups. `focus: false` shows the window with `SW_SHOWNOACTIVATE`.
5. **Native anchored popups are not implemented on Windows** in GPUI 0.3.0 (`WindowKind::AnchoredPopup` is rejected). gpui-kit popovers, menus and tooltips are drawn **inside** their window and clipped to it.
6. **GPUI Fast** (the `gpui-fast` feature of gpui-kit) *does* draw popups beyond the window on Windows (`gpui-fast-windows/src/fast/popup_host`): two never-activated borderless windows per popup, owned by the GPUI window. It is an alternative to opening our own popup windows. Its windows are created internally, so they'd need the process-wide exclusion net (below).
7. **HWND access**: `raw_window_handle::HasWindowHandle::window_handle(window)` (call it with the trait path: `Window` has an inherent `window_handle()` that returns GPUI's `AnyWindowHandle`).
8. **Windows with DirectComposition** get `WS_EX_NOREDIRECTIONBITMAP`. S2 checks `WDA_EXCLUDEFROMCAPTURE` still applies to them.
9. `gpui_http_client` is in the dependency tree. Before release, confirm nothing in it runs (Ruya's no-network rule).

## Design added during Phase 0: process-wide exclusion net

`win::install_exclusion_net()` (S1) hooks `EVENT_OBJECT_CREATE`/`EVENT_OBJECT_SHOW` for Ruya's own process (out-of-context, delivered on the GPUI thread) and applies `WDA_EXCLUDEFROMCAPTURE` to every new top-level window, except the one window that must stay capturable (`CAPTURABLE`: the output window). This covers tooltips, menus and popups that GPUI or gpui-kit create internally, which C# had to exclude one by one. It is a safety net; known windows are still excluded explicitly at creation. `--demo` skips installing it.

## How S1 tests itself

`make spike S=s1-panel ARGS=--auto` opens a magenta panel, then with `SendInput`:
- checks the panel is absent from a GDI screen grab (S2);
- clicks a button and checks the handler ran and the foreground window didn't change (S1);
- opens a second GPUI window beside the panel, checks it is placed in physical pixels, didn't take the foreground, and was excluded by the net (S3, S2);
- hovers a tooltip button and lists Ruya's own windows with their affinity.

Baselines that must **fail**, proving the test detects the problem: `ARGS="--auto --activate"` and `ARGS="--auto --no-exclude"`. Log: `%TEMP%\ruya-spikes\s1-panel.log`.

## S1 run, 2026-12-14

Windows 11 build 26300, 2560 × 1440, debug build. `make spike S=s1-panel ARGS=--auto`: **13/13 PASS**. `--activate`: 3 FAIL (foreground taken by click, by opening the popup, by clicking in it). `--no-exclude`: 3 FAIL (panel and popup visible in the screen grab, popup affinity 0). Both baselines failing proves the test detects each problem.

Still to check by hand, since the self-test can't: the tooltip appears on hover over a never-active window (the tooltip is drawn inside the panel: no separate HWND was listed); typing in Notepad continues right after a click; behaviour on a second monitor at another scale.

## S9 run, 2026-12-14

`make spike S=s9-capture ARGS=--auto` opens a topmost test window filled with red at 200,200 (480 × 320), shares exactly that region, and starts a second Windows.Graphics.Capture session on the output window, as Teams does. **14/14 PASS, 5 runs in a row**:
- first present within 5 s; the output window is off-screen (2660,0: right of the 2560-px monitor + 100), 1:1 with the crop, visible, not minimized, not topmost, `WS_EX_APPWINDOW`, no minimize box or title bar, titled "Sharing Region";
- the window capture of the **off-screen** window delivers frames of the crop size, showing the source's red;
- recolouring the source reaches the window capture in 30–72 ms (10/10 flips).

What the spike establishes for the port: `windows` 0.62 covers WGC, the WinRT↔D3D11 interop (`CreateDirect3D11DeviceFromDXGIDevice`, `IDirect3DDxgiInterfaceAccess`), free-threaded frame pools with closures, and flip-model swap chains on a raw HWND, all cross-built from WSL. The C# design (one device, the immediate context behind a lock, a free-threaded pool, crop copy, present) carries over directly. `spikes/s9-capture/src/{gpu,capture,output}.rs` are the starting point for `ruya-win`.

Test fix found on the way: the first captured frame can predate the source window's first paint (it showed the desktop behind it). The source now paints before capture starts, and the check waits up to 2 s for the colour. A stuck pipeline would still fail.

**Open: the yellow capture border.** `GraphicsCaptureAccess::RequestAccessAsync(Borderless)` returns *Allowed* (4), but `SetIsBorderRequired(false)` returns `0x80070490` ("Element not found"), even though `IsBorderRequired` then reads `false`. Check by eye whether the yellow border shows around the screen while `s9-capture --region …` runs. The C# app makes the same calls and swallows a `COMException`, so it may have the same behaviour.

**By hand, still to do:**
1. `make spike S=s9-capture ARGS="--region 100,100,1280,720"`, then in Teams: Share → Window → *Sharing Region*. The far end sees the region live and sharp (and in Meet in Chrome, and in Zoom).
2. While that runs: is there a yellow border around the screen?
3. `ARGS="--region … --show"`: the window shows beside the region; dragging its top strip moves it; double-clicking there does nothing.

Not covered by S9 (later phases): Frozen/Covered, crop changes while live, window targets, buffer growth past monitor size, the presenter-only ring.

## S7 run, 2026-12-14

Design (`spikes/s7-tray`): no tray crate. `tray.rs` adds the icon with `Shell_NotifyIconW` (`NOTIFYICON_VERSION_4`) from a hidden top-level window on GPUI's main thread. It is deliberately not a message-only window, so it gets `TaskbarCreated` and re-adds the icon after an Explorer restart. Callbacks go to GPUI through an `async-channel`. The icon (lavender dot, #C4B5FD, anti-aliased) is drawn in code. The menu is Ruya's own `WindowKind::PopUp` gpui-kit window, not a native menu (native menus can be neither themed nor excluded from capture):
- the S1 net excludes it from capture;
- it is placed with its bottom-left corner at the anchor, inside the work area;
- it takes the foreground with `SetForegroundWindow` (never `activate_window`), as a native tray menu does;
- it closes on losing activation, on Escape, or when an item is picked.

`--auto --simulate` (callbacks posted as the shell would send them): **ALL PASS**:
- left click hides and shows the panel, which never becomes active;
- right click opens the menu next to the icon, excluded from capture (affinity 0x11, absent from a screen grab);
- the tooltip changes ("Ruya – Live");
- the warning notice is shown;
- the icon is removed on exit.

`--auto` with real clicks: the icon went to the **Windows 11 overflow** (new icons do by default), and `Shell_NotifyIconGetRect` returned a 32 × 48 rect at the taskbar's right end, apparently the overflow button. The clicks there never reached Ruya. Simulated callbacks can't give the menu the foreground (`SetForegroundWindow` → false), since only the shell's click grants it.

**Real-click runs (overflow flyout), 2026-12-14.** The self-test learns where the overflow ("^") button is, left-clicks it to open the flyout, then clicks the icon in the flyout. **Run 1: ALL PASS (23 checks):**
- a left click from the flyout toggles the panel, which never activates;
- a right click opens the menu beside the icon, **as the foreground window** (`SetForegroundWindow` succeeds: the shell's click grants it);
- the menu is excluded from capture;
- a real click on "Show Ruya" runs it and closes the menu;
- clicking another app closes the menu, and so does Escape.

**Runs 2 and 3:** after clicking the overflow button, `Shell_NotifyIconGetRect` kept returning the button's rect, so the test never found the icon (5 FAIL, all at "reaching the icon"). `--simulate` passed in the same session. This is a test-harness limit with the Windows 11 overflow (it seems to depend on the flyout's state left by the previous run, and each run adds a brand-new icon), not a Ruya behaviour. For stable real-click runs, show the icon on the taskbar.

**Superseded note: still to check, after showing the icon on the taskbar** (Settings → Personalization → Taskbar → Other system tray icons → s7-tray: On): `make spike S=s7-tray ARGS=--auto`. This adds real-click checks: the menu takes the foreground, an item click runs, and clicking another app or pressing Escape closes the menu.

Port notes:
- Ruya should also handle the icon living in the overflow, since that is where it starts on every new install. Left click from the overflow flyout must work too.
- The self-test's icon-rect check can't tell the icon from the overflow button. Compare against the overflow button's own rect, or accept that real-click runs need the icon promoted.
- Icon identity: Windows remembers "show on taskbar" per exe path (or per `guidItem`). A GUID ties the setting to a signed exe path; decide when packaging.

## S8 run, 2026-12-15

Findings from the source:
- **gpui-kit's theme starts Light** (`gpui_component::theme::init` calls `Theme::change(Light)`). Ruya must call `Theme::sync_system_appearance` at startup and from one `observe_window_appearance` observer. The theme is global, so every window repaints (panel, popups, Settings).
- **GPUI handles the rest on Windows:** on `WM_SETTINGCHANGE("ImmersiveColorSet")` it re-applies `DWMWA_USE_IMMERSIVE_DARK_MODE` to each window and fires the appearance callback. `MicaBackdrop`/`MicaAltBackdrop` are set through `DWMWA_SYSTEMBACKDROP_TYPE`. No Win32 code is needed in Ruya for S8.
- For Mica to show, the area must be left unpainted (transparent). The spike's sidebar is, and its content pane paints `theme.background`.

`--auto` (Windows apps theme: light): **ALL PASS**:
- the gpui-kit theme is light and the panel renders light;
- the Settings title bar isn't dark (`DWMWA_USE_IMMERSIVE_DARK_MODE` = 0);
- Settings has Mica (backdrop type 2);
- the panel never took the foreground.

With Windows on light, these checks can't tell "synced" from "gpui-kit's default", so the live switch is what proves S8. `--auto --toggle` sets `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme` to the opposite value and broadcasts `ImmersiveColorSet`, as Settings does. It checks both windows and the title bar follow, then restores the value.

`--auto --toggle`, run 2026-12-15: **ALL PASS (16 checks)**. Light → dark: the theme syncs to dark, the panel repaints dark, `DWMWA_USE_IMMERSIVE_DARK_MODE` = 1. Dark → light: all three follow back. The user's setting was confirmed restored afterwards (`AppsUseLightTheme` = 1).

## S5 + Follow me run, 2026-12-15

`spikes/s5-preview` combines the two, since the preview must follow whatever Follow me switches to. It reuses S9's `gpu`/`capture`/`output` (the output window gained `resize` and a preview tap) and S1's `win`. Three topmost test apps on their own thread: A and B ticked, C not, D a dialog owned by A. The share starts on A, parked off-screen. A window capture of the output window checks what the audience gets.

`--auto` (real `SendInput` clicks and keys): **ALL PASS (39 checks), 3 runs in a row.**
- **Preview:** the picture and the panel's on-screen pixels match the audience at start, after every switch and after the churn. 15 s of the shared app changing colour every 100 ms gives 4.8–4.9 updates/s. With nothing changing there are no updates. Memory: private +0.0 MB, GPU +1.0 MB over 75 updates.
- **Follow me**, with every switch keeping the same output window:
  - clicking ticked B switches (exactly once) and the output resizes to B (480 × 320 → 560 × 360);
  - clicking unticked C keeps B;
  - clicking A switches back;
  - a click on A's dialog doesn't switch (the root owner is A);
  - B bringing itself to the front without input doesn't switch;
  - a long Alt+Tab (Alt held 1.5 s) into B switches when Alt is released;
  - Frozen pauses Follow me, and so does turning it off.

`--auto --leak` (every old preview image kept alive): 2 FAIL, private +33 MB and GPU +21 MB. So the memory checks do catch a leak.

Findings:
- **GPUI 0.3 frees preview images itself:** its atlas cache holds `Weak<RenderImage>`s and reaps a tile once no `Arc` holds the image. `cx.drop_image` only frees it sooner. Ruya must not keep old preview `Arc`s, for example in history or logs.
- **`RenderImage` is BGRA,** the same layout as the D3D back buffer: the readback goes to GPUI with no conversion (wrapped in an `image::RgbaImage`, image 0.25).
- **GPU downscaling without Direct2D:** a mip-mapped copy plus `GenerateMips` gives a box-filtered preview, and only ~1/4 of a frame is read back.
- **Re-entrancy:** creating a capture pumps messages, so a second foreground event can arrive mid-switch. The guard (`SWITCHING`) must be checked *before* borrowing the session: in Rust a nested switch panics on the `RefCell` borrow, where C# crashed later.
- **Resizing from the capture thread:** `ResizeBuffers` under the context lock, then `SetWindowPos(SWP_ASYNCWINDOWPOS)`. A render thread must never wait on the window's thread, or closing the old capture during a switch can deadlock.
- **DPI:** GPUI embeds a PerMonitorV2 manifest (`gpui/windows-manifest`, through `embed-resource`), and it works when cross-compiled (checked in the exes). GPUI itself never calls `SetProcessDpiAwarenessContext`.
- **Test lesson:** windows opened by a background process open *behind* the foreground app, so the first S5 run's clicks landed on the terminal. Test apps are topmost now. Ruya's own windows are unaffected: the panel and overlays are topmost, and the output window is off-screen.

## S4 run, 2026-12-15 (colour picker focus, tooltips, outside-click dismissal)

`spikes/s4-picker`: a never-active panel (colour ball, "Windows…", a tooltip target), a picker PopUp with a gpui-kit `Input`, a non-activating window list, and an EDIT window of ours as the presented app (so typing never goes anywhere else).

`--auto`: **ALL PASS (31 checks), 3 runs.** Typing reaches the app; hovering the panel builds the tooltip and draws it (60/256 samples change) without touching the keyboard; the colour ball opens the picker, which takes the keyboard and is excluded; Ctrl+A, "3E8EED", Enter applies the colour, closes, and the app gets keys again (no hex leaks into it); Escape closes without applying and gives the keyboard back; a click on the app closes the picker and the app keeps the keyboard; the window list opens without taking the keyboard, ticks items and stays open, ignores clicks on the panel, and closes on a click outside; typing continues throughout. `--auto --no-take` (the picker doesn't take the keyboard): 12 FAIL, the hex lands in the app.

Findings:
- Give the keyboard back **before** removing the picker, and only on Enter/Escape. After a click elsewhere, Windows already put it where the presenter wanted.
- Catch Escape in the **capture** phase (`capture_key_down`) on the picker's root: gpui-kit's `Input` has its own Escape binding.
- A never-active popup gets no deactivation, so outside clicks come from the platform thread's low-level mouse hook (post, return at once).

## S6 run, 2026-12-15 (pickers in gpui-kit)

`spikes/s6-pickers`: "Share region…" and "Share window…" on a panel open transparent gpui-kit windows, one per monitor, sized with `SetWindowPos` to the monitor's physical rect. All geometry uses `GetCursorPos`, as in C#.

`--auto`: **ALL PASS (24 checks), 3 runs debug + 1 release.** It covers the monitor exactly; takes the keyboard; dims to exactly 60 % (sRGB blend: C0C0C0 → 737373); opens in 93–95 ms with no flash (51 samples, each either undimmed or dimmed); crosshair cursor; the selection is undimmed while dragging; release returns the exact physical rect (`region 900,500 400x300`); Esc cancels; `WDA_EXCLUDEFROMCAPTURE` removes the transparent full-screen window from a screen grab. Window picker: hand cursor, hovered window undimmed, click then crop gives exact insets, Enter shares the whole window.

Findings:
- **gpui-kit's `Root` paints the theme background** (the theme plugin's `style`), so `WindowBackgroundAppearance::Transparent` alone shows an opaque window. Fix: set `Root`'s own style background to transparent (`window.root::<gpui_kit::base::Root>()`, then `style().background`). Its style is refined after the plugins'.
- **A window can't remove itself inside its own update** (`AnyWindowHandle::update` fails while it's being updated): close sibling windows through `cx.defer`.
- **One window per monitor.** A window spanning monitors with different DPI gets `WM_DPICHANGED`, and GPUI resizes it to the suggested rect. Per-monitor windows avoid that entirely, and each picker draws in its own monitor's scale.
- The cursor shape updates on the next mouse move after it changes (fine for a person; the test glides after the click).
- Decision: **pickers move from "raw Win32" to gpui-kit** (theme, text and the hint pill for free). Raw Win32 stays the fallback.

## S11 run, 2026-12-15 (overlays riding on another process's window)

`spikes/s11-overlay`: no GPUI. A second copy of the exe (`--app`) plays the presented app in another process. The frame overlay is a `WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` window on a thread of its own, drawn with `UpdateLayeredWindow` from a premultiplied DIB: lavender edge, alpha-1 band outside it, alpha 0 inside.

`--auto`: **ALL PASS (21 checks), 3 runs.** The edge is drawn; `GWLP_HWNDPARENT` to the other process's window is accepted; the overlay is just above the app; a click inside reaches the app; a click on the invisible band reaches the overlay, not the app, and doesn't take the foreground; excluded from a screen grab; a window brought in front of the app covers the overlay too, and activating the app brings the overlay back on top; minimising the app hides it and restoring shows it; it follows a move of the app in ~20 ms (`EVENT_OBJECT_LOCATIONCHANGE`, out of context, filtered to the app's process); while the app hangs for 3 s, the overlay thread answers within 10 ms and a move of the overlay takes 0 ms.

Findings:
- **A z-order change of an owned overlay waits for its owner's thread:** a plain `SetWindowPos(HWND_TOP)` blocked **~1.6 s** while the app hung. With `SWP_NOOWNERZORDER` or `SWP_ASYNCWINDOWPOS` it takes 0 ms. Rule for `ruya-win::overlay`: every z-order change of a following overlay uses one of them (C#'s WPF path had the same exposure, hidden by the dispatcher).
- **Ink cost:** a full-screen (2560×1440) `UpdateLayeredWindow` takes 5.3 ms median, 7.7 ms max. That's fine for redrawing on pen moves at 60 Hz. Dirty-rect updates (`UPDATELAYEREDWINDOWINFO.prcDirty`) are an optimisation if needed on 4K.
- Background-started processes can't take the foreground (test harness only: a synthetic Alt press lifts it). Ruya itself always acts right after the presenter's own input.

## S12 run, 2026-12-15 (video placeholder, Direct2D)

`spikes/s12-video-d2d`: **ALL PASS.**
- **Direct2D:** an `ID2D1DeviceContext` on the shared D3D11 device draws into our textures. A Gaussian blur (σ 8, hard border) turns a black|white edge into grey 0x85, with the far ends untouched.
- **Video:** `MediaPlayer` in frame-server mode, muted and looping, plays Windows' own 4500×3000 OOBE clip through `CopyFrameToVideoSurface` into our texture: 109–113 frames in 4 s, first frame after ~300 ms, 11 distinct colours over time. A letterboxed `DrawBitmap` keeps its bars black.
- The `windows` crate WinRT event handlers must be `Send`. D3D interfaces aren't, so wrap them (`unsafe impl Send`, used only under the context lock).

## GPUI shaders (cross-build workaround)

`gpui_renderer_d3d11` compiles its HLSL with `fxc.exe` when built on Windows. Built from Linux, debug builds get **empty placeholder shaders**: the exe builds but no GPUI window can open ("gpui_renderer_d3d11 was built without compiled shaders"). Release builds refuse to build at all. The crate reads precompiled `.cso` files from `GPUI_SHADERS_DIR` instead.

`tools/gpui-shaders` compiles them on Windows with the in-box `d3dcompiler_47.dll` (the compiler `fxc.exe` wraps): same entry points, `vs_4_1`/`ps_4_1`, optimization level 3. Output: `shaders/gpui_renderer_d3d11-0.3.0/` (16 `.cso` + the matching `shaders.hlsl`), checked into the repo. `.cargo/config.toml` sets `GPUI_SHADERS_DIR`. **After every GPUI upgrade, run `make shaders`** and update the folder name in the Makefile and config.

## Environment issue (resolved 2026-12-14 by the user)

Installing `llvm` in WSL (for cargo-xwin) re-ran `systemd-binfmt`, which removed WSL's `WSLInterop` registration. Since then WSL can't start any Windows `.exe`, `powershell.exe` included ("Exec format error"). This is a known WSL issue. The fix is to re-register it now and keep it registered across restarts:

```sh
echo ':WSLInterop:M::MZ::/init:PF' | sudo tee /proc/sys/fs/binfmt_misc/register
echo ':WSLInterop:M::MZ::/init:PF' | sudo tee /usr/lib/binfmt.d/WSLInterop.conf
```

(`wsl --shutdown` from Windows also restores it until the next time `systemd-binfmt` restarts.)

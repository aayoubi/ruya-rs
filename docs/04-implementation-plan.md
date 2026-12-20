# Ruya in Rust: implementation plan

Status: **Phase 0 is complete; no showstoppers.** This plan replaces sections 2, 5 and 7 of `03-rust-port-plan.md` where they differ. The evidence is in `spikes.md` (S1–S12).

Inputs: `01-codebase-analysis.md` (C# structure), `02-feature-inventory.md` (feature IDs A1…I5), `spikes.md` (what was proven, and how).

---

## 1. Feasibility verdict

Every feature in the inventory can be built with Rust, the `windows` crate and gpui-kit 1.0.0 on Windows 11. Nothing needs a fork of GPUI or gpui-kit. Five things need a workaround, all proven in the spikes:

| Constraint found | Workaround (proven) | Spike |
|---|---|---|
| GPUI activates its windows on click (`MA_ACTIVATE`). | `WS_EX_NOACTIVATE`, plus a subclass answering `MA_NOACTIVATE`. | S1 |
| `Window::activate_window()` injects an Alt key press. | Never call it. Take the foreground with `SetForegroundWindow` right after the presenter's input. | S1, S4, S7 |
| GPUI popovers, menus and tooltips are clipped to their window (no anchored popups on Windows). | Separate PopUp windows for menus and lists. Tooltips stay inside the panel, which is big enough. | S3, S4, S7 |
| gpui-kit's `Root` paints an opaque background, so "transparent" windows aren't. | Clear `Root`'s own style background. | S6 |
| Debug cross-builds of GPUI get placeholder shaders. | Precompiled `.cso` shaders via `GPUI_SHADERS_DIR` (`make shaders`). | S10 |

Still to check by hand. None of these is a feasibility risk, because the same Win32 recipes already work in the shipping C# app:
- Teams/Meet/Zoom sharing the off-screen "Sharing Region" window. S9 already checks it with a window capture, the way meeting apps capture.
- Mixed-DPI monitors (this machine has one). The design avoids windows that span monitors (§3).
- Running an ARM64 build (it builds; this machine is x64).

## 2. Architecture (final)

### 2.1 Crates

```
crates/
  ruya-core     pure Rust: no windows, no gpui. All decisions and their tests. Builds and tests on Linux.
  ruya-win      Windows platform layer: GPU, capture, output, compositor, overlays, hooks, windowing, shell.
  ruya-session  toolkit-free orchestration: Session::handle(Command) -> Vec<Event>, platform behind traits.
  ruya-app      the gpui-kit shell, binary "Ruya": panel, strip, popups, pickers, settings, tray, theme, startup.
  ruya-cli      headless dev tool: --share-region, stdin commands (Phase 2 milestone, kept for tests).
tools/
  gpui-shaders  compiles GPUI's HLSL with d3dcompiler_47 (exists).
spikes/         kept as reference until M10, then removed.
```

Dependency direction: `session → core`, `win → core`, `app → {session, win, core}`, `cli → {session, win, core}`. `session` sees neither Windows nor gpui: it defines traits for the platform, which `app` and `cli` implement with `ruya-win`, so it builds and tests on Linux. `win` never sees gpui (windows are handed in as `HWND`s).

### 2.2 Which toolkit draws what (changed after S6)

| Surface | Toolkit | Notes |
|---|---|---|
| Control panel, strip, window/screen list, cheatsheet, colour picker, tray menu | gpui-kit PopUp windows | Non-activating (S1), excluded (S2). The colour picker and tray menu take the foreground (S4, S7). |
| Settings | gpui-kit normal window | Mica + dark title bar follow the system (S8). |
| **Region and window pickers** | **gpui-kit**, transparent, one window per monitor | Moved from "raw Win32" after S6. Raw Win32 stays the fallback. |
| Output window ("Sharing Region") + presenter ring | raw Win32 + DXGI flip swap chain | S9. |
| Frame, ink, pen cursor, redaction outlines, tile overlays | raw Win32 layered windows (`UpdateLayeredWindow`), D2D-drawn | S11. Per-pixel alpha hit-testing across processes needs layered windows. |
| Capture, compositor, effects, placeholders, preview tap | `windows` crate: WGC, D3D11, D2D, DirectWrite, WIC, MediaPlayer | S5, S9, S12. |
| Tray icon | raw `Shell_NotifyIconW` (v4) on a hidden top-level window | S7. The menu is a gpui-kit window. |

### 2.3 Threads

| Thread | Owns |
|---|---|
| **Main (GPUI)** | gpui-kit windows, tray icon window, app state view. Receives `PlatformEvent`s over `async-channel`. |
| **Platform** (own pump) | `RegisterHotKey`, LL mouse/keyboard hooks, WinEvent hooks (foreground, location, destroy, minimise), window tracker, overlays, Follow me, outside-click watch. Sends `PlatformEvent`. Receives `PlatformCommand` (posted message + queue). |
| **Output** (own pump, one per output) | "Sharing Region" window and ring. |
| **Render** (one per output) | `FrameSelector`, compositor, present, preview tap. Never waits on a window thread (S5: `SWP_ASYNCWINDOWPOS`). |
| **WGC pool threads** | `FrameArrived`: copy the newest frame into the render loop's pending slot (`arc-swap`/`Mutex<Option<_>>`), then return. |
| **Preview timer** | 200 ms readback → `Arc<RenderImage>` → main (S5). |
| **Media** | MediaPlayer frame server callbacks (S12), copying under the context lock. |

The D3D11 immediate context lives behind one `Mutex` (`Gpu::context`, C#'s `ContextLock`). D2D uses the same device and the same lock.

### 2.4 Engineering rules learnt in Phase 0 (enforce in review)

1. Never call `Window::activate_window()`. Never use gpui-kit system notifications (they call it).
2. Presenter windows: `WS_EX_NOACTIVATE` + `MA_NOACTIVATE` subclass, shown with `focus: false`.
3. Exclusion: exclude every known window explicitly, plus the process-wide WinEvent net. The only capturable window is the output window (`CAPTURABLE`). `--demo` skips both.
4. Foreground is taken only right after the presenter's own input (a click on Ruya, a hotkey, a tray click), and only by the colour picker, pickers, tray menu and Settings. Give it back on Enter/Escape, before removing the window. After an outside click, don't (S4).
5. gpui-kit `Input` binds Escape itself: handle Escape in `capture_key_down` on the popup root (S4).
6. A never-active popup closes on outside clicks through the platform thread's LL mouse hook (S4).
7. Transparent gpui-kit windows: clear `Root`'s background (S6).
8. Never remove a window from inside its own update: `cx.defer` (S6).
9. Full-screen surfaces are one window per monitor, never one spanning mixed DPI (S6).
10. Overlays that follow a window change z-order only with `SWP_NOOWNERZORDER` or `SWP_ASYNCWINDOWPOS`. A plain change blocks ~1.6 s on a hung app (S11).
11. Owning a foreign window: `AttachThreadInput(.., false)` after every placement (S11, C#'s DetachInput).
12. Hooks copy, post and return. Never borrow shared state across a call that pumps messages. Re-entrancy guards are checked before any `RefCell` borrow (S5).
13. Preview images: hand `Arc<RenderImage>` (BGRA) to the panel and keep no old ones; GPUI frees atlas tiles when the last `Arc` goes (S5).
14. Theme: `Theme::sync_system_appearance` at startup and in `observe_window_appearance` (S8).
15. WinRT event handlers must be `Send`. D3D interfaces get a newtype with `unsafe impl Send`, used only under the context lock (S12).
16. Borderless capture: request it and ignore `SetIsBorderRequired`'s 0x80070490 (S9: no border appears).
17. No network: before release, confirm `gpui_http_client` never runs (cargo-deny / a firewall test).

## 3. Repository and build

| Item | Decision |
|---|---|
| Toolchain | `rust-toolchain.toml`: stable, targets x86_64 + aarch64 `pc-windows-msvc`. Edition 2024. |
| Build | `make build`, `make release ARCH=x64|arm64` with cargo-xwin from WSL. `CARGO_TARGET_DIR=~/.cache/rsruya-target`. |
| Shaders | `shaders/gpui_renderer_d3d11-0.3.0/*.cso`, committed; regenerate with `make shaders` when GPUI is upgraded. |
| Pins | `gpui-kit = "=1.0.0"` (GPUI 0.3.0), `windows = "0.62"`. Upgrades are deliberate tasks, with the spikes re-run. |
| Lint | `make clippy` (deny warnings in crates, not spikes), `make fmt`. |
| Tests | `make test` (core on Linux + Windows), `make test-win` (Windows non-desktop, WARP device), `make test-desktop` (real input, serial, never while the user types), `make qa` (prints the QA checklist sections per milestone). |
| Logs | `tracing` to `%LOCALAPPDATA%\Ruya\logs\ruya.log`, rolling, no network sink. Panic hook writes the panic and backtrace there. |
| Manifest | GPUI's embedded manifest gives PerMonitorV2 + Common Controls 6. Add version info and the icon through an `embed-resource` build script in `ruya-app` (`asInvoker`). |

## 4. Milestones

Estimates are focused single-developer weeks with agent help. Each milestone ends with its exit check, its ported tests green, and `spikes.md`-style notes for anything surprising.

### M0 — Foundations (1 wk)
- Workspace with the five crates and empty public APIs; Makefile targets above; `tracing` setup; panic hook.
- Promote spike code into crates as the first real modules, with tests:
  - `win.rs` → `ruya-win::windowing::{presenter, exclusion}`;
  - `gpu.rs` → `ruya-win::graphics::gpu`;
  - `tray.rs` → `ruya-win::shell::tray`;
  - `tools/gpui-shaders` stays.
- Settings fixture files copied from the C# repo (real `settings.json` variants: old Guckloch, pre-migration hotkeys, corrupt).
- **Exit:** `make build` for both architectures, `make test` runs an empty suite, and a "hello panel" non-activating window starts from `ruya-app`.

### M1 — `ruya-core` (2–3 wks) — no Windows needed
Port `Ruya.Core` file by file with its tests (same test names, `rstest` for theories):
1. geometry: `RectI`, `PointI`, `SizeI`, `CropInsets`, `RegionMath`, `FrameHitTest`, `SnapMath`, `OutputPlacement`, `PanelPlacement`, `StripPlacement`, `PreviewSize`, `WindowFit`, `FollowApp`, `TileLayout`, `TileStacking`, `ArrangedLayout`;
2. presentation: `PresentationState`, `FrameAction`, `FrameSelector`, `StateToggles`;
3. input: `HotkeyChord`, `VirtualKeys`, `Modifiers`, `OwnedHotkeys`, `DrawKeys`, `ShortcutSheet`;
4. ink: `InkModel`, `InkStroke`, `InkHistory`, `InkPalette`, `Hsv`, `RippleModel`;
5. effects: `Zoom`/`ZoomFollower`/`ViewRect`, `Redactions`, `WindowRedactions`;
6. scenes: `Scene`, `SceneMatcher`, `SceneList`, `QuickSwitch`, `FollowMe` (already ported in S5: `decide`, `is_presenter_key`), `FrontAppAdd`, `NowSharing`, `TilePicks`, `TileSet`, `WindowChoices`, `ScreenChoices`;
7. settings: `AppSettings` (serde camelCase, string enums, `#[serde(default)]`), `normalized()`, `SettingsStore` (atomic write, corrupt → `.bak`, Guckloch adoption), `HotkeyMigration`;
8. theme: `ThemeKind`, `ColorContrast`, tokens (light/dark from `Tokens.*.xaml`) as plain data.
- **Exit:** every ported Core test green on Linux and Windows. Golden tests: C# settings fixtures load, and saving writes JSON the C# app reads back unchanged.

### M2 — Capture → output pipeline + `ruya-cli` (3 wks)
`ruya-win::{graphics, capture, output}`:
- `Gpu` (hardware; WARP for tests), `ContextLock`, readback helpers.
- `WgcFrameSource`: monitor/window items, buffers ≥ the largest monitor and grown on demand, free-threaded pool, borderless request, `Closed` event, cursor toggle (S9).
- `Compositor`: crop copy, retained texture, placeholder hook. `RenderLoop`: pending-frame slot, `FrameSelector` actions, keep-newest outside Live.
- `OutputWindow`: styles, title, icon, `HTCAPTION` strip, no double-click, off-screen parking, `resize` (async), ring window, capturable. Hall-of-mirrors check (B6).
- `PreviewTap` (S5), `MonitorInfoProvider`, `CaptureExclusion` (+ net).
- `ruya-cli --share-region X,Y,W,H` with stdin `live|freeze|cover|quit`.
- Port `RenderLoopTests`, `CompositorTests`, `OffscreenCaptureTests`, `OutputWindowTests` (WARP and Desktop lanes).
- **Exit:** with the CLI, Teams shares "Sharing Region" live, and Frozen/Covered behave as in QA B1–B2, B7, C1–C3. **This is also the manual Teams check left over from S9.**
- **Status (2026-12-15):** done except the manual Teams check. Notes:
  - `RenderOverlays` moved to `ruya-core::presentation` (plain data the session builds on Linux).
  - The device contexts (D3D11 + D2D) share one `Mutex` (`Gpu::context()`); the compositor takes the locked contexts as an argument instead of re-locking (C#'s lock is re-entrant, Rust's isn't). Lock order: context, then compositor state.
  - `OutputWindow` keeps C#'s own pump thread per window, so its resize is synchronous (no `SWP_ASYNCWINDOWPOS` needed) and the back buffer isn't cached (fetched per frame; `ResizeBuffers` never meets an outstanding reference).
  - The exclusion net skips windows of class `RuyaOutput` (several outputs when tiling); `exclusion::set_disabled` is the `--demo` switch.
  - `tests/pipeline.rs` (desktop) is the automated stand-in for the Teams check: the CLI's pipeline watched through a WGC window capture of "Sharing Region", through Live → Frozen → Covered → Live.
  - Parity: 39 of 40 tests in the ported Windows test classes; `TiledLoop_FeedsThePreview` waited for the tiled loop (covered in M8 by the tiled desktop tests, read through the preview tap).

### M3 — Platform thread (2 wks)
`ruya-win::{input, windowing}` on the platform thread:
- `GlobalHotkeys` (`RegisterHotKey`, taken hotkey → `PlatformEvent::HotkeyTaken`), `LowLevelHooks`, `AltMenuMask`, `WinEventHooks` (one static callback, a map keyed by hook handle), `ForegroundWatcher` (root owner), `WindowTracker` (location/destroy/minimise/restore, title changes), `WindowEnumerator` (z-order, cloaked/tool windows filtered, icons via `WM_GETICON`/class icon → BGRA for GPUI, exe name), `window_at` (S6), `OutsideClickWatch` (S4), `MessageWindow`.
- `PlatformCommand`/`PlatformEvent` enums and the channel pair.
- Port `GlobalHotkeysTests`, `LowLevelHooksTests`, `WindowTrackerTests`, `ForegroundWatcherTests`, `WindowEnumeratorTests`, `CaptureExclusionTests`.
- **Exit:** desktop tests green; a hung foreign app never delays hook callbacks (S11-style test).
- **Status (2026-12-15):** done; the input lane is left for a hands-off run. Notes:
  - `ruya-win::platform::Platform` starts the thread; `send(PlatformCommand)`, `call(timeout, f)` for one-off work there, events on an `async_channel::Receiver<PlatformEvent>`. Commands wake it through a message-only window (thread messages are lost in modal loops).
  - Follow me's input time is noted inline in the LL hooks and travels with each `Foreground` event (`ms_since_input`); `ForgetInput` after a switch.
  - Hook, WinEvent and message-window callbacks are thread-local maps keyed by handle, so a dropped owner never leaves a dangling callback (C#'s "collected delegate" crashes). The LL hooks are installed once per thread and shared.
  - Nothing on the platform thread sends a message without a timeout: titles come from `InternalGetWindowText`; `small_icon` (up to 3 × 100 ms on a hung app) runs off the platform thread, because Windows drops LL hooks that stall.
  - The tracker also reports title changes (`EVENT_OBJECT_NAMECHANGE`); `window_at` also skips click-through windows (S6).
  - Test lanes: `make test-desktop` (windows, no input) and `make test-input` (`interactive::` tests: injected keys/clicks, foreground changes; run by hand). `tests/platform.rs::hung_app_never_delays_the_platform_thread` is the exit check.
  - Parity: 66 of 67 in the ported Windows test classes (the tiled one waits for M8).

### M4 — `ruya-session` (2–3 wks)
A toolkit-free state machine porting `PresentationSession`, `ShareTile`, `SessionStarter`, `SceneResolver`, `CaptureTarget`, `FollowMeController`, `TileStackingController`, `TiledPipeline`:
- `Session::handle(Command) -> Vec<Event>`. Platform objects sit behind traits (`FrameSourceFactory`, `OutputHost`, `OverlayHost`, `WindowInfo`), with fakes for tests (C#'s `FakeFrameSource` pattern).
- Rules:
  - `SwitchTarget` keeps the output window;
  - state + `beforeCover`;
  - draw/redact exclusivity;
  - notices as events;
  - the Follow me `switching` guard and `ForgetInput` after every switch (S5).
- Port `SessionTests`, `SessionStarterTests`, `SceneResolverTests`, `FollowMeControllerTests`, `PreviewSessionTests`, `FrameFollowsWindowTests`.
- **Exit:** session tests green on Linux with fakes, and on Windows with the real platform through `ruya-cli`.
- **Status (2026-12-15):** done for single shares (region or window); tiled shares stay with M8. Notes:
  - `Session<B: Backend>` holds the state machine; `B` is `win::WinBackend` (WGC, render loop, output window, preview tap, window watch) or `fake::FakeBackend` (a pretend desktop the tests drive). The session is used from one pumping thread; signals from other threads (capture ended, window moved or minimised, output closed) are queued and handled in `process_inputs()`, after the session's waker fires. Each source and watch carries a tag, so a late signal from an old target is ignored (C#'s `ReferenceEquals(_source, source)` checks).
  - Changes come out as `SessionEvent`s through `take_events()` instead of C# events. Follow me hears about switches through `on_session_event` (`TargetSwitched` forgets the input); `on_activated_after` takes the input time that the platform thread sends with each foreground event.
  - The overlay builder and its effect state are shared with the render thread through `Arc`s and atomics (C# locks). C#'s nested-switch crash can't happen here: the controller's `switching` guard is kept, and a test re-enters it 20 times during one switch.
  - `ruya-cli` now runs on the session: `--share-region X,Y,W,H | --share-window TITLE`, with `region …`, `window …`, `follow` and `show` commands on stdin.
  - The Windows backend shows black (or white) for every placeholder kind until M6. Tiled shares came with M8.
  - Parity: 54 of 64 tests in the ported App test classes; deferred were 4 tiled `SessionStarter` tests (ported in M8), the video placeholder test (M6), the hook-connected Follow me test and the 4 `FrameFollowsWindow` tests (presenter frame overlays, M5).

### M5 — App shell: daily-driver alpha (4–5 wks)
`ruya-app` on gpui-kit:
- Startup: single instance (mutex `Local\Ruya.App` + signal to the running one), `--demo` (no exclusion, DEMO badge), `--share-region`, settings load, theme sync.
- Theme: Ruya tokens as a gpui-kit theme, lavender accent, icon set (decision D3 below).
- **Control panel** (F1–F3), split into components: `SharingHeader`, `StateBar`, `ToolBar`, `ChipRow` (scenes, quick switch, tiled), `PreviewCard`, plus the `?` cheatsheet popup (F4). Panel position memory with monitor fallback (G5).
- **Popups:** window/screen list with ＋ ticks, "Share selected", "Tile (n)", layout choice (A3–A6); colour picker with SV square, hue bar, hex, presets (D2, S4).
- **Pickers:** region and window (A1, A2), one window per monitor (S6); the panel hides during a pick and returns after (F9).
- **Strip** (F5), `Win+Alt+Q` (F6) with `PanelShowGate`, tray + menu (F7, S7), notices (F11), "Sharing" line (A14).
- `make ui-renders` replacement: gpui `test-support` renders of each surface in both themes (I3).
- **Exit (alpha):** QA "Control panel", "Look", "Sharing", "States" pass. Ruya can replace the C# build for region/window/screen sharing with Live/Frozen/Covered.
- **Status (2026-12-15):** the shell works end to end; its exit needs a hands-on QA pass (below). Notes:
  - `ruya-app` keeps one `Ruya` entity (session, settings, quick switch, platform thread, notices, preview); the panel, popups, pickers and tray observe it.
  - Done: single instance with show signal, `--demo` badge, `--share-region`, settings load and save; the panel (sharing line, Live/Frozen/Covered, preview card, Region…/Window…/List/screens, scene chips with Save scene, quick-switch chips, show output, stop, `?`, ✕); its strip; Hidden/Full/Strip with `Win+Alt+Q` and the tray; placement memory for panel and strip (`PanelPlacement`, `StripPlacement`); the window list with ＋ ticks; the cheatsheet; region and window pickers that hide the panel and bring it back (`PanelShowGate` behaviour); the tray menu and tooltip; notices on the panel, or as tray balloons when the panel is away.
  - The Ruya tokens (surface, card, edge, text, muted, lavender accent, error; light and dark) are applied over gpui-kit's theme and follow Windows live.
  - Not yet: Segoe Fluent icons (the panel uses text glyphs), the colour picker (moves to M6 with Draw), "Share selected" / "Tile (n)" in the list (done in M8), the strip's right-click "Hide Ruya", Settings… (M7), `ui-renders`, mixed-DPI QA. The 4 `FrameFollowsWindow` tests belong to the frame overlay (M6), not here.
  - Two GPUI-on-Windows rules came out of this (in the code as comments):
    - Never block the UI thread on a WinRT async operation: GPUI's UI thread is a COM STA and the completion needs its message loop. `GraphicsCaptureAccess::RequestAccessAsync(..).join()` deadlocked the first share; it now runs once on a helper thread.
    - Win32 calls that move, size or show a GPUI window (`SetWindowPos`, `ShowWindow`, `SetForegroundWindow`, `SWP_FRAMECHANGED`) send it messages synchronously. Made inside an update, GPUI drops them ("RefCell already borrowed") along with the frame they request. They run from a foreground task instead (`hwnd::outside_app`). WGC calls during a share start still pump a few frame requests into the borrow; the next `notify` repaints, so they are harmless.
  - GPUI popups keep an invisible 7 px resize border; placement works on the visible frame (DWM frame bounds).
  - Tests: `Ruya --self-test` (in `make check`) drives the app through the model with no input and never takes the foreground: 61 checks over sharing, states, list, quick switch, scenes, cheatsheet, strip, drag memory (synthetic `WM_EXITSIZEMOVE`), hide/show, stop. It keeps its settings in a temporary file. `Ruya --self-test --input` (in `make test-input`, hands off) adds the picker drag, Esc, the tray menu, a strip click that must not take the foreground, and an outside click on the window list.
  - `ruya-cli --snapshot EXE OUT.png` saves each window of a process through WGC; with `--demo` it shows Ruya's own UI.

### M6 — Overlays and presenter tools (3–4 wks)
`ruya-win::overlay` (raw layered windows on the platform thread, S11) and compositor effects:
- `OverlayWindow` base:
  - layered with premultiplied D2D drawing (D2D DC render target or DIB + `UpdateLayeredWindow`, dirty rects);
  - exclusion;
  - an alpha-1 hit band;
  - following a window: owner via `GWLP_HWNDPARENT`, z-order by rule 10, DetachInput, match the owner's topmost band, topmost fallback for elevated apps;
  - occluder holes for tiles.
- Frame overlay (E1–E7):
  - colours by state;
  - dashed outline in draw and redact modes;
  - drag and resize with snapping;
  - Shift-drag fits the region to a window;
  - keyboard nudge (keys come from the LL hook while the frame is focused).
- Ink overlay and pen cursor (D1, D3–D5), with the Alt menu suppressed while drawing (AltMenuMask).
- Compositor (S12 paths): ink, cursor highlight and ripples (D6), spotlight (D7), zoom with smooth follow (D8), redaction blur (D9, D2D Gaussian blur in the same pass), fit to window (D10), per tile (D11).
- **Exit:** QA "Annotation and cursor", "Redact", "Spotlight and zoom", "Frame". Overlay desktop tests ported from C#, plus the S11 checks as permanent tests.
- **Status (2026-12-15):** built and tested without input; the exit needs the hands-on QA pass and `make test-input`.
  - `ruya-win::overlay` runs the overlays on their own thread ("Ruya overlays"), not the platform thread: a slow frame never delays a hotkey or a hook. The UI thread sends specs (`OverlayCommand`) and hears back the presenter's frame edits (`OverlayEvent`). `LayeredWindow` is the base: Direct2D into a premultiplied DIB, `UpdateLayeredWindow`, excluded, topmost or riding on the shared window (owner, its topmost band, `SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS`, input detached).
  - Frame (E1–E7): state colour, dashed in draw and redact modes, an invisible alpha-1 grab band, drag and resize with snapping to windows and screens, Shift-drag fits to the window under the pointer on release, arrow-key nudge after a click on the frame (the frame activates, so the keys come as `WM_KEYDOWN`, no hook needed), the overlap warning chip, the zoom outline.
  - Ink overlay (D1, D3–D5): the presenter's copy of strokes and shapes (Ctrl rectangle, Shift line, Alt ellipse with the Alt-menu mask) and the outlined "Redacted" boxes; click-through except in draw or redact mode; never activates; the pen pointer with the ink colour in its nib. It hides when there is nothing to show. Changes made elsewhere (undo, redo, clear) are picked up by a 50 ms revision check.
  - Panel tools: Zoom, Draw, ink swatch (the 10 presets), Spotlight, Redact, Fit, and Clear ink. While drawing, Ruya holds Ctrl+Z, Ctrl+Y, Ctrl+Shift+Z and the colour letters (`DrawKeys`), and releases them during a pick.
  - Click ripples: the platform thread reports every mouse-down, and the session ripples the ones inside the shared area.
  - A fifth GPUI-on-Windows rule: give `Ruya.exe` an 8 MiB main-thread stack (`crates/ruya-app/build.rs`). With the default 1 MiB, a debug build overflowed when the panel switched to the strip.
  - Placeholders (S12, C# `PlaceholderFactory`): black, white, gradient, blurred last frame, the four animated scenes (Paused, Aurora, Constellation, Ripples; ~30 fps redraws only while drawn), a still image (WIC) and a looping muted video (MediaPlayer frame server). A missing or broken file shows black with a notice. Covered now looks as in C#; before, the default (Paused) was plain black.
  - `make test-win` now runs every crate's non-desktop tests. Before, the Windows crates' WARP tests (compositor, render loop, placeholders) were in no lane.
  - The ink colour picker (D2): the swatch opens a popup with a saturation/value square, a hue bar, a hex box and the presets. Dragging previews, and releasing, a preset or Enter commits. It's a separate window, because a gpui-component popover would be clipped by the panel's content-sized window. It is non-activating until the hex box is clicked, then gives the keyboard back on close. While it is open the draw-mode letters are released.
  - Occluder holes for tiles came with M8.
  - Tests: `crates/ruya-win/tests/overlays.rs` (desktop, 13) covers the frame (placement, topmost, exclusion, move, snap, resize), frames following their window (C# `FrameFollowsWindowTests`), the S11 ownership checks (detached queues, owner destroyed, hung app) and ink shapes and redaction (C# `InkOverlayTests`), through simulated drags and strokes. `crates/ruya-win/tests/placeholders.rs` ports C#'s `PlaceholderTests` (19, the video one in the desktop lane). The self-test now checks that Covered animates, the frame (placement, exclusion, foreground, a nudge both ways) and the tools (draw and redact catch the mouse and release it, strokes and boxes show and hide, undo, Clear ink, a colour letter, the Ctrl+Z hold, zoom and spotlight toggles). Real drags on the frame and real strokes (plain and Ctrl for a rectangle) are in `Ruya --self-test --input` (`make test-input`, hands off).

### M7 — Settings window (1–2 wks)
A normal gpui-kit window (S8):
- Sidebar sections: General, Shortcuts, Drawing, Spotlight & Zoom, Covered, Frame colours, Scenes (G1).
- The hotkey field captures chords from key events (with the Win modifier) and is validated with `HotkeyChord::is_usable_global`. Save stays disabled while anything is invalid (G2).
- File picker: `IFileOpenDialog` via the `windows` crate.
- Changes apply live to the session.
- **Exit:** G1–G5; intent of `SettingsWindowTests` ported as gpui `test-support` tests.
- **Status (2026-12-15):** built and tested without input; the hotkey box with real keys is in `make test-input`. Notes:
  - The state, checks and result live in `ruya_core::settings::draft::SettingsDraft` (C#: the window's `Validate` and `BuildResult`). The `SettingsWindowTests` intents are unit tests there, on Linux: defaults valid with 7 sections; a chord Ruya holds is no conflict; problems under the boxes (not a chord / add Ctrl, Alt or Win / used twice / in use by another app); audience preview and Follow me round-trip; scene rename, move and delete keep everything else, chords written canonically; a missing Image/Video file disables Save. A gpui `test-support` window test was not needed: the window only binds controls to the draft.
  - "In use by another app" is a trial `RegisterHotKey` (`ruya_win::input::is_taken`); chords Ruya holds (`owned_hotkeys`) are skipped.
  - Save applies at once: `Ruya::save_settings` lets the old chords go and registers the new ones (sharing ones only while sharing). C# applied on Save too; there is no live preview while editing.
  - Opened from the panel's ⚙ or the tray menu's "Settings…", above the panel (topmost) when the panel shows. Esc or Cancel closes without saving. Not resizable, 780 × 580, Mica behind the sidebar, the title bar follows light/dark (GPUI, S8).
  - **Differences from C#:** Settings is kept from the audience by the exclusion net, like every Ruya window (C# left it capturable). The colour rows are a swatch, a hex box and (for ink) the presets, not the picker popup. Both are easy to change.
  - The theme now also sets the primary-button and slider colours and rebuilds gpui-kit's tokens from the colours (they were derived before Ruya's edits, so primary buttons were black).
  - `ruya-cli --snapshot EXE OUT.png [TITLE]` skips windows it can't capture and can pick windows by title.
  - **Hands-on QA left:** type chords into every box (Win combinations: the shell keeps some, such as Win+L); Browse… for an image and a video; the dark theme; a Save while sharing, then use the new keys.

### M8 — Advanced sharing (3–4 wks)
- Features:
  - share screen (A4);
  - ⧉ switching (A5);
  - quick switch (A6);
  - Follow app ⚓ (A10);
  - Follow me (A11): the S5 platform code, plus the panel toggle and the modal gate;
  - scenes and their hotkeys (A12);
  - tiled grid (A7);
  - As arranged (A8): stacking, monitor fallback, growth only while Live;
  - add front app (A9);
  - target lost (A13).
- Port `TiledRenderLoop`, `TileCompositor`, `TileTarget` and their tests.
- **Exit:** QA "Scenes", "Tiled sharing", "Arranged sharing", "Follow me", "Edge cases".
- **Status (2026-12-15):** done; the exit needs the hands-on QA pass (below). Notes:
  - The tiler (`ruya-win`):
    - `TileTarget` is double-buffered across resizes and tells the tiler on present.
    - `TileCompositor` draws the grid on #1E1E1E, a placeholder per empty or closed cell, and the neighbours dimmed for the spotlit tile. As arranged it draws the windows 1:1, back to front, on the placeholder's background, with whole-picture spotlight and zoom. Frozen keeps the last live layout. The retained picture leaves out the audience-only effects.
    - `TiledRenderLoop` makes one picture per 16 ms at most. It resizes the output outside the context lock, and to an arranged canvas only while Live.
  - The session:
    - A tiled share has a tile per window, each drawing into its own target, plus a `Tiler` that scales them into the output window. The output stays through every change: start tiled, single to tiled, reflow, tiled to single. Reflow keeps the windows still ticked (loops, frames and ink) and drops the others only after the tiler lets them go. Leaving tiling for one window keeps that window's frozen frame.
    - A closed tiled window covers only its own tile.
    - Redactions follow their window in and out of tiling.
    - `tile_at` picks the front window where tiled windows overlap. The cursor, ripples, zoom and spotlight belong to the tile under the pointer.
  - As arranged: `refresh_stacking` (C#: `TileStackingController.Refresh`) runs when windows move, close or are re-cropped. The app also runs it on foreground changes and every 250 ms while tiled, for z-order changes nothing reports. The picture is published only while Live. Windows on different monitors fall back to the grid with a notice.
  - Presenter overlays: the overlay thread keeps a frame and an ink overlay per tile. Where a tiled window in front covers a back one, the back window's overlays are cleared to alpha 0 (the occluder holes), so strokes and clicks reach the front window.
  - App:
    - The window list's foot has "Share selected (n)", "Tile (n)" and Grid / As arranged. The "Tiled (n)" chip heads the quick-switch row. While tiled, ticks and the tiled set change together.
    - Add front app (its hotkey) tiles the window in front with what is shared.
    - The ⚓ Follow app tool follows the window under a region, and goes back to a fixed region.
  - Tests:
    - `ruya-win/tests/tiles.rs`: 31 WARP tests, from C# `TileCompositorTests`, `TileTargetTests` and `TiledRenderLoop*Tests`.
    - `ruya-session/tests/tiled.rs`: 34 tests on the fake desktop, from `TiledSessionTests` and `ShareTileTests`, plus 4 tiled `SessionStarterTests`.
    - Desktop tests: 2 tiled shares read through the preview tap, and 4 tiled overlay tests from `TiledOverlayTests`.
    - The self-test opens two probe windows. They have their own class, are topmost and never activate. The exclusion net and window bounds treat them as another app's windows. With them it checks tiling cell by cell in the audience preview, As arranged, a frame per tile, Add front app and Follow app.
  - Not automated: the pixel-level As arranged checks against real overlapping windows (the WARP tests cover the drawing, and the fake desktop covers the decisions); a real two-monitor fallback; the `addFrontApp` hotkey itself, which needs the real foreground (the self-test calls the same model function).
  - Hands-on QA left: "Tiled sharing", "Arranged sharing" (overlaps, bringing a window forward, moving one while Frozen), drawing across overlapping tiles, Add front app from another app, Follow app on a real app, Scenes, Follow me, Edge cases.

### M9 — Covered backgrounds and polish (1–2 wks)
- Solid, Gradient + message, Blurred last frame + message, Pause/Aurora/Constellation/Ripples (D2D, animated only while Covered), Image (WIC, letterbox), Video (S12 MediaPlayer frame server, muted, loop). Missing/corrupt file → black + notice (C5). Start as Covered (C4).
- Preview polish: the preview shows exactly what the audience gets, including zoom, ink and redaction (F3).
- **Exit:** QA "Covered" items; animation cost is zero when uncovered (no frames rendered).
- **Status (2026-12-15):** done. Most of it landed with M6. Notes:
  - Every placeholder kind is in `ruya-win::graphics::placeholders` (C# `PlaceholderFactory`). A missing or broken image or video shows black, with a notice (C5).
  - The animated scenes redraw at about 30 fps only while they are being drawn: their ticker stops 300 ms after the last draw, so uncovering costs nothing (`pause_asks_for_redraws_while_shown_and_stops_when_no_longer_drawn`). As in C#, the As arranged background is the placeholder without its message, so an animated kind animates there while Live.
  - Start as Covered (C4): single and tiled shares start their loops (and the tiler) Covered, so no live frame slips out first. There are tests for both.
  - The preview (F3) reads the output's back buffer through `PreviewTap`, so it is exactly what the audience gets. New WARP tests check that ink and the zoomed view reach it; earlier ones covered Covered, resize and the tiled picture.
  - Hands-on QA left: the "Covered" items (each kind on a real share, Image and Video files, the message text).

### M10 — Release (1–2 wks)
- Version resource, icon, manifest; `make dist` → zips per architecture (I4); optional signing.
- Full QA checklist:
  - Windows 11 × Teams/Meet/Zoom;
  - mixed-DPI rig;
  - ARM64 device;
  - side by side with the C# build.
- No-network check (I5); README, CHANGELOG, AGENTS.md for the Rust repo; remove `spikes/`.
- **Exit:** the QA checklist passes on x64 and ARM64; Rust Ruya becomes the shipping build.
- **Status (2026-12-17):** done. The hands-on QA passed (2026-12-17) and `spikes/` was removed (it is in git history).
  - `make dist` builds `dist/Ruya-VERSION-win-{x64,arm64}.zip`, each holding `Ruya.exe` and the README. The release x64 build passes `--self-test`.
  - The exe needs nothing installed: GPUI's shaders are compiled in, and the C runtime is linked statically (`+crt-static` in `.cargo/config.toml`; before that the zip needed `VCRUNTIME140.dll`). Its only other imports ship with Windows 11.
  - `crates/ruya-app/build.rs` embeds the icon (`res/ruya.ico`, from C#; the tray uses it too) and a version resource from the crate version, with `llvm-rc`. GPUI's `windows-manifest` already embeds an application manifest covering C#'s (Windows 10/11, per-monitor DPI v2, asInvoker), so Ruya adds none: a second one fails to link.
  - Signing is not set up; it stays optional.
  - No network (I5): no crate in `Ruya.exe` opens connections. `http`/`http-body` come in through `gpui_http_client`'s traits, and GPUI's default client is `NullHttpClient`. Ruya's code has no sockets, WinHTTP or URL images. The QA checklist has a Resource Monitor check for it.
  - `README.md` (release section), `CHANGELOG.md` (0.1.0), `AGENTS.md` and `docs/qa-checklist.md` (C#'s checklist for this build, plus packaging and port-parity sections) are written.
  - Left for a person:
    - the QA checklist on x64 and ARM64, with Teams, Meet and Zoom, mixed DPI, and side by side with the C# build;
    - `make test-input`.

### After M10 (2026-12-17, branch `m11-polish`)
- The tray menu has C#'s look, in Windows 11 style: rounded corners and shadow from DWM, icons, separators, the current state bold in the accent colour, and ↑ ↓ Enter.
- The C# spec `2026-12-16-mirror-wording-and-recent-windows-design.md` is ported: the start actions say "Mirror"; the output window is titled "🟢 Ruya Sharing Window"; `RecentWindows` (core, with C#'s 6 tests) puts recently used windows first in the list. Core parity is 276/276.
- Segoe Fluent icons across the panel, strip, list and Settings (`crates/ruya-app/src/icons.rs`, C#'s `Icons`). The tools are icon buttons, as in C#.
- The Follow me (⇄) button beside the quick-switch chips (it was only in Settings).
- `make ui-renders` (`Ruya.exe --render-ui DIR`, the M5 leftover): 15 surfaces in light and dark, through in-process WGC (`ruya_win::capture::snapshot`, shared with `ruya-cli --snapshot`).
- `PanelPlacement::resize`: a panel on the bottom margin grows upward when its height changes, instead of running into the taskbar (C# keeps the top-left).
- The panel has the C# look (`crates/ruya-app/src/look.rs`: header pill, primary and card buttons, pills, round tools, chips, segments, cards, badge). It has an idle layout like C#'s at 260 DIPs and the sharing layout at 340, with DWM rounded corners. `PanelPlacement::resize` also keeps the right edge of a panel on the right margin. Not ported: C#'s motion (the sliding state fill, the LIVE pulse, the fade-in), and Mica in Settings.
- `make parity` still lists 7 App and Windows tests as "later milestone". 4 of them are ported under shorter names in `ruya-win/tests/overlays.rs`, which the check does not search.

### UX enhancements (2026-12-20, branch `m12-ux`)
Beyond the C# app, from the brainstorm of 2026-12-19 (items 1–12, plus the two reminders the user asked for):
- `ruya-core::tips`: `AppStartWatch` (Teams starting), `is_teams`, `HINT_SHARES`, and `NoticeAction::for_notice` (what a notice offers), tested on Linux. Settings gains `hideShareReminder`, `hideTeamsSuggestion` and `sharingHintsShown`, written only when not default, so a default file stays byte for byte C#'s (C# skips unknown properties and drops them when it saves).
- `ruya-win`: `windowing::processes::any_running` (a ToolHelp snapshot, polled every 5 s from a background task), `Tray::tip` (an information notification without sound) and `TrayEvent::NotificationClicked`, `windowing::uia::button_names` (UI Automation, for the self-test).
- `ruya-app`: the share tip and reminders (`model::on_started`, `teams_started`; no notifications when unattended); `osd` (the state toast); `Notice` with an action and ✕; `menu::Source::{Strip, Screens}` with `open_here` (never active; a click outside closes it); `app_icons` (window icons fetched on a background task); accessible names on every `look` control; Settings rows (`toggle_row`, `irow`) and sidebar icons.
- The self-test checks the tip and hint, reads the panel's 23 button names through UI Automation, opens the strip's menu and sees the toast (excluded, never active). GPUI builds its accessibility tree on the first request, so the check retries for up to 4 s.
- The tiling foreground check now accepts the window Ruya switched to: dropping to one window brings it to the front (as C# does), which Windows allows once the user has been idle past the foreground lock (200 s). The check failed whenever the machine was idle.
- `make ui-renders` adds the tip, a notice, the screens and strip menus, and the toast (20 surfaces per theme).

### Nice to haves (2026-12-20, branch `m12-ux`)
- `ruya-core`: `tips::format_elapsed`, `tips::TOUR`; `QuickSwitch::move_item`, `SceneList::moved`, `Scene::thumbnail_key` (FNV-1a of the target, so a renamed scene keeps its picture). Settings gain `compactPanel` and `tourDone`, written only when set.
- `ruya-win`: the output window's caption is a third owned window (`label_hwnd`), click-through, never active, excluded from capture, painted in the ring's colour; the ring itself is unchanged, so its C# parity tests stand.
- `ruya-app`: `thumbnails` (PNG write, prune, load as BGRA), the tour card, the compact toggle, the badge's clock (a 1 s tick while the full panel shows a share), chip and scene drag and drop (GPUI `on_drag` / `drag_over` / `on_drop`), `look::arrive` (an opacity fade; animating size would resize the panel window every frame).
- Settings' Save keeps `tourDone` and the hint count the panel changed while it was open.
- The self-test checks the tour, the clock, compact (the panel shrinks by the preview and tools), a scene thumbnail in its throwaway folder, and a dragged scene's new number. Renders add the tour, scenes and compact panels (23 surfaces per theme).

**Total: about 23–32 weeks.** A daily driver (M0–M5) comes at about 12–15 weeks; M6 and M7 bring it to the feature set most presenters use.

## 5. C# → Rust map (where each file goes)

| C# | Rust |
|---|---|
| `Ruya.Core/*` | `ruya-core::{geometry, presentation, input, ink, effects, scenes, settings, theme}` |
| `Ruya.Windows/Capture/*` | `ruya-win::capture` |
| `Ruya.Windows/Graphics/*` (GraphicsDevice, Compositor, TileCompositor, placeholders, Letterbox) | `ruya-win::graphics::{gpu, compositor, tiles, placeholder::*}` |
| `Ruya.Windows/Output/*` (OutputWindow, RenderLoop, TiledRenderLoop, TileTarget, PreviewTapTarget, OffscreenTarget) | `ruya-win::output::*` |
| `Ruya.Windows/Input/*` | `ruya-win::input::{hotkeys, hooks, alt_menu}` |
| `Ruya.Windows/Windowing/*` | `ruya-win::windowing::{enumerator, tracker, foreground, win_events, monitors, exclusion, message_window}` |
| `Ruya.Windows/Dialogs/*` | `ruya-win::shell::dialogs` (`IFileOpenDialog`) |
| `Ruya.App/Overlays/*` | `ruya-win::overlay::{base, frame, ink, pen_cursor, tiles}` (platform thread) |
| `Ruya.App/Picking/*` | `ruya-app::pickers::{region, window}` (gpui-kit) |
| `Ruya.App/Session/*` | `ruya-session::*` |
| `Ruya.App/Panel/*`, `Controls/*` | `ruya-app::panel::*`, `ruya-app::popups::{window_list, color_picker, cheatsheet}` |
| `Ruya.App/Settings/*` | `ruya-app::settings` |
| `Ruya.App/Tray/*` | `ruya-win::shell::tray` + `ruya-app::tray_menu` |
| `Ruya.App/Theme/*` | `ruya-core::theme` (tokens) + `ruya-app::theme` (gpui-kit theme) |
| `Ruya.App/App.xaml.cs`, `SingleInstance`, `PanelShowGate`, `PanelToggle` | `ruya-app::{main, single_instance, panel_gate}` |

## 6. Testing

- **Core:** every C# Core test, same names, so parity can be checked by listing them. Runs on Linux in seconds.
- **GPU (WARP):** compositor, render loop and placeholder tests with readback, headless (`make test-win`).
- **Desktop (`#[ignore]`, `make test-desktop`, serial):** the spikes' self-tests become permanent tests:
  - S1 non-activation;
  - S2 exclusion;
  - S4 keyboard handoff;
  - S5 preview and Follow me;
  - S6 pickers;
  - S7 tray (simulated lane always; real clicks optional);
  - S8 theme toggle (needs consent: it changes the user's theme);
  - S9 audience capture;
  - S11 overlays.
  Each keeps its baseline mode (`--activate`, `--no-exclude`, `--no-take`, `--leak`) as a negative test.
- **UI renders:** gpui `test-support` snapshots of each surface, light and dark.
- **Acceptance:** `docs/qa-checklist.md` copied over unchanged. Each milestone exit names its sections.
- **Rule kept from C#:** desktop tests inject real input; never run them while the user is typing.

## 7. Risks (after Phase 0)

| Risk | Likelihood / impact | Mitigation |
|---|---|---|
| gpui-kit 1.0.0 / GPUI 0.3.0 churn | High / medium | Exact pins; UI kept thin over `ruya-session`; spikes re-run before every upgrade. |
| Mixed-DPI placement of gpui-kit windows (untested here) | Medium / medium | Physical pixels everywhere, `SetWindowPos` on the HWND, one window per monitor for full-screen surfaces; M5 exit on a mixed-DPI rig. |
| Meeting apps and the off-screen output window | Low / high | Same recipe as the shipping C# app; M2 exit is a real Teams test. |
| Scope (641 tests, 17 specs) | High / high | Parity-first, feature freeze, QA checklist as the contract, M5 daily driver early. |
| Tray real-click automation flaky (Win11 overflow) | Known / low | Simulated lane in CI; real clicks by hand at M5/M10. |
| ARM64 untested at runtime | Medium / medium | Borrow or rent an ARM64 device before M10; the build already succeeds. |
| Debug-build GPU/UI speed | Low / low | Release builds for manual QA (S5/S6 pass in release too). |

## 8. Decisions (taken 2026-12-15)

1. **Icons:** Segoe Fluent Icons (system font), the same look as C#.
2. **The C# app during the port:** keeps shipping fixes under a feature freeze until M10.
3. **Spike code:** `spikes/` stays as reference and regression probes until M10, then is deleted.
4. Docs, spikes and tooling committed before M0.

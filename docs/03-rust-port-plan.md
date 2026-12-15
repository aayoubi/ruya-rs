# Plan: porting Ruya from C#/WPF to Rust with gpui-kit

> **Superseded in part by `04-implementation-plan.md`** (after Phase 0, 2026-12-15): pickers move to gpui-kit, overlay rules, thread model and milestones are updated there.

Inputs: `01-codebase-analysis.md`, `02-feature-inventory.md` (feature IDs A1…I5 below refer to it).
Target repo: `/mnt/d/projects/rsruya`.

## 1. Goals and non-goals

**Goals**
- Feature parity with Ruya C# (v0.1.0 + Unreleased), measured by the existing `docs/qa-checklist.md`.
- Same settings file (`%APPDATA%\Ruya\settings.json`, camelCase, string enums): users upgrade without losing hotkeys, scenes or colours.
- Same invariants (01 §5). They are behaviour, not implementation, and the QA checklist tests them.
- Single native `.exe` per architecture (x64, ARM64), no runtime to install.

**Non-goals (for the port itself)**
- New features. Freeze the C# feature set while porting; new ideas go to a backlog.
- macOS/Linux. GPUI is cross-platform, but capture, exclusion and window ownership are Windows-only. Keep the core crate portable so the door stays open.
- Pixel-identical UI. Same layout, behaviour and tokens; gpui-kit components may look slightly different.

## 2. The key decision: what GPUI draws, and what stays raw Win32

GPUI/gpui-kit is a good fit for the presenter's *panels* (control panel, strip, lists, settings). It is a poor fit for the windows whose value lies in precise Win32 behaviour. Split accordingly:

| Surface | Implemented with | Why |
|---|---|---|
| Control panel, strip, window/screen list, cheatsheet, colour picker, tray menu, Settings | **gpui-kit** windows, then patched via their HWND (ex-styles, affinity, subclass) | Rich UI, theming, lists, forms: what gpui-kit is for. |
| Output window ("Sharing Region") + ring | **raw Win32 + DXGI flip swap chain** (`windows` crate), own thread | Must be capturable, never topmost, off-screen, 1:1 with the crop, `HTCAPTION` strip. Already raw Win32 in C#. |
| Frame overlay, ink overlay, pen cursor, tile overlays | **raw Win32 layered windows** drawn with Direct2D (DirectComposition or `UpdateLayeredWindow`) | Per-pixel-alpha click-through, foreign owner (`GWLP_HWNDPARENT`), input-queue detaching, topmost/owned switching, one per tile. GPUI doesn't expose this, and these windows have trivial UI. |
| Region and window pickers | **raw Win32** full-screen layered windows (D2D for the hint pill) — revisit after spike S6 | Full-virtual-desktop transparent windows with crosshair selection; little UI. |
| Capture, compositor, render loops, placeholders, preview tap | **`windows` crate**: WinRT Graphics.Capture, D3D11, D2D, DirectWrite, WIC, MediaPlayer | Direct 1:1 port of `Ruya.Windows`. |

Consequence: about half of the C# app (`Ruya.Windows` + overlays + pickers) does not touch GPUI at all. The GPUI-specific risk is concentrated in the panel family and is retired by the Phase 0 spikes.

## 3. Workspace layout

```
rsruya/
├─ Cargo.toml                 # workspace, pinned toolchain in rust-toolchain.toml
├─ crates/
│  ├─ ruya-core/              # pure Rust, no `windows`, no gpui  ← Ruya.Core
│  │   └─ src/{presentation,geometry,effects,ink,input,scenes,settings,theme}/
│  ├─ ruya-win/               # Windows platform layer           ← Ruya.Windows + overlays + pickers
│  │   └─ src/{capture,graphics,output,overlay,picker,input,windowing,shell}/
│  ├─ ruya-session/           # orchestration, no UI toolkit     ← PresentationSession, ShareTile, SessionStarter, controllers
│  └─ ruya-app/               # gpui-kit shell, binary "Ruya"     ← panel, strip, popups, settings, tray, theme, startup
├─ assets/                    # ruya.ico, fonts if any, icons
├─ tests/                     # cross-crate desktop tests (#[ignore] by default)
├─ docs/
└─ Makefile                   # drives Windows cargo.exe from WSL, like the C# Makefile drives dotnet.exe
```

Splitting `ruya-session` out of the app (the C# code mixes it into `Ruya.App`) gives: session logic testable without GPUI, a headless `ruya-cli --share-region` early milestone, and a UI layer that only observes session state and sends commands.

## 4. Crate mapping

| C# | Rust |
|---|---|
| WPF + H.NotifyIcon | `gpui-kit = "=1.0.0"` (pins GPUI 0.3.0); `tray-icon` (+ `muda` only if a native menu is acceptable; see S7) |
| CsWin32 | `windows` crate (Win32 + WinRT in one), feature-gated per namespace |
| Vortice D3D11/DXGI/D2D/DWrite/WIC | `windows` crate (`Win32_Graphics_Direct3D11`, `Dxgi`, `Direct2D`, `DirectWrite`, `Imaging`, `DirectComposition`) |
| Windows.Graphics.Capture / MediaPlayer | `windows` crate (`Graphics_Capture`, `Media_Playback`); no extra wrapper (keeps control over pool recreation and the borderless request) |
| System.Text.Json source gen | `serde` + `serde_json` (`#[serde(rename_all = "camelCase")]`, `#[serde(default)]` replaces `Normalized()` gaps) |
| `record` value equality | `#[derive(Clone, PartialEq, Eq, Hash, Debug)]` |
| `ImmutableArray`, `ValueList<T>` | `Vec<T>` / `Arc<[T]>` |
| Threads, `AutoResetEvent`, `Interlocked` | `std::thread`, `crossbeam-channel` / `parking_lot`, `std::sync::atomic`, `arc-swap` for the pending frame slot |
| UI-thread `Dispatcher` | GPUI `AsyncApp` + `async-channel` from platform threads into the app |
| `System.Numerics` | `glam` (or `windows_numerics::Matrix3x2` directly for D2D) |
| Mutex single instance | `CreateMutexW` + a named event / `WM_COPYDATA` to the running instance |
| xUnit | `cargo test`; `rstest` for theories; `#[ignore]` + `--include-ignored` for Desktop; gpui `test-support` for UI |
| Trace | `tracing` + `tracing-subscriber` (file in `%LOCALAPPDATA%\Ruya\logs`, no network) |

## 5. Threading model

| Thread | Owns |
|---|---|
| **Main / GPUI** | GPUI app loop (it runs the Win32 message pump), gpui-kit windows, tray icon, session state model. |
| **Platform thread** (STA, own pump, message-only window) | `RegisterHotKey`, `WH_MOUSE_LL`/`WH_KEYBOARD_LL`, WinEvent hooks, `ForegroundWatcher`, overlays and pickers, `GraphicsCaptureItem` creation (so `Closed` arrives here). Keeps hook latency independent of GPUI frame work, which matters because Windows silently drops slow LL hooks. |
| **Render thread** (one per output) | `FrameSelector`, compositor, present. |
| **Output window thread** | `OutputWindow` pump (as in C#). |
| **Preview timer** | 200 ms readback → `Arc<RenderImage>` to the panel. |

Rules: platform → app messages go through one `enum PlatformEvent` channel; app → platform through `enum PlatformCommand` posted with `PostThreadMessageW`/a wake event. The D3D immediate context stays behind one `Mutex` (the C# `ContextLock`). Hook callbacks copy and post, nothing else.

Note: C# created overlays on the UI thread. Moving them to the platform thread is a deliberate change: overlays must stay responsive while GPUI renders, and they are raw Win32 anyway. If owning a foreign window attaches that thread's input queue, the `DetachInput` rule still applies.

## 6. Phase 0 — spikes (do first, ~1–2 weeks)

Each spike is a small binary in `spikes/`, with a yes/no outcome recorded in `docs/spikes.md`. Any "no" changes the plan before real work starts.

| # | Question | Pass criterion | Fallback |
|---|---|---|---|
| S1 | Can a gpui-kit window be made **non-activating** (WS_EX_NOACTIVATE + subclass returning `MA_NOACTIVATE` on `WM_MOUSEACTIVATE`, shown with `SW_SHOWNOACTIVATE`) and still get clicks, hover and tooltips? | Typing in Notepad continues after clicking a panel button. | Fork/patch `gpui_windows`; worst case, a raw Win32 panel host. |
| S2 | Does `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` on GPUI's HWND hide it from WGC and Teams while keeping it visible locally? | Absent in a WGC capture of the monitor. | None needed in theory; this is an OS feature. |
| S3 | **Separate popup windows**: open a GPUI window beside the panel (window list, cheatsheet), positioned in physical pixels via `SetWindowPos`, topmost, excluded, dismissed by an outside click without stealing focus. | Behaves like the WPF popups on mixed-DPI monitors. | Grow the panel window to host popups inline (changes the UX). |
| S4 | **Colour picker focus exception**: the picker window takes keyboard focus while open and hands it back to the presented app on close. | Hex box gets keys; PowerPoint arrows work after close. | Raw Win32 edit box. |
| S5 | **Live preview image**: update an `img()` from BGRA bytes 5×/s without leaks or flicker. | Stable memory over 30 min. | Lower rate; or share the D3D texture if GPUI exposes it. |
| S6 | Pickers in GPUI: transparent, full virtual desktop, crosshair cursor. | Works across mixed DPI. | Keep raw Win32 (plan default). |
| S7 | **Tray**: `tray-icon` on the GPUI main thread, left click event, menu excluded from capture. | Left click toggles panel; menu absent from capture. | Right-click opens a small GPUI popup window as the menu (likely needed anyway: native menus can't be excluded or themed). |
| S8 | **System theme** follows live (`window.appearance()` / observer) and Mica/dark title bar on the Settings window. | Switching Windows theme repaints at once. | `DwmSetWindowAttribute` on the HWND. |
| S9 | **End-to-end capture** in Rust: WGC → D3D11 copy → raw output window off-screen → Teams shares it live. | Far end sees a live picture. | (None: this is the core product.) |
| S10 | **Build from WSL**: Windows `cargo.exe` via Makefile for `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`. | Both artifacts build. | `cargo-xwin` cross-build from Linux. |

Also record: gpui-kit 1.0.0 was published on 2026-12-14. Pin it exactly (`=1.0.0`) and treat upgrades as deliberate tasks.

## 7. Phases

Estimates are rough single-developer weeks, assuming agent help and that the spikes pass.

### Phase 1 — `ruya-core` (2–3 wks)
Port all of `Ruya.Core` with its tests (~40 test files) first. It is pure logic, needs no Windows machine, and everything else depends on it.
- Order: geometry → presentation (`FrameSelector`, `StateToggles`) → input (`HotkeyChord`, `VirtualKeys`, `DrawKeys`, `ShortcutSheet`) → ink (`InkModel`, `InkHistory`, `InkPalette`, `Hsv`, `RippleModel`) → effects (`Zoom`, `Redactions`) → tiling/arranged → scenes/quick switch/follow me → settings (serde, migration, `.bak`, Guckloch adoption).
- **Exit:** all ported Core tests green on Linux and Windows; a golden test reads settings files written by the C# app and writes byte-compatible JSON.

### Phase 2 — Capture → output pipeline (3–4 wks)
`ruya-win::{capture, graphics, output}` + a headless `ruya-cli`.
- `GraphicsDevice` (hardware + WARP for tests), `WgcFrameSource` (buffers ≥ largest monitor, grow, borderless), `Compositor` (crop copy, retained texture, placeholder hook), `RenderLoop` (pending-frame slot, keep-newest-outside-Live), `OutputWindow` (styles, `HTCAPTION`, off-screen parking, ring window, icon), `CaptureExclusion`, `MonitorInfoProvider`, `OutputPlacement`.
- `ruya-cli --share-region X,Y,W,H` with stdin commands `live|freeze|cover|quit`.
- **Exit:** QA "Sharing" and "States" items C1–C3, B1–B2, B7 pass in Teams with the CLI. Port `RenderLoopTests`, `CompositorTests`, `OffscreenCaptureTests`, `OutputWindowTests`.

### Phase 3 — Platform input and window tracking (2 wks)
`ruya-win::{input, windowing}` on the platform thread.
- `GlobalHotkeys`, `LowLevelHooks`, `AltMenuMask`, `WinEventHooks` (one static callback keyed by hook handle; in Rust a `static` map rather than delegates), `WindowTracker`, `ForegroundWatcher`, `WindowEnumerator` (icons via `WM_GETICON`/class icon → BGRA for GPUI), `MessageWindow`.
- **Exit:** port `GlobalHotkeysTests`, `LowLevelHooksTests`, `WindowTrackerTests`, `ForegroundWatcherTests`, `WindowEnumeratorTests`, `CaptureExclusionTests` (Desktop tests, `#[ignore]`d by default).

### Phase 4 — Overlays, pickers and presenter tools (3–4 wks)
`ruya-win::{overlay, picker}` and compositor effects.
- Overlay base: layered window, exclusion, alpha-1/255 hit band, owner-follows-window with `DetachInput`, topmost fallback for elevated apps.
- Frame overlay (colours by state, drag/resize, snapping, Shift-drag window fit, keyboard nudge, zoom outline, dashed in draw/redact), ink overlay (strokes, shapes, presenter-side rendering identical to compositor), pen cursor, redaction outlines.
- Compositor effects: ink, cursor highlight, ripples, spotlight, zoom, redaction blur (D2D Border + GaussianBlur in the same pass).
- Region and window pickers (crop step included).
- **Exit:** QA sections "Annotation and cursor", "Redact", "Spotlight and zoom", "Frame" pass via `ruya-cli` (D1–D11 except UI bits, E1–E7, A1–A2).

### Phase 5 — `ruya-session` (2–3 wks)
Port `PresentationSession`, `ShareTile`, `SessionStarter`, `SceneResolver`, `CaptureTarget`, `FollowMeController`, `TileStackingController`, `TiledPipeline` as a toolkit-free state machine: `Session::handle(Command) -> Vec<Event>`, with platform objects behind traits so tests use fakes (the C# `FakeFrameSource` pattern).
- `SwitchTarget` keeps the output window; state + `beforeCover`; effects exclusivity; notices.
- **Exit:** port `SessionTests`, `SessionStarterTests`, `SceneResolverTests`, `FollowMeControllerTests`, `PreviewSessionTests`, `FrameFollowsWindowTests` logic.

### Phase 6 — gpui-kit shell (4–5 wks)
`ruya-app`.
- Startup: single instance, `--demo`, `--share-region`, Per-Monitor-V2 manifest, panic hook → log file.
- Theme: Ruya tokens (light/dark from `Tokens.*.xaml`) as a gpui-kit theme, lavender accent, Segoe Fluent Icons glyphs (or Lucide equivalents shipped with gpui-kit; decide once).
- Control panel (F1–F4): view over session state; Sharing line, state buttons with tooltips, tool toggles, colour ball, scene and quick-switch chips, Tiled chip, preview, `?`. Break the 1.5k-line C# window into components: `SharingHeader`, `StateBar`, `ToolBar`, `ChipRow`, `PreviewCard`, `CheatSheet`.
- Popup windows: window/screen list with ＋ ticks, Share selected, Tile (n), Layout Grid/As arranged; colour picker (S4); cheatsheet.
- Strip (F5), Win+Alt+Q toggle (F6), `PanelShowGate`, tray + menu (F7), notices (F11).
- **Exit:** QA "Control panel" and "Look" sections. `make ui-renders` replacement: gpui `test-support` screenshots of each surface in both themes.

### Phase 7 — Settings window (1–2 wks)
gpui-kit sidebar + forms: General, Shortcuts (hotkey capture field, validation, Save disabled while invalid), Drawing, Spotlight & Zoom (sliders), Covered (kind, file picker, message), Frame colours, Scenes (rename, reorder, remove). Mica + dark title bar (S8). Applies live to the session.
- **Exit:** G1–G5; port `SettingsWindowTests` intent.

### Phase 8 — Advanced sharing (3–4 wks)
Share screen, ⧉ switching, quick switch, follow app, follow me, scenes with hotkeys, tiled grid, As arranged (stacking, monitor fallback, growth only while Live), add front app, target-lost handling (A3–A14).
- Port `TiledRenderLoop`, `TileCompositor`, `TileTarget` and their tests.
- **Exit:** QA "Scenes", "Tiled sharing", "Arranged sharing", "Follow me", "Edge cases".

### Phase 9 — Covered backgrounds and preview polish (1–2 wks)
Solid, Gradient, Blurred, Pause, Aurora, Constellation, Ripples (D2D, animate only while Covered), Image (WIC, letterbox), Video (`MediaPlayer` frame server, muted loop), missing-file fallback (C5). Preview tap (F3).

### Phase 10 — Release (1–2 wks)
Version info resource, icon, manifest; `build/publish.ps1` equivalent (zip per arch); optional signing step; full QA checklist on Win10/11 × Teams/Meet/Zoom × mixed DPI; side-by-side comparison against the C# build; README/CHANGELOG/AGENTS.md for the Rust repo.

**Total:** roughly 25–35 weeks of focused work for full parity. A usable "daily driver" (region/window/screen share, states, panel, strip, tray, hotkeys, draw/zoom/spotlight/redact, settings) is reachable after Phases 0–7, about 60% of the way.

## 8. Testing strategy

- **Core:** every C# Core test ported first, same names, so parity is checkable by listing.
- **GPU:** WARP device (`D3D_DRIVER_TYPE_WARP`) for headless compositor/render-loop tests with texture readback, as in `TextureTestHelpers`.
- **Desktop:** tests that inject input or open topmost windows are `#[ignore]` and run with `make test-desktop` (serial: `--test-threads=1`). Same rule as now: never while the user is typing.
- **UI:** gpui `test-support` for panel logic and headless renders in both themes.
- **Acceptance:** `docs/qa-checklist.md` copied over unchanged; each phase's exit criterion names its sections.
- **Settings compatibility:** fixtures of real C# `settings.json` files (old Guckloch, pre-migration hotkeys, corrupt) as golden tests.

## 9. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| GPUI can't host a truly non-activating panel (S1) | High: breaks "clicking never takes focus" | Spike first; patch `gpui_windows` via `[patch]`; fallback raw host. |
| gpui-kit 1.0.0 is a day old; GPUI is pre-1.0 and changes often | Medium | Pin exact versions; keep UI code thin over `ruya-session`; budget upgrade time. |
| Popovers clipped to their window | Medium | Separate GPUI windows (S3). |
| Physical vs logical pixels in GPUI on mixed DPI | Medium | Position every window with `SetWindowPos` on the HWND; keep geometry in physical pixels in core. |
| Tray menu can't be excluded from capture | Low | Own popup window as the menu (S7). |
| Overlays moved to a separate thread from the C# design | Medium | Desktop tests for owner/z-order behaviour; `DetachInput` after each placement. |
| `windows` crate WinRT ergonomics (MediaPlayer, capture events) | Low–medium | Spike S9 covers capture; video placeholder last (Phase 9). |
| Scope: 641 tests and 17 specs of behaviour | High | Strict parity-first, feature freeze, QA checklist as the contract. |

## 10. Decisions to make before Phase 1

1. **Minimum Windows version**: Windows 11 (22000+, as the C# project file and AGENTS.md say) or Windows 10 2004 (as the README says)?
2. **Rename or keep**: binary name, settings path, mutex name. Recommended: keep `Ruya`, same settings path, same mutex, so the Rust build is a drop-in replacement (and blocks running both at once).
3. **Icons**: Segoe Fluent Icons (system font, Windows look) or gpui-kit's bundled Lucide (portable)?
4. **C# app during the port**: keep shipping fixes in C# until the Rust build passes the QA checklist? Recommended yes, with the feature freeze.
5. **Spike outcome review**: go/no-go on gpui-kit for the panel after S1–S5.

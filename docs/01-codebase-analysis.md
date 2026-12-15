# Ruya (C#) codebase analysis

Source: `/mnt/d/projects/guckloch` (repo folder keeps the old name; the product is **Ruya**, formerly Guckloch). 173 commits, v0.1.0 tagged 2026-12-07, plus a large `[Unreleased]` block.

## 1. What it is

A Windows tray app that renders part of the desktop (a region, a cropped window, a whole screen, or 2–4 windows tiled or "as arranged") into one plain top-level window titled **"Sharing Region"**. The presenter shares *that* window in Teams, Meet or Zoom. Because the meeting app only ever sees that window, Ruya can:

- switch what is shared without the meeting app re-picking (scenes, quick switch, follow me, tiling);
- **freeze** or **cover** the picture while the presenter keeps working;
- add audience-only effects: ink, cursor highlight, click ripples, spotlight, zoom, redaction blur.

All presenter-side UI (control panel, frame, ink overlay, popups) is hidden from every capture with `WDA_EXCLUDEFROMCAPTURE` and never takes focus.

## 2. Stack

| Piece | Technology |
|---|---|
| Runtime | .NET 10, `net10.0-windows10.0.22621.0`, self-contained single-file publish, x64 + ARM64 |
| UI | WPF (code-built, little XAML: only theme tokens and control styles), H.NotifyIcon.Wpf for the tray |
| Capture | Windows.Graphics.Capture (WinRT), free-threaded `Direct3D11CaptureFramePool` |
| GPU | Direct3D 11 + Direct2D + DirectWrite through Vortice 3.8; WIC for images; WinRT `MediaPlayer` frame server for video |
| Win32 | CsWin32 source generator (`NativeMethods.txt`, ~110 APIs) |
| Tests | xUnit v3 on Microsoft.Testing.Platform, 641 tests, traits `Desktop` (real input) and `Render` (PNG renders) |
| Build | Makefile driving the Windows `dotnet.exe` from WSL; `build/publish.ps1` zips |

## 3. Layout and size (~12k lines of source, excluding tests)

| Project | Lines | Role |
|---|---|---|
| `Ruya.Core` | ~2,100 | Pure logic, no Windows references. All decisions live here. |
| `Ruya.Windows` | ~3,200 | Platform layer: capture, compositor, render loops, output window, hooks, hotkeys, window tracking. |
| `Ruya.App` | ~6,500 | WPF shell: session orchestration, control panel (1,547 lines), settings, overlays, pickers, tray, theme. |

### Ruya.Core (portable logic, the easiest and most valuable thing to port first)

| Area | Types |
|---|---|
| Presentation | `PresentationState` (Live/Frozen/Covered), `FrameAction`, `FrameSelector` (the retained-frame invariant), `StateToggles` |
| Geometry | `RectI`, `PointI`, `SizeI`, `CropInsets`, `RegionMath`, `FrameHitTest`, `SnapMath`, `OutputPlacement`, `PanelPlacement`, `StripPlacement`, `PreviewSize`, `WindowFit`, `FollowApp`, `TileLayout`, `TileStacking`, `ArrangedLayout` |
| Effects | `Zoom` (`ZoomFollower`, `ViewRect`), `Redactions`, `WindowRedactions` |
| Ink | `InkModel`, `InkStroke`, `InkHistory` (undo/redo across tiles), `InkPalette` (10 presets + letters), `Hsv`, `RippleModel` |
| Input | `HotkeyChord` (parse/format/`IsUsableGlobal`), `VirtualKeys`, `Modifiers`, `OwnedHotkeys`, `DrawKeys`, `ShortcutSheet` |
| Scenes | `Scene`, `SceneMatcher`, `SceneList`, `QuickSwitch`, `FollowMe`, `FrontAppAdd`, `NowSharing`, `TilePicks`, `TileSet`, `WindowChoices`, `ScreenChoices` |
| Settings | `AppSettings` (+ `Normalized()` repair), `SettingsStore` (corrupt → `.bak`, Guckloch adoption), `HotkeyMigration`, `ValueList<T>` |
| Theme | `ThemeKind`, `ColorContrast` |

### Ruya.Windows (platform)

| Area | Types |
|---|---|
| Capture | `WgcFrameSource` (buffers ≥ largest monitor, grows on demand, borderless request), `CaptureItemFactory`, `CapturedFrame` |
| Graphics | `GraphicsDevice` (D3D11 + D2D, shared `ContextLock`), `Compositor` (crop copy, retained texture, zoom, redaction blur, ink, spotlight, cursor FX), `TileCompositor`, placeholders (`Solid`, `Image`, `Video`, `Gradient`, `Blurred`, animated `Pause`/`Aurora`/`Constellation`/`Ripples`), `Letterbox` |
| Output | `OutputWindow` (raw Win32 popup on its own thread, flip swap chain, off-screen parking, presenter-only ring window), `RenderLoop`, `TiledRenderLoop`, `TileTarget`, `PreviewTapTarget` (GPU downscale + 200 ms readback), `OffscreenTarget` |
| Input | `GlobalHotkeys` (`RegisterHotKey`), `LowLevelHooks` (WH_MOUSE_LL / WH_KEYBOARD_LL), `AltMenuMask` |
| Windowing | `WindowEnumerator`, `WindowTracker` (WinEvent location/destroy/minimize), `ForegroundWatcher`, `WinEventHooks` (static dispatch), `MessageWindow`, `MonitorInfoProvider`, `CaptureExclusion` |

### Ruya.App (shell)

| Area | Types |
|---|---|
| Startup | `App` (args `--demo`, `--share-region X,Y,W,H`), `SingleInstance` (mutex `Local\Ruya.App` + signal), `PanelShowGate`, `PanelToggle` |
| Session | `PresentationSession` (742 lines: start/switch/stop, tiles, effects, state, preview), `ShareTile`, `SessionStarter`, `SceneResolver`, `CaptureTarget`, `TiledPipeline`, `TileStackingController`, `FollowMeController` |
| Panel | `ControlPanelWindow` (1,547 lines), `PanelStrip` |
| Overlays | `OverlayWindowBase` (exclusion, owner-follows-window, input detach), `FrameOverlayWindow`, `InkOverlayWindow`, `PenCursor`, `TileOverlays` |
| Pickers | `RegionPickerWindow`, `WindowPickerWindow` |
| Other | `SettingsWindow` (sections: General, Shortcuts, Drawing, Spotlight & Zoom, Covered, Frame colours, Scenes), `ColorPickerPanel`, `ColorSwatchButton`, `TrayIconHost`, `Theme/*` (tokens light/dark, Segoe Fluent icons, Mica) |

## 4. Runtime architecture

```
                  UI thread (WPF dispatcher, message pump)
                  ├─ panel, strip, popups, settings, pickers, tray
                  ├─ overlays (frame, ink, pen cursor) per tile
                  ├─ GlobalHotkeys, LowLevelHooks, WinEvent hooks, ForegroundWatcher
                  └─ WgcFrameSource creation (Closed events come through this queue)
                                    │
  WGC thread pool ──FrameArrived──▶ RenderLoop thread (one per output)
                                    │  FrameSelector decides: Skip / PresentLiveAndRetain / PresentRetained / PresentPlaceholder
                                    ▼
                                 Compositor (D3D11 copy + D2D effects, under ContextLock)
                                    ▼
                  OutputWindow thread (own Win32 pump, flip swap chain)  ──▶ meeting app captures it
                                    │
                  PreviewTapTarget ─┘ (downscaled copy, read back every 200 ms → panel preview)
```

Tiled: one `WgcFrameSource` per window → `TiledRenderLoop` (grid via `TileLayout` or 1:1 via `ArrangedLayout`) → `TileCompositor` → the same `OutputWindow`.

## 5. Invariants the port must keep (from AGENTS.md, verified in code)

1. **Physical pixels everywhere**, Per-Monitor-V2. Place windows with `SetWindowPos`.
2. **Frozen shows the last frame seen live.** Only `PresentLiveAndRetain` writes the retained texture. Crop-size changes apply only while Live. Outside Live, keep the newest captured frame unshown, so going Live is instant on a still screen.
3. **Presenter UI never reaches the audience and never takes focus** (`WS_EX_NOACTIVATE` + `WDA_EXCLUDEFROMCAPTURE`; never `WDA_MONITOR`). Popups are separate windows and each must be excluded. Exception: the colour picker takes the keyboard while open.
4. **Output window**: capturable, never topmost, no minimize box, not resizable (1:1 with crop), `WS_POPUP | WS_EX_APPWINDOW`, top strip answers `HTCAPTION`, parked off-screen (never minimized or cloaked), ring drawn by a separate excluded window.
5. **Window-share overlays are owned by the shared window** (`GWLP_HWNDPARENT`), so other apps can cover them; detach input queues after every placement, or a hung app stalls Ruya. Region overlays stay topmost.
6. **Click-through by alpha**: alpha 0 passes clicks, alpha 1/255 catches them.
7. **Hook callbacks copy, post and return** `CallNextHookEx` at once. Hooks/hotkeys only while sharing, except the show-panel hotkey. Draw-mode letters are hotkeys only while draw mode is on.
8. **Switching targets keeps the output window** (`SwitchTarget`, never Stop/Start).
9. **Audience-only effects** are drawn on the output target only, never into the retained texture; redaction is blurred in the same pass, so no unredacted frame ever reaches the output.
10. **Capture buffers ≥ largest monitor.**
11. **No network access.**

## 6. Observations relevant to the port

- **The Core/Windows/App split is clean.** Core has no platform references and ~40 test files: it ports almost line-for-line to a pure Rust crate, with its tests.
- **The hardest code is not the UI but the window behaviour**: no-activate, capture exclusion, foreign-owned overlays, alpha click-through, off-screen output, input-queue detaching. A UI toolkit helps little there; it needs direct Win32.
- **WPF popups are separate HWNDs**; GPUI/gpui-kit popovers render *inside* their parent window and are clipped to it. The window list, cheatsheet, colour picker and tray menu need their own windows in the port.
- **`ControlPanelWindow` (1.5k lines) and `PresentationSession` (740 lines)** carry most orchestration. Splitting session state from the view is the natural moment to do it in the port.
- **Docs are excellent**: 17 design specs, 10 plans, a QA checklist that doubles as an acceptance test list. The feature inventory (02) is derived from them.
- **Inconsistency to resolve:** README says Windows 10 2004+, AGENTS.md and the project file say Windows 11 (22000+).

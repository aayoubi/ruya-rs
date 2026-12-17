# Changelog

All notable changes to Ruya (Rust). The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Changed

- **"Mirror" on the start actions** (C# spec `2026-12-16-mirror-wording-and-recent-windows-design.md`). Ruya mirrors what you pick into its own window, which the meeting app then shares; the buttons now say so. The tray menu says **Mirror a region… / Mirror a window… / Stop mirroring**, the list says **Mirror selected (n)**, the pickers say "…to mirror", the panel's status label is **Mirroring**, and its Stop button says **Stop mirroring**. Text about the audience keeps "share".
- **The output window is titled "🟢 Ruya Sharing Window"** (was "Sharing Region"), so it is easy to spot in the meeting app's window picker.
- **The window list puts the windows you used most recently first**, a just-minimised one included; the rest follow in stacking order.
- **Icons**: the panel, strip, window list and Settings use Segoe Fluent icons like the C# app, instead of text symbols. The tools (zoom, draw, spotlight, redact, fit, follow) are icon buttons named in their tooltips; the panel's Stop says **Stop**.

### Added

- **Follow me button** (⇄) beside the quick-switch chips, shown while a window is ticked, as in C#. It turns Follow me on and off and saves the setting.
- **`make ui-renders`** (`Ruya.exe --render-ui DIR`): a PNG of the panel (idle, sharing, strip), the tray menu, the cheatsheet, every Settings page, the colour picker and the window list, in light and dark. It shares a probe window, never takes the foreground, and uses a throwaway settings store.

- **Tray menu**: the C# menu's look, in Windows 11's style. It has rounded corners with the menu shadow, Segoe Fluent icons, separators between groups, and the current state in the accent colour and bold. ↑ ↓ and Enter work as in a native menu.

## [0.1.0] - 2026-12-15

The first build of the Rust + gpui-kit port of Ruya for Windows. It aims at the C# app's feature set (C# `CHANGELOG.md`, up to the panel strip, ink undo and As arranged sharing); `docs/04-implementation-plan.md` records each milestone, and `docs/qa-checklist.md` what is still to be checked by hand.

### Added

- **Sharing**: a region, a window (cropped, following it as it moves) or a whole screen, rendered 1:1 into the "Sharing Region" window, which sits off-screen until shown. Switching what is shared never makes the meeting app re-pick the window.
- **States**: Live, Frozen (the last frame the audience saw live) and Covered. Covered shows Black, White, Gradient, Blurred last frame, Pause, Aurora, Constellation, Ripples, an image or a looping muted video, with an optional message. Animated backgrounds cost nothing once uncovered. Start as Covered is supported.
- **Control panel**: share buttons, window and screen lists, the Sharing line, the audience preview, Quick switch chips with Follow me, scenes, the shortcut cheatsheet, and the strip it shrinks to while sharing. The tray icon and Win+Alt+Q show and hide it.
- **Demo tools**: drawing (pen, line, rectangle, circle; undo and redo; colour keys; colour picker), the cursor highlight and click ripples, redaction, spotlight and zoom.
- **Frame**: the region's frame resizes, snaps, moves with the keyboard, fits the app in front (⤢) and can follow an app (⚓). An app share's frame rides on its window.
- **Tiled sharing**: 2–4 windows in one output, as a Grid or As arranged (overlapping as on the desktop, on one monitor). Win+Alt+A adds the app in front.
- **Settings**: hotkeys, Covered background, effects, scenes, appearance. Ruya reads and writes the C# app's `%APPDATA%\Ruya\settings.json` unchanged.
- **Packaging**: `make dist` builds self-contained zips for x64 and ARM64 (`Ruya.exe` with its icon and version resource, and the C runtime linked in). Ruya makes no network connections.
- `Ruya.exe --self-test` drives the real app end to end with a throwaway settings store; `--demo` leaves Ruya's own windows visible to screen capture.

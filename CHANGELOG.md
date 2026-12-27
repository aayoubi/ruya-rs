# Changelog

All notable changes to Ruya (Rust). The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [0.2.0] - 2026-12-27

### Changed

- **"Mirror" on the start actions** (C# spec `2026-12-16-mirror-wording-and-recent-windows-design.md`). Ruya mirrors what you pick into its own window, which the meeting app then shares; the buttons now say so. The tray menu says **Mirror a region… / Mirror a window… / Stop mirroring**, the list says **Mirror selected (n)**, the pickers say "…to mirror", the panel's status label is **Mirroring**, and its Stop button says **Stop mirroring**. Text about the audience keeps "share".
- **The output window is titled "🟢 Ruya Sharing Window"** (was "Sharing Region"), so it is easy to spot in the meeting app's window picker.
- **The window list puts the windows you used most recently first**, a just-minimised one included; the rest follow in stacking order.
- **Icons**: the panel, strip, window list and Settings use Segoe Fluent icons like the C# app, instead of text symbols. The tools (zoom, draw, spotlight, redact, fit, follow) are icon buttons named in their tooltips; the panel's Stop says **Stop**.
- **The panel has the C# app's look** (C# spec `2026-11-30-ui-polish-design.md`). It has Windows 11 rounded corners and shadow, and a graphite header pill with the dot logo and the RUYA wordmark.
  - Idle, it is narrower: **Mirror region** is the primary button, **Mirror window** has a ▾ for the list, then **Mirror screen** (one screen starts at once; several open the list) and Settings as a quiet footer.
  - While sharing, a card shows the preview, what is mirrored and a LIVE / FROZEN / COVERED badge, under the Quick switch and Scenes captions with their chips.
  - Live / Frozen / Covered are segments. The tools, and switching to a region, a window or the list, are round icon buttons on one card. Clear ink and Show output are pills, and Stop is a graphite pill with a red icon. A hint line shows the freeze and cover hotkeys.
  - The lit Frozen or Covered segment now turns itself off, as its hotkey does.
  - Save scene sits on the Mirroring card; the Scenes section shows once there are scenes. The hotkey hint shows for the first three shares only.
  - In dark mode the header, the badge and Stop have an outline, so the graphite stands out from the surface.
  - A panel on the right margin keeps its right edge when its width changes.

### Added

- **A welcome tour** on the idle panel the first time: three tips (mirror, share Ruya's window in Teams, freeze or cover). Settings → General shows it again.
- **How long you've been mirroring**, on the panel's badge: "LIVE · 12:04".
- **A compact panel while sharing**: the ˄ in the header (or Settings → General) hides the preview and the tool card; the states, chips, Stop and every hotkey stay.
- **Scene thumbnails**: Save scene keeps a small picture of the preview, shown on the scene's chip (PNGs in `%APPDATA%\Ruya\scene-thumbnails`; scenes saved by C# have none).
- **Drag to reorder** quick-switch chips and scene chips; a scene's number and Alt+Shift hotkey follow its place.
- **A caption on the output window**, "What your audience sees", on the ring's top-left: like the ring, only you see it.
- **Cards fade in** (the tour, the reminder, notices), unless Windows' animation effects are off.
- **A reminder to share Ruya's window** when mirroring starts: a quiet notification, and a tip on the panel with **Show it** (brings the window on screen) and **Got it**. Each new share needs Ruya's window picked again in the meeting app.
- **A suggestion to mirror with Ruya when Teams starts** (the new and classic Teams), as a notification while nothing is mirrored. Clicking either notification opens the panel. Settings → General → Reminders turns each one off.
- **A toast by the pointer** ("Audience: Frozen") when Live / Frozen / Covered changes while the panel is hidden or the strip. It never takes the focus and is kept from the audience.
- **Notices offer the fix**: **Mirror another…** when the shared window closes or its screen goes; **Open Settings** at the right page for a taken hotkey, full scenes or a missing placeholder file; **Hide output** when the output window overlaps the shared region. ✕ dismisses a notice.
- **Screen readers name every panel button** (role, name, and the tooltip as description; lit tools and chips report their state). The self-test checks it through UI Automation.
- **Mirror screen with several screens** opens a menu of screens at the pointer (C#: its screen list), instead of the whole window list.
- **The strip's right-click menu: Hide Ruya** (as in C#).
- **Windows' own icons** on the Mirroring card, the quick-switch chips and the window list, read off the UI thread.
- **Click the preview** to bring the shared window on screen, or park it again.
- **The tray tooltip names what is mirrored**: "Ruya – Excel · Live".
- **Settings in the C# look**: icons on the sidebar and the rows, a lavender bar on the selected page, switches at the right end of their rows, and a Reminders card in General.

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

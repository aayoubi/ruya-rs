# Ruya feature inventory (parity target for the Rust port)

Derived from README, CHANGELOG (v0.1.0 + Unreleased), `docs/qa-checklist.md`, the design specs and the code. IDs are used by the port plan (03) to track parity.

## A. Sharing targets

| ID | Feature |
|---|---|
| A1 | **Share region**: full-screen picker, drag a rectangle (themed hint pill, lavender selection). |
| A2 | **Share window**: click a window, then crop inside it (e.g. hide a browser URL bar). The app's dialogs, menus and pop-ups are included (Rust, Windows 11 24H2+). |
| A3 | **Window list (▾)**: open apps with icon, title, app name; minimized included; Ruya's own windows excluded; picking shares it whole, restores and brings it to front. |
| A4 | **Share screen**: one monitor shares at once; several are listed left to right with size and "primary". |
| A5 | **Switch while sharing (⧉)**: list of screens (shared one marked) then windows; picking switches without the meeting app re-picking. |
| A6 | **Quick switch**: ＋ on list rows ticks windows/screens without closing the list; "Share selected" starts with the first; chips switch in one click, keep each window's crop, light the current one, right-click removes, closed windows drop off. Lasts until quit. |
| A7 | **Tiled sharing**: tick 2–4 windows → "▦ Tile (n)"; grid layouts side by side, 2+1, 2×2; tick/untick reflows live; down to one becomes a single share with its remembered crop; >4 refused. Per-tile crop. |
| A8 | **As arranged layout**: tiles drawn 1:1 where they sit on the desktop, overlaps and z-order included; only those windows reach the audience; picture grows/shrinks while Live; empty corners show the Covered background without message; windows on different monitors fall back to grid with a notice. Layout choice persisted. |
| A9 | **Add front app (Win+Alt+A)**: sharing one window + another app in front → tile both; already tiled → add as next tile (≤4); otherwise a notice explains why not. |
| A10 | **Follow app (⚓)**: region inside one window → share that window cropped to the same area; moves with it; dragged-over windows don't leak. ⚓ again returns to a fixed region. Dimmed when the region spans windows. |
| A11 | **Follow me**: while sharing, clicking or Alt+Tabbing (incl. long Alt+Tab, taskbar) into a ticked window switches to it. Ignores dialogs of the shared app and windows that come forward by themselves. Paused while Frozen/Covered; off while tiled. Persisted. |
| A12 | **Scenes**: "＋ Save scene" (region or window + crop), numbered chips, `Alt+Shift+1…9`; window scenes re-find the app by exe + class (+ title) after restarts; closed app → notice, share kept. Rename/reorder/remove in Settings. Max 9. |
| A13 | **Target lost**: shared window closes → Covered + notice; minimized → overlays hide, last frame held, notice; restore resumes. Tiled window closes → placeholder cell + notice, then reflow; none left → Covered. |
| A14 | **"Sharing" line**: names what the audience sees (title · app (· cropped), "Screen 2 · 2560 × 1440", "Region 800 × 600 on Screen 1", "Tiled · n windows: …", "Arranged · n windows: …"); follows title changes. |
| A15 | **Hidden apps** (Rust only): Settings → Hidden apps lists apps by exe (picked from running apps); in screen and region shares their windows (owned pop-ups and helper-process pop-ups included) reach the audience as gray areas with the app's name, only the visible parts, burned into the frame so Frozen keeps them. **Hide Windows notifications** grays Windows' own notification pop-ups. Never in window or tiled shares. Persisted (`hiddenApps`, `hideWindowsNotifications`). |

## B. Output window ("Sharing Region")

| ID | Feature |
|---|---|
| B1 | Plain capturable window, titled "Sharing Region", Ruya icon in taskbar, Alt+Tab and meeting-app pickers. No title bar, no minimize, not resizable; client area 1:1 with the crop. |
| B2 | **Parked off-screen** by default (right of all monitors); still captured live at any size. |
| B3 | **▢ Show / Hide window** on the panel: brings it beside the shared area or onto another screen; next share starts parked. Monitor changes never make it appear. |
| B4 | Drag the top strip to move; double-click does nothing; rest is click-ignoring. |
| B5 | Presenter-only lavender ring around it (separate excluded window) following theme. |
| B6 | **Hall-of-mirrors guard**: on a single monitor with overlap, warn (tray notification + chip on frame). Placement avoids the region. |
| B7 | Content larger than the screen is still fully delivered. |

## C. Presentation states

| ID | Feature |
|---|---|
| C1 | **Live / Frozen / Covered** with frame colours red / blue / grey (configurable). |
| C2 | `Win+Alt+S` Live ⇄ Frozen (from Covered → Frozen). `Win+Alt+C` Covered ⇄ previous state. Clicking a lit state button returns (Covered → previous, Frozen → Live). |
| C3 | Frozen shows the last frame seen live, never anything captured while Covered. Unfreeze/uncover shows the current screen instantly, even if nothing moves. |
| C4 | **Start sharing as Covered** option. |
| C5 | **Covered backgrounds**: Pause (default, animated), Aurora, Constellation, Ripples, Gradient + message, Blurred last frame + message, Black, White, Image (letterboxed), looping muted Video. Message text configurable (default "One moment…"). Animations cost nothing once uncovered. Missing/corrupt file → black + notice. |

## D. Presenter tools (audience-side effects)

| ID | Feature |
|---|---|
| D1 | **Draw mode** (`Ctrl+2`, ✎): freehand; Ctrl-drag rectangle, Shift-drag line, Alt-drag ellipse (Alt menu suppressed). Clicks don't reach the app while on; keyboard focus stays in the app. Frame goes dashed. |
| D2 | Ink colour ball + **colour picker** (SV square, hue bar, hex box, 10 presets; drag previews, release commits; excluded from capture; takes keyboard while open, returns it on close). Ink width setting. |
| D3 | **Colour letters in draw mode**: R O Y G C B P M W K. |
| D4 | **Undo/redo** (`Ctrl+Z`, `Ctrl+Y`/`Ctrl+Shift+Z`) across tiles in drawing order; Clear ink (`Win+Alt+E`) is undoable; history resets on switch/stop. |
| D5 | **Pen cursor** whose nib shows the ink colour. |
| D6 | **Cursor highlight** and **click ripples** (Live only). |
| D7 | **Spotlight** (`Ctrl+3`, ◎): dims all but a soft circle around the pointer; none when pointer leaves; radius/dim configurable; in tiled mode dims other cells too. |
| D8 | **Zoom** (`Ctrl+1`, ⌕): magnifies around the pointer, smooth follow, clamped to region; dashed outline on presenter's frame; ink zooms with content; works while Frozen; level 1.5–4. |
| D9 | **Redact** (`Ctrl+5`, ▨): drag boxes blurred for the audience from the first frame, in Live/Frozen/zoomed; presenter sees "Redacted" outlines; click a box to remove; survives scene switches, cleared on Stop; per-window redactions persist when a window leaves and rejoins a tiled share. Draw and redact are mutually exclusive. |
| D10 | **Fit to window** (`Ctrl+4`, ⤢): fit region to the foreground app (also maximized). Hidden while sharing a window. |
| D11 | Every tool works per tile in tiled mode, constrained to the tile under the pointer (arranged: zoom/spotlight act on the whole picture). |

## E. Frame (presenter-only border)

| ID | Feature |
|---|---|
| E1 | Coloured frame around the shared area, absent from capture, shown as soon as sharing starts. |
| E2 | Drag edges/corners to resize; **snapping** to window and screen edges. |
| E3 | **Shift-drag** outlines the window under the pointer; release fits the region to it. |
| E4 | Keyboard nudge: click frame, arrows move, Shift+arrows resize, Ctrl for 1 px. |
| E5 | Clicks inside the region reach the app. |
| E6 | **Frames follow their window**: window-share frames sit at the window's z-order (other apps cover them), minimized app hides them, elevated app falls back to topmost; region frames stay topmost; tiled overlapping windows don't draw over each other. |
| E7 | Mixed DPI: region snaps to one monitor; crop stays pixel-exact. |

## F. Control panel and shell

| ID | Feature |
|---|---|
| F1 | Floating panel, never takes focus, excluded from capture; opens bottom-right of the main screen on first run; remembers position (falls back if the monitor is gone); mixed-DPI aware. |
| F2 | Panel content: Sharing line, Live/Frozen/Covered (tooltips with shortcuts), Zoom, Draw + colour ball, Spotlight, Redact, Fit, ⚓, ⧉, Follow me ⇄ (only when something is ticked), Clear ink, Stop, ▢ Show window, scenes chips + Save scene, quick-switch chips, Tiled chip, ? cheatsheet, ✕. |
| F3 | **Audience preview**: live thumbnail of exactly what the audience gets (state, zoom, ink, redaction) within a moment; can be disabled in Settings. |
| F4 | **Shortcut cheatsheet (?)** beside the panel, reflects customised hotkeys. |
| F5 | **Panel strip**: ✕ while sharing shrinks to a slim strip on the right screen edge with state dot (filled/ring/grey), Add an app, Cover toggle, Open; drag vertically (remembered); right-click → Hide Ruya; stopping the share reopens the full panel. |
| F6 | **Win+Alt+Q** (always registered): idle show/hide panel; sharing panel ⇄ strip; inert while a picker or Settings is open. |
| F7 | **Tray**: lavender dot icon; left click = Win+Alt+Q; right-click themed menu (Show Ruya, Share region…, Share window…, Live / Frozen / Covered with the current one checked, Stop sharing, Settings…, Quit), excluded from capture; tooltip "Ruya – {state}" while sharing; warning balloons for notices. |
| F8 | **Single instance**: second launch shows the running panel and exits. |
| F9 | Pickers hide the panel while open and restore it after (also on cancel). |
| F10 | **Theme**: light/dark follows Windows live, including open popups; lavender accent; Segoe Fluent icons. |
| F11 | **Notices**: tray notifications / in-panel notices for errors and refusals. |

## G. Settings

| ID | Feature |
|---|---|
| G1 | Settings window with sidebar sections: General (start covered, audience preview, follow me), Shortcuts, Drawing (ink colour, width), Spotlight & Zoom, Covered (background kind, file, message), Frame colours, Scenes (rename, reorder, remove). |
| G2 | Hotkey editor with validation (must include Ctrl/Alt/Win, conflicts); Save disabled while invalid; applies live. |
| G3 | Windows 11 chrome: dark title bar following theme, Mica sidebar on 22H2+. |
| G4 | Storage `%APPDATA%\Ruya\settings.json` (camelCase, string enums), corrupt → `.bak` + defaults, value repair (`Normalized`), hotkey default migration, one-time copy from `%APPDATA%\Guckloch`. |
| G5 | Persisted UI state: panel position, strip top, tile layout mode, last region. |

## H. Hotkeys (defaults)

`Win+Alt+S` freeze, `Win+Alt+C` cover, `Win+Alt+E` clear ink, `Ctrl+1` zoom, `Ctrl+2` draw, `Ctrl+3` spotlight, `Ctrl+4` fit, `Ctrl+5` redact, `Win+Alt+Q` show panel, `Win+Alt+A` add front app, `Alt+Shift+1…9` scenes; draw-mode-only: colour letters, `Ctrl+Z`, `Ctrl+Y`, `Ctrl+Shift+Z`. Registered only while sharing (except show panel). A taken hotkey gives a notice and Ruya keeps running.

## I. Developer and ops

| ID | Feature |
|---|---|
| I1 | `--share-region X,Y,W,H` starts sharing immediately. |
| I2 | `--demo`: nothing excluded from capture, DEMO badge. |
| I3 | `make ui-renders`: PNGs of every surface in both themes. |
| I4 | Self-contained zips for win-x64 and win-arm64. |
| I5 | Privacy: no network connections, no telemetry. |

# Ruya (Rust): QA checklist

Run this before each release. Record pass/fail plus notes in the results table at the bottom. It is the C# checklist (`guckloch/docs/qa-checklist.md`) for the Rust build, plus a section on the port itself. Ported from C# on 2026-12-15.

Most items need a person: `make check`, `make test-desktop` and `make test-input` cover what can be automated (see "Automated" at the end).

**Meeting apps:** Teams (new), Google Meet in Chrome, Google Meet in Edge, Zoom
**Operating systems:** Windows 11 24H2 or later (the Rust build is Windows 11 only)
**Hardware:** at least one setup with two monitors at mixed DPI (100% + 150%), and one ARM64 device

## For each meeting app × OS

### Sharing
- [ ] Region mode: the far end sees only the region, at sharp 1:1 quality
- [ ] Window mode: pick Edge, crop below the URL bar. The far end never sees the URL bar, including while you move and resize Edge
- [ ] The output window hidden behind other windows still updates at the far end
- [ ] The output window on a second monitor works
- [ ] Window mode: the shared app opens a modal dialog (Save as, a confirmation): the far end sees it over the window (Windows 11 24H2 and later)
- [ ] Settings → Hidden apps: hide Teams and Outlook, share a screen; a Teams chat pop-up, a Teams window and an Outlook reminder reach the far end as gray areas with the app's name, also while Frozen; a window in front of Teams cuts its gray area; sharing the Teams window itself shows it
- [ ] Hidden apps with **Hide Windows notifications** on: a Windows toast (new Outlook, or any app's notification) is a gray area at the far end

### Control panel
- [ ] Starting Ruya opens the panel (bottom-right of the main screen on first run)
- [ ] Starting `Ruya.exe` again while it runs shows the panel of the running copy; no second copy stays open
- [ ] ✕ while idle hides the panel; a left click on the tray icon and **Show Ruya** (tray right-click menu) bring it back
- [ ] ✕ while sharing shrinks the panel to a slim strip flush to the right edge of its screen, without stopping the share; the strip is absent at the far end and clicking it never takes focus
- [ ] Strip: the dot shows Live (filled), Frozen (ring), Covered (grey); **Add an app** opens the window list beside it; **Cover** covers and a second click uncovers; **Open** brings back the full panel where it was
- [ ] Strip: drag it up or down along the edge; it stays on the edge and keeps that height after restarting Ruya; right-click → **Hide Ruya** hides it (absent at the far end), Win+Alt+Q brings back the full panel
- [ ] Stopping the share (tray, or the shared window closing) while the strip shows opens the full panel
- [ ] Win+Alt+Q from any app: idle it shows / hides the panel; sharing it switches full panel ⇄ strip; while a picker or Settings is open it does nothing
- [ ] A left click on the tray icon does the same as Win+Alt+Q; right-click opens the menu
- [ ] Win+Alt+A while sharing one window, with another app in front: both are tiled; again with a third app: three tiles; with the shared app in front, a region share or Ruya in front: a notice and nothing changes; a fifth window: "Tile up to 4 windows"
- [ ] Clicking the lit **Covered** goes back to what was showing before (Live or Frozen); clicking the lit **Frozen** goes Live
- [ ] The panel is absent from the output window and at the far end, even when placed over the shared region
- [ ] Clicking panel buttons never takes focus: typing in the presented app continues right after a click
- [ ] **▾** next to Mirror window lists the open apps (icon, title, app; minimized ones too, no Ruya windows), the ones used most recently first, a just-minimized one included; picking one shares it whole and brings it to the front; a minimized one is restored first; the list is absent at the far end
- [ ] **Mirror screen** with one monitor shares it whole at once; with two or more it lists them left to right (size, primary marked) and picking one shares that whole screen, taskbar included
- [ ] With scenes saved (wider panel), Mirror region, Mirror window ▾, Mirror screen and Settings all end at the same right edge
- [ ] While sharing, **⧉** lists screens (the shared one marked) above the windows; picking a screen switches to it without re-picking in the meeting app
- [ ] While sharing, the panel's **Mirroring** line names what the audience sees: window title · app (· cropped), a whole screen, or a region and its screen; it updates when switching and when the window's title changes
- [ ] **＋** on list rows ticks windows/screens for **Quick switch** without closing the list; **Mirror selected** (idle) shares the first; each chip switches with one click, keeps each window's crop, lights the one shared; right-click removes; a closed window's chip disappears
- [ ] While sharing, **⧉** lists windows with the shared one marked; picking another switches without re-picking in the meeting app
- [ ] Mirror region / Mirror window: the panel hides while picking and comes back afterwards, also after cancelling
- [ ] Hovering Live, Frozen or Covered shows a tooltip with its shortcut; the tooltip is absent at the far end even over the shared region
- [ ] **?** on the panel opens the shortcut cheatsheet beside it, showing hotkeys changed in Settings; clicking ? or elsewhere closes it; it is absent at the far end
- [ ] Settings opened from the panel appear above it; after saving, the panel's hotkey hint shows the new keys
- [ ] Settings: every section looks right in the dark theme (title bar dark on Windows 11), and Save stays disabled while a hotkey or file is invalid
- [ ] The panel remembers where you dragged it; after unplugging that monitor it returns to the main screen
- [ ] Mixed DPI: dragging the panel across the monitor seam keeps it sized correctly
- [ ] The shared window has no title bar; it is listed as **🟢 Ruya Sharing Window** with the Ruya icon in the taskbar, Alt+Tab and the meeting app's window picker (Teams, Zoom, Meet in Chrome)
- [ ] Sharing starts with the Ruya Sharing Window off-screen; Teams, Zoom and Meet in Chrome still list it, show its preview, and the far end sees a live picture
- [ ] **▢ Show window** brings it next to the shared area (or onto another screen); **▢ Hide window** parks it again; the next share starts parked
- [ ] Sharing a window bigger than the screen the Ruya Sharing Window would sit on: the far end still gets the whole picture
- [ ] Connecting or rearranging a monitor while it is parked does not make it appear
- [ ] Dragging the top strip of the Ruya Sharing Window moves it; double-clicking there does nothing; the rest of it ignores clicks
- [ ] A thin purple outline surrounds the shown Ruya Sharing Window, follows it when dragged, goes behind other windows with it, and is absent at the far end

### States
- [ ] Live → Frozen (panel, hotkey and tray): the far end holds the image; the frame turns blue
- [ ] `Win+Alt+S` toggles Live ⇄ Frozen; from Covered it goes to Frozen
- [ ] `Win+Alt+C` hides and unhides, returning to Frozen if you covered while Frozen
- [ ] Settings saved by an older version: customised Frozen/Covered/Clear-ink hotkeys carry over; old defaults become the new ones
- [ ] Live → Covered: the far end sees the placeholder; the frame turns grey
- [ ] **Covered → log in somewhere → Frozen:** the far end sees the frame from *before* Covered, never the login screen
- [ ] With *Start sharing as: Covered*, the far end sees only the Covered background from the first moment; redact, then `Win+Alt+C` goes live at once, even if nothing on screen moves
- [ ] Uncovering (or unfreezing) a still screen shows what is on screen now, not an older frame
- [ ] Covered shows the pause animation on black by default: smooth, no stutter, the message below it; it stops costing CPU once uncovered
- [ ] Aurora, Constellation and Ripples each animate smoothly with the message readable on top
- [ ] Placeholder variants: pause animation (default), gradient with message, blurred last frame with message, black, white, image (letterboxed), looping muted video
- [ ] **Blurred after Covered → log in → Covered again:** the blur shows the frame from before covering, never the login screen
- [ ] Uncovering is instant (no visible delay)

### Annotation and cursor
- [ ] `Ctrl+2` and the panel's ✎ turn drawing on and off (the frame goes dashed); drag draws freehand on your screen and at the far end
- [ ] Ctrl-drag draws a rectangle, Shift-drag a line, Alt-drag a circle; releasing Alt does **not** open the app's menu bar (try Notepad)
- [ ] While drawing is on, clicks in the region don't reach the app; after `Ctrl+2` they do again
- [ ] The presented app keeps focus: in PowerPoint, the arrow keys change slides right after drawing
- [ ] Clicks show ripples at the far end in Live only; the cursor highlight is visible in Live
- [ ] `Win+Alt+E` clears the ink
- [ ] Lines, rectangles and circles look the same on your screen and at the far end
- [ ] Clicking the colour ball opens the picker at once; dragging in the square or on the hue bar previews on the ball, releasing sets the colour of new ink only; a preset sets it and closes the picker; the picker is absent at the far end (share the whole screen to check)
- [ ] In the picker, clicking the hex box lets you type a colour (e.g. `34C759`, Enter); a click elsewhere closes the picker, and the presented app has the keyboard again (in PowerPoint, arrow keys change slides)
- [ ] In draw mode, the pointer is a pen whose nib is the ink colour; it changes as soon as the colour does
- [ ] In draw mode, R O Y G C B P M W K change the ink colour (the ball follows) and type nothing into the app
- [ ] In draw mode, Ctrl+Z removes the last stroke, Ctrl+Y / Ctrl+Shift+Z bring it back; after `Win+Alt+E`, Ctrl+Z brings all the ink back; with tiled windows, undo goes back in drawing order across windows
- [ ] After `Ctrl+2` turns drawing off (and after Stop), the letters and Ctrl+Z reach the app again (try Notepad)
- [ ] With Settings open while drawing, typing in Settings' text boxes works

### Redact
- [ ] `Ctrl+5` and the panel's ▨ turn redact mode on and off (the frame goes dashed); drag over text: the far end sees it blurred and unreadable, you see a "Redacted" outline
- [ ] The blur is there from the first frame of the drag, in Live and Frozen, and also while zoomed (it moves with the zoom)
- [ ] Clicking a box in redact mode removes it; clicks elsewhere do nothing
- [ ] Redactions stay after switching scenes and are gone after Stop
- [ ] Redact and draw modes switch each other off

### Spotlight and zoom
- [ ] `Ctrl+3` and the panel's ◎ dim everything at the far end except a soft circle around the pointer; nothing dims when the pointer leaves the shared area
- [ ] `Ctrl+1` and the panel's ⌕ zoom the far end around the pointer, smoothly following it and never showing outside the region
- [ ] While zoomed, a dashed outline on your frame matches what the far end sees; ink zooms with the content
- [ ] Zoom keeps working while Frozen; Covered shows the background unzoomed
- [ ] Radius, dimming and magnification changed in Settings apply immediately

### Scenes
- [ ] **＋ Save scene** while sharing a region and while sharing a window: chips appear, numbered
- [ ] Clicking a chip (or `Alt+Shift+N`) switches what the far end sees **without** re-picking the window in the meeting app
- [ ] A window scene finds the app again after it was restarted; a closed app gives a notice and keeps the current share
- [ ] Scenes renamed, reordered and removed in Settings show up on the panel; `Alt+Shift+N` follows the new order
- [ ] Switching while Frozen keeps showing the frozen frame until you unfreeze

### Tiled sharing
- [ ] Tick 2, 3 and 4 windows in the window list, then click "▦  Tile (n)" beside "Mirror selected": they share tiled in one output window (side by side, 2 + 1, 2 x 2); the far end sees one window
- [ ] With more than 4 windows ticked the Tile button is disabled (tooltip "Tile up to 4 windows: untick some")
- [ ] While tiled, ticking or unticking a window reflows the tiling without the meeting app re-picking; unticking down to one switches to a normal single share of that window with its remembered crop; a fifth tick is refused with the notice "Tile up to 4 windows."
- [ ] Cropping one tile leaves the other tiles untouched
- [ ] Draw, zoom, spotlight and redact work on the tile under the pointer, and the effect stays inside that tile
- [ ] A redacted window stays redacted when it leaves the share and comes back: redact in tile B, click A's chip, then the Tiled chip (and: untick B, tick it again); the far end never sees B unblurred
- [ ] Spotlight in one cell also dims the other cells; ink and cursor effects look the same size in every cell as in a single share
- [ ] Frozen holds each tile's last live frame; Covered covers every tile, and going Frozen again never shows content from while Covered
- [ ] Closing a tiled window: its cell shows the placeholder at once with a notice, then within about a second it drops out and the rest reflow; one left becomes a single share; none left goes Covered
- [ ] Minimising a tiled window: its cell keeps its last frame
- [ ] The "▦ Tiled (n)" chip is lit while tiled; clicking a window chip leaves tiling; clicking the Tiled chip returns to the set with each window's crop restored; right-click on it is ignored while tiled
- [ ] While tiled, ⚓ Follow is disabled and "Save scene" is hidden; the Sharing line reads "Tiled · n windows: …"
- [ ] Switching between tiled and single sharing (and back) keeps the meeting app sharing the same output window
- [ ] Frame and ink overlays are absent from the far end in tiled mode

### Arranged sharing
- [ ] With 2+ windows ticked, the window list shows "Layout: Grid / As arranged" under the Share/Tile row; the chosen one is lit and is remembered after a restart
- [ ] PowerPoint (not full screen) over part of Excel, "As arranged", shared in Teams and in Zoom: the far end sees both windows overlapping exactly as on the desktop, at full sharpness, and nothing else
- [ ] Clicking Excel (bringing it in front of PowerPoint) brings it to the front for the audience within a moment; clicking PowerPoint puts it back on top
- [ ] A chat popup, a notification or another app dragged over the two windows never reaches the far end; the empty corners show the Covered background without its message ("Blurred" shows dark grey)
- [ ] Dragging a window apart while Live grows the picture; together again shrinks it; the meeting app keeps sharing without re-picking
- [ ] While Frozen, moving windows or flipping Grid ↔ As arranged changes nothing for the audience; going Live shows the new arrangement at once
- [ ] Minimising one window keeps its place and last frame; closing one drops it from the picture and the picture shrinks
- [ ] Dragging one window to another monitor shows "As arranged needs all windows on the same monitor" and the grid; dragging it back returns to As arranged
- [ ] Zoom (Ctrl+1) and spotlight (Ctrl+3) act on the whole picture, across both windows; draw and redact go to the window visibly under the pointer
- [ ] Covered shows the full placeholder, with its message, over the whole picture
- [ ] The Sharing line reads "Arranged · n windows: …" (and "Tiled · …" while falling back to the grid)

### Follow me
- [ ] Tick 3 windows, share one, turn Follow me on (panel ⇄ button beside "Quick switch", lit; or Settings → General): clicking into another ticked window switches the share to it, with its remembered crop
- [ ] Alt+Tab into a ticked window switches; so does a long Alt+Tab browse (Alt held for seconds) and picking it on the taskbar
- [ ] Clicking or Alt+Tabbing into an app that isn't ticked leaves the share where it is
- [ ] A dialog of the shared app (Save As) doesn't switch away; a ticked app that comes to the front by itself (no click or key) doesn't switch
- [ ] Frozen and Covered pause it; going Live doesn't jump, the next click does; while tiled it does nothing
- [ ] Sharing a region, clicking a ticked window switches to that window
- [ ] Turning it off (panel or Settings) stops it at once; the setting survives a restart
- [ ] The ⇄ button shows only while at least one window is ticked; the meeting app keeps sharing the same output window through every switch

### Frame
- [ ] The border is visible to you but absent from the output window and the far end
- [ ] The border shows as soon as sharing starts (region and window)
- [ ] Dragging edges and corners resizes the region; the output follows
- [ ] Dragging near a window or screen edge snaps to it
- [ ] Shift-drag outlines the window under the pointer; releasing switches the region to it (the far end doesn't see intermediate windows)
- [ ] `Ctrl+4` and the panel's ⤢ fit the region to the app you're working in (also maximized); the ⤢ button is absent while sharing a window
- [ ] ⚓ is dimmed while the region spans two windows and offers "Follow <app>" once it sits inside one; following keeps the far end's picture identical, then moving the app moves the share and a window dragged over it is absent at the far end; ⚓ again returns to a fixed region over the same area; no re-pick in the meeting app either way
- [ ] Click the frame, then arrows move it, Shift+arrows resize it, and Ctrl+arrow moves 1 px
- [ ] Clicks inside the region reach the app beneath
- [ ] Sharing an app (single or tiled), drag another app over it: that app covers the red frame and gets clicks along the frame's edge; clicking the shared app brings its frame back with it; minimising the shared app hides the frame
- [ ] Sharing a region, drag another app over it: the frame stays on top
- [ ] Sharing an app, switch to another app with a scene or Follow me: the frame moves to the new app and follows it in the same way
- [ ] Share an app run as administrator (Ruya not elevated): the frame still shows (on top of everything, as before) and cropping works
- [ ] Share an app, then make it hang (e.g. a debugger break): the Ruya panel and the frames of other apps still respond
- [ ] Close a shared app while sharing: no stray frame is left on screen

### Look
- [ ] Windows Settings → Personalisation → Colours: switch Light ↔ Dark with the panel, a panel list, a tooltip and Settings open. Everything repaints at once, with readable text in both.
- [ ] Settings: the title bar follows light/dark. Settings is absent from screen capture, like every other Ruya window but the output.
- [ ] The tray icon is Ruya's icon (`crates/ruya-app/res/ruya.ico`, also in Explorer and the taskbar); the tray menu is themed, its checked state is marked, and it doesn't appear in the shared picture when it is open over a shared region.
- [ ] Region and window pickers: the hint is a themed pill; the selection and highlight are lavender.
- [ ] The output window's ring is lavender, and follows a light/dark switch while sharing.
- [ ] `make ui-renders` pictures (dist/ui/) look right in both themes.
- [ ] Audience preview: while sharing, the Sharing card shows what the meeting app gets. Freeze, Cover, zoom, ink and a redaction all show in it within a moment; Settings → General → Audience preview off hides it at once.

### Guidance and accessibility (beyond C#)
- [ ] Start mirroring: a quiet notification says to share "🟢 Ruya Sharing Window" in Teams, and the panel shows the same tip. **Show it** brings the window on screen; **Got it** hides the tip until the next share. Clicking the notification opens the panel.
- [ ] Start Teams while Ruya runs and nothing is mirrored: within a few seconds a notification suggests mirroring with Ruya; clicking it opens the panel. While mirroring, starting Teams suggests nothing.
- [ ] Settings → General → Reminders: with each switch off and saved, its notification (and the panel tip) no longer appear.
- [ ] Hide the panel (or shrink it to the strip), then freeze, cover and go live with the hotkeys: a toast by the pointer says "Audience: …" each time, never takes the focus, is gone after a moment, and isn't in the shared picture.
- [ ] A notice with a fix offers it: close the shared window (**Mirror another…** opens the list), take a Ruya hotkey in another app (**Open Settings** opens Shortcuts). ✕ dismisses a notice.
- [ ] With two or more screens, **Mirror screen** opens a menu of screens at the pointer; picking one mirrors it; a click elsewhere closes it.
- [ ] Right-click the strip: a **Hide Ruya** menu; it hides Ruya (the tray icon and the hotkey bring it back).
- [ ] Click the panel's preview: the shared window comes on screen; click again: it is parked off-screen.
- [ ] Hover the tray icon while mirroring: the tooltip names what is mirrored and the state.
- [ ] The Mirroring card, the quick-switch chips and the window list show each window's own icon.
- [ ] The hotkey hint under the panel's actions shows for the first three shares only.
- [ ] Narrator (Win+Ctrl+Enter): moving through the panel reads every button by name (Live, Zoom, Stop…).

### Nice to haves (beyond C#)
- [ ] First run (rename `%APPDATA%\Ruya\settings.json` aside, or a new Windows user): the idle panel shows the welcome tour; Next ×3 / Done ends it, Skip ends it; it doesn't come back after a restart. Settings → General → Welcome tour → Show brings it back.
- [ ] While mirroring, the badge counts up ("LIVE · 0:42"), past an hour too ("1:00:05"); it restarts with each share.
- [ ] The header's ˄ makes the panel compact (no preview, no tools); ˅ brings them back; the choice is kept after a restart. The tool hotkeys still work while compact.
- [ ] Save scene: the scene chip shows a thumbnail of the preview. Remove the scene in Settings and save another: the old thumbnail file goes from `%APPDATA%\Ruya\scene-thumbnails`.
- [ ] Drag a quick-switch chip onto another: they change places. Drag scene 2 onto scene 1: it becomes 1, and Alt+Shift+1 shares it.
- [ ] Show output: "What your audience sees" sits above the window's top-left, follows drags, and isn't in the meeting's picture.
- [ ] With Settings → Accessibility → Visual effects → Animation effects off, cards appear without fading.

### Edge cases
- [ ] Single monitor with a full-screen region: the overlap warning shows (tray notification and chip on the frame)
- [ ] Mixed DPI: drag the region across the monitor seam. It snaps to one monitor and the crop stays pixel-exact
- [ ] The shared window closes mid-session: the output switches to Covered and shows a notice
- [ ] The shared window is minimized: the overlays hide, the output holds the last frame, and a notice appears; restoring resumes Live
- [ ] Hotkey already taken by another app: a notice appears and Ruya keeps running
- [ ] A missing or corrupt placeholder file falls back to black with a notice
- [ ] A corrupt `settings.json` is renamed to `.bak` and the defaults load

### Packaging
- [ ] `make dist` builds `dist/Ruya-VERSION-win-x64.zip` and `-win-arm64.zip`, each holding `Ruya.exe` and `README.md`
- [ ] The x64 zip runs on a clean Windows 11 VM: no Visual C++ redistributable, no other install (the C runtime is linked statically)
- [ ] The ARM64 zip runs on ARM64 hardware, and passes `Ruya.exe --self-test` there
- [ ] Explorer → `Ruya.exe` → Properties → Details shows the product name Ruya and the version
- [ ] No network: with Ruya running a full session (share, draw, cover with an image and a video, scenes, Settings), Resource Monitor → Network shows no connection from `Ruya.exe`

### Port parity (until the Rust build ships)
- [ ] Side by side with the C# build, on the same `%APPDATA%\Ruya\settings.json` (one at a time: they are single-instance each, but share the file): settings saved by either open unchanged in the other
- [ ] Each section above behaves the same in both builds; note every difference in the results table
- [ ] The look matches closely enough: panel, lists, strip, popups and Settings in light and dark (Segoe Fluent icons, spacing)

## Automated

- `make check`: fmt, clippy, every test that needs no desktop, and `Ruya.exe --self-test`, which drives the real app with a throwaway settings store: start, share a region, the states and the tray, draw and redact, Settings (hotkeys, Save), the panel strip, tiling and As arranged with probe windows, Add front app, Follow app, stop. The Covered kinds are WARP tests (`ruya-win/tests/placeholders.rs`).
- `make test-desktop`: tests that open windows on the desktop without input (capture, output, overlays, session on real windows).
- `make test-input`: tests that inject keys and clicks or take the foreground, and `Ruya.exe --self-test --input`. Run it yourself, hands off the keyboard and mouse.

## Results

| Date | Tester | OS | App | Failures / notes |
|---|---|---|---|---|
| | | | | |

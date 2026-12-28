# Hidden apps: chosen apps show as gray zones in a screen or region share

**Status:** design, approach chosen with the user on 2026-12-28.

## Intent

During a call, a presenter shares a whole screen (or a region) and a Teams chat message or an Outlook email pops up
on it, in front of the audience. The presenter wants to name apps once ("never show Teams, Outlook") and have
Ruya paint a gray zone over those apps' windows in the shared picture, whatever they do: main windows, chat
popups, reminders, toasts.

The threat is **chat and email popups during calls** (the user's words). It is a strong safety net, not a
guarantee that no pixel can ever leak.

## Goals

- A list of **hidden apps** in Settings, matched by executable name (`ms-teams.exe`, `olk.exe`, `OUTLOOK.EXE`…).
  Every visible top-level window of a matching process is hidden: main windows, owned popups, menus, toasts.
- A **"Hide Windows notifications"** switch. New Outlook and Teams (when set to use Windows notifications) show
  their alerts as Windows toasts, drawn by a Windows process, not by the app; the switch hides those too.
- Applies to **screen and region shares** (`CaptureTarget::Region`). Not to window or tiled shares: there only the
  chosen windows reach the audience already, and a window the presenter shares on purpose is never grayed.
- Only the **visible part** of a hidden window is grayed: a Teams window behind the browser grays only what
  sticks out.
- Works in Live and Frozen, and in the "Blurred last frame" Covered background.

## Non-goals

- Pixel-perfect leak-proofing (that would mean rebuilding the screen from per-window captures: rejected, below).
- Hiding parts of the shared app's own content (that's redaction, D9).
- Hiding apps in window or tiled shares.
- Porting to the C# app.

## Anti-goals

- A hidden app's content in the **retained (frozen) frame**, ever: freezing must not reveal what Live grayed.
- Gray zones that lag visibly behind a moving window, or that flicker.
- Making the audience's picture stutter.
- Graying something that isn't a hidden app (a window in front of Teams) when it's clearly not occluded.

## Approaches

| | How | Trade-off |
|---|---|---|
| **A. Gray boxes (chosen)** | Each captured frame, list the hidden apps' windows in z-order, take the parts not covered by windows in front, paint them gray in the output | Share stays live; a popup may show for at most about a frame as it appears or moves (mitigated below) |
| B. Rebuild the screen from per-window captures | Like "As arranged" (A8) for every window, skipping hidden apps | Leak-proof, but dozens of captures, menus and taskbar parts missing, far more work and load |
| C. Cover the whole share | Go Covered while a hidden app is on screen | Simplest, but the audience loses the picture every time a chat arrives |

The user picked A, plus the notifications switch.

## How it works

1. **Sample, per captured frame, on the render thread.** When a new frame arrives for a region share and the hidden
   list is non-empty (or the notifications switch is on), list top-level windows with `EnumWindows` (front to
   back). For each: visible, not cloaked (`DWMWA_CLOAKED`), not minimized, its DWM frame bounds, its process id.
   Process id → exe name is cached (cleared when a process id is reused: cache by pid plus process creation time,
   or drop entries whose `OpenProcess` fails). None of these calls sends a window message, so a hung app can't
   stall the render thread. Sampling *after* the frame arrived means a window that has just been shown is already
   known (Windows reports it shown before it paints).
2. **Decide (ruya-core, pure, unit-tested).** `HiddenZones::compute(windows, hidden, region) -> Vec<RectI>`:
   - a window is *hidden* when its exe matches the list (case-insensitive), or the exe of its root owner
     (`GetAncestor(GA_ROOTOWNER)`) does, or, with the switch on, it is a Windows notification window (step 5).
     The owner match catches popups drawn by a helper process (new Teams and new Outlook run on WebView2, whose
     menus and dropdowns may be top-level windows of `msedgewebview2.exe` owned by the app's window). *(Builder's
     call after review; the spike checks it.)*
   - its visible part = its bounds minus the union of the *occluding* windows in front of it, as rectangles
     (rectangle subtraction; a small list is fine);
   - an *occluder* is a window in front that is opaque and ordinary: not another hidden window (it's gray anyway),
     not one of Ruya's own windows, not a layered click-through window (`WS_EX_LAYERED | WS_EX_TRANSPARENT`).
     When in doubt a window is not an occluder: graying too much is safe, too little is not;
   - each part is padded by `PAD` px (proposed 4), clipped to the shared region and converted to output space.
3. **Cover movement.** The boxes drawn for a frame are the union of this frame's and the previous frame's boxes,
   so a window moving between two frames stays covered at both positions. A closed window's gray lasts one
   extra frame, which is harmless. A hidden window **first seen less than 500 ms ago** gets a wide pad (proposed
   48 px), because toasts and popups slide or fade in and DWM may draw them off their final bounds while they
   animate. *(Builder's call after review; the spike tunes the numbers.)*
4. **Draw into the retained frame.** The boxes are filled **into the retained texture** right after the live crop
   is copied into it (`FrameAction::PresentLiveAndRetain`), before anything else is drawn. Unlike redaction blur,
   which stays out of the retained texture so removing a box reveals the content, hidden zones are burned in:
   Frozen, zoom, the Blurred-last-frame background and the audience preview then can never show the hidden app.
   The retained texture needs `D3D11_BIND_RENDER_TARGET` for this.
5. **Windows notifications.** With the switch on, the visible top-level windows of `ShellExperienceHost.exe` are
   hidden (on Windows 11 this hosts the toasts and the notification centre). **To verify on the user's
   Windows 11 machine first** (a spike): which process and class the toasts use on 24H2/25H2. If that process
   also draws flyouts (notification centre, quick settings, calendar), they are grayed too: they show
   notifications or personal details, which is what the presenter wants hidden. Only if the spike finds
   something the audience needs to see does the match narrow to the toast window class. *(Builder's call after
   review.)* The match lives in ruya-core next to the exe match, so it is one place to adjust.

## What the audience sees

A flat neutral gray (proposed: the Covered frame's gray, `colors.covered`), with the app's name small and centred
when the zone is big enough ("Microsoft Teams" from the exe's file description, else the exe name without
`.exe`). No icon. The presenter sees nothing on their own screen (they need Teams to use it); the audience preview
shows the gray zones.

## Settings

- `hiddenApps: string[]` (exe names, stored lower-case) and `hideWindowsNotifications: bool`, both new top-level
  keys in `settings.json`, defaults `[]` and `false`.
- **The C# app shares this file** and drops keys it doesn't know when it saves. Using the C# app after the Rust one
  would clear the list. Accepted: the user no longer uses the C# app (2026-12-28).
- Settings page, in the sharing section: "Hidden apps" with the list (icon, app name, exe, a remove ✕ per row),
  an "Add app…" button that opens a picker of **running apps** (from the window enumerator, grouped by exe,
  Ruya's own excluded), and the "Hide Windows notifications" switch. One line of help: "Shown as a gray area in
  screen and region shares." Every control gets its accessible name through `look.rs`.
- Changes apply to a running share at once (the render thread reads the current settings).

## Where the code goes

- `ruya-core`: settings fields, raw/JSON (de)serialization, draft; `HiddenZones` (matching, occlusion,
  padding, clipping, union with the previous frame). Tests on Linux.
- `ruya-win`: `windowing::hidden_apps` (the sampler: enumeration, pid → exe cache, notification windows);
  compositor fill into the retained texture; `RenderLoop` calling the sampler for region shares.
- `ruya-session`: tells the backend whether hiding is on for the current target (region shares only), so
  `FakeBackend` tests can check region shares turn it on and window/tiled shares don't. The per-frame boxes stay
  inside `ruya-win`'s render loop: the session never sees individual frames. *(Builder's call after review.)*
- `ruya-app`: the Settings section and the running-apps picker; `--self-test` covers the controls' names.
- Tests: core unit tests for the geometry; a desktop test (`make test-desktop`, no input) that shows a probe
  window of a test exe name over a region share and checks the output pixels there are gray, Live and Frozen.

## Left to the builder

- Rectangle subtraction details, `PAD`, the minimum zone size for the label, the label font.
- Exact cache invalidation for pid → exe.
- Whether to skip the sampling when the hidden list matches no running process (an optimization).

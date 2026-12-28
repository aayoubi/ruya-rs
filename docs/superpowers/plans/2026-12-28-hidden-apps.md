# Hidden apps Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In screen and region shares, windows of apps the presenter lists (and, with a switch, Windows notifications) reach the audience as gray zones.

**Architecture:** `ruya-core` decides which screen rectangles to gray (matching, occlusion, padding, movement cover) from a plain list of desktop windows. `ruya-win`'s render loop samples that list for every new live frame of a monitor capture, and the compositor burns the zones into the retained frame before anything else is drawn. `ruya-session` turns hiding on for region shares only, through a new `Pipeline::set_hiding`. `ruya-app` adds a "Hidden apps" Settings page.

**Tech Stack:** Rust, windows 0.62 (Win32 windowing, D3D11/D2D/DirectWrite), gpui-kit.

**Spec:** `docs/superpowers/specs/2026-12-28-hidden-apps-design.md`

## Global Constraints

- Settings keys: `hiddenApps` (string array, exe names stored lower-case) and `hideWindowsNotifications` (bool); defaults `[]` / `false`, written only when not default (`skip_serializing_if`), so a default file stays byte for byte the same.
- Applies to `CaptureTarget::Region` (screen and region) only; never window or tiled shares.
- Zones are burned into the retained texture; redaction blur stays out of it (unchanged).
- `PAD` = 4 px; a window first seen less than 500 ms ago is padded 48 px; zones of the previous frame are kept one more frame.
- Notification windows: visible top-level windows of `shellexperiencehost.exe` or `shellhost.exe`, ignoring any smaller than 16×16 (ShellHost keeps a 1×1 window up). To confirm with the user on a real toast (see the last task).
- Zone fill: the Covered frame colour (`settings.colors.covered`), label = `app_name(exe)`, shown only when the zone is at least 120×40.
- Never block GPUI's UI thread; the sampler sends no window messages (no `SendMessage`, titles not needed).
- No network; tests never touch the real settings file.
- `cargo fmt -p <crate>`, never `--all`; `make check` before each commit; never run `make test-input`.

## Review Focus

- A hidden window behind a full-screen browser: nothing grayed (occlusion) — core test `fully_covered_window_has_no_zone`.
- A hidden app's popup on top of everything while the share is Frozen: the frozen picture has the gray, and unfreezing shows a new live frame (compositor test `hidden_zone_is_burned_into_the_retained_frame`).
- Two monitors: the region is on the second monitor, whose origin is not 0,0 — zones must land at the right place (core test `zones_are_relative_to_the_region`, session test `hiding_origin_is_the_monitor_origin`).
- Settings saved while sharing: the running share picks the new list up without restarting (session test `settings_change_updates_hiding`).
- Switching from a region share to a window share: hiding turns off (session test `window_share_turns_hiding_off`).

---

### Task 1: Settings fields

**Files:**
- Modify: `crates/ruya-core/src/settings/mod.rs` (`AppSettings`), `crates/ruya-core/src/settings/raw.rs` (`RawSettings`, `normalize`), `crates/ruya-core/src/settings/draft.rs` (`SettingsDraft`)
- Test: the existing `#[cfg(test)]` modules of `store.rs`/`draft.rs`

**Interfaces:**
- Produces: `AppSettings::hidden_apps: Vec<String>`, `AppSettings::hide_windows_notifications: bool`; `SettingsDraft::hidden_apps: Vec<String>`, `SettingsDraft::hide_notifications: bool`, `SettingsDraft::add_hidden_app(&mut self, exe: &str)` (lower-cases, no duplicates, keeps order), `SettingsDraft::remove_hidden_app(&mut self, i: usize)`.

- [ ] **Step 1: Failing tests:** `hidden_apps_round_trip` (from_json of `{"hiddenApps":["MS-Teams.exe","olk.exe","ms-teams.exe"],"hideWindowsNotifications":true}` gives `["ms-teams.exe","olk.exe"]` and `true`; to_json then from_json gives the same); `default_file_has_no_hidden_apps_keys` (`to_json(&AppSettings::default())` contains neither key); `draft_adds_hidden_apps_once_lower_case` (add "Teams.EXE" twice → `["teams.exe"]`; remove 0 → empty; apply gives the settings fields).
- [ ] **Step 2:** `tools/wintest.sh` is not needed: `cargo test -p ruya-core settings` — FAIL (unknown fields).
- [ ] **Step 3:** Add the fields; `normalize` lower-cases, trims, drops empty strings and duplicates.
- [ ] **Step 4:** `cargo test -p ruya-core` — PASS.
- [ ] **Step 5:** Commit `Settings: hidden apps and Windows notifications`.

### Task 2: Hidden zones (core)

**Files:**
- Create: `crates/ruya-core/src/effects/hidden_zones.rs`; export from `effects/mod.rs`
- Modify: `crates/ruya-core/src/presentation/overlays.rs` (`RenderOverlays::hidden`)

**Interfaces:**
- Produces:
  - `pub struct HiddenApps { pub exes: Vec<String>, pub notifications: bool }` with `fn from_settings(s: &AppSettings) -> Option<HiddenApps>` (None when the list is empty and the switch is off) and `fn hides(&self, w: &DesktopWindow) -> bool`.
  - `pub struct DesktopWindow { pub id: WindowId, pub bounds: RectI, pub exe: String, pub owner_exe: String, pub occludes: bool }` (front first; `exe`/`owner_exe` lower-case; `owner_exe` is the root owner's exe, equal to `exe` when unowned).
  - `pub struct HiddenZone { pub rect: RectI, pub label: String }` (rect in output space: relative to the shared region).
  - `pub struct HiddenZones` (state across frames) with `fn new() -> Self` and `fn update(&mut self, windows: &[DesktopWindow], apps: &HiddenApps, region: RectI, now: Duration) -> Vec<HiddenZone>`; constants `PAD = 4`, `NEW_PAD = 48`, `NEW_FOR = Duration::from_millis(500)`, `MIN_NOTIFICATION = 16`.
  - `RenderOverlays::hidden: Vec<HiddenZone>` (empty in `empty()`).
- [ ] **Step 1: Failing tests** in `hidden_zones.rs`:
  - `matches_exe_or_root_owner_case_insensitively` (owner_exe "ms-teams.exe", exe "msedgewebview2.exe" → hidden).
  - `notifications_only_with_the_switch_and_not_tiny` (shellhost.exe 1×1 never; shellexperiencehost.exe 360×100 only with `notifications`).
  - `fully_covered_window_has_no_zone`, `partly_covered_window_grays_what_sticks_out` (Teams 0,0,400×300 behind browser 100,0,400×300 → one zone 0,0,(100+PAD)×300 clipped to the region), `non_occluding_window_in_front_does_not_cut_the_zone`, `hidden_window_in_front_is_not_an_occluder`.
  - `zones_are_relative_to_the_region` (region 2560,0,1920×1080; window 2660,100,200×100 → rect (96,96,208,108)).
  - `new_window_gets_the_wide_pad_then_the_normal_one` (first update at t=0 → padded 48; same window at t=600 ms → padded 4, plus last frame's zone kept once).
  - `previous_frame_zones_are_kept_one_frame` (window moves 0→300 px: the second result holds both positions; the third only the new one).
  - `label_is_the_app_name` (`ms-teams.exe` → "ms-teams").
- [ ] **Step 2:** `cargo test -p ruya-core hidden_zones` — FAIL (module missing).
- [ ] **Step 3:** Implement. Rectangle subtraction: `fn subtract(r: RectI, cut: RectI) -> Vec<RectI>` (up to 4 pieces: top, bottom, left, right bands), applied for each occluder in front. Padding applies after subtraction; then clip to the region and offset by `-region.x, -region.y`; empty results dropped. Movement cover: the result is this frame's zones plus the previous call's (deduplicated by rect).
- [ ] **Step 4:** `cargo test -p ruya-core` — PASS; `cargo clippy -p ruya-core`.
- [ ] **Step 5:** Commit `Core: hidden zones from desktop windows`.

### Task 3: Sampler and compositor (win)

**Files:**
- Create: `crates/ruya-win/src/windowing/desktop.rs` (register in `windowing/mod.rs`)
- Modify: `crates/ruya-win/src/graphics/compositor.rs`, `crates/ruya-win/src/output/render_loop.rs`
- Test: `crates/ruya-win/tests/compositor.rs` (WARP), `crates/ruya-win/tests/windowing.rs` (desktop)

**Interfaces:**
- Consumes: Task 2 types.
- Produces:
  - `windowing::desktop::DesktopSampler` with `fn new() -> Self` and `fn windows(&mut self) -> Vec<DesktopWindow>`: `EnumWindows` front first; visible, not cloaked, not minimised, non-empty frame bounds; `occludes` = not this process's window (unless its class is `probe::CLASS`), not `WS_EX_TRANSPARENT`, not `WS_EX_LAYERED` with `WS_EX_TRANSPARENT`, not a shell class (`Progman`, `WorkerW`); pid → exe cache (`HashMap<u32, String>`, cleared when it reaches 512 entries).
  - `pub struct Hiding { pub apps: HiddenApps, pub origin: PointI }` in `ruya-core::effects::hidden_zones` (origin: the captured monitor's top-left, so texture → screen is `+origin`).
  - `RenderLoop::set_hiding(&self, hiding: Option<Hiding>)` (any thread; requests a redraw). On every frame that passes the crop resolver while Live, the worker calls `sampler.windows()` and `zones.update(.., crop.offset(origin), now)`, and puts the result in `overlays.hidden` of that render; other renders get no zones (the retained frame has them already). `HiddenZones` is reset when hiding changes.
  - Compositor: on `PresentLiveAndRetain`, after the crop copy into the retained texture, fills each `overlays.hidden` zone into it (D2D on the retained texture: it gains `D3D11_BIND_RENDER_TARGET`), with the label centred when the zone is at least 120×40. Fill colour: new field `RenderOverlays::hidden_color: [f32; 4]`, set by the render loop from `Hiding` (add `pub color: [f32; 4]` to `Hiding`).
- [ ] **Step 1: Failing tests:** in `compositor.rs`: `hidden_zone_is_burned_into_the_retained_frame` (live RED 100×100, zone 10,10,30×30 color GREEN-ish: out pixel (20,20) is the fill, (60,60) RED; then `PresentRetained` without zones: (20,20) still the fill); `hidden_zone_ignored_outside_live_retain` (a `PresentRetained` with zones leaves the retained frame untouched). In `windowing.rs` (desktop, `#[ignore = "desktop"]`): `sampler_lists_a_test_window_with_its_exe_front_first` (a `SolidColorTestWindow` shows up with this test exe's lower-case name, `occludes` true, and before a second one created earlier).
- [ ] **Step 2:** `tools/wintest.sh -p ruya-win --test compositor hidden` — FAIL.
- [ ] **Step 3:** Implement sampler, compositor fill, render loop plumbing.
- [ ] **Step 4:** `tools/wintest.sh -p ruya-win --test compositor` and `tools/wintest.sh -p ruya-win --test windowing -- --ignored --test-threads=1 sampler` — PASS.
- [ ] **Step 5:** Commit `Win: gray hidden apps into the retained frame`.

### Task 4: Session turns it on for region shares

**Files:**
- Modify: `crates/ruya-session/src/backend.rs` (`Pipeline::set_hiding`), `crates/ruya-session/src/win.rs`, `crates/ruya-session/src/fake.rs` (`PipelineRecord::hiding: Option<Hiding>`), `crates/ruya-session/src/session.rs`
- Test: `crates/ruya-session/tests/session.rs`

**Interfaces:**
- Consumes: `Hiding`, `HiddenApps::from_settings`, `RenderLoop::set_hiding`.
- Produces: `fn set_hiding(&mut self, hiding: Option<Hiding>)` on `Pipeline`. Session calls it after each successful attach (Monitor source: `Some` when `HiddenApps::from_settings` is Some, origin = `monitor.bounds` top-left, color = `colors.covered` parsed like the frame colours; Window source: `None`) and for every tile when settings change.
- [ ] **Step 1: Failing tests:** `region_share_turns_hiding_on` (settings with `hidden_apps = ["ms-teams.exe"]`: the pipeline record's hiding has those apps), `hiding_origin_is_the_monitor_origin` (second fake monitor at 1920,0 → origin (1920,0)), `no_hidden_apps_no_hiding`, `window_share_turns_hiding_off` (switch from region to window → `None`), `tiled_tiles_never_hide`, `settings_change_updates_hiding`.
- [ ] **Step 2:** `cargo test -p ruya-session hiding` — FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test -p ruya-session` — PASS.
- [ ] **Step 5:** Commit `Session: hidden apps in screen and region shares`.

### Task 5: Settings page

**Files:**
- Modify: `crates/ruya-core/src/settings/draft.rs` (`SECTIONS` gains `"Hidden apps"` at the end), `crates/ruya-app/src/settings.rs` (new `fn hidden_apps(&self, t, cx)`, `section_icon` gains `icons::HIDE`), `crates/ruya-app/src/icons.rs` (`pub const HIDE: &str = "\u{ED1A}";`), `crates/ruya-app/src/selftest.rs`

**Interfaces:**
- Consumes: Task 1 draft API; `ruya_win::windowing::enumerator::candidates(true, false)` for running apps.
- Produces: page "Hidden apps", subtitle "Shown as a gray area in screen and region shares, so chats and emails never pop up in front of the audience." Card 1: one row per hidden app (`app_name`, exe muted, ✕ button `("remove-hidden", i)` with tooltip "Stop hiding"), or "No hidden apps yet." Card 2, header "Running apps": one row per running exe not already hidden (sorted by app name, Ruya's own process excluded) with a button `("hide-app", i)` labelled "Hide"; the list is read when the page is opened. Card 3: `toggle_row` with `Switch::new("hide-notifications")`, label "Hide Windows notifications", hint "Notification pop-ups drawn by Windows (new Outlook, Teams with Windows notifications), and the notification centre".
- [ ] **Step 1:** Self-test check (failing): opening Settings on the last section finds the switch named "Hide Windows notifications" through UI Automation (follow the existing per-section checks near `selftest.rs:484`).
- [ ] **Step 2:** `make check` — FAIL on that check.
- [ ] **Step 3:** Implement the page.
- [ ] **Step 4:** `make check` — PASS; `make ui-renders` and look at `dist/ui/` Settings "Hidden apps" in light and dark.
- [ ] **Step 5:** Commit `Settings: Hidden apps page`.

### Task 6: End-to-end check and docs

**Files:**
- Test: `crates/ruya-session/tests/desktop.rs` (desktop lane)
- Modify: `docs/02-feature-inventory.md` (new row A15 "Hidden apps"), `docs/qa-checklist.md` (manual: Teams chat popup during a screen share; Outlook reminder; a Windows toast)

- [ ] **Step 1: Desktop test** `screen_share_grays_a_hidden_app_live_and_frozen`: a `SolidColorTestWindow` (RED) on monitor 0; settings hide this test exe; share the monitor with `WinBackend`; the output pixel at the window's centre (in output space) becomes the covered colour; Freeze; still the covered colour; the pixel 50 px outside the window is not.
- [ ] **Step 2:** `tools/wintest.sh -p ruya-session --test desktop -- --ignored --test-threads=1 hidden` — PASS (write it after Tasks 1–4: it should pass at once; if it fails, debug before going on).
- [ ] **Step 3:** Docs rows.
- [ ] **Step 4:** `make check` and `make test-desktop` — PASS.
- [ ] **Step 5:** Commit `Hidden apps: desktop test and docs`.
- [ ] **Step 6:** Ask the user to confirm on a real Teams/Outlook popup and a Windows toast (on this machine a test toast created no visible window: notifications may be muted, or the toast is drawn without a window of its own).

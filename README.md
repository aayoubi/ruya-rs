# Ruya for Windows

*Ruya* (رؤية) is Arabic for "vision" or "sight".

**Share only what matters in Teams, Google Meet or Zoom: one app, a few apps you hop between, or a rectangle. Freeze it while you log in, cover it while you switch, draw on it while you talk.**

![Ruya: share only what matters](docs/images/hero.svg)

Ruya mirrors what you pick into one plain window, **"🟢 Ruya Sharing Window"**, live and at full quality. Your meeting app shares that window, so it only ever sees what you mirror. A notification, a chat or a browser tab outside it never reaches the audience.

This is the Rust + [gpui-kit](https://crates.io/crates/gpui-kit) rewrite of the [C# Ruya](https://github.com/aayoubi/ruya-csharp): the same app as a single self-contained exe, with a few extras (see [What's new in the Rust build](#whats-new-in-the-rust-build)).

## Get started

Website: **[ruya.aayo.dev](https://ruya.aayo.dev)**.

**[Download the latest release](https://github.com/aayoubi/ruya-rs/releases/latest)**: `Ruya-VERSION-win-x64.zip`, or `win-arm64` for ARM. Unzip it anywhere and run `Ruya.exe`; it lives in the tray. Requires **Windows 11**, x64 or ARM64. Nothing to install, no admin rights.

The exe is not code-signed yet. SmartScreen may say "Windows protected your PC": click *More info → Run anyway*, or right-click the zip → *Properties* → *Unblock* before extracting.

## In three steps

1. **Mirror.** Start `Ruya.exe`. On the panel, choose **Mirror region** and drag a box, **Mirror window** and click an app, or **Mirror screen**.
2. **Share in your meeting app, once.** Pick the window *🟢 Ruya Sharing Window*. Ruya reminds you when mirroring starts.
   - **Teams:** Share → Window → *🟢 Ruya Sharing Window*
   - **Google Meet** (Chrome or Edge): Present now → A window → *🟢 Ruya Sharing Window*
   - **Zoom:** Share Screen → *🟢 Ruya Sharing Window*
3. **Present.** `Win+Alt+S` freezes, `Win+Alt+C` covers, `Ctrl+2` draws. Switch what Ruya mirrors any time: the meeting app keeps sharing the same window and never asks "can you see my screen?".

## Why Ruya

- **Not all or nothing.** Meeting apps share a whole screen or a whole window. Ruya shares only the part you mean: never your tabs, chats or desktop.
- **A pause button.** Freeze the picture, or cover it, while you keep working underneath.
- **No re-sharing.** Switch apps with one click; the audience follows without a new share.

## What you can mirror

| | How |
|---|---|
| **An app** | **Mirror window**: click it, or pick it from the **▾** list (recently used first). The share follows the window, and nothing dragged on top of it leaks. Drag the frame to trim it, for example to hide a URL bar. |
| **Several apps** | Tick **＋** on each in the list: they become one-click chips under **Quick switch**. Or **Tile** 2–4 of them side by side, or exactly **as arranged** on your desktop (overlaps included; the windows must be on one monitor, or Ruya tiles them side by side until they are). |
| **A region** | **Mirror region**: drag a rectangle anywhere. Menus and popups inside it show, across apps. |
| **A screen** | **Mirror screen**: a whole monitor (with several, pick which from a menu), still with freeze, cover and drawing. |

No plugin, no virtual camera, no admin rights.

## Live, Frozen, Covered: you pick what they see

| State | The audience sees | The frame you see |
|---|---|---|
| **Live** | what you mirror, in real time, with cursor highlight and click ripples | red |
| **Frozen** `Win+Alt+S` | the last live picture, while you log in or tidy up | blue |
| **Covered** `Win+Alt+C` | a calm animated background with "One moment…", or a gradient, the blurred last picture, black, white, an image or a looping muted video | grey |

The frame around what you mirror tells you the state; the audience never sees it. When the panel is out of the way, a small toast by the pointer says what the audience sees now. Frozen isn't private: if the frozen picture itself is sensitive, cover or redact it. **Settings → Covered → Start sharing as Covered** lets you set up in peace.

## Adjust what you mirror

- **Drag the frame's edges or corners** to trim or grow what the audience sees; they snap to nearby windows and screen edges.
- **Shift-drag** (a region): the region fits the window under the pointer when you let go. **Fit** (`Ctrl+4`) does the same for the window you're working in.
- **Click the frame, then use the arrow keys** to move it; **Shift+arrows** resizes, and holding **Ctrl** as well goes 1 pixel at a time.
- Clicks inside the frame reach your app as usual.

## Quick switch and Follow me

![Follow me: Teams follows the app you click into](docs/images/follow-me.svg)

Tick the apps you'll present and they become chips on the panel; drag a chip to reorder. Turn on **Follow me** (⇄ on the panel, or Settings → General) and you don't even need the chips: click, Alt+Tab or the taskbar into a ticked app and the audience follows. Anything not ticked (mail, chat, Teams itself) is ignored.

## Draw, spotlight, zoom, redact

| | |
|---|---|
| ![Drawing on the shared app](docs/images/draw.svg) | **✏️ Draw** `Ctrl+2`: freehand; hold **Shift** for a line, **Ctrl** for a rectangle, **Alt** for a circle. Your keyboard stays in the app. `Win+Alt+E` clears the ink. |
| ![Spotlight and zoom](docs/images/spotlight-zoom.svg) | **🔦 Spotlight** `Ctrl+3` dims everything but your pointer; **🔍 Zoom** `Ctrl+1` magnifies around it. Only the audience gets the effect. |
| ![Redacted fields](docs/images/redact.svg) | **🙈 Redact** `Ctrl+5`: drag over a password, an email, a customer name. The audience sees it blurred from the very first frame, Live and Frozen; you see it outlined as "Redacted". |

## And there's more

- **🎬 Scenes:** **＋ Save scene** remembers a region or window, with a thumbnail. Switch to it with its chip or `Alt+Shift+1…9`; drag chips to renumber them.
- **⚓ Follow app:** turn a region into a window share with the same crop, so it moves with the window.
- **📐 Fit and snap:** when you mirror a region, `Ctrl+4` fits it to the window under it; edges snap to windows and screens.
- **👀 Audience preview:** a live picture on the panel of exactly what the meeting app gets. Click it to bring the sharing window on screen.
- **⏱️ How long:** the panel's badge counts the time since mirroring started ("LIVE · 12:04").
- **🔔 Reminders:** when mirroring starts, a reminder to share Ruya's window; when Teams starts, a suggestion to mirror. Both can be turned off in Settings → General → Reminders.
- **🌗 Light and dark**, following your Windows theme. **♿ Screen readers** name every panel button.

## The control panel

The panel floats on top, never takes the focus from the app you present, and is invisible to the audience. **?** lists every shortcut. While sharing, it shows what's mirrored with a live preview, the quick-switch chips, Live / Frozen / Covered, the tools, and your scenes. **˄** makes it compact.

**✕** hides the panel; while sharing it shrinks it to a slim strip at the screen's edge instead (right-click the strip to hide Ruya altogether). `Win+Alt+Q`, a click on the tray icon, or starting `Ruya.exe` again brings it back. To quit, right-click the tray icon → **Quit Ruya**.

| First run | After mirroring starts | While sharing, with scenes | Compact |
|---|---|---|---|
| ![The welcome tour](docs/images/screens/panel-tour-light.png) | ![The reminder to share Ruya's window](docs/images/screens/panel-tip-dark.png) | ![The panel while sharing](docs/images/screens/panel-scenes-dark.png) | ![The compact panel](docs/images/screens/panel-compact-light.png) |

## Shortcuts

| Default | Does |
|---|---|
| `Win+Alt+S` | Freeze / unfreeze |
| `Win+Alt+C` | Cover / uncover |
| `Win+Alt+E` | Clear ink |
| `Win+Alt+Q` | Show or hide the panel (the strip while sharing) |
| `Win+Alt+A` | Tile the app in front with what you mirror (up to 4) |
| `Ctrl+1` · `2` · `3` | Zoom · draw · spotlight |
| `Ctrl+4` | Fit the region to the window under it (region shares) |
| `Ctrl+5` | Redact |
| `Alt+Shift+1…9` | Scene 1…9 |

`Ctrl+1…5` and the scene keys belong to Ruya only while sharing; meanwhile, apps that use them (switching browser tabs with `Ctrl+1…4`, for example) don't get them. All of them can be changed in Settings.

## Private by design

- **🔒 Stays local.** No network connections, no telemetry. Windows doesn't prompt for capture permission for desktop apps.
- **👻 Invisible UI.** The frame, the panel, its popups and the outlines never reach the audience.
- **🌫️ Blur first.** Redaction is applied before any frame reaches the meeting app.
- **📦 No install.** Unzip and run: no admin rights, no runtime to install.

## Settings

Open them from the panel's ⚙ or the tray menu:

- **General:** the audience preview, Follow me, the compact panel, the reminders, and the welcome tour.
- **Shortcuts:** every hotkey, changeable.
- **Drawing:** the ink colour and width.
- **Spotlight & zoom:** the spotlight's size and dimming, and the zoom level.
- **Covered:** what the audience sees while covered: an animation (Pause, Aurora, Constellation, Ripples), a gradient, the blurred last picture, black, white, an image or a video, with your message ("One moment…" by default). Also *Start sharing as Covered*.
- **Frame colours** for Live, Frozen and Covered.
- **Scenes:** rename, reorder, remove.

They are kept in `%APPDATA%\Ruya\settings.json`, the same file as the [C# Ruya](https://github.com/aayoubi/ruya-csharp): you can switch between the two and keep your hotkeys, colours and scenes.

## Questions

**Can I minimize the "🟢 Ruya Sharing Window"?** No: meeting apps can't capture minimized windows. It parks itself just off-screen instead, where it is still captured live. **Show output** on the panel (or a click on the preview) brings it back on screen.

**An app's menus don't show up.** When you mirror an app, its menus and popups are separate windows and stay out. Mirror a region if you need them.

**A video shows up black.** DRM-protected video (streaming services in Edge, for example) can't be captured by any screen-sharing tool.

**I see a yellow border, or a mirror effect.** Some meeting apps draw their own border around a shared window. A mirror effect means the sharing window overlaps what it shows: Ruya warns you and offers to hide it.

**Something went wrong.** Ruya keeps logs in `%LOCALAPPDATA%\Ruya\logs`: attach the latest one when you report a problem.

**How do I uninstall it?** Quit Ruya, then delete `Ruya.exe`, `%LOCALAPPDATA%\Ruya` (logs) and `%APPDATA%\Ruya` (settings and scene thumbnails). Keep `%APPDATA%\Ruya` if you still use the C# Ruya: it shares the settings file.

## What's new in the Rust build

Everything in the [C# app](https://github.com/aayoubi/ruya-csharp), plus:

- reminders to share Ruya's window, and to mirror when Teams starts;
- a welcome tour, the badge's clock and a compact panel;
- scene thumbnails, and chips and scenes you reorder by dragging;
- a toast when the state changes, and notices with a button that fixes the problem;
- a menu to pick a screen, names for screen readers, and a "What your audience sees" caption on the sharing window that only you see.

Details in [CHANGELOG.md](CHANGELOG.md).

## License

[Apache License 2.0](LICENSE). Copies and modified versions must keep the copyright and the [NOTICE](NOTICE) file, which credits Ruya, and must say what they changed. The licence doesn't cover the name "Ruya" or its logo.

---

## Development

Ruya is built from **WSL** and cross-compiled for Windows with [cargo-xwin](https://github.com/rust-cross/cargo-xwin); the `.exe`s run through WSL interop. Setup: rustup (stable), `cargo install cargo-xwin`, clang, lld and llvm-rc, and WSL interop enabled. Build output goes to `~/.cache/rsruya-target`.

| Path | What |
|---|---|
| `crates/ruya-core` | Decisions: geometry, states, ink, scenes, tiling, settings (JSON compatible with C#). Pure Rust, tests on Linux. |
| `crates/ruya-session` | The sharing session as a state machine over a `Backend` trait. Pure Rust, tests on Linux. |
| `crates/ruya-win` | Windows platform layer: GPU, capture, output, overlays, hooks, windowing, tray. |
| `crates/ruya-app` | The app (`Ruya.exe`): gpui-kit panel, popups, pickers, settings, `--self-test`. |
| `crates/ruya-cli` | Headless sharing for development and tests. |
| `shaders/` | GPUI's D3D11 shaders, precompiled (see below). |
| `tools/` | GPUI shader compiler, settings fixture generator (C#), Windows test runner. |
| `docs/` | Analysis, feature inventory, port plan, spike results, QA checklist. |
| `site/` | The website, [ruya.aayo.dev](https://ruya.aayo.dev): static HTML and CSS, no build step. |

```
make build            # debug build (ARCH=arm64 for ARM64)
make run ARGS=--demo  # start Ruya; --demo leaves its UI visible to screen capture
make check            # fmt, clippy, tests and Ruya.exe --self-test: before each commit
make test             # Linux tests + Windows tests that need no desktop
make test-desktop     # tests that open windows on the desktop (no input)
make test-input       # tests that press keys, click and take focus: hands off the keyboard!
make ui-renders       # a PNG of every window and popup in light and dark, in dist/ui/
make share REGION=100,100,1280,720   # mirror a region headless; type live / freeze / cover / quit
make parity           # every ported C# test has a Rust test of the same name (needs a ruya-csharp clone; CSHARP=../guckloch by default)
make dist             # release zips for x64 and ARM64: dist/Ruya-VERSION-win-{x64,arm64}.zip
make site-serve       # preview the website on http://localhost:8080
make site-deploy      # publish the website to ruya.aayo.dev
```

**The website** is `site/`, served by the assets-only Cloudflare Worker `ruya` on [ruya.aayo.dev](https://ruya.aayo.dev) (and `ruya.apps-ecf.workers.dev`). Its config, custom domain included, is `cloudflare.config.ts`. `make site` copies `docs/images` into `site/img` (not committed), so the README and the site share one set of pictures; `make site-deploy` then runs `cf deploy site` with an authenticated [`cf` CLI](https://developers.cloudflare.com/cf/). Deploys are manual: pushing doesn't publish the site. `site/404.html` is served for any unknown path, so its links are root-absolute.

**Why `shaders/` is checked in:** GPUI compiles its Direct3D shaders with Windows' `fxc.exe` at build time. Cross-built from Linux, it can't: debug builds get empty shaders (no window can open) and release builds refuse to build. So `tools/gpui-shaders` compiles them once on Windows, and `.cargo/config.toml` points GPUI at the result. Run `make shaders` after upgrading GPUI.

The C# app ([aayoubi/ruya-csharp](https://github.com/aayoubi/ruya-csharp)) is the authority on behaviour: its specs, in `docs/superpowers/specs/`, are what this port follows.

**Releasing:** `make dist`, then go through `docs/qa-checklist.md` on x64 and ARM64. Each zip holds `Ruya.exe` (self-contained: the C runtime is linked statically), this README, LICENSE and NOTICE. Guidance for coding agents is in [AGENTS.md](AGENTS.md).

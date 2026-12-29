# AGENTS.md

Guidance for coding agents working on **Ruya (Rust)**: the Rust + gpui-kit port of the C# Ruya (`../guckloch`). Ruya is a Windows 11 tray app with a floating control panel. It mirrors a screen region, a window (cropped), a whole screen or 2–4 tiled windows into one shareable window, "🟢 Ruya Sharing Window". The audience view can be Live, Frozen or Covered, with drawing, zoom, spotlight, redaction and scenes.

The C# app is the authority on behaviour: its specs are in `../guckloch/docs/superpowers/specs/`, and its `AGENTS.md` invariants hold here too. This repo's docs:

- `docs/01-codebase-analysis.md`, `docs/02-feature-inventory.md` (feature ids such as C4, F3, I5): what the C# app does
- `docs/03-rust-port-plan.md`, `docs/spikes.md`: how the port works and why (Phase 0 spikes; their code was removed after M10 and is in git history)
- `docs/04-implementation-plan.md`: milestones M0–M10, with a status block per milestone
- `docs/qa-checklist.md`: the release checklist

## Commands

The repo lives on a Windows drive and is driven from **WSL**. It cross-compiles with **cargo-xwin** (`.cargo/config.toml` defaults to `x86_64-pc-windows-msvc`) and runs the `.exe`s through WSL interop. Build output: `~/.cache/rsruya-target`.

```sh
make build [ARCH=arm64]   # debug build
make dist                 # release zips for x64 and ARM64 in dist/
make check                # fmt check, clippy, tests, Ruya.exe --self-test: run before each commit
make test-desktop         # tests that open windows on the desktop (no input)
make test-input           # tests that inject input or take the foreground: the user's to run
make parity               # every ported C# test has a Rust test of the same name
make ui-renders           # PNGs of every surface in light and dark (dist/ui/): look at UI changes
make help
```

- One crate's Windows tests: `tools/wintest.sh -p ruya-win --test overlays`; desktop tests take `-- --ignored --test-threads=1 <filter>`.
- Format with `cargo fmt -p <crate>…` (or `make fmt`), never `cargo fmt --all`: `tools/` is not formatted.
- **Never run `make test-input`, `interactive::` tests or `Ruya.exe --self-test --input` yourself.** They press keys, click and take the foreground, which breaks whatever the user is typing. `make check` and `make test-desktop` are safe.
- **Never read or write the user's real `%APPDATA%\Ruya\settings.json` from tests or the self-test.** The C# app shares that file. The self-test uses a throwaway store.

## Architecture

| Crate | Rule |
|---|---|
| `crates/ruya-core` | Pure Rust, no Windows. All decision logic: geometry, `FrameSelector`, ink, scenes, tiling (`TileLayout`, `TileSet`, `TileStacking`, `Arrangement`), Follow me, settings (`SettingsStore`, JSON compatible with C#). Tests run on Linux. |
| `crates/ruya-session` | The sharing session as a state machine over a `Backend` trait (`Session`: start, switch target, single ⇄ tiled, states, overlays). `FakeBackend` tests run on Linux; `WinBackend` wires `ruya-win`. |
| `crates/ruya-win` | The Windows platform layer (windows 0.62): `Gpu` (D3D11/D2D), WGC capture, `RenderLoop`, tiling (`TileTarget`, `TileCompositor`, `TiledRenderLoop`), output window, `PreviewTap`, placeholders, overlays (frame and ink, on their own thread), hooks, hotkeys, windowing (enumerator, exclusion, tracker), tray. |
| `crates/ruya-app` | `Ruya.exe`: gpui-kit panel, strip, lists, pickers, popups, Settings, the `Ruya` model that owns the session, and `--self-test`. |
| `crates/ruya-cli` | Headless sharing for development (`make share`). |

## Invariants (beyond the C# ones)

- **Never block GPUI's UI thread on WinRT or on another thread's window.** Win32 calls that move or show windows go through `hwnd::outside_app` (they can re-enter GPUI's window procedure).
- **Place windows by their DWM frame bounds** (`DWMWA_EXTENDED_FRAME_BOUNDS`), not `GetWindowRect`.
- **Hidden windows don't render in GPUI**: keep a window shown (off-screen if need be) when its picture is needed.
- **The main thread has an 8 MiB stack** (`crates/ruya-app/build.rs`): GPUI's layout is deep in debug builds.
- **Every Ruya window is excluded from capture** by a process-wide net (`windowing::exclusion`), except the output window's class and the self-test's probe windows (`windowing::probe::CLASS`). `--demo` turns the net off.
- **GPUI's shaders are precompiled** in `shaders/`: run `make shaders` after a GPUI upgrade.
- **The release exe needs nothing installed**: the C runtime is linked statically (`.cargo/config.toml`). The icon and version resource come from `crates/ruya-app/build.rs` (`llvm-rc`); GPUI embeds the application manifest (Windows 10/11, per-monitor DPI v2).
- **Every control in the panel has an accessible name**: build them from `look.rs` (which sets the role, name and toggled state); the self-test reads them through UI Automation.
- **No network.** Nothing in Ruya opens a connection (I5). GPUI's HTTP client is its `NullHttpClient`; don't add one.

## Website

`site/` is the public website, [ruya.aayo.dev](https://ruya.aayo.dev): static HTML and CSS served by the assets-only Cloudflare Worker `ruya` (`cloudflare.config.ts`, which also declares the custom domain). No JavaScript and no build step.

- Preview with `make site-serve`; publish with `make site-deploy` (an authenticated `cf` CLI; find commands with `cf cli search`, never wrangler). Pushing does not deploy.
- Pictures come from `docs/images`, copied into `site/img` by `make site`; `site/img` is not committed. Change the pictures in `docs/images`.
- Keep the site's text in step with the README: features, shortcuts and requirements. Facts come from the README and the app, never from guesses.
- The C# repository is private: don't link to it from the site.

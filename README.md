# Ruya (Rust)

Ruya shares part of your screen in a meeting without the meeting app ever seeing the rest. It mirrors a region, a window or a screen into one window, "🟢 Ruya Sharing Window", which you share in Teams, Meet or Zoom. This is the Rust + gpui-kit port of the C# app; see `docs/` for the plan.

Windows 11 only. Built from WSL with cargo-xwin.

When mirroring starts, Ruya reminds you to share its window in Teams; when Teams starts, it suggests mirroring. Both are notifications you can turn off in Settings → General → Reminders.

## Layout

| Path | What |
|---|---|
| `crates/ruya-core` | Decisions: geometry, states, ink, scenes, settings. Pure Rust, tests on Linux. |
| `crates/ruya-session` | The sharing session as a state machine. Pure Rust, tests on Linux. |
| `crates/ruya-win` | Windows platform layer: GPU, capture, output, overlays, hooks, windowing, tray. |
| `crates/ruya-app` | The app (`Ruya.exe`): gpui-kit panel, popups, pickers, settings. |
| `crates/ruya-cli` | Headless sharing for development and tests. |
| `tools/` | GPUI shader compiler, settings fixture generator (C#), Windows test runner. |
| `docs/` | Analysis, feature inventory, plans, spike results. |

## Commands

```
make build            # debug build (ARCH=arm64 for ARM64)
make dist             # release zips for x64 and ARM64: dist/Ruya-VERSION-win-{x64,arm64}.zip
make run ARGS=--demo  # start Ruya; --demo leaves its UI visible to screen capture
make test             # Linux tests + Windows tests that need no desktop
make test-desktop     # tests that open windows on the desktop (no input)
make test-input       # tests that press keys/click/take focus (incl. Ruya --self-test --input): hands off!
make check            # fmt, clippy, tests, and Ruya.exe --self-test
make ui-renders       # a PNG of every window and popup in light and dark, in dist/ui/
make share REGION=100,100,1280,720   # share a region headless, then share "🟢 Ruya Sharing Window" in
                                     # your meeting app; type live / freeze / cover / quit
make parity           # every ported C# test has a Rust test of the same name
```

Setup: rustup (stable), `cargo install cargo-xwin`, clang/lld/llvm-rc, and WSL interop enabled. Build output goes to `~/.cache/rsruya-target`.

## Release

`make dist`, then go through `docs/qa-checklist.md` on x64 and ARM64. Each zip holds `Ruya.exe` (self-contained: no installer, no runtime) and this README. Changes are listed in `CHANGELOG.md`; guidance for coding agents is in `AGENTS.md`.

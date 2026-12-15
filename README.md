# Ruya (Rust)

Ruya shares part of your screen in a meeting without the meeting app ever seeing the rest. It renders a region, a window or a screen into one window, "Sharing Region", which you share in Teams, Meet or Zoom. This is the Rust + gpui-kit port of the C# app; see `docs/` for the plan.

Windows 11 only. Built from WSL with cargo-xwin.

## Layout

| Path | What |
|---|---|
| `crates/ruya-core` | Decisions: geometry, states, ink, scenes, settings. Pure Rust, tests on Linux. |
| `crates/ruya-session` | The sharing session as a state machine. Pure Rust, tests on Linux. |
| `crates/ruya-win` | Windows platform layer: GPU, capture, output, overlays, hooks, windowing, tray. |
| `crates/ruya-app` | The app (`Ruya.exe`): gpui-kit panel, popups, pickers, settings. |
| `crates/ruya-cli` | Headless sharing for development and tests. |
| `spikes/` | Phase 0 experiments (reference until the port ships). |
| `tools/` | GPUI shader compiler, settings fixture generator (C#), Windows test runner. |
| `docs/` | Analysis, feature inventory, plans, spike results. |

## Commands

```
make build            # debug build (ARCH=arm64 for ARM64)
make run ARGS=--demo  # start Ruya; --demo leaves its UI visible to screen capture
make test             # Linux tests + Windows tests that need no desktop
make test-desktop     # tests that open windows or inject input (not while typing!)
make check            # fmt, clippy, tests, and Ruya.exe --self-test
```

Setup: rustup (stable), `cargo install cargo-xwin`, clang/lld, and WSL interop enabled. Build output goes to `~/.cache/rsruya-target`.

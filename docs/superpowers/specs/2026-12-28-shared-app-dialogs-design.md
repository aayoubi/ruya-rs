# Shared app's dialogs reach the audience

**Status:** short design (small change), 2026-12-28.

**Intent.** When the presenter shares one window and the app opens a modal dialog (Save as, a confirmation, a
settings box), the dialog is a separate top-level window, so a window capture leaves it out and the audience
doesn't see what the presenter is doing.

**Approaches.**
- **Capture secondary windows (chosen).** Windows 11 24H2 added `GraphicsCaptureSession.IncludeSecondaryWindows`:
  the window capture then includes the window's dialogs, menus and popups. One call next to
  `SetIsCursorCaptureEnabled` in `crates/ruya-win/src/capture/wgc.rs`, only for window items, ignored (logged
  once) where the API isn't there.
- Composite the dialog as an extra "arranged" layer over the window: works on older builds and past the window's
  edges, but much more work. Kept for later if the limits below matter in practice.

**Limits to check on the machine.** Before 24H2 nothing changes. A dialog that extends past the window, or past the
crop, is likely clipped to the shared window's bounds.

**Scope.** Window shares and tiled tiles (both use window capture). Region and screen shares already see dialogs.

**Tests.** A desktop test (no input): a probe window plus an owned probe dialog over it; the shared output shows
the dialog's pixels on 24H2+, and is skipped with a note on older builds.

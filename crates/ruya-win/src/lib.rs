//! Ruya's Windows platform layer (C#: `Ruya.Windows`, plus the overlays and pickers' Win32 parts).
//!
//! No UI toolkit here: windows from gpui-kit are handed in as `HWND`s. Threading rules are in
//! `docs/04-implementation-plan.md` §2.3–2.4.

#![cfg(windows)]

pub mod capture;
pub mod graphics;
pub mod input;
pub mod output;
pub mod overlay;
pub mod platform;
pub mod shell;
pub mod windowing;

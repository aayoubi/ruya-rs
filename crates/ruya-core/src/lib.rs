//! Ruya's decisions, free of Windows and of any UI toolkit (C#: `Ruya.Core`).
//!
//! Everything here builds and tests on Linux. Geometry is in physical pixels.

#![forbid(unsafe_code)]

pub mod effects;
pub mod geometry;
pub mod ink;
pub mod input;
pub mod presentation;
pub mod scenes;
pub mod settings;
pub mod shell;
pub mod theme;
pub mod tips;
pub mod window;

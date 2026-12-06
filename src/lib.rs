//! winmgr: a small tiling window manager for Windows 11 with per-monitor
//! layers, a top bar, and pinned-app routing.

mod app;
mod autostart;
mod bar;
mod classify;
mod color;
mod config;
mod draw;
mod geometry;
mod highlight;
mod keys;
mod logging;
mod pinned;
mod platform;
mod taskbar;
mod tray;
mod tree;
mod usage;
mod wm;
#[cfg(test)]
mod wm_tests;

// Re-export types for convenience across the crate
pub use crate::color::Rgba;
pub use crate::draw::Canvas;
pub use crate::usage::UsageData;

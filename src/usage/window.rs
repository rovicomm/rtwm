//! Desktop window display for the Claude Usage Meter.
//!
//! Creates a centered floating window that shows the usage meter canvas.
//!
//! **DEPRECATED**: This module is now deprecated. The usage meter has been
//! integrated directly into the top bar in `src/bar.rs`. This code exists
//! for backwards compatibility but should not be used in new implementations.
//!
//! Note: Full implementation requires proper Windows GDI types which need
//! additional feature flags. This is a placeholder structure.

use crate::config::Usage;
use crate::draw::Canvas;
use crate::usage::render::draw_usage_meter;
use crate::usage::render::UsageMeterConfig;
use crate::usage::UsageData;

/// Desktop window for the usage meter display.
#[deprecated(
    since = "0.2.0",
    note = "Usage meter has been integrated into the top bar. See src/bar.rs"
)]
pub struct UsageWindow {
    pub canvas: Canvas,
    width: i32,
    height: i32,
}

impl UsageWindow {
    /// Create a new usage meter window centered on screen.
    #[deprecated(
        since = "0.2.0",
        note = "Usage meter has been integrated into the top bar. See src/bar.rs"
    )]
    pub fn create(cfg: &Usage) -> Option<Self> {
        let (width, height) = (cfg.window_size, cfg.window_size);

        Some(Self {
            canvas: Canvas::new(width, height),
            width,
            height,
        })
    }

    /// Update the window display with new usage data.
    #[deprecated(
        since = "0.2.0",
        note = "Usage meter has been integrated into the top bar. See src/bar.rs"
    )]
    pub fn update(&mut self, usage: &UsageData) {
        let show_fire = false; // Would need access to config for proper check

        draw_usage_meter(
            &mut self.canvas,
            usage.five_pct,
            &usage.format_reset_short(chrono::Utc::now()),
            usage.week_pct,
            &usage.format_reset_short(chrono::Utc::now()),
            show_fire,
            UsageMeterConfig::default(),
        );
    }

    /// Get the canvas for rendering.
    #[deprecated(
        since = "0.2.0",
        note = "Usage meter has been integrated into the top bar. See src/bar.rs"
    )]
    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    /// Get the canvas mutably.
    #[deprecated(
        since = "0.2.0",
        note = "Usage meter has been integrated into the top bar. See src/bar.rs"
    )]
    pub fn canvas_mut(&mut self) -> &mut Canvas {
        &mut self.canvas
    }

    /// Get window dimensions.
    #[deprecated(
        since = "0.2.0",
        note = "Usage meter has been integrated into the top bar. See src/bar.rs"
    )]
    pub fn dimensions(&self) -> (i32, i32) {
        (self.width, self.height)
    }
}

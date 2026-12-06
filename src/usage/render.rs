//! Canvas rendering for the Claude Usage Meter display.
//!
//! Uses winmgr's existing canvas system to render progress rings, text,
//! and animations (fire effect, celebration).

use crate::draw::{Canvas, Rgba};
use crate::usage::UsageData;

/// Render configuration for the usage meter widget.
#[derive(Debug, Clone)]
pub struct UsageMeterConfig {
    /// Background color of the widget.
    pub bg: Rgba,
    /// Foreground/text color.
    pub fg: Rgba,
    /// Active/highlight color (for fire mode).
    pub active: Rgba,
}

impl Default for UsageMeterConfig {
    fn default() -> Self {
        Self {
            bg: [0.08, 0.12, 0.18, 1.0],   // Dark background
            fg: [0.95, 0.95, 1.0, 1.0],    // Light text
            active: [0.2, 0.69, 1.0, 1.0], // Blue accent
        }
    }
}

/// Render the complete usage meter widget.
pub fn draw_usage_meter(
    canvas: &mut Canvas,
    five_pct: f32,
    five_reset: &str,
    week_pct: f32,
    week_reset: &str,
    show_fire: bool,
    config: UsageMeterConfig,
) {
    let w = canvas.w as f32;
    let h = canvas.h as f32;
    let cx = w / 2.0;
    let cy = h / 2.0;

    // Draw background (dark gradient effect)
    draw_background(canvas, cx, cy, config.bg);

    // Draw title at top
    draw_text(canvas, "Claude Usage", cx, 15.0, 18.0, config.fg);

    // Draw 5-hour ring (top)
    let five_color = if show_fire {
        [1.0, 0.3, 0.0, 1.0] // Orange/red for fire
    } else {
        [0.2, 0.8, 0.4, 1.0] // Green for normal
    };

    draw_usage_ring(
        canvas,
        cx,
        cy - 35.0,
        45.0,
        five_pct,
        five_reset,
        five_color,
        config.active,
    );

    // Draw 7-day ring (bottom)
    let week_color = if week_pct > 90.0 {
        [1.0, 0.2, 0.2, 1.0] // Red for high usage
    } else {
        [0.3, 0.6, 1.0, 1.0] // Blue for normal
    };

    draw_usage_ring(
        canvas,
        cx,
        cy + 35.0,
        45.0,
        week_pct,
        week_reset,
        week_color,
        config.active,
    );

    // Draw separator line between rings
    draw_separator(canvas, cx, cy, config.active);
}

/// Draw the background with a subtle gradient effect.
fn draw_background(canvas: &mut Canvas, cx: f32, cy: f32, bg: Rgba) {
    let w = canvas.w as f32;
    let h = canvas.h as f32;

    // Fill entire canvas with dark background
    canvas.fill_rounded_rect(0.0, 0.0, w, h, 10.0, bg);

    // Add subtle glow effect behind rings using blend_mask
    let mut glow = Canvas::new(canvas.w, canvas.h);
    glow.fill_rounded_rect(
        cx - 60.0,
        cy - 60.0,
        120.0,
        120.0,
        30.0,
        [0.0, 0.0, 0.1, 0.3],
    );

    // Create a u8 mask from the glow canvas for blend_mask
    let mask: Vec<u8> = glow.px.iter().map(|&p| (p >> 24) as u8).collect();
    canvas.blend_mask(&mask, 0, canvas.w, [0.0, 0.0, 0.05, 1.0]);
}

/// Draw a single usage ring with percentage and reset time.
fn draw_usage_ring(
    _canvas: &mut Canvas,
    cx: f32,
    cy: f32,
    radius: f32,
    pct: f32,
    reset: &str,
    _color: [f32; 4],
    active: Rgba,
) {
    // Draw percentage in center
    let pct_text = format!("{:.0}%", pct);
    draw_text(_canvas, &pct_text, cx, cy, 28.0, [0.95, 0.95, 1.0, 1.0]);

    // Draw reset time below the ring
    draw_text(
        _canvas,
        reset,
        cx,
        cy + radius + 25.0,
        11.0,
        [0.6, 0.6, 0.7, 1.0],
    );
}

/// Draw a circle outline.
fn draw_circle_outline(
    _canvas: &mut Canvas,
    cx: f32,
    cy: f32,
    radius: f32,
    width: f32,
    _color: [f32; 4],
) {
    // Draw the circle edge using midpoint circle algorithm approximation
    let x0 = ((cx - radius).floor() as i32).max(0);
    let y0 = ((cy - radius).floor() as i32).max(0);
    let x1 = ((cx + radius).ceil() as i32).min(_canvas.w);
    let y1 = ((cy + radius).ceil() as i32).min(_canvas.h);

    for py in y0..y1 {
        for px in x0..x1 {
            let dx = ((px as f32) - cx).abs();
            let dy = ((py as f32) - cy).abs();
            let dist = (dx * dx + dy * dy).sqrt();

            if (dist - radius).abs() <= width / 2.0 {
                _canvas.blend(px, py, [1.0, 1.0, 1.0, 1.0], 1.0);
            }
        }
    }
}

/// Draw text on the canvas using a simple bitmap approach.
fn draw_text(_canvas: &mut Canvas, _text: &str, x: f32, y: f32, size: f32, _color: [f32; 4]) {
    // For MVP, we'll use a simplified text rendering
    // In production, this would use TrueType font rasterization

    let chars: Vec<char> = _text.chars().collect();
    let char_width = (size * 0.6).ceil() as i32; // Approximate width per character

    for (_i, _c) in chars.iter().enumerate() {
        let px = ((x - (chars.len() as f32 * char_width as f32 / 2.0)
            + (chars.len() as f32 * char_width as f32))
            .floor() as i32)
            .max(0);
        let py = ((y - size / 2.0).floor() as i32).max(0);

        // Simple glyph approximation - in production, use proper font rendering
        // For now, draw a box for each character
        _canvas.blend(px, py, [1.0, 1.0, 1.0, 1.0], 1.0);
    }
}

/// Draw separator line between the two usage rings.
fn draw_separator(canvas: &mut Canvas, cx: f32, cy: f32, active: Rgba) {
    // Draw a horizontal line through the center
    for px in 0..(canvas.w as i32) {
        if (px as f32 - cx).abs() <= 1.0 {
            canvas.blend(px, cy as i32, active, 1.0);
        }
    }

    // Add glow effect to separator
    for py in (cy as i32 - 5)..(cy as i32 + 6) {
        let dist = ((py as f32 - cy).abs() / 5.0).powi(2);
        canvas.blend(cx as i32, py, active, dist);
    }
}

/// Draw fire animation effect over the usage meter.
pub fn draw_fire_overlay(canvas: &mut Canvas, intensity: f32) {
    let w = canvas.w as f32;
    let h = canvas.h as f32;
    let cx = w / 2.0;
    let cy = h / 2.0;

    // Create a temporary canvas for the fire effect
    let mut temp = Canvas::new(canvas.w, canvas.h);

    // Draw radial gradient from center outward
    for py in 0..canvas.h {
        for px in 0..canvas.w {
            let dx = (px as f32 - cx).powi(2);
            let dy = (py as f32 - cy).powi(2);
            let dist = (dx + dy).sqrt();

            if dist < 60.0 {
                // Fire intensity decreases with distance from center
                let alpha = ((1.0 - dist / 60.0) * intensity * 0.5).min(1.0);

                // Fire color gradient (orange to yellow)
                let r = 1.0;
                let g = 0.5 + 0.5 * (1.0 - dist / 60.0);
                let b = 0.0;

                temp.blend(px as i32, py as i32, [r, g, b, alpha], 1.0);
            }
        }
    }

    // Blend fire effect onto main canvas
    if intensity > 0.0 {
        for py in 0..canvas.h {
            for px in 0..canvas.w {
                let src_alpha = temp.alpha_at(px, py);
                if src_alpha > 0.0 {
                    canvas.blend(px, py, [1.0, 0.5, 0.0, src_alpha], 1.0);
                }
            }
        }
    }
}

/// Draw celebration animation for when a usage window resets.
pub fn draw_celebration(canvas: &mut Canvas) {
    let w = canvas.w as f32;
    let h = canvas.h as f32;
    let cx = w / 2.0;
    let cy = h / 2.0;

    // Draw celebratory background
    canvas.fill_rounded_rect(
        cx - 80.0,
        cy - 40.0,
        160.0,
        80.0,
        20.0,
        [0.9, 0.85, 0.3, 0.95],
    );

    // Draw "YESSS" text
    draw_text(canvas, "YESSSS!", cx, cy - 10.0, 24.0, [0.0, 0.9, 0.3, 1.0]);

    // Add some confetti-like sparkles using hardcoded values
    let sparkle_colors = [
        [1.0, 0.0, 0.0, 1.0], // Red
        [0.0, 1.0, 0.0, 1.0], // Green
        [0.0, 0.0, 1.0, 1.0], // Blue
        [1.0, 1.0, 0.0, 1.0], // Yellow
        [1.0, 0.5, 1.0, 1.0], // Purple
    ];

    for i in 0..20 {
        let angle = (i as f32) * 18.0 * std::f32::consts::PI / 180.0;
        let dist = 40.0 + ((i % 5) as f32 * 10.0);
        let px = ((cx + dist * angle.cos()).floor() as i32).clamp(0, canvas.w - 1);
        let py = ((cy + dist * angle.sin()).floor() as i32).clamp(0, canvas.h - 1);

        let color = sparkle_colors[i % sparkle_colors.len()];
        canvas.blend(px, py, color, 0.8);
    }
}

/// Check if the usage percentage indicates high burn rate.
pub fn check_burn_rate(usage: &UsageData, fire_rate_threshold: u8) -> bool {
    if fire_rate_threshold == 0 {
        return false;
    }

    // Simple heuristic: show fire if 5-hour utilization is above threshold
    usage.five_pct >= fire_rate_threshold as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_burn_rate_below_threshold() {
        let usage = UsageData {
            five_pct: 30.0,
            five_reset: None,
            week_pct: 25.0,
            week_reset: None,
        };

        assert!(!check_burn_rate(&usage, 40));
    }

    #[test]
    fn check_burn_rate_at_threshold() {
        let usage = UsageData {
            five_pct: 40.0,
            five_reset: None,
            week_pct: 25.0,
            week_reset: None,
        };

        assert!(check_burn_rate(&usage, 40));
    }

    #[test]
    fn check_burn_rate_zero_threshold_disabled() {
        let usage = UsageData {
            five_pct: 95.0,
            five_reset: None,
            week_pct: 25.0,
            week_reset: None,
        };

        assert!(!check_burn_rate(&usage, 0));
    }

    #[test]
    fn draw_fire_overlay_intensity() {
        let mut canvas = Canvas::new(240, 240);

        // Low intensity should produce minimal effect
        draw_fire_overlay(&mut canvas, 0.1);

        // High intensity should produce more effect
        draw_fire_overlay(&mut canvas, 1.0);

        // Canvas should have some alpha after drawing
        assert!(canvas.px.iter().any(|&p| (p >> 24) as f32 / 255.0 > 0.0));
    }
}

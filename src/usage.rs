//! Usage meter core logic: fetching, parsing, and storing Claude API usage data.
//!
//! This module integrates with GeekMagic's usage meter functionality to display
//! real-time Claude API usage statistics (5-hour session and 7-day weekly limits).

pub mod auth;
pub mod fetch;
pub mod render;
pub mod window;

// Re-export Rgba from draw module - single source of truth
pub use crate::draw::Rgba;

use chrono::{DateTime, Utc};
use serde::Deserialize;

/// Raw response from Anthropic's OAuth usage endpoint.
#[derive(Debug, Deserialize)]
pub struct RawUsage {
    five_hour: Option<FiveHour>,
    seven_day: Option<SevenDay>,
}

#[derive(Debug, Deserialize)]
pub struct FiveHour {
    utilization: Option<f64>,
    resets_at: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SevenDay {
    utilization: Option<f64>,
    resets_at: Option<String>,
}

/// Processed usage data for display.
#[derive(Debug, Clone)]
pub struct UsageData {
    /// 5-hour session percentage (0-100).
    pub five_pct: f32,
    /// When the 5-hour window resets.
    pub five_reset: Option<DateTime<Utc>>,
    /// 7-day weekly percentage (0-100).
    pub week_pct: f32,
    /// When the 7-day window resets.
    pub week_reset: Option<DateTime<Utc>>,
}

impl UsageData {
    /// Format reset time for display in user-friendly format.
    pub fn format_reset(&self, now: DateTime<Utc>) -> String {
        match self.five_reset {
            None => "unknown".to_string(),
            Some(reset) => {
                let secs = (reset - now).num_seconds();
                if secs <= 0 {
                    "soon".to_string()
                } else if secs < 3600 {
                    // Less than 1 hour: show minutes
                    let mins = secs / 60;
                    let secs_rem = secs % 60;
                    format!("in {}m {}s", mins, secs_rem)
                } else if secs < 86400 {
                    // Less than 1 day: show hours and minutes
                    let hours = secs / 3600;
                    let mins = (secs % 3600) / 60;
                    format!("in {}h {}m", hours, mins)
                } else {
                    // More than a day: show full datetime
                    reset.format("%a %d %b %H:%M").to_string()
                }
            }
        }
    }

    /// Format reset time for short display (just the minutes).
    pub fn format_reset_short(&self, now: DateTime<Utc>) -> String {
        match self.five_reset {
            None => "??".to_string(),
            Some(reset) => {
                let secs = (reset - now).num_seconds();
                if secs <= 0 {
                    "done".to_string()
                } else if secs < 3600 {
                    format!("{}m", secs / 60 + if secs % 60 == 0 { 0 } else { 1 })
                } else {
                    let hours = secs / 3600;
                    let mins = (secs % 3600) / 60;
                    format!("{}h {}m", hours, mins)
                }
            }
        }
    }
}

/// Authentication state for display.
#[derive(Debug, Clone)]
pub struct AuthState {
    /// Path to credentials file.
    pub credentials_path: String,
    /// Source of the token (cached, OAuth, etc.).
    pub source: String,
    /// Seconds until expiration, or None if not tracked.
    pub expires_in: Option<u64>,
}

/// Errors that can occur when fetching usage data.
#[derive(Debug)]
pub enum UsageError {
    /// Not authenticated with Claude Code (no credentials file).
    NotAuthenticated,
    /// Authentication failed for some reason.
    AuthFailed(String),
    /// Rate limited by the API. Contains retry-after seconds.
    RateLimited(u64),
    /// Network error.
    Network(std::io::Error),
    /// API returned an unexpected error.
    ApiError(String),
}

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UsageError::NotAuthenticated => write!(
                f,
                "Not authenticated with Claude Code. Run 'claude' once to authenticate."
            ),
            UsageError::AuthFailed(msg) => write!(f, "Authentication failed: {}", msg),
            UsageError::RateLimited(secs) => write!(f, "Rate limited. Retry after {}s", secs),
            UsageError::Network(err) => write!(f, "Network error: {}", err),
            UsageError::ApiError(msg) => write!(f, "API error: {}", msg),
        }
    }
}

impl std::error::Error for UsageError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_reset_short_less_than_minute() {
        let now = chrono::Utc::now();
        let one_min_away = now + chrono::Duration::minutes(1);

        // Create a UsageData with a reset time 59 seconds away
        let data = UsageData {
            five_pct: 50.0,
            five_reset: Some(one_min_away),
            week_pct: 25.0,
            week_reset: None,
        };

        let result = data.format_reset_short(now);
        // Should show "in 1m" or similar format for less than an hour
        assert!(result.contains("1m") || result.starts_with("in 1"));
    }

    #[test]
    fn format_reset_short_more_than_hour() {
        let now = chrono::Utc::now();
        let two_hours_away = now + chrono::Duration::hours(2);

        let data = UsageData {
            five_pct: 50.0,
            five_reset: Some(two_hours_away),
            week_pct: 25.0,
            week_reset: None,
        };

        let result = data.format_reset_short(now);
        assert!(result.starts_with("2h"));
    }

    #[test]
    fn format_reset_none() {
        let now = chrono::Utc::now();

        let data = UsageData {
            five_pct: 50.0,
            five_reset: None,
            week_pct: 25.0,
            week_reset: None,
        };

        assert_eq!(data.format_reset_short(now), "??");
    }

    #[test]
    fn usage_error_display() {
        assert_eq!(
            UsageError::NotAuthenticated.to_string(),
            "Not authenticated with Claude Code. Run 'claude' once to authenticate."
        );

        assert_eq!(
            UsageError::RateLimited(30).to_string(),
            "Rate limited. Retry after 30s"
        );
    }
}

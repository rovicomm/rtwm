//! Fetcher module for making HTTP requests to the Anthropic usage API.
//!
//! Handles rate limiting, authentication, and response parsing.

use crate::usage::{FiveHour, RawUsage, SevenDay, UsageData, UsageError};

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const BETA_HEADER: &str = "oauth-2025-04-20";

/// HTTP client for fetching usage data.
pub struct Fetcher {
    token: String,
}

impl Fetcher {
    /// Create a new fetcher with valid authentication.
    pub fn new() -> Result<Self, UsageError> {
        let token = crate::usage::auth::ensure_authenticated()?;
        Ok(Self { token })
    }

    /// Fetch usage data from Anthropic API.
    pub fn fetch(&self) -> Result<UsageData, UsageError> {
        // For MVP, we'll use a simple HTTP client approach.
        // The full WinHTTP implementation can be added later.
        // This is a placeholder that will panic until proper HTTP support is added.

        // TODO: Implement proper HTTP request using reqwest or similar crate
        // For now, return an error to indicate this needs implementation

        Err(UsageError::Network(std::io::Error::new(
            std::io::ErrorKind::Other,
            "HTTP client not yet implemented. Usage meter fetch requires external HTTP support.",
        )))
    }

    /// Check if burn rate exceeds threshold (for fire animation).
    pub fn check_burn_rate(&self, usage: &UsageData, _window_seconds: u64) -> bool {
        // Simplified: just check if 5-hour utilization is high (>80%)
        // A proper implementation would track usage over the window period
        usage.five_pct > 80.0
    }
}

/// Parse raw API response into UsageData.
fn parse_usage(raw: RawUsage) -> Result<UsageData, UsageError> {
    let five = raw.five_hour.map_or_else(
        || FiveHour {
            utilization: Some(0.0),
            resets_at: None,
        },
        |f| f,
    );

    let week = raw.seven_day.map_or_else(
        || SevenDay {
            utilization: Some(0.0),
            resets_at: None,
        },
        |s| s,
    );

    Ok(UsageData {
        five_pct: five.utilization.unwrap_or(0.0) as f32,
        five_reset: parse_reset_time(five.resets_at)?,
        week_pct: week.utilization.unwrap_or(0.0) as f32,
        week_reset: parse_reset_time(week.resets_at)?,
    })
}

/// Parse ISO 8601 datetime string to DateTime<Utc>.
fn parse_reset_time(
    reset_str: Option<String>,
) -> Result<Option<chrono::DateTime<chrono::Utc>>, UsageError> {
    reset_str.map_or_else(
        || Ok(None),
        |s| {
            // Try RFC 3339 format first (ISO 8601)
            chrono::DateTime::parse_from_rfc3339(&s)
                .map(|dt| Some(dt.with_timezone(&chrono::Utc)))
                .map_err(|_| UsageError::ApiError("Invalid reset time format".to_string()))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_usage_empty_response() {
        let raw = RawUsage {
            five_hour: None,
            seven_day: None,
        };
        let usage = parse_usage(raw).unwrap();
        assert_eq!(usage.five_pct, 0.0);
        assert_eq!(usage.week_pct, 0.0);
    }

    #[test]
    fn parse_usage_with_values() {
        let raw = RawUsage {
            five_hour: Some(FiveHour {
                utilization: Some(50.5),
                resets_at: None,
            }),
            seven_day: Some(SevenDay {
                utilization: Some(25.3),
                resets_at: None,
            }),
        };
        let usage = parse_usage(raw).unwrap();
        assert!((usage.five_pct - 50.5).abs() < 0.01);
        assert!((usage.week_pct - 25.3).abs() < 0.01);
    }

    #[test]
    fn parse_reset_time_none() {
        let result = parse_reset_time(None).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn parse_reset_time_invalid() {
        let result = parse_reset_time(Some("invalid".to_string()));
        assert!(result.is_err());
    }
}

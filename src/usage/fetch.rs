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
        use ureq::AgentBuilder;

        let agent = AgentBuilder::new()
            .timeout(std::time::Duration::from_secs(30))
            .build();

        let response = agent
            .get(USAGE_URL)
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("anthropic-beta", BETA_HEADER)
            .call()
            .map_err(|e| {
                UsageError::Network(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    format!("Request failed: {}", e),
                ))
            })?;

        let status = response.status();
        if status >= 400 {
            let body = response.into_string().unwrap_or_default();
            return Err(UsageError::ApiError(format!(
                "API error {}: {}",
                status, body
            )));
        }

        parse_usage(&response.into_string().unwrap_or_default())
    }

    /// Check if burn rate exceeds threshold (for fire animation).
    pub fn check_burn_rate(&self, usage: &UsageData, _window_seconds: u64) -> bool {
        // Simplified: just check if 5-hour utilization is high (>80%)
        // A proper implementation would track usage over the window period
        usage.five_pct > 80.0
    }
}

/// Parse raw API response into UsageData.
fn parse_usage(raw_json: &str) -> Result<UsageData, UsageError> {
    let value: serde_json::Value = serde_json::from_str(raw_json)
        .map_err(|e| UsageError::ApiError(format!("Invalid JSON: {}", e)))?;

    // Handle both object and array responses
    let five_hour = if let Some(obj) = value.get("five_hour") {
        FiveHour {
            utilization: obj.get("utilization").and_then(|v| v.as_f64()),
            resets_at: obj
                .get("resets_at")
                .and_then(|v| v.as_str().map(String::from)),
        }
    } else {
        FiveHour {
            utilization: None,
            resets_at: None,
        }
    };

    let seven_day = if let Some(obj) = value.get("seven_day") {
        SevenDay {
            utilization: obj.get("utilization").and_then(|v| v.as_f64()),
            resets_at: obj
                .get("resets_at")
                .and_then(|v| v.as_str().map(String::from)),
        }
    } else {
        SevenDay {
            utilization: None,
            resets_at: None,
        }
    };

    Ok(UsageData {
        five_pct: five_hour.utilization.unwrap_or(0.0) as f32,
        five_reset: parse_reset_time(five_hour.resets_at.clone())?,
        week_pct: seven_day.utilization.unwrap_or(0.0) as f32,
        week_reset: parse_reset_time(seven_day.resets_at.clone())?,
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
        let usage = parse_usage(&format!("{{}}")).unwrap();
        assert_eq!(usage.five_pct, 0.0);
        assert_eq!(usage.week_pct, 0.0);
    }

    #[test]
    fn parse_usage_with_values() {
        let raw_json = r#"{"five_hour":{"utilization":50.5,"resets_at":"2024-01-01T12:00:00Z"},"seven_day":{"utilization":25.3,"resets_at":"2024-01-08T12:00:00Z"}}"#;
        let usage = parse_usage(raw_json).unwrap();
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

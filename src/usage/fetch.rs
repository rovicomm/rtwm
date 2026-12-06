//! The one HTTPS request the usage meter makes.

use std::time::Duration;

use crate::usage::{UsageData, UsageError};

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const BETA_HEADER: &str = "oauth-2025-04-20";
const TIMEOUT: Duration = Duration::from_secs(10);
/// Wait this long after a 429 that does not say how long to wait.
const DEFAULT_RETRY_SECS: u64 = 300;

/// Ask for the account's usage. Blocks for up to `TIMEOUT`.
pub fn fetch(token: &str) -> Result<UsageData, UsageError> {
    let agent = ureq::AgentBuilder::new().timeout(TIMEOUT).build();
    let answer = agent
        .get(USAGE_URL)
        .set("Authorization", &format!("Bearer {token}"))
        .set("anthropic-beta", BETA_HEADER)
        .call();
    match answer {
        Ok(response) => {
            let body = response
                .into_string()
                .map_err(|e| UsageError::Network(e.to_string()))?;
            UsageData::parse(&body)
        }
        // ureq reports every status of 400 and above as an error.
        Err(ureq::Error::Status(code, response)) => {
            Err(status_error(code, response.header("retry-after")))
        }
        Err(e) => Err(UsageError::Network(e.to_string())),
    }
}

fn status_error(code: u16, retry_after: Option<&str>) -> UsageError {
    match code {
        401 | 403 => UsageError::Auth(format!(
            "the server refused the token (HTTP {code}); run `claude` once to renew it"
        )),
        429 => UsageError::RateLimited(
            retry_after
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(DEFAULT_RETRY_SECS),
        ),
        _ => UsageError::Api(format!("HTTP {code}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_map_to_what_the_user_can_do_about_them() {
        assert!(matches!(status_error(401, None), UsageError::Auth(_)));
        assert!(matches!(status_error(403, None), UsageError::Auth(_)));
        assert_eq!(status_error(429, Some(" 42 ")), UsageError::RateLimited(42));
        assert_eq!(
            status_error(429, None),
            UsageError::RateLimited(DEFAULT_RETRY_SECS)
        );
        assert_eq!(
            status_error(429, Some("Wed, 21 Oct 2026 07:28:00 GMT")),
            UsageError::RateLimited(DEFAULT_RETRY_SECS)
        );
        assert_eq!(status_error(500, None), UsageError::Api("HTTP 500".into()));
    }
}

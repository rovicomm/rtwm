//! Claude usage meter: how much of the 5-hour and 7-day limits is used.
//!
//! The figures come from the endpoint Claude Code itself asks, with the
//! sign-in token Claude Code keeps on disk (`auth.rs`). That endpoint is not a
//! documented API, so everything here fails soft: an error only changes what
//! the bar shows.

pub mod auth;
pub mod fetch;

use chrono::{DateTime, Utc};
use serde::Deserialize;

/// The server's answer. Fields are read leniently so that a change in one of
/// them does not lose the others.
#[derive(Debug, Deserialize)]
struct RawUsage {
    five_hour: Option<RawWindow>,
    seven_day: Option<RawWindow>,
}

#[derive(Debug, Deserialize)]
struct RawWindow {
    utilization: Option<serde_json::Value>,
    resets_at: Option<serde_json::Value>,
}

impl RawWindow {
    fn percent(&self) -> f32 {
        self.utilization
            .as_ref()
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as f32
    }

    fn reset(&self) -> Option<DateTime<Utc>> {
        let text = self.resets_at.as_ref()?.as_str()?;
        DateTime::parse_from_rfc3339(text)
            .ok()
            .map(|t| t.with_timezone(&Utc))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageData {
    /// Share of the 5-hour limit used, 0..100.
    pub five_pct: f32,
    pub five_reset: Option<DateTime<Utc>>,
    /// Share of the 7-day limit used, 0..100.
    pub week_pct: f32,
    pub week_reset: Option<DateTime<Utc>>,
}

impl UsageData {
    pub fn parse(body: &str) -> Result<UsageData, UsageError> {
        let raw: RawUsage = serde_json::from_str(body)
            .map_err(|e| UsageError::Api(format!("unexpected answer: {e}")))?;
        if raw.five_hour.is_none() && raw.seven_day.is_none() {
            return Err(UsageError::Api("the answer holds no usage figures".into()));
        }
        let (five_pct, five_reset) = raw
            .five_hour
            .map_or((0.0, None), |w| (w.percent(), w.reset()));
        let (week_pct, week_reset) = raw
            .seven_day
            .map_or((0.0, None), |w| (w.percent(), w.reset()));
        Ok(UsageData {
            five_pct,
            five_reset,
            week_pct,
            week_reset,
        })
    }
}

/// How long until a limit resets, for people: "42m", "3h 5m", "2d 4h".
pub fn format_reset(reset: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String {
    let Some(reset) = reset else {
        return "unknown".into();
    };
    let secs = (reset - now).num_seconds();
    if secs <= 0 {
        return "now".into();
    }
    // Round up so "in 0m" never shows while time is left.
    let mins = (secs + 59) / 60;
    if mins < 60 {
        format!("{mins}m")
    } else if mins < 24 * 60 {
        format!("{}h {}m", mins / 60, mins % 60)
    } else {
        format!("{}d {}h", mins / (24 * 60), mins % (24 * 60) / 60)
    }
}

/// What the bar shows of the meter. Whole percentages, so the bar repaints
/// only when a figure it displays changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Meter {
    /// Switched on, no answer yet.
    Waiting,
    Values {
        five: u8,
        week: u8,
    },
    /// The last attempt failed and there is nothing to show.
    Failed,
}

impl Meter {
    pub fn of(data: &UsageData) -> Meter {
        let whole = |p: f32| p.round().clamp(0.0, 100.0) as u8;
        Meter::Values {
            five: whole(data.five_pct),
            week: whole(data.week_pct),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum UsageError {
    /// Claude Code has not signed in on this machine.
    NotSignedIn,
    /// There is a token but it cannot be used (unreadable, expired, refused).
    Auth(String),
    /// The server asked to wait this many seconds.
    RateLimited(u64),
    Network(String),
    Api(String),
}

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UsageError::NotSignedIn => {
                write!(f, "Claude Code is not signed in; run `claude` once")
            }
            UsageError::Auth(msg) => write!(f, "sign-in problem: {msg}"),
            UsageError::RateLimited(secs) => write!(f, "rate limited, retry in {secs}s"),
            UsageError::Network(msg) => write!(f, "network error: {msg}"),
            UsageError::Api(msg) => write!(f, "server error: {msg}"),
        }
    }
}

/// Read the token and ask for the figures. Blocks on the network: call it
/// from a worker thread, never from the window manager's thread.
pub fn fetch_now() -> Result<UsageData, UsageError> {
    let now_ms = Utc::now().timestamp_millis();
    let token = auth::read_token(&auth::credentials_path())?;
    token.check_fresh(now_ms)?;
    fetch::fetch(&token.access)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = r#"{
        "five_hour": {"utilization": 41.6, "resets_at": "2026-01-01T12:00:00Z"},
        "seven_day": {"utilization": 18.2, "resets_at": "2026-01-05T08:30:00+00:00"},
        "something_new": {"utilization": 3}
    }"#;

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn answer_is_parsed_and_unknown_fields_are_ignored() {
        let u = UsageData::parse(BODY).unwrap();
        assert!((u.five_pct - 41.6).abs() < 0.01);
        assert!((u.week_pct - 18.2).abs() < 0.01);
        assert_eq!(u.five_reset, Some(at("2026-01-01T12:00:00Z")));
        assert_eq!(u.week_reset, Some(at("2026-01-05T08:30:00Z")));
        assert_eq!(Meter::of(&u), Meter::Values { five: 42, week: 18 });
    }

    #[test]
    fn a_missing_or_odd_reset_time_does_not_lose_the_figures() {
        let u = UsageData::parse(
            r#"{"five_hour": {"utilization": 7, "resets_at": null},
                "seven_day": {"utilization": 9.5, "resets_at": "next tuesday"}}"#,
        )
        .unwrap();
        assert_eq!((u.five_pct, u.five_reset), (7.0, None));
        assert_eq!((u.week_pct, u.week_reset), (9.5, None));
        let u = UsageData::parse(r#"{"five_hour": {"utilization": 250}}"#).unwrap();
        assert_eq!(Meter::of(&u), Meter::Values { five: 100, week: 0 });
    }

    #[test]
    fn an_answer_without_figures_is_an_error() {
        assert!(matches!(UsageData::parse("{}"), Err(UsageError::Api(_))));
        assert!(matches!(
            UsageData::parse("<html>"),
            Err(UsageError::Api(_))
        ));
    }

    #[test]
    fn reset_times_read_naturally() {
        let now = at("2026-01-01T10:00:00Z");
        let after = |secs: i64| format_reset(Some(now + chrono::Duration::seconds(secs)), now);
        assert_eq!(format_reset(None, now), "unknown");
        assert_eq!(after(-5), "now");
        assert_eq!(after(20), "1m");
        assert_eq!(after(60), "1m");
        assert_eq!(after(61), "2m");
        assert_eq!(after(2 * 3600 + 5 * 60), "2h 5m");
        assert_eq!(after(2 * 86400 + 4 * 3600), "2d 4h");
    }
}

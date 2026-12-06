//! The sign-in token Claude Code keeps on disk. Read only: winmgr never
//! writes, refreshes or removes it.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::usage::UsageError;

/// `%USERPROFILE%\.claude\.credentials.json`
pub fn credentials_path() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".claude")
        .join(".credentials.json")
}

#[derive(Deserialize)]
struct File {
    #[serde(rename = "claudeAiOauth")]
    oauth: Option<Oauth>,
}

#[derive(Deserialize)]
struct Oauth {
    #[serde(rename = "accessToken")]
    access_token: Option<String>,
    /// Milliseconds since the Unix epoch.
    #[serde(rename = "expiresAt")]
    expires_at: Option<i64>,
}

pub struct Token {
    pub access: String,
    /// Milliseconds since the Unix epoch, when the file says.
    pub expires_at_ms: Option<i64>,
}

impl Token {
    /// Claude Code renews the token when it runs; winmgr only notices.
    pub fn check_fresh(&self, now_ms: i64) -> Result<(), UsageError> {
        match self.expires_at_ms {
            Some(at) if at <= now_ms => Err(UsageError::Auth(
                "the token has expired; run `claude` once to renew it".into(),
            )),
            _ => Ok(()),
        }
    }
}

pub fn read_token(path: &Path) -> Result<Token, UsageError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(UsageError::NotSignedIn),
        Err(e) => return Err(UsageError::Auth(format!("{}: {e}", path.display()))),
    };
    // The parse error is not passed on: it can quote the file's contents.
    let file: File = serde_json::from_str(&text)
        .map_err(|_| UsageError::Auth(format!("{} is not readable JSON", path.display())))?;
    let oauth = file.oauth.ok_or(UsageError::NotSignedIn)?;
    let access = oauth
        .access_token
        .filter(|t| !t.is_empty())
        .ok_or(UsageError::NotSignedIn)?;
    Ok(Token {
        access,
        expires_at_ms: oauth.expires_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_with(name: &str, content: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("winmgr-test-{}-{name}.json", std::process::id()));
        std::fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn reads_the_layout_claude_code_writes() {
        let path = file_with(
            "ok",
            r#"{"claudeAiOauth": {"accessToken": "abc", "refreshToken": "r",
                "expiresAt": 2000, "scopes": ["x"]}, "mcpOAuth": {}}"#,
        );
        let token = read_token(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(token.access, "abc");
        assert_eq!(token.expires_at_ms, Some(2000));
        assert!(token.check_fresh(1999).is_ok());
        assert!(matches!(token.check_fresh(2000), Err(UsageError::Auth(_))));
    }

    #[test]
    fn a_token_without_an_expiry_is_tried() {
        let path = file_with("noexp", r#"{"claudeAiOauth": {"accessToken": "abc"}}"#);
        let token = read_token(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(token.check_fresh(i64::MAX).is_ok());
    }

    #[test]
    fn no_file_or_no_token_means_not_signed_in() {
        let missing = std::env::temp_dir().join("winmgr-test-no-such-file.json");
        assert!(matches!(read_token(&missing), Err(UsageError::NotSignedIn)));
        for (name, content) in [
            ("empty", "{}"),
            ("other", r#"{"mcpOAuth": {}}"#),
            ("blank", r#"{"claudeAiOauth": {"accessToken": ""}}"#),
            ("old", r#"{"access_token": "abc"}"#),
        ] {
            let path = file_with(name, content);
            let got = read_token(&path);
            let _ = std::fs::remove_file(&path);
            assert!(matches!(got, Err(UsageError::NotSignedIn)), "{name}");
        }
    }

    #[test]
    fn a_broken_file_is_reported_without_quoting_it() {
        let path = file_with("broken", r#"{"claudeAiOauth": {"accessToken": "sekrit"#);
        let got = read_token(&path);
        let _ = std::fs::remove_file(&path);
        match got {
            Err(UsageError::Auth(msg)) => assert!(!msg.contains("sekrit"), "{msg}"),
            _ => panic!("expected a sign-in problem"),
        }
    }

    #[test]
    fn the_file_is_the_dotted_one_in_the_profile() {
        let path = credentials_path();
        assert!(path.ends_with(Path::new(".claude").join(".credentials.json")));
    }
}

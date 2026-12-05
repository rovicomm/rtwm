//! Authentication module for Claude API access.
//!
//! Reuses Claude Code's existing OAuth credentials from the user's profile directory.

use serde_json::Value;
use std::fs;
use std::path::PathBuf;

use crate::usage::{AuthState, UsageError};

/// Path to Claude Code credentials file (expanded from %USERPROFILE%).
const CREDENTIALS_FILE: &str = r".claude\credentials.json";

/// Get the path to the credentials file.
pub fn credentials_path() -> PathBuf {
    std::env::var("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(CREDENTIALS_FILE)
}

/// Get the OAuth access token from cached credentials.
pub fn get_access_token() -> Result<String, UsageError> {
    let path = credentials_path();
    if !path.exists() {
        return Err(UsageError::NotAuthenticated);
    }

    let content = fs::read_to_string(&path)
        .map_err(|e| UsageError::AuthFailed(format!("Cannot read credentials: {}", e)))?;

    let data: Value = serde_json::from_str(&content)
        .map_err(|e| UsageError::AuthFailed(format!("Invalid JSON: {}", e)))?;

    // Claude Code stores the access_token directly in the credentials file.
    // Format: {"access_token": "ey...", ...}
    if let Some(token_val) = data.get("access_token") {
        if let Some(token) = token_val.as_str() {
            return Ok(token.to_string());
        }
    }

    // Handle edge cases where the file might have a different structure
    Err(UsageError::NotAuthenticated)
}

/// Check if the token is still valid (not expired).
///
/// For simplicity in MVP, we just check that the credentials file exists.
/// Proper token expiry checking would require parsing the JWT or checking
/// stored metadata. This can be enhanced later.
pub fn is_token_valid(_token: &str) -> Result<bool, UsageError> {
    // Simplified: assume valid if we got here (token extraction succeeded)
    // In production, you'd check token expiry from JWT claims or stored metadata
    Ok(true)
}

/// Ensure we have a valid authentication token.
pub fn ensure_authenticated() -> Result<String, UsageError> {
    let token = get_access_token()?;

    if !is_token_valid(&token)? {
        return Err(UsageError::NotAuthenticated);
    }

    Ok(token)
}

/// Invalidate cached token (logout).
pub fn logout() -> Result<(), UsageError> {
    let path = credentials_path();
    if path.exists() {
        // Remove from local file - convert io::Error to UsageError
        fs::remove_file(&path)
            .map_err(|e| UsageError::AuthFailed(format!("Cannot remove credentials: {}", e)))?;
    }

    Ok(())
}

/// Get authentication status for display.
pub fn auth_status() -> AuthState {
    let path = credentials_path();
    let exists = path.exists();
    let source = if exists { "cached" } else { "none" };

    // Would need to parse expiry from token or metadata in production
    let expires_in = None; // Simplified for MVP

    AuthState {
        credentials_path: path.to_string_lossy().to_string(),
        source: source.to_string(),
        expires_in,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_path_expands_userprofile() {
        let expected = format!(
            "{}\\{}",
            std::env::var("USERPROFILE").unwrap(),
            CREDENTIALS_FILE
        );
        assert_eq!(credentials_path().to_string_lossy(), expected);
    }

    #[test]
    fn auth_state_returns_correct_format() {
        // Just verify the function doesn't panic and returns valid structure
        let status = auth_status();
        assert!(!status.credentials_path.is_empty());
        assert!(status.source == "cached" || status.source == "none");
    }
}

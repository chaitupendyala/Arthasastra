//! Single-user sign-in: one Argon2id password hash in `settings`, random
//! session tokens stored only as SHA-256 hashes, sent as an HttpOnly cookie.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::Argon2;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};

use crate::AppState;

pub const SESSION_COOKIE: &str = "artha_session";
pub const SESSION_DAYS: i64 = 30;
pub const MIN_PASSWORD_LEN: usize = 10;
const MAX_FAILURES: usize = 10;
const FAILURE_WINDOW: Duration = Duration::from_secs(15 * 60);

pub fn hash_password(password: &str) -> Result<String> {
    Ok(Argon2::default()
        .hash_password(password.as_bytes())
        .map_err(|e| anyhow!("hashing password: {e}"))?
        .to_string())
}

pub fn verify_password(password: &str, phc: &str) -> bool {
    match PasswordHash::new(phc) {
        Ok(parsed) => Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok(),
        Err(_) => false,
    }
}

pub fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

pub fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::fill(&mut bytes);
    hex::encode(bytes)
}

pub async fn password_hash(state: &AppState) -> Result<Option<String>> {
    state
        .db
        .call(|c| Ok(c.query_row("SELECT value FROM settings WHERE key = 'password_hash'", [], |r| r.get(0)).optional()?))
        .await
}

pub async fn set_password(state: &AppState, password: &str) -> Result<()> {
    let phc = hash_password(password)?;
    state
        .db
        .call(move |c| {
            c.execute(
                "INSERT INTO settings (key, value) VALUES ('password_hash', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [phc],
            )?;
            Ok(())
        })
        .await
}

/// Create a session and return the `Set-Cookie` header value.
pub async fn start_session(state: &AppState) -> Result<String> {
    let token = new_token();
    let hash = token_hash(&token);
    let now = chrono::Utc::now();
    let created = now.to_rfc3339();
    let expires = (now + chrono::Duration::days(SESSION_DAYS)).to_rfc3339();
    let now_s = created.clone();
    state
        .db
        .call(move |c| {
            c.execute("DELETE FROM sessions WHERE expires_at < ?1", [&now_s])?;
            c.execute("INSERT INTO sessions (token_hash, created_at, expires_at) VALUES (?1, ?2, ?3)", params![hash, created, expires])?;
            Ok(())
        })
        .await?;
    Ok(session_cookie(&token, SESSION_DAYS * 86400, state.cfg.secure_cookies()))
}

pub async fn end_session(state: &AppState, headers: &HeaderMap) -> Result<String> {
    if let Some(token) = cookie_value(headers, SESSION_COOKIE) {
        let hash = token_hash(&token);
        state.db.call(move |c| Ok(c.execute("DELETE FROM sessions WHERE token_hash = ?1", [hash])?)).await?;
    }
    Ok(session_cookie("", 0, state.cfg.secure_cookies()))
}

/// Sign out every device (used after a password change).
pub async fn end_all_sessions(state: &AppState) -> Result<()> {
    state.db.call(|c| Ok(c.execute("DELETE FROM sessions", [])?)).await?;
    Ok(())
}

fn session_cookie(token: &str, max_age: i64, secure: bool) -> String {
    format!(
        "{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{}",
        if secure { "; Secure" } else { "" }
    )
}

pub fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
        .filter(|v| !v.is_empty())
}

async fn session_valid(state: &AppState, token: String) -> bool {
    let hash = token_hash(&token);
    let now = chrono::Utc::now().to_rfc3339();
    state
        .db
        .call(move |c| {
            Ok(c.query_row("SELECT 1 FROM sessions WHERE token_hash = ?1 AND expires_at > ?2", params![hash, now], |_| Ok(()))
                .optional()?
                .is_some())
        })
        .await
        .unwrap_or(false)
}

/// Brute-force guard: at most `MAX_FAILURES` wrong passwords per window.
pub struct LoginThrottle {
    failures: std::sync::Mutex<VecDeque<Instant>>,
}

impl Default for LoginThrottle {
    fn default() -> Self {
        LoginThrottle { failures: std::sync::Mutex::new(VecDeque::new()) }
    }
}

impl LoginThrottle {
    pub fn locked(&self) -> bool {
        let mut f = self.failures.lock().unwrap_or_else(|e| e.into_inner());
        while f.front().is_some_and(|t| t.elapsed() > FAILURE_WINDOW) {
            f.pop_front();
        }
        f.len() >= MAX_FAILURES
    }
    pub fn record_failure(&self) {
        self.failures.lock().unwrap_or_else(|e| e.into_inner()).push_back(Instant::now());
    }
    pub fn reset(&self) {
        self.failures.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Extractor that only succeeds for a signed-in request.
pub struct AuthUser;

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        if let Some(token) = cookie_value(&parts.headers, SESSION_COOKIE)
            && session_valid(state, token).await {
                return Ok(AuthUser);
            }
        let path = parts.uri.path();
        if parts.method == Method::GET && !path.starts_with("/api/") {
            let next = parts.uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
            Err(Redirect::to(&format!("/login?next={}", encode_component(next))).into_response())
        } else {
            Err((StatusCode::UNAUTHORIZED, "sign in required").into_response())
        }
    }
}

/// Only same-site relative paths are allowed as post-login destinations.
pub fn safe_next(next: Option<&str>) -> String {
    match next {
        Some(n) if n.starts_with('/') && !n.starts_with("//") && !n.contains('\\') => n.to_string(),
        _ => "/".to_string(),
    }
}

pub fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_round_trip() {
        let h = hash_password("correct horse battery").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_password("correct horse battery", &h));
        assert!(!verify_password("wrong", &h));
        assert!(!verify_password("x", "not-a-hash"));
    }

    #[test]
    fn next_is_restricted_to_local_paths() {
        assert_eq!(safe_next(Some("/digests/3")), "/digests/3");
        assert_eq!(safe_next(Some("//evil.com")), "/");
        assert_eq!(safe_next(Some("https://evil.com")), "/");
        assert_eq!(safe_next(Some("/\\evil.com")), "/");
        assert_eq!(safe_next(None), "/");
    }

    #[test]
    fn reads_cookie() {
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, "a=1; artha_session=abc; b=2".parse().unwrap());
        assert_eq!(cookie_value(&h, SESSION_COOKIE).as_deref(), Some("abc"));
        assert_eq!(cookie_value(&h, "missing"), None);
    }

    #[test]
    fn throttle_locks_after_limit() {
        let t = LoginThrottle::default();
        for _ in 0..MAX_FAILURES {
            assert!(!t.locked());
            t.record_failure();
        }
        assert!(t.locked());
        t.reset();
        assert!(!t.locked());
    }
}

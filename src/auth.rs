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
/// Username for installs made before usernames existed.
pub const DEFAULT_USERNAME: &str = "admin";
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

/// The sign-in username (`admin` until one is chosen).
pub async fn username(state: &AppState) -> Result<String> {
    let stored: Option<String> = state
        .db
        .call(|c| Ok(c.query_row("SELECT value FROM settings WHERE key = 'username'", [], |r| r.get(0)).optional()?))
        .await?;
    Ok(stored.unwrap_or_else(|| DEFAULT_USERNAME.to_string()))
}

pub async fn set_username(state: &AppState, username: &str) -> Result<()> {
    let name = username.to_string();
    state
        .db
        .call(move |c| {
            c.execute(
                "INSERT INTO settings (key, value) VALUES ('username', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [name],
            )?;
            Ok(())
        })
        .await
}

/// A valid username, trimmed: 1-40 letters, digits or `. _ - @`.
pub fn clean_username(input: &str) -> Option<String> {
    let s = input.trim();
    let ok = !s.is_empty()
        && s.chars().count() <= 40
        && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '@'));
    ok.then(|| s.to_string())
}

pub enum Credentials {
    /// No password has been set yet: run setup first.
    NoAccount,
    /// Too many recent failures.
    Locked,
    Wrong,
    Ok,
}

/// Check a username and password, with the brute-force throttle. Usernames
/// are compared case-insensitively.
pub async fn check_credentials(state: &AppState, username: &str, password: &str) -> Result<Credentials> {
    let Some(phc) = password_hash(state).await? else { return Ok(Credentials::NoAccount) };
    if state.throttle.locked() {
        return Ok(Credentials::Locked);
    }
    let expected = self::username(state).await?;
    let pw = password.to_string();
    let password_ok = tokio::task::spawn_blocking(move || verify_password(&pw, &phc)).await.unwrap_or(false);
    if !password_ok || !username.trim().eq_ignore_ascii_case(&expected) {
        state.throttle.record_failure();
        tokio::time::sleep(Duration::from_millis(400)).await;
        return Ok(Credentials::Wrong);
    }
    state.throttle.reset();
    Ok(Credentials::Ok)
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

/// Sign-in for the Android app: a long-lived session sent as
/// `Authorization: Bearer <token>`. Stored like a browser session, so a
/// password change signs the app out too.
pub const APP_SESSION_DAYS: i64 = 365;

pub async fn start_app_session(state: &AppState) -> Result<(String, String)> {
    let token = new_token();
    let hash = token_hash(&token);
    let now = chrono::Utc::now();
    let created = now.to_rfc3339();
    let expires = (now + chrono::Duration::days(APP_SESSION_DAYS)).to_rfc3339();
    let (now_s, exp) = (created.clone(), expires.clone());
    state
        .db
        .call(move |c| {
            c.execute("DELETE FROM sessions WHERE expires_at < ?1", [&now_s])?;
            c.execute("INSERT INTO sessions (token_hash, created_at, expires_at) VALUES (?1, ?2, ?3)", params![hash, created, exp])?;
            Ok(())
        })
        .await?;
    Ok((token, expires))
}

pub async fn end_bearer_session(state: &AppState, headers: &HeaderMap) -> Result<()> {
    if let Some(token) = bearer_token(headers) {
        let hash = token_hash(&token);
        state.db.call(move |c| Ok(c.execute("DELETE FROM sessions WHERE token_hash = ?1", [hash])?)).await?;
    }
    Ok(())
}

pub fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let v = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = v.trim().split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then(|| token.to_string())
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
        if let Some(token) = bearer_token(&parts.headers)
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
    fn usernames() {
        assert_eq!(clean_username("  chai "), Some("chai".into()));
        assert_eq!(clean_username("me@home.lan"), Some("me@home.lan".into()));
        assert_eq!(clean_username(""), None);
        assert_eq!(clean_username("two words"), None);
        assert_eq!(clean_username(&"x".repeat(41)), None);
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

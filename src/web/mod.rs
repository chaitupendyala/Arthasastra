//! HTTP layer: router, shared page chrome, errors, security headers.

mod api;
mod budget_pages;
pub mod fmt;
mod pages;
mod split_api;
mod trend_pages;
mod v1;

use askama::Template;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post};
use axum::Router;

use crate::{money, AppState};

pub const FLASH_COOKIE: &str = "artha_flash";

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/static/app.css", get(css))
        .route("/static/app.js", get(js))
        .route("/static/private.js", get(private_js))
        .route("/static/charts.js", get(charts_js))
        .route("/static/split.js", get(split_js))
        .route("/static/icon.svg", get(icon))
        .route("/static/icon-192.png", get(icon_192))
        .route("/static/icon-512.png", get(icon_512))
        .route("/static/icon-maskable-512.png", get(icon_maskable))
        .route("/static/apple-touch-icon.png", get(apple_touch_icon))
        .route("/apple-touch-icon.png", get(apple_touch_icon))
        .route("/manifest.webmanifest", get(manifest))
        .route("/setup", get(pages::setup_page).post(pages::setup_submit))
        .route("/login", get(pages::login_page).post(pages::login_submit))
        .route("/logout", post(pages::logout))
        .route("/", get(pages::home))
        .route("/trends", get(trend_pages::trends_page))
        .route("/budgets", get(budget_pages::budgets_page).post(budget_pages::budgets_save))
        .route("/transactions", get(pages::transactions))
        .route("/transactions/{id}", get(pages::transaction_page).post(pages::transaction_save))
        .route("/transactions/{id}/split", get(pages::split_page))
        .route("/accounts", get(pages::accounts))
        .route("/accounts/manual", post(pages::manual_account_create))
        .route("/accounts/{id}", get(pages::account_page).post(pages::account_save))
        .route("/accounts/{id}/delete", post(pages::account_delete))
        .route("/digests", get(pages::digests))
        .route("/digests/{id}", get(pages::digest_page))
        .route("/connections", get(pages::connections))
        .route("/connections/{id}/remove", post(pages::connection_remove))
        .route("/sync", post(pages::sync_now))
        .route("/settings", get(pages::settings))
        .route("/settings/password", post(pages::change_password))
        .route("/settings/username", post(pages::change_username))
        .route("/settings/test-push", post(pages::test_push))
        .route("/rules/{id}/delete", post(pages::rule_delete))
        .route("/oauth-return", get(pages::oauth_return))
        .route("/api/link-token", post(api::link_token))
        .route("/api/exchange", post(api::exchange))
        .route("/api/relinked", post(api::relinked))
        // JSON API for the Android app (bearer-token sign-in)
        .route("/api/v1/status", get(v1::status))
        .route("/api/v1/setup", post(v1::setup))
        .route("/api/v1/login", post(v1::login))
        .route("/api/v1/me", get(v1::me))
        .route("/api/v1/logout", post(v1::logout))
        .route("/api/v1/summary", get(v1::summary))
        .route("/api/v1/widget", get(v1::widget))
        .route("/api/v1/trends", get(v1::trends))
        .route("/api/v1/categories", get(v1::categories))
        .route("/api/v1/budgets", get(v1::budgets))
        .route("/api/v1/budgets/{id}", post(v1::budget_save))
        .route("/api/v1/transactions", get(v1::transactions))
        .route("/api/v1/transactions/{id}", get(v1::transaction).post(v1::transaction_save))
        .route("/api/v1/transactions/{id}/split", get(split_api::get_split).post(split_api::save_split).delete(split_api::delete_split))
        .route("/api/v1/transactions/{id}/split/draft", post(split_api::save_draft))
        .route("/api/v1/transactions/{id}/split/done", post(split_api::set_done))
        .route("/api/v1/people", get(split_api::people))
        .route("/api/v1/people/{id}", delete(split_api::forget_person))
        .route(
            "/api/v1/transactions/{id}/receipt",
            get(split_api::get_receipt)
                .post(split_api::upload_receipt)
                .layer(DefaultBodyLimit::max(crate::receipts::MAX_BYTES + 1024)),
        )
        .route("/api/v1/accounts", get(v1::accounts).post(v1::account_create))
        .route("/api/v1/accounts/{id}", get(v1::account).post(v1::account_save).delete(v1::account_delete))
        .route("/api/v1/digests", get(v1::digests))
        .route("/api/v1/digests/{id}", get(v1::digest))
        .route("/api/v1/rules", get(v1::rules))
        .route("/api/v1/rules/{id}", delete(v1::rule_delete))
        .route("/api/v1/sync", post(v1::sync_now))
        .layer(middleware::from_fn_with_state(state.clone(), same_origin_writes))
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

async fn health(State(state): State<AppState>) -> Response {
    let ok = state.db.call(|c| Ok(c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))?)).await.is_ok();
    let body = serde_json::json!({ "status": if ok { "ok" } else { "db_error" } });
    let code = if ok { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE };
    (code, axum::Json(body)).into_response()
}

fn asset(content_type: &'static str, body: &'static str) -> Response {
    ([(header::CONTENT_TYPE, content_type), (header::CACHE_CONTROL, "public, max-age=3600")], body).into_response()
}
async fn css() -> Response {
    asset("text/css; charset=utf-8", include_str!("../../static/app.css"))
}
async fn js() -> Response {
    asset("text/javascript; charset=utf-8", include_str!("../../static/app.js"))
}
async fn private_js() -> Response {
    asset("text/javascript; charset=utf-8", include_str!("../../static/private.js"))
}
async fn charts_js() -> Response {
    asset("text/javascript; charset=utf-8", include_str!("../../static/charts.js"))
}
async fn split_js() -> Response {
    asset("text/javascript; charset=utf-8", include_str!("../../static/split.js"))
}
async fn icon() -> Response {
    asset("image/svg+xml", include_str!("../../static/icon.svg"))
}
fn png(body: &'static [u8]) -> Response {
    ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "public, max-age=3600")], body).into_response()
}
async fn icon_192() -> Response {
    png(include_bytes!("../../static/icon-192.png"))
}
async fn icon_512() -> Response {
    png(include_bytes!("../../static/icon-512.png"))
}
async fn icon_maskable() -> Response {
    png(include_bytes!("../../static/icon-maskable-512.png"))
}
async fn apple_touch_icon() -> Response {
    png(include_bytes!("../../static/apple-touch-icon.png"))
}
async fn manifest() -> Response {
    asset("application/manifest+json", include_str!("../../static/manifest.webmanifest"))
}

/// Reject cross-site form posts. Browsers always send `Origin` on POST. It
/// must name either the host the request arrived for (LAN access) or exactly
/// `ARTHA_PUBLIC_URL` (behind a tunnel or proxy that rewrites `Host`).
async fn same_origin_writes(State(state): State<AppState>, req: Request, next: Next) -> Response {
    if req.method() != Method::GET && req.method() != Method::HEAD {
        let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
        if let Some(origin) = req.headers().get(header::ORIGIN).and_then(|o| o.to_str().ok())
            && !origin_allowed(origin, host, &state.cfg.public_url) {
                return (StatusCode::FORBIDDEN, "cross-site request blocked").into_response();
            }
    }
    next.run(req).await
}

pub fn origin_allowed(origin: &str, host: &str, public_url: &str) -> bool {
    if origin == "null" {
        return false;
    }
    let origin = origin.trim_end_matches('/');
    let origin_host = origin.split("://").nth(1).unwrap_or("");
    (!host.is_empty() && origin_host == host) || origin.eq_ignore_ascii_case(public_url)
}

async fn security_headers(req: Request, next: Next) -> Response {
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    h.insert("referrer-policy", HeaderValue::from_static("same-origin"));
    h.insert("x-frame-options", HeaderValue::from_static("DENY"));
    if !h.contains_key(header::CACHE_CONTROL) {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    resp
}

/// Every handler error becomes a logged 500 with a plain page.
pub struct AppError(anyhow::Error);

impl<E: Into<anyhow::Error>> From<E> for AppError {
    fn from(e: E) -> Self {
        AppError(e.into())
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        tracing::error!("request failed: {:#}", self.0);
        let page = format!(
            "<!doctype html><meta name=viewport content='width=device-width,initial-scale=1'><link rel=stylesheet href=/static/app.css>\
             <main class=narrow><div class=card><h1>Something went wrong</h1><p class=muted>{}</p><p><a href=/>Back to home</a></p></div></main>",
            html_escape(&format!("{:#}", self.0))
        );
        (StatusCode::INTERNAL_SERVER_ERROR, Html(page)).into_response()
    }
}

pub type WebResult<T = Response> = Result<T, AppError>;

pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// Header and navigation shared by every signed-in page.
pub struct Chrome {
    pub active: &'static str,
    pub net_worth: String,
    pub net_worth_negative: bool,
    pub flash: Option<String>,
    pub needs_relogin: Vec<String>,
}

pub async fn chrome(state: &AppState, active: &'static str, headers: &HeaderMap) -> anyhow::Result<Chrome> {
    let (nw, broken) = state
        .db
        .call(|c| {
            let nw = crate::reports::net_worth(c)?;
            let mut stmt = c.prepare("SELECT institution_name FROM items WHERE status = 'login_required' ORDER BY institution_name")?;
            let broken: Vec<String> = stmt.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            Ok((nw, broken))
        })
        .await?;
    Ok(Chrome {
        active,
        net_worth: money::fmt_whole(nw.total),
        net_worth_negative: nw.total < 0,
        flash: crate::auth::cookie_value(headers, FLASH_COOKIE).map(|v| decode_component(&v)),
        needs_relogin: broken,
    })
}

/// Render a page; clears a shown flash message.
pub fn render<T: Template>(tpl: &T, flash_shown: bool) -> WebResult {
    let body = tpl.render()?;
    let mut resp = Html(body).into_response();
    if flash_shown {
        resp.headers_mut()
            .append(header::SET_COOKIE, HeaderValue::from_static("artha_flash=; Path=/; Max-Age=0; SameSite=Lax"));
    }
    Ok(resp)
}

/// Redirect after a form post, carrying a one-time message.
pub fn redirect_with(to: &str, message: &str) -> Response {
    let mut resp = Redirect::to(to).into_response();
    let cookie = format!("{FLASH_COOKIE}={}; Path=/; Max-Age=60; SameSite=Lax", crate::auth::encode_component(message));
    if let Ok(v) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().append(header::SET_COOKIE, v);
    }
    resp
}

pub fn decode_component(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        let public = "https://artha.example.com";
        assert!(origin_allowed("http://192.168.1.42:8080", "192.168.1.42:8080", public));
        assert!(origin_allowed("https://artha.example.com", "localhost:8080", public), "tunnel rewrote Host");
        assert!(!origin_allowed("http://artha.example.com", "localhost:8080", public), "scheme must match");
        assert!(!origin_allowed("https://evil.example", "localhost:8080", public));
        assert!(!origin_allowed("https://artha.example.com.evil.io", "localhost:8080", public));
        assert!(!origin_allowed("null", "localhost:8080", public));
    }

    #[test]
    fn flash_round_trip() {
        let msg = "Saved · 3 transactions updated & rule added";
        assert_eq!(decode_component(&crate::auth::encode_component(msg)), msg);
        assert_eq!(decode_component("50%"), "50%");
    }
}

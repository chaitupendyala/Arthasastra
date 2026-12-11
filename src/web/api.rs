//! JSON endpoints used by the Plaid Link script on the Connections page.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::json;

use crate::auth::AuthUser;
use crate::AppState;

fn fail(code: StatusCode, msg: impl Into<String>) -> Response {
    (code, msg.into()).into_response()
}

#[derive(Deserialize)]
pub struct LinkTokenReq {
    pub item_id: Option<i64>,
}

pub async fn link_token(_: AuthUser, State(state): State<AppState>, Json(req): Json<LinkTokenReq>) -> Response {
    let Some(plaid) = state.plaid.clone() else {
        return fail(StatusCode::BAD_REQUEST, "Plaid is not configured. Set PLAID_CLIENT_ID and PLAID_SECRET.");
    };
    let access_token = match req.item_id {
        None => None,
        Some(id) => match state
            .db
            .call(move |c| Ok(c.query_row("SELECT access_token FROM items WHERE id = ?1", [id], |r| r.get::<_, String>(0)).optional()?))
            .await
        {
            Ok(Some(t)) => Some(t),
            Ok(None) => return fail(StatusCode::NOT_FOUND, "That connection no longer exists."),
            Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        },
    };
    let redirect = state.cfg.plaid.as_ref().and_then(|p| p.redirect_uri.clone());
    match plaid.link_token_create(redirect.as_deref(), access_token.as_deref()).await {
        Ok(token) => Json(json!({ "link_token": token })).into_response(),
        Err(e) => fail(StatusCode::BAD_GATEWAY, e.user_message()),
    }
}

#[derive(Deserialize)]
pub struct ExchangeReq {
    pub public_token: String,
    #[serde(default)]
    pub institution_name: String,
}

pub async fn exchange(_: AuthUser, State(state): State<AppState>, Json(req): Json<ExchangeReq>) -> Response {
    match crate::sync::register_item(&state, &req.public_token, &req.institution_name).await {
        Ok(item_id) => {
            tokio::spawn(crate::sync::catch_up_history(state.clone(), item_id, "link"));
            Json(json!({ "item_id": item_id })).into_response()
        }
        Err(e) => fail(StatusCode::BAD_GATEWAY, format!("{e:#}")),
    }
}

#[derive(Deserialize)]
pub struct RelinkedReq {
    pub item_id: i64,
}

/// Update-mode Link succeeded: the same access token works again.
pub async fn relinked(_: AuthUser, State(state): State<AppState>, Json(req): Json<RelinkedReq>) -> Response {
    let id = req.item_id;
    let res = state
        .db
        .call(move |c| Ok(c.execute("UPDATE items SET status = 'healthy', status_detail = NULL WHERE id = ?1", params![id])?))
        .await;
    match res {
        Ok(1) => {
            spawn_sync(&state, "relink");
            Json(json!({ "ok": true })).into_response()
        }
        Ok(_) => fail(StatusCode::NOT_FOUND, "That connection no longer exists."),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

fn spawn_sync(state: &AppState, trigger: &'static str) {
    let state = state.clone();
    tokio::spawn(async move {
        if let Err(e) = crate::sync::run(&state, trigger).await {
            tracing::error!("sync after {trigger} failed: {e:#}");
        }
    });
}

//! Test harness: the real app on a random port, plus fake Plaid and ntfy
//! servers that record what they receive.

#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};

use arthasastr::{AppState, Config, Db};

#[derive(Default)]
pub struct FakePlaid {
    /// Scripted /transactions/sync responses, served in order.
    pub sync_queue: VecDeque<(u16, Value)>,
    /// Cursor sent on every /transactions/sync call (None = no cursor).
    pub sync_cursors: Vec<Option<String>>,
    pub link_bodies: Vec<Value>,
    pub removed_tokens: Vec<String>,
}

pub type Shared<T> = Arc<Mutex<T>>;

pub fn accounts() -> Value {
    json!([
        {"account_id": "acc-chk", "name": "Chase Checking", "official_name": "Total Checking", "mask": "0000",
         "type": "depository", "subtype": "checking",
         "balances": {"current": 1000.00, "available": 950.00, "iso_currency_code": "USD", "limit": null}},
        {"account_id": "acc-cc", "name": "Freedom Card", "official_name": null, "mask": "1111",
         "type": "credit", "subtype": "credit card",
         "balances": {"current": 250.00, "available": 4750.00, "iso_currency_code": "USD", "limit": 5000}}
    ])
}

#[allow(clippy::too_many_arguments)]
pub fn txn(id: &str, account: &str, amount: f64, date: &str, name: &str, merchant: Option<&str>, pending: bool, pending_id: Option<&str>, pfc: (&str, &str)) -> Value {
    json!({
        "transaction_id": id, "account_id": account, "amount": amount, "iso_currency_code": "USD",
        "date": date, "authorized_date": date, "name": name, "merchant_name": merchant,
        "pending": pending, "pending_transaction_id": pending_id,
        "personal_finance_category": {"primary": pfc.0, "detailed": pfc.1, "confidence_level": "HIGH"},
        "payment_channel": "in store", "logo_url": null
    })
}

pub fn page(added: Vec<Value>, modified: Vec<Value>, removed: Vec<&str>, next: &str, has_more: bool) -> (u16, Value) {
    (
        200,
        json!({
            "accounts": accounts(), "added": added, "modified": modified,
            "removed": removed.iter().map(|id| json!({"account_id": "acc-chk", "transaction_id": id})).collect::<Vec<_>>(),
            "next_cursor": next, "has_more": has_more, "request_id": "req",
            "transactions_update_status": "HISTORICAL_UPDATE_COMPLETE"
        }),
    )
}

/// A sync page carrying a specific `transactions_update_status`.
pub fn page_with_status(added: Vec<Value>, next: &str, status: &str) -> (u16, Value) {
    let (code, mut body) = page(added, vec![], vec![], next, false);
    body["transactions_update_status"] = json!(status);
    (code, body)
}

pub fn plaid_error(code: &str, display: Option<&str>) -> (u16, Value) {
    (400, json!({"error_type": "ITEM_ERROR", "error_code": code, "error_message": format!("{code} happened"), "display_message": display, "request_id": "req"}))
}

async fn fake_plaid_router(state: Shared<FakePlaid>) -> Router {
    async fn link(State(s): State<Shared<FakePlaid>>, Json(b): Json<Value>) -> Json<Value> {
        s.lock().unwrap().link_bodies.push(b);
        Json(json!({"link_token": "link-sandbox-abc", "expiration": "2030-01-01T00:00:00Z", "request_id": "r"}))
    }
    async fn exchange(Json(b): Json<Value>) -> (StatusCode, Json<Value>) {
        if b["public_token"] == "public-bad" {
            return (StatusCode::BAD_REQUEST, Json(json!({"error_type": "INVALID_INPUT", "error_code": "INVALID_PUBLIC_TOKEN", "error_message": "bad", "display_message": null})));
        }
        (StatusCode::OK, Json(json!({"access_token": "access-sandbox-1", "item_id": "item-1", "request_id": "r"})))
    }
    async fn accounts_get() -> Json<Value> {
        Json(json!({"accounts": accounts(), "item": {"item_id": "item-1"}, "request_id": "r"}))
    }
    async fn sync(State(s): State<Shared<FakePlaid>>, Json(b): Json<Value>) -> (StatusCode, Json<Value>) {
        let mut st = s.lock().unwrap();
        assert_eq!(b["client_id"], "test-client");
        assert_eq!(b["secret"], "test-secret");
        st.sync_cursors.push(b.get("cursor").and_then(Value::as_str).map(str::to_string));
        let cursor = b.get("cursor").and_then(Value::as_str).unwrap_or("").to_string();
        let (code, body) = st.sync_queue.pop_front().unwrap_or_else(|| page(vec![], vec![], vec![], &cursor, false));
        (StatusCode::from_u16(code).unwrap(), Json(body))
    }
    async fn remove(State(s): State<Shared<FakePlaid>>, Json(b): Json<Value>) -> Json<Value> {
        s.lock().unwrap().removed_tokens.push(b["access_token"].as_str().unwrap_or("").into());
        Json(json!({"request_id": "r"}))
    }
    Router::new()
        .route("/link/token/create", post(link))
        .route("/item/public_token/exchange", post(exchange))
        .route("/accounts/get", post(accounts_get))
        .route("/transactions/sync", post(sync))
        .route("/item/remove", post(remove))
        .with_state(state)
}

async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{addr}")
}

pub struct Harness {
    pub base: String,
    pub client: reqwest::Client,
    pub state: AppState,
    pub plaid: Shared<FakePlaid>,
    pub pushes: Shared<Vec<Value>>,
    pub dir: tempfile::TempDir,
}

pub async fn start(extra: &[(&str, &str)]) -> Harness {
    let plaid: Shared<FakePlaid> = Arc::default();
    let plaid_url = serve(fake_plaid_router(plaid.clone()).await).await;

    let pushes: Shared<Vec<Value>> = Arc::default();
    let p2 = pushes.clone();
    let ntfy = Router::new().route(
        "/",
        post(move |Json(b): Json<Value>| {
            let p = p2.clone();
            async move {
                p.lock().unwrap().push(b);
                Json(json!({"id": "x"}))
            }
        }),
    );
    let ntfy_url = serve(ntfy).await;

    let dir = tempfile::tempdir().unwrap();
    let mut env: HashMap<String, String> = HashMap::from([
        ("ARTHA_DB_KEY".into(), "integration-test-key".into()),
        ("ARTHA_DB_PATH".into(), dir.path().join("t.db").to_string_lossy().into()),
        ("ARTHA_PUBLIC_URL".into(), "http://phone.test".into()),
        ("PLAID_CLIENT_ID".into(), "test-client".into()),
        ("PLAID_SECRET".into(), "test-secret".into()),
        ("PLAID_BASE_URL".into(), plaid_url),
        ("NTFY_URL".into(), ntfy_url),
        ("NTFY_TOPIC".into(), "money".into()),
    ]);
    for (k, v) in extra {
        env.insert(k.to_string(), v.to_string());
    }
    let cfg = Config::from_lookup(|k| env.get(k).cloned()).unwrap();
    let db = Db::open(&cfg.db_path, &cfg.db_key).unwrap();
    let state = AppState::new(cfg, db);
    let base = serve(arthasastr::web::router(state.clone())).await;

    let client = reqwest::Client::builder().cookie_store(true).redirect(reqwest::redirect::Policy::none()).build().unwrap();
    Harness { base, client, state, plaid, pushes, dir }
}

impl Harness {
    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    pub async fn get(&self, path: &str) -> reqwest::Response {
        self.client.get(self.url(path)).send().await.unwrap()
    }

    pub async fn get_ok(&self, path: &str) -> String {
        let r = self.get(path).await;
        assert_eq!(r.status(), 200, "GET {path}");
        r.text().await.unwrap()
    }

    pub async fn post_form(&self, path: &str, form: &[(&str, &str)]) -> reqwest::Response {
        self.client.post(self.url(path)).header("origin", &self.base).form(form).send().await.unwrap()
    }

    pub async fn post_json(&self, path: &str, body: Value) -> reqwest::Response {
        self.client.post(self.url(path)).header("origin", &self.base).json(&body).send().await.unwrap()
    }

    pub async fn sign_up(&self) {
        let r = self.post_form("/setup", &[("username", "admin"), ("password", "a long passphrase"), ("confirm", "a long passphrase"), ("next", "/")]).await;
        assert_eq!(r.status(), 303);
    }

    pub fn query_i64(&self, sql: &str) -> i64 {
        let sql = sql.to_string();
        self.state.db.with(move |c| Ok(c.query_row(&sql, [], |r| r.get(0))?)).unwrap()
    }

    pub fn query_str(&self, sql: &str) -> Option<String> {
        let sql = sql.to_string();
        self.state.db.with(move |c| Ok(c.query_row(&sql, [], |r| r.get(0))?)).unwrap()
    }

    /// Wait until `n` sync runs have finished (background runs included).
    pub async fn wait_runs(&self, n: i64) {
        for _ in 0..200 {
            if self.query_i64("SELECT count(*) FROM sync_runs WHERE finished_at IS NOT NULL") >= n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("timed out waiting for {n} finished sync runs");
    }

    pub fn pushes(&self) -> Vec<Value> {
        self.pushes.lock().unwrap().clone()
    }

    pub fn queue(&self, responses: Vec<(u16, Value)>) {
        self.plaid.lock().unwrap().sync_queue.extend(responses);
    }
}

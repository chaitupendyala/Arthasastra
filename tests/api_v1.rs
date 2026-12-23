//! The Android app's JSON API, driven over HTTP with a bearer token.

mod common;

use chrono::Duration;
use common::*;
use reqwest::{Client, StatusCode};
use rusqlite::params;
use serde_json::{json, Value};

struct App {
    base: String,
    http: Client,
    token: String,
}

impl App {
    fn url(&self, p: &str) -> String {
        format!("{}{}", self.base, p)
    }
    async fn get(&self, p: &str) -> Value {
        let r = self.http.get(self.url(p)).bearer_auth(&self.token).send().await.unwrap();
        assert_eq!(r.status(), 200, "GET {p}");
        r.json().await.unwrap()
    }
    async fn send(&self, method: reqwest::Method, p: &str, body: Option<Value>) -> reqwest::Response {
        let mut req = self.http.request(method, self.url(p)).bearer_auth(&self.token);
        if let Some(b) = body {
            req = req.json(&b);
        }
        req.send().await.unwrap()
    }
}

fn seed(h: &Harness) -> (i64, i64) {
    let today = h.state.today();
    let d = |n: i64| (today - Duration::days(n)).to_string();
    let first = today.format("%Y-%m-01").to_string();
    h.state
        .db
        .with(move |c| {
            let cat = |name: &str| -> i64 { c.query_row("SELECT id FROM categories WHERE name = ?1", [name], |r| r.get(0)).unwrap() };
            let (groc, coffee, pay) = (cat("Groceries"), cat("Restaurants & coffee"), cat("Paycheck"));
            c.execute("INSERT INTO accounts (name, type, subtype, mask, current_cents, available_cents) VALUES ('Checking', 'depository', 'checking', '0000', 500000, 490000)", [])?;
            let chk = c.last_insert_rowid();
            c.execute("INSERT INTO accounts (name, type, mask, current_cents) VALUES ('Card', 'credit', '1111', 20000)", [])?;
            let now = "2026-01-01T00:00:00Z";
            let add = |acct: i64, date: &str, name: &str, key: &str, cents: i64, cat: i64| {
                c.execute(
                    "INSERT INTO transactions (account_id, date, name, merchant_name, merchant_key, amount_cents, category_id, category_source, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?3, ?4, ?5, ?6, 'plaid', ?7, ?7)",
                    params![acct, date, name, key, cents, cat, now],
                )
                .unwrap();
                c.last_insert_rowid()
            };
            add(chk, &first, "Acme Payroll", "acme payroll", -300000, pay);
            add(chk, &d(0), "Whole Foods", "whole foods", 8000, groc);
            let coffee_id = add(chk, &d(0), "Blue Bottle", "blue bottle", 650, coffee);
            add(chk, &d(1), "Blue Bottle", "blue bottle", 700, coffee);
            Ok((chk, coffee_id))
        })
        .unwrap()
}

#[tokio::test]
async fn android_api() {
    let h = start(&[]).await;
    let http = Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();

    // Before an account exists, login says so and status asks for setup.
    let r = http.post(h.url("/api/v1/login")).json(&json!({"username": "admin", "password": "whatever"})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    let st: Value = http.get(h.url("/api/v1/status")).send().await.unwrap().json().await.unwrap();
    assert_eq!(st["setup_required"], true);
    h.sign_up().await;
    let st: Value = http.get(h.url("/api/v1/status")).send().await.unwrap().json().await.unwrap();
    assert_eq!(st["setup_required"], false);
    let r = http.post(h.url("/api/v1/setup")).json(&json!({"username": "eve", "password": "a long passphrase"})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT, "setup cannot run twice");
    let (checking, coffee_id) = seed(&h);

    // ---- sign in
    let r = http.post(h.url("/api/v1/login")).json(&json!({"username": "admin", "password": "wrong password"})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "Wrong username or password.");
    let r = http.post(h.url("/api/v1/login")).json(&json!({"username": "someone", "password": "a long passphrase"})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "right password, wrong username");
    assert_eq!(http.get(h.url("/api/v1/summary")).send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert_eq!(http.get(h.url("/api/v1/summary")).bearer_auth("not-a-token").send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    let r = http.post(h.url("/api/v1/login")).json(&json!({"username": "Admin", "password": "a long passphrase"})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let token = r.json::<Value>().await.unwrap()["token"].as_str().unwrap().to_string();
    let app = App { base: h.base.clone(), http: http.clone(), token };

    // ---- summary matches the seeded month
    let s = app.get("/api/v1/summary").await;
    assert_eq!(s["income_cents"], 300000);
    assert_eq!(s["spent_cents"], 8000 + 650 + 700);
    assert_eq!(s["left_cents"], 300000 - 9350);
    assert_eq!(s["categories"][0]["name"], "Groceries");
    assert_eq!(s["net_worth"]["total_cents"], 500000 - 20000);
    assert_eq!(s["paychecks"][0]["cents"], 300000);
    assert_eq!(s["is_current_month"], true);
    let w = app.get("/api/v1/widget").await;
    assert_eq!(w["net_worth_cents"], 480000);
    assert_eq!(w["recent"].as_array().unwrap().len(), 4);

    // ---- transactions: filters and detail
    let t = app.get("/api/v1/transactions?q=bottle").await;
    assert_eq!(t["total"], 2);
    assert_eq!(t["items"][0]["account"], "Checking ••0000");
    let t = app.get(&format!("/api/v1/transactions?account={checking}&min=50")).await;
    assert_eq!(t["total"], 2, "payroll and groceries are at least $50");
    let d = app.get(&format!("/api/v1/transactions/{coffee_id}")).await;
    assert_eq!(d["category"], "Restaurants & coffee");
    assert_eq!(d["has_rule"], false);
    assert_eq!(app.send(reqwest::Method::GET, "/api/v1/transactions/999999", None).await.status(), 404);

    // ---- edit: recategorise with a rule; the other Blue Bottle follows
    let cats = app.get("/api/v1/categories").await;
    let groceries = cats.as_array().unwrap().iter().find(|c| c["name"] == "Groceries").unwrap()["id"].as_i64().unwrap();
    let r = app
        .send(reqwest::Method::POST, &format!("/api/v1/transactions/{coffee_id}"), Some(json!({"category_id": groceries, "note": "beans", "make_rule": true})))
        .await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap()["rule_updated"], 1);
    let d = app.get(&format!("/api/v1/transactions/{coffee_id}")).await;
    assert_eq!((d["category"].as_str(), d["note"].as_str(), d["has_rule"].as_bool()), (Some("Groceries"), Some("beans"), Some(true)));
    let r = app.send(reqwest::Method::POST, &format!("/api/v1/transactions/{coffee_id}"), Some(json!({"category_id": 99999}))).await;
    assert_eq!(r.status(), 400);
    let rules = app.get("/api/v1/rules").await;
    assert_eq!(rules[0]["merchant"], "blue bottle");
    let rule_id = rules[0]["id"].as_i64().unwrap();
    assert_eq!(app.send(reqwest::Method::DELETE, &format!("/api/v1/rules/{rule_id}"), None).await.status(), 204);
    assert_eq!(app.get("/api/v1/rules").await.as_array().unwrap().len(), 0);

    // ---- accounts: manual account lifecycle
    let r = app.send(reqwest::Method::POST, "/api/v1/accounts", Some(json!({"name": "House", "account_type": "property", "balance": "350,000"}))).await;
    assert_eq!(r.status(), 201);
    let house = r.json::<Value>().await.unwrap()["id"].as_i64().unwrap();
    let r = app.send(reqwest::Method::POST, "/api/v1/accounts", Some(json!({"name": "", "account_type": "property", "balance": "1"}))).await;
    assert_eq!(r.status(), 400);
    let a = app.get("/api/v1/accounts").await;
    assert_eq!(a["net_worth"]["total_cents"], 480000 + 35_000_000);
    let r = app.send(reqwest::Method::POST, &format!("/api/v1/accounts/{house}"), Some(json!({"balance": "360000", "hidden": false}))).await;
    assert_eq!(r.status(), 200);
    assert_eq!(app.get(&format!("/api/v1/accounts/{house}")).await["balance_cents"], 36_000_000);
    let acct = app.get(&format!("/api/v1/accounts/{checking}")).await;
    assert_eq!(acct["recent"].as_array().unwrap().len(), 4);
    assert_eq!(acct["type_label"], "Cash · Checking");
    assert_eq!(app.send(reqwest::Method::DELETE, &format!("/api/v1/accounts/{checking}"), None).await.status(), 400, "Plaid accounts stay");
    assert_eq!(app.send(reqwest::Method::DELETE, &format!("/api/v1/accounts/{house}"), None).await.status(), 204);

    // ---- digests
    let digest = h
        .state
        .db
        .with(|c| {
            let ids: Vec<i64> = c.prepare("SELECT id FROM transactions")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            Ok(arthasastr::sync::create_digest(c, None, &ids, "2026-01-01T00:00:00Z")?.0)
        })
        .unwrap();
    let list = app.get("/api/v1/digests").await;
    assert_eq!(list["digests"][0]["id"], digest);
    let one = app.get(&format!("/api/v1/digests/{digest}")).await;
    assert_eq!(one["count"], 4);
    assert_eq!(one["groups"][0]["account"], "Checking ••0000");

    // ---- the website still works side by side, and its pages are unchanged
    assert!(h.get_ok("/transactions?q=bottle").await.contains("Blue Bottle"));

    // ---- a password change signs the app out; logout revokes the token
    let r = h.post_form("/settings/password", &[("current", "a long passphrase"), ("password", "another long one"), ("confirm", "another long one")]).await;
    assert_eq!(r.status(), 303);
    assert_eq!(app.send(reqwest::Method::GET, "/api/v1/summary", None).await.status(), 401);
    let r = http.post(h.url("/api/v1/login")).json(&json!({"username": "admin", "password": "another long one"})).send().await.unwrap();
    let app = App { token: r.json::<Value>().await.unwrap()["token"].as_str().unwrap().into(), ..app };
    assert_eq!(app.send(reqwest::Method::POST, "/api/v1/logout", None).await.status(), 204);
    assert_eq!(app.send(reqwest::Method::GET, "/api/v1/summary", None).await.status(), 401);
}

#[tokio::test]
async fn first_run_from_the_app() {
    let h = start(&[]).await;
    let http = Client::new();
    let bad = http.post(h.url("/api/v1/setup")).json(&json!({"username": "two words", "password": "a long passphrase"})).send().await.unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let short = http.post(h.url("/api/v1/setup")).json(&json!({"username": "chai", "password": "short"})).send().await.unwrap();
    assert_eq!(short.status(), StatusCode::BAD_REQUEST);
    let r = http.post(h.url("/api/v1/setup")).json(&json!({"username": "chai", "password": "a long passphrase"})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["username"], "chai");
    let me: Value = http.get(h.url("/api/v1/me")).bearer_auth(body["token"].as_str().unwrap()).send().await.unwrap().json().await.unwrap();
    assert_eq!(me["username"], "chai");

    // The website now asks for that username too.
    let r = h.post_form("/login", &[("username", "admin"), ("password", "a long passphrase"), ("next", "/")]).await;
    assert_eq!(r.status(), 401);
    let r = h.post_form("/login", &[("username", "chai"), ("password", "a long passphrase"), ("next", "/")]).await;
    assert_eq!(r.status(), 303);
    // ...and the username can be changed there.
    let r = h.post_form("/settings/username", &[("current", "a long passphrase"), ("username", "chaitanya")]).await;
    assert_eq!(r.status(), 303);
    let r = http.post(h.url("/api/v1/login")).json(&json!({"username": "chaitanya", "password": "a long passphrase"})).send().await.unwrap();
    assert_eq!(r.status(), 200);
}

#[tokio::test]
async fn budgets_api_widget_and_pages() {
    let h = start(&[]).await;
    h.sign_up().await;
    seed(&h);
    let http = Client::new();
    let r = http.post(h.url("/api/v1/login")).json(&json!({"username": "admin", "password": "a long passphrase"})).send().await.unwrap();
    let app = App { base: h.base.clone(), http, token: r.json::<Value>().await.unwrap()["token"].as_str().unwrap().into() };
    let cat = |name: &str| h.query_i64(&format!("SELECT id FROM categories WHERE name = '{name}'"));
    let (groceries, coffee, pay) = (cat("Groceries"), cat("Restaurants & coffee"), cat("Paycheck"));
    let n_expense = h.query_i64("SELECT count(*) FROM categories WHERE kind = 'expense'");

    // Every spending category is listed, none budgeted yet.
    let b = app.get("/api/v1/budgets").await;
    assert_eq!(b["any"], false);
    assert_eq!(b["items"].as_array().unwrap().len() as i64, n_expense);
    assert_eq!(app.get("/api/v1/widget").await["budgets"]["items"].as_array().unwrap().len(), 0);

    // Set one from the app.
    let r = app.send(reqwest::Method::POST, &format!("/api/v1/budgets/{groceries}"), Some(json!({"limit": "100", "rollover": true}))).await;
    assert_eq!(r.status(), 200);
    let b: Value = r.json().await.unwrap();
    let g = &b["items"][0];
    assert_eq!((g["category_id"].as_i64(), g["limit_cents"].as_i64(), g["spent_cents"].as_i64(), g["left_cents"].as_i64()), (Some(groceries), Some(10000), Some(8000), Some(2000)));
    assert_eq!(g["rollover"], true);
    assert_eq!(b["total"]["left_cents"], 2000);
    assert_eq!(app.send(reqwest::Method::POST, &format!("/api/v1/budgets/{groceries}"), Some(json!({"limit": "abc"}))).await.status(), 400);
    assert_eq!(app.send(reqwest::Method::POST, &format!("/api/v1/budgets/{pay}"), Some(json!({"limit": "5"}))).await.status(), 400);
    assert_eq!(app.send(reqwest::Method::POST, "/api/v1/budgets/99999", Some(json!({"limit": "5"}))).await.status(), 404);

    // The widget and the app's home get only budgeted categories.
    let w = app.get("/api/v1/widget").await;
    assert_eq!(w["budgets"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(w["budgets"]["items"][0]["name"], "Groceries");
    assert_eq!(app.get("/api/v1/summary").await["budgets"]["any"], true);

    // The website: the edit page shows the limit; saving the form sets another.
    let page = h.get_ok("/budgets").await;
    assert!(page.contains(&format!("name=\"limit_{groceries}\" id=\"limit_{groceries}\" value=\"100\"")), "{page}");
    let (gk, ck, cr) = (format!("limit_{groceries}"), format!("limit_{coffee}"), format!("rollover_{groceries}"));
    let r = h.post_form("/budgets", &[(gk.as_str(), "100"), (cr.as_str(), "1"), (ck.as_str(), "abc")]).await;
    assert_eq!(r.status(), 303);
    assert_eq!(h.query_i64(&format!("SELECT count(*) FROM budgets WHERE category_id = {coffee}")), 0, "a bad field saves nothing");
    let r = h.post_form("/budgets", &[(gk.as_str(), "100"), (cr.as_str(), "1"), (ck.as_str(), "10")]).await;
    assert_eq!(r.status(), 303);
    assert_eq!(r.headers()["location"], "/");
    let home = h.get_ok("/").await;
    assert!(home.contains("$20 left"), "groceries");
    assert!(home.contains("$4 over"), "coffee: $13.50 of $10");
    assert!(h.get_ok("/settings").await.contains("href=\"/budgets\""));

    // Clearing a field removes that budget.
    let r = h.post_form("/budgets", &[(gk.as_str(), ""), (ck.as_str(), "10")]).await;
    assert_eq!(r.status(), 303);
    let b = app.get("/api/v1/budgets").await;
    let g = b["items"].as_array().unwrap().iter().find(|i| i["category_id"] == groceries).unwrap().clone();
    assert!(g["limit_cents"].is_null());
    assert_eq!(g["rollover"], false);
}

#[tokio::test]
async fn trends_for_charts() {
    let h = start(&[]).await;
    h.sign_up().await;
    h.post_form("/accounts/manual", &[("name", "Cash"), ("account_type", "depository"), ("balance", "500")]).await;
    let v: serde_json::Value = h.get("/api/v1/trends").await.json().await.unwrap();
    assert_eq!(v["net_worth"][0]["cents"], 50_000, "today's value is live: {v}");
    assert_eq!(v["pace"]["comparable"], false);
    assert_eq!(v["months"].as_array().unwrap().len(), 0);
    let w: serde_json::Value = h.get("/api/v1/widget").await.json().await.unwrap();
    assert_eq!(w["trends"], v);
    assert!(h.get_ok("/trends").await.contains("the line appears tomorrow"));
    assert_eq!(h.get("/static/charts.js").await.status(), 200);
}

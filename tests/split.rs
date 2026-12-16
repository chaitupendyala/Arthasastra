//! Splitting a bill: upload, read, share, save to Splitwise, and the budget
//! counting only your share. Runs against fake Splitwise and Plaid servers.

mod common;

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use common::*;
use rusqlite::params;
use serde_json::{json, Value};

#[derive(Default)]
struct FakeSplitwise {
    created: Vec<Value>,
    updated: Vec<(i64, Value)>,
    deleted: Vec<i64>,
    fail_create: bool,
}

async fn fake_splitwise() -> (String, Shared<FakeSplitwise>) {
    let s: Shared<FakeSplitwise> = Arc::default();
    fn authed(h: &HeaderMap) {
        assert_eq!(h.get("authorization").unwrap(), "Bearer sw-key");
    }
    async fn me(h: HeaderMap) -> Json<Value> {
        authed(&h);
        Json(json!({"user": {"id": 100, "first_name": "Chai", "last_name": "P", "email": "me@x.io"}}))
    }
    async fn friends(h: HeaderMap) -> Json<Value> {
        authed(&h);
        Json(json!({"friends": [
            {"id": 202, "first_name": "Priya", "last_name": null, "email": "priya@x.io", "picture": {"medium": null}},
            {"id": 201, "first_name": "Ravi", "last_name": "K", "email": "ravi@x.io"}
        ]}))
    }
    async fn create(State(s): State<Shared<FakeSplitwise>>, h: HeaderMap, Json(b): Json<Value>) -> Json<Value> {
        authed(&h);
        let mut st = s.lock().unwrap();
        if st.fail_create {
            return Json(json!({"expenses": [], "errors": {"base": ["Shares don't add up"]}}));
        }
        st.created.push(b);
        Json(json!({"expenses": [{"id": 9000 + st.created.len() as i64}], "errors": {}}))
    }
    async fn update(State(s): State<Shared<FakeSplitwise>>, Path(id): Path<i64>, Json(b): Json<Value>) -> (StatusCode, Json<Value>) {
        let mut st = s.lock().unwrap();
        if st.deleted.contains(&id) {
            return (StatusCode::NOT_FOUND, Json(json!({"errors": {"base": ["Not found"]}})));
        }
        st.updated.push((id, b));
        (StatusCode::OK, Json(json!({"expenses": [{"id": id}], "errors": {}})))
    }
    async fn delete(State(s): State<Shared<FakeSplitwise>>, Path(id): Path<i64>) -> Json<Value> {
        s.lock().unwrap().deleted.push(id);
        Json(json!({"success": true}))
    }
    let router = Router::new()
        .route("/get_current_user", get(me))
        .route("/get_friends", get(friends))
        .route("/create_expense", post(create))
        .route("/update_expense/{id}", post(update))
        .route("/delete_expense/{id}", post(delete))
        .with_state(s.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (format!("http://{addr}"), s)
}

/// A one-page PDF with these lines of text (what an emailed receipt is).
fn pdf(lines: &[&str]) -> Vec<u8> {
    let mut content = String::from("BT /F1 11 Tf 20 380 Td 14 TL\n");
    for l in lines {
        content.push_str(&format!("({}) Tj T*\n", l.replace('(', "\\(").replace(')', "\\)")));
    }
    content.push_str("ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for off in offsets {
        out.extend(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    out
}

fn has(cmd: &str) -> bool {
    std::process::Command::new(cmd).arg("-v").output().is_ok()
}

fn seed_dinner(h: &Harness, cents: i64) -> i64 {
    let today = h.state.today();
    h.state
        .db
        .with(move |c| {
            let food: i64 = c.query_row("SELECT id FROM categories WHERE name = 'Restaurants & coffee'", [], |r| r.get(0))?;
            c.execute("INSERT INTO accounts (name, type, mask, current_cents) VALUES ('Card', 'credit', '1111', 0)", [])?;
            let acct = c.last_insert_rowid();
            c.execute(
                "INSERT INTO transactions (account_id, date, name, merchant_name, merchant_key, amount_cents, category_id, category_source, created_at, updated_at)
                 VALUES (?1, ?2, 'TAJ PALACE AUSTIN', 'Taj Palace', 'taj palace', ?3, ?4, 'plaid', 'now', 'now')",
                params![acct, today.to_string(), cents, food],
            )?;
            let id = c.last_insert_rowid();
            arthasastr::budgets::set_limit(c, food, Some(10_000), today, "now")?;
            Ok(id)
        })
        .unwrap()
}

fn food_spent(h: &Harness) -> i64 {
    let today = h.state.today();
    h.state
        .db
        .with(move |c| {
            let mb = arthasastr::budgets::month_budgets(c, today, today)?;
            Ok(mb.lines.iter().find(|l| l.name == "Restaurants & coffee").unwrap().spent)
        })
        .unwrap()
}

async fn json_of(r: reqwest::Response, code: u16) -> Value {
    let status = r.status().as_u16();
    let body = r.text().await.unwrap();
    assert_eq!(status, code, "{body}");
    serde_json::from_str(&body).unwrap()
}

#[tokio::test]
async fn split_a_dinner_with_friends() {
    if !has("pdftotext") {
        eprintln!("skipping: pdftotext is not installed");
        return;
    }
    let (sw_url, sw) = fake_splitwise().await;
    let h = start(&[("SPLITWISE_API_KEY", "sw-key"), ("SPLITWISE_BASE_URL", &sw_url)]).await;
    h.sign_up().await;
    let id = seed_dinner(&h, 6500);
    let api = format!("/api/v1/transactions/{id}");
    assert_eq!(food_spent(&h), 6500);

    // The transaction page offers to split it.
    assert!(h.get_ok(&format!("/transactions/{id}")).await.contains("Upload bill and split"));
    assert!(h.get_ok(&format!("/transactions/{id}/split")).await.contains("/static/split.js"));

    // ---- a fresh split: just you, and your Splitwise friends to pick from
    let v = json_of(h.get(&format!("{api}/split")).await, 200).await;
    assert_eq!(v["sheet"]["people"], json!([{"id": "me", "name": "You", "splitwise_id": 100}]));
    assert_eq!(v["splitwise"]["friends"][0]["name"], "Priya", "sorted by name");
    assert_eq!(v["splitwise"]["friends"][1]["name"], "Ravi K");
    assert_eq!(v["sheet"]["description"], "Taj Palace");
    assert!(v["receipt"].is_null());

    // ---- upload: not a bill, then the bill as a PDF
    let r = h.client.post(h.url(&format!("{api}/receipt"))).header("origin", &h.base).header("content-type", "text/html").body("<html>").send().await.unwrap();
    assert_eq!(r.status(), 400);
    let bill = pdf(&["TAJ PALACE", "Paneer Tikka        20.00", "Garlic Naan         10.00", "Chicken Biryani     20.00", "Subtotal            50.00", "Tax                  4.00", "Total               54.00", "VISA 1234           54.00"]);
    let r = h.client.post(h.url(&format!("{api}/receipt"))).header("origin", &h.base).header("content-type", "application/pdf").body(bill.clone()).send().await.unwrap();
    let v = json_of(r, 200).await;
    let lines = v["sheet"]["lines"].as_array().unwrap();
    let got: Vec<(String, String, i64)> = lines.iter().map(|l| (l["kind"].as_str().unwrap().into(), l["name"].as_str().unwrap().into(), l["cents"].as_i64().unwrap())).collect();
    assert_eq!(
        got,
        vec![
            ("item".into(), "Paneer Tikka".into(), 2000),
            ("item".into(), "Garlic Naan".into(), 1000),
            ("item".into(), "Chicken Biryani".into(), 2000),
            ("tax".into(), "Tax".into(), 400),
            ("tip".into(), "Tip".into(), 1100),
        ]
    );
    assert!(v["notes"][0].as_str().unwrap().contains("$11.00 tip"), "{}", v["notes"]);
    assert_eq!(v["receipt"]["parser"], "tesseract");
    assert_eq!(v["matches_charge"], true);
    let r = h.get(&format!("{api}/receipt")).await;
    assert_eq!(r.headers()["content-type"], "application/pdf");
    assert_eq!(r.bytes().await.unwrap().to_vec(), bill, "the bill is kept as uploaded");

    // Unsaved, nothing changes yet.
    assert_eq!(food_spent(&h), 6500);
    assert!(h.get_ok(&format!("/transactions/{id}")).await.contains("Continue splitting"));

    // ---- who had what: paneer you; naan you and Ravi; biryani Ravi and Priya
    let mut sheet = v["sheet"].clone();
    sheet["people"].as_array_mut().unwrap().extend([json!({"id": "201", "name": "Ravi K", "splitwise_id": 201}), json!({"id": "202", "name": "Priya", "splitwise_id": 202})]);
    sheet["lines"][0]["shares"] = json!({"me": 1});
    sheet["lines"][1]["shares"] = json!({"me": 1, "201": 1});
    let d = json_of(h.post_json(&format!("{api}/split/draft"), json!({"sheet": sheet})).await, 200).await;
    assert!(d["computed"]["problems"][0].as_str().unwrap().contains("Chicken Biryani"), "{}", d["computed"]["problems"]);
    let r = h.post_json(&format!("{api}/split"), json!({"sheet": sheet})).await;
    assert_eq!(r.status(), 400, "can't save with an item nobody had");

    sheet["lines"][2]["shares"] = json!({"201": 1, "202": 1});
    let d = json_of(h.post_json(&format!("{api}/split/draft"), json!({"sheet": sheet})).await, 200).await;
    // Items: you 25, Ravi 15, Priya 10. Tax and tip (15) follow that: 7.50 / 4.50 / 3.00.
    let totals: Vec<i64> = d["computed"]["people"].as_array().unwrap().iter().map(|p| p["total"].as_i64().unwrap()).collect();
    assert_eq!(totals, vec![3250, 1950, 1300]);
    assert_eq!(d["computed"]["my_share"], 3250);

    // A stranger can't be put on the bill.
    let mut bad = sheet.clone();
    bad["people"].as_array_mut().unwrap().push(json!({"id": "999", "name": "Mallory", "splitwise_id": 999}));
    assert_eq!(h.post_json(&format!("{api}/split/draft"), json!({"sheet": bad})).await.status(), 400);

    // ---- Splitwise refuses: nothing is saved
    sw.lock().unwrap().fail_create = true;
    let r = h.post_json(&format!("{api}/split"), json!({"sheet": sheet})).await;
    assert_eq!(r.status(), 502);
    assert!(r.text().await.unwrap().contains("Shares don't add up"));
    assert_eq!(food_spent(&h), 6500);
    sw.lock().unwrap().fail_create = false;

    // ---- save
    let v = json_of(h.post_json(&format!("{api}/split"), json!({"sheet": sheet})).await, 200).await;
    assert_eq!(v["saved"]["my_share_cents"], 3250);
    assert_eq!(v["saved"]["splitwise_expense_id"], 9001);
    assert_eq!(v["saved"]["unsaved_changes"], false);
    {
        let s = sw.lock().unwrap();
        let b = &s.created[0];
        assert_eq!(b["cost"], "65.00");
        assert_eq!(b["description"], "Taj Palace");
        assert_eq!(b["currency_code"], "USD");
        assert_eq!(b["group_id"], 0);
        assert_eq!((b["users__0__user_id"].clone(), b["users__0__paid_share"].clone(), b["users__0__owed_share"].clone()), (json!(100), json!("65.00"), json!("32.50")));
        assert_eq!((b["users__1__user_id"].clone(), b["users__1__paid_share"].clone(), b["users__1__owed_share"].clone()), (json!(201), json!("0.00"), json!("19.50")));
        assert_eq!((b["users__2__user_id"].clone(), b["users__2__owed_share"].clone()), (json!(202), json!("13.00")));
    }
    // Only your share counts now: budgets, home page, activity, the transaction.
    assert_eq!(food_spent(&h), 3250);
    let summary: Value = h.get("/api/v1/summary").await.json().await.unwrap();
    assert_eq!(summary["spent_cents"], 3250);
    assert!(h.get_ok("/transactions").await.contains("Your share $32.50"));
    let page = h.get_ok(&format!("/transactions/{id}")).await;
    assert!(page.contains("Your share $32.50") && page.contains("on Splitwise"), "{page}");
    let t: Value = h.get(&api).await.json().await.unwrap();
    assert_eq!(t["split"], json!({"my_share_cents": 3250, "total_cents": 6500, "on_splitwise": true}));
    let list: Value = h.get("/api/v1/transactions").await.json().await.unwrap();
    assert_eq!(list["items"][0]["my_share_cents"], 3250);

    // ---- edit: Priya's biryani was actually all Ravi's; the same expense is updated
    sheet["lines"][2]["shares"] = json!({"201": 1});
    sheet["people"].as_array_mut().unwrap().pop();
    let v = json_of(h.post_json(&format!("{api}/split"), json!({"sheet": sheet})).await, 200).await;
    assert_eq!(v["saved"]["splitwise_expense_id"], 9001);
    {
        let s = sw.lock().unwrap();
        assert_eq!(s.created.len(), 1);
        assert_eq!(s.updated[0].0, 9001);
        assert_eq!(s.updated[0].1["users__1__owed_share"], "32.50");
        assert!(s.updated[0].1.get("users__2__user_id").is_none());
    }

    // ---- a split the charge no longer matches (the tip posted later) is flagged
    h.state.db.with(move |c| Ok(c.execute("UPDATE transactions SET amount_cents = 7000 WHERE id = ?1", [id])?)).unwrap();
    assert!(h.get_ok(&format!("/transactions/{id}")).await.contains("Update the split to match"));
    h.state.db.with(move |c| Ok(c.execute("UPDATE transactions SET amount_cents = 6500 WHERE id = ?1", [id])?)).unwrap();

    // ---- remove: the full charge counts again and the expense is deleted
    let r = h.client.delete(h.url(&format!("{api}/split"))).header("origin", &h.base).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(sw.lock().unwrap().deleted, vec![9001]);
    assert_eq!(food_spent(&h), 6500);
    assert_eq!(h.query_i64("SELECT count(*) FROM splits"), 0);

    // Money coming in can't be split.
    h.state.db.with(move |c| Ok(c.execute("UPDATE transactions SET amount_cents = -6500 WHERE id = ?1", [id])?)).unwrap();
    assert_eq!(h.get(&format!("{api}/split")).await.status(), 400);
}

#[tokio::test]
async fn reads_a_photo_on_the_pi() {
    if !has("tesseract") {
        eprintln!("skipping: tesseract is not installed");
        return;
    }
    let h = start(&[]).await;
    h.sign_up().await;
    let id = seed_dinner(&h, 6277);
    let photo = include_bytes!("fixtures/receipt.jpg").to_vec();
    let r = h
        .client
        .post(h.url(&format!("/api/v1/transactions/{id}/receipt")))
        .header("origin", &h.base)
        .header("content-type", "image/jpeg")
        .body(photo)
        .send()
        .await
        .unwrap();
    let v = json_of(r, 200).await;
    let lines = v["sheet"]["lines"].as_array().unwrap();
    let cents: Vec<i64> = lines.iter().map(|l| l["cents"].as_i64().unwrap()).collect();
    assert_eq!(cents, vec![1899, 700, 2150, 450, 600, 478], "{}", v["receipt"]["text"]);
    assert_eq!(lines[5]["kind"], "tax");
    assert_eq!(v["matches_charge"], true);
    assert!(v["notes"].as_array().unwrap().is_empty(), "{}", v["notes"]);
    // Without Splitwise you can still split, but only with yourself.
    assert!(v["splitwise"]["error"].as_str().unwrap().contains("SPLITWISE_API_KEY"));
}

#[tokio::test]
async fn a_split_survives_the_charge_posting() {
    let (sw_url, _sw) = fake_splitwise().await;
    let h = start(&[("SPLITWISE_API_KEY", "sw-key"), ("SPLITWISE_BASE_URL", &sw_url)]).await;
    h.sign_up().await;
    let today = h.state.today().to_string();
    let food = ("FOOD_AND_DRINK", "FOOD_AND_DRINK_RESTAURANT");
    h.queue(vec![page(vec![txn("pend-1", "acc-cc", 40.0, &today, "PIZZA PLACE", Some("Pizza Place"), true, None, food)], vec![], vec![], "c1", false)]);
    assert_eq!(h.post_json("/api/exchange", json!({"public_token": "public-sandbox-1", "institution_name": "Chase"})).await.status(), 200);
    h.wait_runs(1).await;
    let pending_id = h.query_i64("SELECT id FROM transactions WHERE plaid_transaction_id = 'pend-1'");

    let sheet = json!({
        "description": "Pizza",
        "people": [{"id": "me", "name": "You"}, {"id": "201", "name": "Ravi K", "splitwise_id": 201}],
        "lines": [{"kind": "item", "name": "Large pie", "cents": 4000, "shares": {"me": 1, "201": 1}}]
    });
    let r = h.post_json(&format!("/api/v1/transactions/{pending_id}/split"), json!({"sheet": sheet})).await;
    json_of(r, 200).await;

    // The posted charge (with the tip) replaces the pending one.
    h.queue(vec![page(
        vec![txn("post-1", "acc-cc", 46.0, &today, "PIZZA PLACE", Some("Pizza Place"), false, Some("pend-1"), food)],
        vec![],
        vec!["pend-1"],
        "c2",
        false,
    )]);
    let r = h.post_form("/sync", &[]).await;
    assert_eq!(r.status(), 303);
    h.wait_runs(2).await;
    let posted_id = h.query_i64("SELECT id FROM transactions WHERE plaid_transaction_id = 'post-1'");
    assert_eq!(h.query_i64("SELECT transaction_id FROM splits"), posted_id, "the split moved to the posted charge");
    assert_eq!(h.query_i64("SELECT my_share_cents FROM splits"), 2000);
    let page = h.get_ok(&format!("/transactions/{posted_id}")).await;
    assert!(page.contains("Your share $20.00"));
    assert!(page.contains("Update the split to match"), "the tip isn't in the split yet");
}

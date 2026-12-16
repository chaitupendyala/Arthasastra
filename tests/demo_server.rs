//! Not a test: `cargo test --test demo_server -- --ignored --nocapture`
//! starts the app with three months of realistic fake data for manual
//! browsing and screenshots. Password: "a long passphrase".

mod common;

use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Duration;
use common::*;
use serde_json::{json, Value};

/// Splitwise with a few friends; expenses are accepted and forgotten.
async fn demo_splitwise() -> String {
    let router = Router::new()
        .route("/get_current_user", get(|| async { Json(json!({"user": {"id": 1, "first_name": "Demo", "last_name": "User"}})) }))
        .route(
            "/get_friends",
            get(|| async {
                Json(json!({"friends": [
                    {"id": 11, "first_name": "Ananya", "last_name": "Rao", "email": "ananya@example.com"},
                    {"id": 12, "first_name": "Marcus", "last_name": "Lee", "email": "marcus@example.com"},
                    {"id": 13, "first_name": "Priya", "last_name": "S", "email": "priya@example.com"},
                    {"id": 14, "first_name": "Sam", "last_name": "Ortiz", "email": "sam@example.com"}
                ]}))
            }),
        )
        .route("/create_expense", post(|| async { Json(json!({"expenses": [{"id": 501}], "errors": {}})) }))
        .route("/update_expense/{id}", post(|| async { Json(json!({"expenses": [{"id": 501}], "errors": {}})) }))
        .route("/delete_expense/{id}", post(|| async { Json(json!({"success": true})) }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{addr}")
}

#[tokio::test]
#[ignore]
async fn demo_server() {
    let splitwise = demo_splitwise().await;
    let h = start(&[("SPLITWISE_API_KEY", "demo"), ("SPLITWISE_BASE_URL", &splitwise)]).await;
    h.sign_up().await;
    let today = h.state.today();
    let d = |n: i64| (today - Duration::days(n)).to_string();

    let mut history: Vec<Value> = vec![];
    let mut id = 0;
    let mut push = |acct: &str, amt: f64, days: i64, name: &str, merchant: Option<&str>, pfc: (&str, &str)| {
        id += 1;
        history.push(txn(&format!("h{id}"), acct, amt, &d(days), name, merchant, false, None, pfc));
    };
    for k in 0..7 {
        push("acc-chk", -3125.40, 4 + k * 14, "ACME CORP PAYROLL", Some("Acme Corp"), ("INCOME", "INCOME_WAGES"));
    }
    for m in 0..3 {
        let base = 3 + m * 30;
        push("acc-chk", 1850.0, base + 1, "BELL APARTMENTS RENT", Some("Bell Apartments"), ("RENT_AND_UTILITIES", "RENT_AND_UTILITIES_RENT"));
        push("acc-chk", 92.0 + m as f64 * 7.0, base + 8, "AUSTIN ENERGY", Some("Austin Energy"), ("RENT_AND_UTILITIES", "RENT_AND_UTILITIES_GAS_AND_ELECTRICITY"));
        push("acc-cc", 15.49, base + 2, "NETFLIX.COM", Some("Netflix"), ("ENTERTAINMENT", "ENTERTAINMENT_TV_AND_MOVIES"));
        push("acc-cc", 11.99, base + 5, "SPOTIFY USA", Some("Spotify"), ("ENTERTAINMENT", "ENTERTAINMENT_MUSIC_AND_AUDIO"));
        push("acc-cc", 72.0, base + 12, "T-MOBILE", Some("T-Mobile"), ("RENT_AND_UTILITIES", "RENT_AND_UTILITIES_TELEPHONE"));
        push("acc-chk", 600.0, base + 6, "CHASE CREDIT CRD AUTOPAY", None, ("LOAN_PAYMENTS", "LOAN_PAYMENTS_CREDIT_CARD_PAYMENT"));
        push("acc-cc", -600.0, base + 6, "PAYMENT THANK YOU", None, ("LOAN_PAYMENTS", "LOAN_PAYMENTS_CREDIT_CARD_PAYMENT"));
        push("acc-chk", 450.0, base + 3, "TESLA INSURANCE", Some("Tesla Insurance"), ("GENERAL_SERVICES", "GENERAL_SERVICES_INSURANCE"));
    }
    for w in 0..13 {
        push("acc-cc", 64.0 + (w % 4) as f64 * 11.3, 2 + w * 7, "H-E-B #455", Some("H-E-B"), ("FOOD_AND_DRINK", "FOOD_AND_DRINK_GROCERIES"));
        push("acc-cc", 18.5 + (w % 3) as f64 * 9.0, 1 + w * 7, "TORCHYS TACOS", Some("Torchy's Tacos"), ("FOOD_AND_DRINK", "FOOD_AND_DRINK_RESTAURANT"));
        push("acc-cc", 6.25, 3 + w * 7, "SQ *MOZART'S COFFEE", Some("Mozart's Coffee"), ("FOOD_AND_DRINK", "FOOD_AND_DRINK_COFFEE"));
        if w % 2 == 0 {
            push("acc-cc", 38.0 + w as f64, 5 + w * 7, "TESLA SUPERCHARGER", Some("Tesla Supercharger"), ("TRANSPORTATION", "TRANSPORTATION_GAS"));
            push("acc-cc", 29.99 + w as f64 * 4.1, 4 + w * 7, "AMAZON MKTPL", Some("Amazon"), ("GENERAL_MERCHANDISE", "GENERAL_MERCHANDISE_ONLINE_MARKETPLACES"));
        }
    }
    push("acc-cc", 212.40, 20, "DELTA AIR LINES", Some("Delta"), ("TRAVEL", "TRAVEL_FLIGHTS"));
    push("acc-cc", 45.0, 16, "CVS PHARMACY", Some("CVS"), ("MEDICAL", "MEDICAL_PHARMACIES_AND_SUPPLEMENTS"));
    push("acc-cc", -24.99, 9, "AMAZON REFUND", Some("Amazon"), ("GENERAL_MERCHANDISE", "GENERAL_MERCHANDISE_ONLINE_MARKETPLACES"));

    h.queue(vec![page(history, vec![], vec![], "c1", false)]);
    h.post_json("/api/exchange", json!({"public_token": "public-sandbox-1", "institution_name": "Chase"})).await;
    h.wait_runs(1).await;

    // A later sync with genuinely new activity -> a digest
    h.queue(vec![page(
        vec![
            txn("n1", "acc-cc", 7.85, &d(0), "SQ *MOZART'S COFFEE", Some("Mozart's Coffee"), true, None, ("FOOD_AND_DRINK", "FOOD_AND_DRINK_COFFEE")),
            txn("n2", "acc-cc", 54.12, &d(0), "H-E-B #455", Some("H-E-B"), true, None, ("FOOD_AND_DRINK", "FOOD_AND_DRINK_GROCERIES")),
            txn("n3", "acc-chk", 120.0, &d(1), "ZELLE TRANSFER", None, false, None, ("TRANSFER_OUT", "TRANSFER_OUT_ACCOUNT_TRANSFER")),
            txn("n4", "acc-cc", 64.30, &d(1), "TARGET 00012", Some("Target"), false, None, ("GENERAL_MERCHANDISE", "GENERAL_MERCHANDISE_SUPERSTORES")),
            // A dinner you paid for everyone (tests/fixtures/receipt.jpg is its bill).
            txn("n5", "acc-cc", 75.00, &d(0), "TAJ PALACE AUSTIN", Some("Taj Palace"), false, None, ("FOOD_AND_DRINK", "FOOD_AND_DRINK_RESTAURANT")),
        ],
        vec![],
        vec![],
        "c2",
        false,
    )]);
    h.post_form("/sync", &[]).await;
    h.post_form("/accounts/manual", &[("name", "Fidelity 401(k)"), ("account_type", "investment"), ("balance", "48210.55")]).await;
    h.post_form("/accounts/manual", &[("name", "Cash"), ("account_type", "depository"), ("balance", "240")]).await;

    // A few budgets so the home page and the widget have something to show.
    let budgets: Vec<(String, &str)> = [("Groceries", "300"), ("Restaurants & coffee", "150"), ("Shopping", "120"), ("Transportation", "100"), ("Entertainment", "40")]
        .into_iter()
        .map(|(name, limit)| (format!("limit_{}", h.query_i64(&format!("SELECT id FROM categories WHERE name = '{name}'"))), limit))
        .collect();
    let form: Vec<(&str, &str)> = budgets.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    h.post_form("/budgets", &form).await;

    println!("DEMO_URL={}", h.base);
    std::fs::write("/tmp/demo_url", &h.base).unwrap();
    tokio::time::sleep(std::time::Duration::from_secs(900)).await;
}

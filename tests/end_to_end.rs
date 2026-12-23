//! The whole product, driven over HTTP against fake Plaid and ntfy.

mod common;

use chrono::Duration;
use common::*;
use serde_json::json;

fn day(h: &Harness, days_ago: i64) -> String {
    (h.state.today() - Duration::days(days_ago)).to_string()
}

fn net_worth_in(html: &str) -> String {
    let start = html.find("id=\"net-worth\">").expect("net worth in header") + "id=\"net-worth\">".len();
    html[start..start + html[start..].find('<').unwrap()].to_string()
}

const PAYROLL: (&str, &str) = ("INCOME", "INCOME_WAGES");
const TV: (&str, &str) = ("ENTERTAINMENT", "ENTERTAINMENT_TV_AND_MOVIES");
const CARD_PAYMENT: (&str, &str) = ("LOAN_PAYMENTS", "LOAN_PAYMENTS_CREDIT_CARD_PAYMENT");
const GROCERY: (&str, &str) = ("FOOD_AND_DRINK", "FOOD_AND_DRINK_GROCERIES");
const COFFEE: (&str, &str) = ("FOOD_AND_DRINK", "FOOD_AND_DRINK_COFFEE");
const SHOP: (&str, &str) = ("GENERAL_MERCHANDISE", "GENERAL_MERCHANDISE_ONLINE_MARKETPLACES");

#[tokio::test]
async fn full_flow() {
    let h = start(&[("ARTHA_FAILURE_ALERT_AFTER", "2"), ("PLAID_ENV", "production")]).await;

    // ---- first run: setup, then sign-in is required everywhere
    let r = h.get("/").await;
    assert_eq!(r.status(), 303);
    assert_eq!(r.headers()["location"], "/login?next=/");
    let r = h.get("/login").await;
    assert_eq!(r.headers()["location"], "/setup");
    let r = h.post_form("/setup", &[("password", "short"), ("confirm", "short")]).await;
    assert_eq!(r.status(), 400);
    h.sign_up().await;
    assert_eq!(h.get("/setup").await.headers()["location"], "/login", "setup cannot be re-run");
    let home = h.get_ok("/").await;
    assert_eq!(net_worth_in(&home), "$0");
    assert!(home.contains("No accounts yet"));

    // ---- Plaid Link token: new link asks for transactions + 2 years of history
    let r = h.post_json("/api/link-token", json!({})).await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<serde_json::Value>().await.unwrap()["link_token"], "link-sandbox-abc");
    {
        let p = h.plaid.lock().unwrap();
        let body = &p.link_bodies[0];
        assert_eq!(body["products"], json!(["transactions"]));
        assert_eq!(body["transactions"]["days_requested"], 730);
        assert!(body.get("redirect_uri").is_none());
        assert!(body.get("access_token").is_none());
    }

    // ---- link a bank: the initial pull is history, so no notification
    h.queue(vec![page(
        vec![
            txn("pay-1", "acc-chk", -2500.0, &day(&h, 42), "ACME CORP PAYROLL", Some("Acme Corp"), false, None, PAYROLL),
            txn("pay-2", "acc-chk", -2500.0, &day(&h, 28), "ACME CORP PAYROLL", Some("Acme Corp"), false, None, PAYROLL),
            txn("pay-3", "acc-chk", -2500.0, &day(&h, 14), "ACME CORP PAYROLL", Some("Acme Corp"), false, None, PAYROLL),
            txn("nflx-1", "acc-cc", 15.49, &day(&h, 70), "NETFLIX.COM", Some("Netflix"), false, None, TV),
            txn("nflx-2", "acc-cc", 15.49, &day(&h, 40), "NETFLIX.COM", Some("Netflix"), false, None, TV),
            txn("nflx-3", "acc-cc", 15.49, &day(&h, 10), "NETFLIX.COM", Some("Netflix"), false, None, TV),
            txn("ccpay-chk", "acc-chk", 200.0, &day(&h, 5), "CHASE CREDIT CRD AUTOPAY", None, false, None, CARD_PAYMENT),
            txn("ccpay-cc", "acc-cc", -200.0, &day(&h, 5), "PAYMENT THANK YOU", None, false, None, CARD_PAYMENT),
            txn("heb", "acc-cc", 82.10, &day(&h, 3), "H-E-B #123", Some("H-E-B"), false, None, GROCERY),
            txn("rmv-me", "acc-chk", 9.99, &day(&h, 2), "OLD CHARGE", None, false, None, SHOP),
            txn("mod-me", "acc-cc", 30.0, &day(&h, 2), "TARGET", Some("Target"), false, None, SHOP),
        ],
        vec![],
        vec![],
        "c1",
        false,
    )]);
    let r = h.post_json("/api/exchange", json!({"public_token": "public-sandbox-1", "institution_name": "Chase"})).await;
    assert_eq!(r.status(), 200);
    h.wait_runs(1).await;
    assert_eq!(h.query_i64("SELECT count(*) FROM transactions"), 11);
    assert_eq!(h.query_i64("SELECT count(*) FROM digests"), 0, "backfill must not create a digest");
    assert!(h.pushes().is_empty(), "backfill must not notify");
    assert_eq!(h.query_i64("SELECT CAST(value AS INTEGER) FROM settings WHERE key='items_linked_total'"), 1);
    let home = h.get_ok("/").await;
    assert_eq!(net_worth_in(&home), "$750", "checking 1,000 minus card 250");

    // ---- second sync: Plaid reports a mutation mid-pagination, we restart
    h.queue(vec![
        page(vec![txn("coffee-p", "acc-chk", 6.50, &day(&h, 0), "SQ *BLUE BOTTLE", Some("Blue Bottle Coffee"), true, None, COFFEE)], vec![], vec![], "c2a", true),
        plaid_error("TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION", None),
        page(vec![txn("coffee-p", "acc-chk", 6.50, &day(&h, 0), "SQ *BLUE BOTTLE", Some("Blue Bottle Coffee"), true, None, COFFEE)], vec![], vec![], "c2a", true),
        page(
            vec![
                txn("amzn", "acc-cc", 45.0, &day(&h, 1), "AMAZON MKTPL", Some("Amazon"), false, None, SHOP),
                txn("pay-4", "acc-chk", -2500.0, &day(&h, 0), "ACME CORP PAYROLL", Some("Acme Corp"), false, None, PAYROLL),
                txn("late", "acc-chk", 12.0, &day(&h, 30), "OLD BOOKSTORE", None, false, None, SHOP),
            ],
            vec![txn("mod-me", "acc-cc", 35.0, &day(&h, 2), "TARGET", Some("Target"), false, None, SHOP)],
            vec!["rmv-me"],
            "c3",
            false,
        ),
    ]);
    let r = h.post_form("/sync", &[]).await;
    assert_eq!(r.status(), 303);
    {
        let p = h.plaid.lock().unwrap();
        let c: Vec<Option<&str>> = p.sync_cursors.iter().map(|c| c.as_deref()).collect();
        assert_eq!(c, vec![None, Some("c1"), Some("c2a"), Some("c1"), Some("c2a")], "restart from the original cursor");
    }
    assert_eq!(h.query_str("SELECT cursor FROM items").as_deref(), Some("c3"));
    assert_eq!(h.query_i64("SELECT count(*) FROM transactions WHERE plaid_transaction_id='rmv-me'"), 0);
    assert_eq!(h.query_i64("SELECT amount_cents FROM transactions WHERE plaid_transaction_id='mod-me'"), 3500);
    assert_eq!(h.query_i64("SELECT count(*) FROM transactions WHERE plaid_transaction_id='coffee-p'"), 1, "no duplicate from the restart");

    // the digest: 3 new (coffee, amazon, paycheck); the late 30-day-old one is filed silently
    assert_eq!(h.query_i64("SELECT txn_count FROM digests WHERE id=1"), 3);
    assert_eq!(h.query_i64("SELECT out_cents FROM digests WHERE id=1"), 5150);
    assert_eq!(h.query_i64("SELECT in_cents FROM digests WHERE id=1"), 250000);
    let pushes = h.pushes();
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0]["topic"], "money");
    assert_eq!(pushes[0]["title"], "3 new transactions");
    assert_eq!(pushes[0]["click"], "http://phone.test/digests/1");
    let msg = pushes[0]["message"].as_str().unwrap();
    assert!(msg.contains("$51.50 spent, $2,500.00 received"), "{msg}");
    assert!(msg.contains("Chase Checking ••0000: 2 ($6.50)"), "{msg}");
    assert!(msg.contains("Freedom Card ••1111: 1 ($45.00)"), "{msg}");
    assert_eq!(h.query_i64("SELECT pushed FROM digests WHERE id=1"), 1);

    let digest = h.get_ok("/digests/1").await;
    assert!(digest.contains("Chase Checking ••0000") && digest.contains("Freedom Card ••1111"));
    assert!(digest.contains("Blue Bottle Coffee") && digest.contains("Amazon") && digest.contains("Acme Corp"));
    assert!(digest.contains("Pending"));
    assert!(!digest.contains("Old Bookstore") && !digest.contains("OLD BOOKSTORE"));
    assert!(h.get_ok("/digests").await.contains("3 new transactions"));

    // ---- recategorise the pending coffee and make a rule
    let coffee_id = h.query_i64("SELECT id FROM transactions WHERE plaid_transaction_id='coffee-p'");
    let groceries = h.query_i64("SELECT id FROM categories WHERE name='Groceries'").to_string();
    let r = h.post_form(&format!("/transactions/{coffee_id}"), &[("category_id", groceries.as_str()), ("note", "beans")]).await;
    assert_eq!(r.status(), 303);
    let page_html = h.get_ok(&format!("/transactions/{coffee_id}")).await;
    assert!(page_html.contains("Saved."), "flash shown");
    assert!(!h.get_ok(&format!("/transactions/{coffee_id}")).await.contains("Saved."), "flash shown once");
    assert_eq!(h.query_i64("SELECT count(*) FROM rules"), 0);

    // a rule from one Netflix charge re-files the other two
    let services = h.query_i64("SELECT id FROM categories WHERE name='Services'").to_string();
    let nflx = h.query_i64("SELECT id FROM transactions WHERE plaid_transaction_id='nflx-3'");
    h.post_form(&format!("/transactions/{nflx}"), &[("category_id", services.as_str()), ("make_rule", "1")]).await;
    assert!(h.get_ok(&format!("/transactions/{nflx}")).await.contains("2 other transactions from Netflix updated"));
    assert_eq!(h.query_i64(&format!("SELECT count(*) FROM transactions WHERE merchant_key='netflix' AND category_id={services}")), 3);

    // ---- the pending coffee posts: edits carry over, nothing re-notified
    h.queue(vec![page(
        vec![txn("coffee", "acc-chk", 6.50, &day(&h, 0), "SQ *BLUE BOTTLE", Some("Blue Bottle Coffee"), false, Some("coffee-p"), COFFEE)],
        vec![],
        vec!["coffee-p"],
        "c4",
        false,
    )]);
    h.post_form("/sync", &[]).await;
    assert_eq!(h.pushes().len(), 1, "posting of an already-notified pending charge is not news");
    assert_eq!(h.query_i64("SELECT count(*) FROM transactions WHERE merchant_key='blue bottle coffee'"), 1);
    assert_eq!(h.query_str("SELECT note FROM transactions WHERE plaid_transaction_id='coffee'").as_deref(), Some("beans"));
    assert_eq!(h.query_i64("SELECT category_id FROM transactions WHERE plaid_transaction_id='coffee'").to_string(), groceries);
    assert_eq!(h.query_i64("SELECT pending FROM transactions WHERE plaid_transaction_id='coffee'"), 0);
    let new_id = h.query_i64("SELECT id FROM transactions WHERE plaid_transaction_id='coffee'");
    assert_eq!(h.query_i64(&format!("SELECT count(*) FROM digest_items WHERE transaction_id={new_id}")), 1, "digest link follows the posted txn");

    // ---- pages render with the right numbers
    let home = h.get_ok("/").await;
    assert_eq!(net_worth_in(&home), "$750");
    assert!(home.contains("Netflix") && home.contains("Monthly"), "recurring subscription detected");
    assert!(home.contains("Acme Corp") && home.contains("Next around"), "salary section");
    assert!(!home.contains("Credit card payment"), "card payments are not spending");
    assert!(h.get_ok("/transactions?q=blue").await.contains("Blue Bottle Coffee"));
    let filtered = h.get_ok("/transactions?q=zzz-nothing").await;
    assert!(filtered.contains("No transactions match"));
    let accounts = h.get_ok("/accounts").await;
    assert!(accounts.contains("Chase Checking ••0000") && accounts.contains("$1,000.00") && accounts.contains("Freedom Card ••1111"));
    let chk = h.query_i64("SELECT id FROM accounts WHERE plaid_account_id='acc-chk'");
    assert!(h.get_ok(&format!("/accounts/{chk}")).await.contains("Blue Bottle Coffee"));
    let conns = h.get_ok("/connections").await;
    assert!(conns.contains("Connected") && conns.contains("1 of 10"));
    assert!(h.get_ok("/settings").await.contains("netflix"));
    // deleting the rule returns rule-filed charges to Plaid's category, keeps the hand-edited one
    let rule_id = h.query_i64("SELECT id FROM rules");
    h.post_form(&format!("/rules/{rule_id}/delete"), &[]).await;
    assert_eq!(h.query_i64(&format!("SELECT count(*) FROM transactions WHERE merchant_key='netflix' AND category_id={services}")), 1);

    // ---- manual accounts move net worth, including negative
    h.post_form("/accounts/manual", &[("name", "Cash"), ("account_type", "depository"), ("balance", "100")]).await;
    assert_eq!(net_worth_in(&h.get_ok("/").await), "$850");
    let r = h.post_form("/accounts/manual", &[("name", "Car loan"), ("account_type", "loan"), ("balance", "1,000")]).await;
    let loan_path = r.headers()["location"].to_str().unwrap().to_string();
    assert_eq!(net_worth_in(&h.get_ok("/").await), "-$150");
    h.post_form(&format!("{loan_path}/delete"), &[]).await;
    assert_eq!(net_worth_in(&h.get_ok("/").await), "$850");

    // ---- the bank asks for a new login: alert once, then skip until fixed
    h.queue(vec![plaid_error("ITEM_LOGIN_REQUIRED", Some("Your bank needs you to log in again."))]);
    h.post_form("/sync", &[]).await;
    assert_eq!(h.query_str("SELECT status FROM items").as_deref(), Some("login_required"));
    let pushes = h.pushes();
    assert_eq!(pushes.len(), 2);
    assert_eq!(pushes[1]["title"], "Chase needs you to sign in again");
    assert!(h.get_ok("/").await.contains("Chase needs you to sign in again"));
    let calls_before = h.plaid.lock().unwrap().sync_cursors.len();
    h.post_form("/sync", &[]).await;
    assert_eq!(h.plaid.lock().unwrap().sync_cursors.len(), calls_before, "broken item is skipped");
    assert_eq!(h.pushes().len(), 2, "no repeat alert");

    // update-mode link token, then the user fixes it
    let item_id = h.query_i64("SELECT id FROM items");
    h.post_json("/api/link-token", json!({"item_id": item_id})).await;
    {
        let p = h.plaid.lock().unwrap();
        let body = p.link_bodies.last().unwrap();
        assert_eq!(body["access_token"], "access-sandbox-1");
        assert!(body.get("products").is_none());
    }
    let runs = h.query_i64("SELECT count(*) FROM sync_runs");
    let r = h.post_json("/api/relinked", json!({"item_id": item_id})).await;
    assert_eq!(r.status(), 200);
    h.wait_runs(runs + 1).await;
    assert_eq!(h.query_str("SELECT status FROM items").as_deref(), Some("healthy"));

    // ---- repeated failures: alert exactly when the streak reaches 2
    h.queue(vec![
        (500, json!({"error_type": "API_ERROR", "error_code": "INTERNAL_SERVER_ERROR", "error_message": "boom", "display_message": null})),
        (500, json!({"error_type": "API_ERROR", "error_code": "INTERNAL_SERVER_ERROR", "error_message": "boom", "display_message": null})),
        (500, json!({"error_type": "API_ERROR", "error_code": "INTERNAL_SERVER_ERROR", "error_message": "boom", "display_message": null})),
    ]);
    h.post_form("/sync", &[]).await;
    assert_eq!(h.pushes().len(), 2);
    h.post_form("/sync", &[]).await;
    assert_eq!(h.pushes().len(), 3);
    assert_eq!(h.pushes()[2]["title"], "Sync has failed 2 times in a row");
    h.post_form("/sync", &[]).await;
    assert_eq!(h.pushes().len(), 3, "no alert storm");
    let conns = h.get_ok("/connections").await;
    assert!(conns.contains("Error") && conns.contains("INTERNAL_SERVER_ERROR"));

    // ---- remove the bank: Plaid told, data gone, manual cash remains
    h.post_form(&format!("/connections/{item_id}/remove"), &[]).await;
    assert_eq!(h.plaid.lock().unwrap().removed_tokens, vec!["access-sandbox-1"]);
    assert_eq!(h.query_i64("SELECT count(*) FROM transactions"), 0);
    assert_eq!(net_worth_in(&h.get_ok("/").await), "$100");
    assert!(h.get_ok("/digests/1").await.contains("Blue Bottle Coffee"), "digests are snapshots and survive");
}

#[tokio::test]
async fn auth_and_cross_site_protection() {
    let h = start(&[]).await;
    h.sign_up().await;

    let anon = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let r = anon.get(h.url("/transactions?q=x")).send().await.unwrap();
    assert_eq!(r.status(), 303);
    assert_eq!(r.headers()["location"], "/login?next=/transactions%3Fq%3Dx");
    let r = anon.post(h.url("/api/link-token")).json(&json!({})).send().await.unwrap();
    assert_eq!(r.status(), 401);
    assert_eq!(anon.get(h.url("/health")).send().await.unwrap().status(), 200);

    let r = h.client.post(h.url("/sync")).header("origin", "https://evil.example").send().await.unwrap();
    assert_eq!(r.status(), 403);
    // Behind a tunnel the Host header may be the internal address while the
    // browser's Origin is the public one.
    let r = h.client.post(h.url("/settings/test-push")).header("origin", "http://phone.test").send().await.unwrap();
    assert_eq!(r.status(), 303, "ARTHA_PUBLIC_URL origin accepted");

    // sign out, wrong password, then right password with a safe redirect
    h.post_form("/logout", &[]).await;
    assert_eq!(h.get("/").await.status(), 303);
    let r = h.post_form("/login", &[("username", "admin"), ("password", "wrong password!"), ("next", "/")]).await;
    assert_eq!(r.status(), 401);
    let r = h.post_form("/login", &[("username", "Admin"), ("password", "a long passphrase"), ("next", "//evil.example")]).await;
    assert_eq!(r.status(), 303);
    assert_eq!(r.headers()["location"], "/");
    assert_eq!(h.get("/").await.status(), 200);

    // a bad public token surfaces Plaid's message instead of crashing
    let r = h.post_json("/api/exchange", json!({"public_token": "public-bad", "institution_name": "X"})).await;
    assert_eq!(r.status(), 502);
    assert!(r.text().await.unwrap().contains("INVALID_PUBLIC_TOKEN"));

    // password change signs other sessions out but keeps this one
    let r = h.post_form("/settings/password", &[("current", "a long passphrase"), ("password", "another long one"), ("confirm", "another long one")]).await;
    assert_eq!(r.status(), 303);
    assert_eq!(h.get("/").await.status(), 200);
    assert_eq!(h.query_i64("SELECT count(*) FROM sessions"), 1);
}

#[tokio::test]
async fn without_plaid_the_app_runs_and_sync_explains_why_not() {
    let dir = tempfile::tempdir().unwrap();
    let env = std::collections::HashMap::from([
        ("ARTHA_DB_KEY".to_string(), "integration-test-key".to_string()),
        ("ARTHA_DB_PATH".to_string(), dir.path().join("x.db").to_string_lossy().to_string()),
    ]);
    let cfg = arthasastr::Config::from_lookup(|k| env.get(k).cloned()).unwrap();
    let db = arthasastr::Db::open(&cfg.db_path, &cfg.db_key).unwrap();
    let state = arthasastr::AppState::new(cfg, db);
    let err = arthasastr::sync::run(&state, "manual").await.unwrap_err();
    assert!(err.to_string().contains("PLAID_CLIENT_ID"));
}

#[tokio::test]
async fn new_bank_is_polled_until_two_years_of_history_arrive() {
    let h = start(&[("ARTHA_HISTORY_POLL_SECS", "2"), ("PLAID_ENV", "production")]).await;
    h.sign_up().await;
    h.queue(vec![
        // Plaid is still preparing data right after linking.
        page_with_status(vec![], "", "NOT_READY"),
        // The recent ~30 days arrive first...
        page_with_status(
            vec![
                txn("r1", "acc-chk", 42.0, &day(&h, 0), "TODAY STORE", None, false, None, SHOP),
                txn("r2", "acc-cc", 12.0, &day(&h, 20), "LAST MONTH", None, false, None, SHOP),
            ],
            "c1",
            "INITIAL_UPDATE_COMPLETE",
        ),
        // ...then the older history.
        page_with_status(
            vec![
                txn("o1", "acc-chk", 99.0, &day(&h, 400), "LAST YEAR", None, false, None, SHOP),
                txn("o2", "acc-chk", 77.0, &day(&h, 700), "TWO YEARS AGO", None, false, None, SHOP),
            ],
            "c2",
            "HISTORICAL_UPDATE_COMPLETE",
        ),
    ]);
    let r = h.post_json("/api/exchange", json!({"public_token": "public-sandbox-1", "institution_name": "Chase"})).await;
    assert_eq!(r.status(), 200);

    h.wait_runs(1).await;
    assert_eq!(h.query_i64("SELECT history_complete FROM items"), 0);
    assert!(h.get_ok("/connections").await.contains("Importing history"));

    for _ in 0..200 {
        if h.query_i64("SELECT history_complete FROM items") == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(h.query_i64("SELECT history_complete FROM items"), 1, "catch-up reached the full history");
    assert_eq!(h.query_i64("SELECT count(*) FROM transactions"), 4);
    assert_eq!(h.query_i64("SELECT count(*) FROM digests"), 0, "history is imported silently");
    assert!(h.pushes().is_empty());
    assert_eq!(h.query_i64("SELECT count(*) FROM sync_runs WHERE trigger = 'catch-up'"), 2);

    // Polling stops once the history is complete.
    let calls = h.plaid.lock().unwrap().sync_cursors.len();
    assert_eq!(calls, 3);
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    assert_eq!(h.plaid.lock().unwrap().sync_cursors.len(), calls, "no polling after completion");
    assert!(!h.get_ok("/connections").await.contains("Importing history"));
    assert!(h.get_ok("/transactions?q=two+years").await.contains("TWO YEARS AGO"));
}

#[tokio::test]
async fn amounts_can_be_hidden() {
    let h = start(&[]).await;
    h.sign_up().await;
    h.post_form("/accounts/manual", &[("name", "Cash"), ("account_type", "depository"), ("balance", "4321.09")]).await;
    let js = h.get("/static/private.js").await;
    assert_eq!(js.status(), 200);
    // Every balance on these pages sits in a mask, so none stays readable.
    for path in ["/", "/accounts", "/accounts/1"] {
        let page = h.get_ok(path).await;
        assert!(page.contains("/static/private.js") && page.contains("data-hide-amounts"), "{path}");
        let shown = page.matches("$4,321").count();
        let masked = page.matches("<span class=\"pv\"><span>$4,321").count() + page.matches("<span class=\"pv\"><span id=\"net-worth\">$4,321").count();
        assert!(shown > 0 && shown == masked, "{path}: {masked} of {shown} masked");
    }
}

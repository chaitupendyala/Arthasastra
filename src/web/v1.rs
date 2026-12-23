//! JSON API for the Android app, under `/api/v1`. Same data and rules as the
//! web pages (it reuses their queries and save logic); amounts are integer
//! cents with Plaid's sign (positive = money out), dates are `YYYY-MM-DD`,
//! times RFC 3339. Sign in with `POST /api/v1/login`, then send
//! `Authorization: Bearer <token>` on every call.

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{Duration, Months, NaiveDate};
use rusqlite::{params_from_iter, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::fmt::type_label;
use super::pages::{self, TxnFilter};
use crate::auth::{self, AuthUser};
use crate::budgets;
use crate::reports::{self, month_start};
use crate::sync::account_label;
use crate::{money, recurring, trends, AppState};

// ------------------------------------------------------------------ errors

pub struct ApiError(StatusCode, String);

impl ApiError {
    pub(super) fn new(code: StatusCode, msg: impl Into<String>) -> Self {
        ApiError(code, msg.into())
    }
    pub(super) fn not_found(what: &str) -> Self {
        ApiError(StatusCode::NOT_FOUND, format!("{what} not found"))
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        let e = e.into();
        tracing::error!("api request failed: {e:#}");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

type ApiResult<T = Response> = Result<T, ApiError>;

fn ok<T: Serialize>(v: T) -> ApiResult {
    Ok(Json(v).into_response())
}

// ------------------------------------------------------------------ auth

/// Public: lets the app's first-run screen know whether to sign in or to
/// create the account.
pub async fn status(State(state): State<AppState>) -> ApiResult {
    let setup_required = auth::password_hash(&state).await?.is_none();
    ok(json!({ "setup_required": setup_required, "version": env!("CARGO_PKG_VERSION") }))
}

#[derive(Deserialize)]
pub struct CredentialsReq {
    #[serde(default)]
    username: String,
    password: String,
}

async fn issue_token(state: &AppState) -> ApiResult {
    let (token, expires_at) = auth::start_app_session(state).await?;
    let username = auth::username(state).await?;
    ok(json!({ "token": token, "expires_at": expires_at, "username": username }))
}

/// First run only: create the account from the app and sign in.
pub async fn setup(State(state): State<AppState>, Json(req): Json<CredentialsReq>) -> ApiResult {
    if auth::password_hash(&state).await?.is_some() {
        return Err(ApiError::new(StatusCode::CONFLICT, "This server already has an account. Sign in instead."));
    }
    let Some(username) = auth::clean_username(&req.username) else {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, pages::USERNAME_RULE));
    };
    if let Some(problem) = pages::password_problem(&req.password, Some(&req.password)) {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, problem));
    }
    auth::set_username(&state, &username).await?;
    auth::set_password(&state, &req.password).await?;
    issue_token(&state).await
}

pub async fn login(State(state): State<AppState>, Json(req): Json<CredentialsReq>) -> ApiResult {
    match auth::check_credentials(&state, &req.username, &req.password).await? {
        auth::Credentials::NoAccount => Err(ApiError::new(StatusCode::CONFLICT, "This server has no account yet. Create one.")),
        auth::Credentials::Locked => Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, "Too many wrong attempts. Wait 15 minutes and try again.")),
        auth::Credentials::Wrong => Err(ApiError::new(StatusCode::UNAUTHORIZED, "Wrong username or password.")),
        auth::Credentials::Ok => issue_token(&state).await,
    }
}

pub async fn me(_: AuthUser, State(state): State<AppState>) -> ApiResult {
    ok(json!({ "username": auth::username(&state).await?, "server_version": env!("CARGO_PKG_VERSION") }))
}

pub async fn logout(_: AuthUser, State(state): State<AppState>, headers: HeaderMap) -> ApiResult {
    auth::end_bearer_session(&state, &headers).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

// ------------------------------------------------------------------ summary

#[derive(Serialize)]
struct CategoryAmount {
    id: i64,
    name: String,
    color: String,
    cents: i64,
}

#[derive(Serialize)]
struct NetWorthJson {
    total_cents: i64,
    assets_cents: i64,
    liabilities_cents: i64,
}

impl From<reports::NetWorth> for NetWorthJson {
    fn from(n: reports::NetWorth) -> Self {
        NetWorthJson { total_cents: n.total, assets_cents: n.assets, liabilities_cents: n.liabilities }
    }
}

#[derive(Serialize)]
struct RecurringJson {
    name: String,
    frequency: &'static str,
    typical_cents: i64,
    monthly_cents: i64,
    next_date: NaiveDate,
    category: String,
}

#[derive(Deserialize)]
pub struct MonthQ {
    month: Option<String>,
}

fn parse_month(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(&format!("{}-01", s.trim()), "%Y-%m-%d").ok()
}

async fn broken_banks(state: &AppState) -> anyhow::Result<Vec<String>> {
    state
        .db
        .call(|c| {
            let mut s = c.prepare("SELECT institution_name FROM items WHERE status = 'login_required' ORDER BY institution_name")?;
            let v: Vec<String> = s.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            Ok(v)
        })
        .await
}

/// Everything on the web home page for one month (default: this month).
pub async fn summary(_: AuthUser, State(state): State<AppState>, Query(q): Query<MonthQ>) -> ApiResult {
    let today = state.today();
    let current = month_start(today);
    let first = q.month.as_deref().and_then(parse_month).filter(|d| *d <= current).unwrap_or(current);
    let prev_first = first - Months::new(1);
    let (summary, prev, inputs, paychecks, nw, last_sync, mb, pace) = state
        .db
        .call(move |c| {
            let mb = budgets::month_budgets(c, first, today)?;
            let pace = trends::pace(c, first, today)?;
            let summary = reports::month_summary(c, first)?;
            let prev = reports::month_summary(c, prev_first)?;
            let inputs = reports::recurring_inputs(c, today - Duration::days(400))?;
            let paychecks = reports::recent_paychecks(c, 3)?;
            let nw = reports::net_worth(c)?;
            let last_sync: Option<String> =
                c.query_row("SELECT MAX(finished_at) FROM sync_runs WHERE status IN ('ok', 'partial')", [], |r| r.get(0))?;
            Ok((summary, prev, inputs, paychecks, nw, last_sync, mb, pace))
        })
        .await?;
    let series = recurring::detect(&inputs, today);
    let expenses: Vec<&recurring::Series> = series.iter().filter(|s| !s.is_income).collect();
    let next_pay = series.iter().filter(|s| s.is_income).max_by_key(|s| (s.category_name == "Paycheck", s.monthly_cents)).map(|s| s.next_date);
    ok(json!({
        "month": first.format("%Y-%m").to_string(),
        "month_label": first.format("%B %Y").to_string(),
        "is_current_month": first == current,
        "spent_cents": summary.spent,
        "income_cents": summary.income,
        "left_cents": summary.income - summary.spent,
        "prev_month": prev_first.format("%Y-%m").to_string(),
        "prev_spent_cents": prev.spent,
        "categories": summary.by_category.into_iter().map(|c| CategoryAmount { id: c.id, name: c.name, color: c.color, cents: c.cents }).collect::<Vec<_>>(),
        "paychecks": paychecks.into_iter().map(|p| json!({ "date": p.date, "name": p.name, "cents": p.cents, "account": p.account })).collect::<Vec<_>>(),
        "next_pay_date": next_pay,
        "recurring": expenses.iter().map(|s| RecurringJson {
            name: s.name.clone(),
            frequency: s.frequency.label(),
            typical_cents: s.typical_cents,
            monthly_cents: s.monthly_cents,
            next_date: s.next_date,
            category: s.category_name.clone(),
        }).collect::<Vec<_>>(),
        "recurring_monthly_cents": expenses.iter().map(|s| s.monthly_cents).sum::<i64>(),
        "net_worth": NetWorthJson::from(nw),
        "last_sync_at": last_sync,
        "next_sync": pages::next_sync_label(&state),
        "needs_relogin": broken_banks(&state).await?,
        "budgets": budgets_json(&mb, false),
        "pace": pace,
    }))
}

/// Everything the charts draw.
pub async fn trends(_: AuthUser, State(state): State<AppState>) -> ApiResult {
    let today = state.today();
    ok(state.db.call(move |c| trends::trends(c, today)).await?)
}

/// Small payload for home-screen widgets.
pub async fn widget(_: AuthUser, State(state): State<AppState>) -> ApiResult {
    let today = state.today();
    let first = month_start(today);
    let (summary, nw, recent, mb, trends) = state
        .db
        .call(move |c| {
            let mb = budgets::month_budgets(c, first, today)?;
            let summary = reports::month_summary(c, first)?;
            let nw = reports::net_worth(c)?;
            let mut s = c.prepare(
                "SELECT t.id, t.date, t.name, t.amount_cents, t.pending, c.name, c.color
                 FROM transactions t JOIN categories c ON c.id = t.category_id JOIN accounts a ON a.id = t.account_id
                 WHERE t.hidden = 0 AND a.hidden = 0 ORDER BY t.date DESC, t.id DESC LIMIT 5",
            )?;
            let recent: Vec<Value> = s
                .query_map([], |r| {
                    Ok(json!({
                        "id": r.get::<_, i64>(0)?, "date": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?,
                        "amount_cents": r.get::<_, i64>(3)?, "pending": r.get::<_, bool>(4)?,
                        "category": r.get::<_, String>(5)?, "color": r.get::<_, String>(6)?,
                    }))
                })?
                .collect::<Result<_, _>>()?;
            Ok((summary, nw, recent, mb, trends::trends(c, today)?))
        })
        .await?;
    ok(json!({
        "month_label": first.format("%B").to_string(),
        "net_worth_cents": nw.total,
        "spent_cents": summary.spent,
        "income_cents": summary.income,
        "left_cents": summary.income - summary.spent,
        "top_categories": summary.by_category.into_iter().take(3).map(|c| json!({ "name": c.name, "color": c.color, "cents": c.cents })).collect::<Vec<_>>(),
        "recent": recent,
        "budgets": budgets_json(&mb, false),
        "trends": trends,
        "as_of": state.now().to_rfc3339(),
    }))
}

// ------------------------------------------------------------------ budgets

fn budget_line_json(l: &budgets::Line) -> Value {
    json!({
        "category_id": l.category_id,
        "name": l.name,
        "color": l.color,
        "limit_cents": l.limit,
        "rollover": l.rollover,
        "carry_cents": l.carry,
        "available_cents": l.available,
        "spent_cents": l.spent,
        "left_cents": l.left,
        "pace_cents": l.pace,
        "per_day_cents": l.per_day,
        "average_cents": l.average,
        "used_pct": l.used_pct(),
        "pace_pct": l.pace_pct(),
        "status": l.status.as_str(),
    })
}

/// One month of budgets. `all` includes categories without a limit (for
/// the editing screen); otherwise only budgeted ones, most used first.
fn budgets_json(mb: &budgets::MonthBudgets, all: bool) -> Value {
    let total_pace = mb.total_pace();
    json!({
        "month": budgets::month_key(mb.first),
        "month_label": mb.first.format("%B %Y").to_string(),
        "is_current_month": mb.is_current,
        "days_in_month": mb.days_in_month,
        "days_left": mb.days_left,
        "any": mb.any(),
        "total": {
            "available_cents": mb.total_available,
            "spent_cents": mb.total_spent,
            "left_cents": mb.total_left,
            "pace_cents": total_pace,
            "status": mb.total_status().as_str(),
        },
        "unbudgeted_cents": mb.unbudgeted_spent,
        "items": mb.lines.iter().filter(|l| all || l.budgeted()).map(budget_line_json).collect::<Vec<_>>(),
    })
}

/// Every spending category with its limit and this month's progress
/// (`?month=YYYY-MM` for an earlier month).
pub async fn budgets(_: AuthUser, State(state): State<AppState>, Query(q): Query<MonthQ>) -> ApiResult {
    let today = state.today();
    let current = month_start(today);
    let first = q.month.as_deref().and_then(parse_month).filter(|d| *d <= current).unwrap_or(current);
    let mb = state.db.call(move |c| budgets::month_budgets(c, first, today)).await?;
    ok(budgets_json(&mb, true))
}

#[derive(Deserialize)]
pub struct BudgetEdit {
    /// Dollars as typed (`"400"`, `"1,250.50"`); empty or null removes the limit.
    limit: Option<String>,
    #[serde(default)]
    rollover: bool,
}

/// Set a category's monthly limit (from this month on) and rollover.
pub async fn budget_save(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(e): Json<BudgetEdit>) -> ApiResult {
    let limit = match e.limit.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(raw) => match money::parse(raw) {
            Some(v) if v >= 0 => Some(v),
            _ => return Err(ApiError::new(StatusCode::BAD_REQUEST, "Enter the limit as an amount, like 400.")),
        },
    };
    let today = state.today();
    let now = crate::db::now_rfc3339();
    let kind: Option<String> =
        state.db.call(move |c| Ok(c.query_row("SELECT kind FROM categories WHERE id = ?1", [id], |r| r.get(0)).optional()?)).await?;
    match kind.as_deref() {
        None => return Err(ApiError::not_found("category")),
        Some("expense") => {}
        Some(_) => return Err(ApiError::new(StatusCode::BAD_REQUEST, "Only spending categories can have a budget.")),
    }
    let mb = state
        .db
        .call(move |c| {
            let before = budgets::month_budgets(c, today, today)?;
            let cur = before.lines.iter().find(|l| l.category_id == id).map(|l| (l.limit, l.rollover));
            if cur.map(|c| c.0) != Some(limit) {
                budgets::set_limit(c, id, limit, today, &now)?;
            }
            budgets::set_rollover(c, id, e.rollover && limit.is_some(), today)?;
            budgets::month_budgets(c, today, today)
        })
        .await?;
    ok(budgets_json(&mb, true))
}

// ------------------------------------------------------------------ transactions

pub async fn categories(_: AuthUser, State(state): State<AppState>) -> ApiResult {
    let cats = state
        .db
        .call(|c| {
            let mut s = c.prepare("SELECT id, name, kind, color FROM categories ORDER BY kind DESC, name")?;
            let v: Vec<Value> = s
                .query_map([], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "kind": r.get::<_, String>(2)?, "color": r.get::<_, String>(3)? })))?
                .collect::<Result<_, _>>()?;
            Ok(v)
        })
        .await?;
    ok(cats)
}

const PAGE_SIZE: i64 = 50;

/// Same filters as the web Activity page: q, account, category, from, to,
/// min, max (dollars), page (0-based).
pub async fn transactions(_: AuthUser, State(state): State<AppState>, Query(f): Query<TxnFilter>) -> ApiResult {
    let (where_sql, vals) = pages::txn_where(&f);
    let page = f.page.unwrap_or(0) as i64;
    let offset = page * PAGE_SIZE;
    let (items, total) = state
        .db
        .call(move |c| {
            let sql = format!(
                "SELECT t.id, t.date, t.name, t.merchant_name, t.category_id, c.name, c.color, c.kind, t.account_id, a.name, a.mask,
                        t.note, t.amount_cents, t.pending, t.hidden, sp.my_share_cents
                 FROM transactions t JOIN categories c ON c.id = t.category_id JOIN accounts a ON a.id = t.account_id
                 LEFT JOIN splits sp ON sp.transaction_id = t.id
                 {where_sql} ORDER BY t.date DESC, t.id DESC LIMIT {} OFFSET {offset}",
                PAGE_SIZE + 1
            );
            let mut stmt = c.prepare(&sql)?;
            let items: Vec<Value> = stmt
                .query_map(params_from_iter(vals.iter()), |r| {
                    let (acct, mask): (String, Option<String>) = (r.get(9)?, r.get(10)?);
                    Ok(json!({
                        "id": r.get::<_, i64>(0)?,
                        "date": r.get::<_, String>(1)?,
                        "name": r.get::<_, String>(2)?,
                        "merchant": r.get::<_, Option<String>>(3)?,
                        "category_id": r.get::<_, i64>(4)?,
                        "category": r.get::<_, String>(5)?,
                        "color": r.get::<_, String>(6)?,
                        "kind": r.get::<_, String>(7)?,
                        "account_id": r.get::<_, i64>(8)?,
                        "account": account_label(&acct, mask.as_deref()),
                        "note": r.get::<_, Option<String>>(11)?.filter(|n| !n.trim().is_empty()),
                        "amount_cents": r.get::<_, i64>(12)?,
                        "pending": r.get::<_, bool>(13)?,
                        "hidden": r.get::<_, bool>(14)?,
                        "my_share_cents": r.get::<_, Option<i64>>(15)?,
                    }))
                })?
                .collect::<Result<_, _>>()?;
            let total: i64 = c.query_row(&format!("SELECT count(*) FROM transactions t {where_sql}"), params_from_iter(vals.iter()), |r| r.get(0))?;
            Ok((items, total))
        })
        .await?;
    let has_more = items.len() as i64 > PAGE_SIZE;
    ok(json!({
        "total": total,
        "page": page,
        "has_more": has_more,
        "items": items.into_iter().take(PAGE_SIZE as usize).collect::<Vec<_>>(),
    }))
}

pub async fn transaction(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let today = state.today();
    let row = state
        .db
        .call(move |c| {
            Ok(c.query_row(
                "SELECT t.id, t.date, t.authorized_date, t.name, t.merchant_name, t.amount_cents, t.pending, t.account_id, a.name, a.mask,
                        t.plaid_category_detailed, t.category_id, c.name, c.color, c.kind, t.category_source, t.note, t.hidden,
                        EXISTS (SELECT 1 FROM rules r WHERE r.merchant_key = t.merchant_key),
                        sp.transaction_id IS NOT NULL, sp.my_share_cents, sp.total_cents, sp.breakdown
                 FROM transactions t JOIN accounts a ON a.id = t.account_id JOIN categories c ON c.id = t.category_id
                 LEFT JOIN splits sp ON sp.transaction_id = t.id WHERE t.id = ?1",
                [id],
                |r| {
                    let (acct, mask): (String, Option<String>) = (r.get(8)?, r.get(9)?);
                    let name: String = r.get(3)?;
                    let merchant: Option<String> = r.get(4)?;
                    Ok(json!({
                        "id": r.get::<_, i64>(0)?,
                        "date": r.get::<_, String>(1)?,
                        "authorized_date": r.get::<_, Option<String>>(2)?,
                        "rule_label": merchant.clone().unwrap_or_else(|| name.clone()),
                        "name": name,
                        "merchant": merchant,
                        "amount_cents": r.get::<_, i64>(5)?,
                        "pending": r.get::<_, bool>(6)?,
                        "account_id": r.get::<_, i64>(7)?,
                        "account": account_label(&acct, mask.as_deref()),
                        "plaid_category": r.get::<_, Option<String>>(10)?.map(|p| p.replace('_', " ").to_lowercase()),
                        "category_id": r.get::<_, i64>(11)?,
                        "category": r.get::<_, String>(12)?,
                        "color": r.get::<_, String>(13)?,
                        "kind": r.get::<_, String>(14)?,
                        "category_source": r.get::<_, String>(15)?,
                        "note": r.get::<_, Option<String>>(16)?,
                        "hidden": r.get::<_, bool>(17)?,
                        "has_rule": r.get::<_, bool>(18)?,
                        // A bill split with friends: only `my_share_cents` counts (null while it's a draft).
                        "split": if r.get::<_, bool>(19)? {
                            let total = r.get::<_, Option<i64>>(21)?;
                            let owed: Vec<crate::split::Owed> =
                                r.get::<_, Option<String>>(22)?.and_then(|b| serde_json::from_str(&b).ok()).unwrap_or_default();
                            let date: String = r.get(1)?;
                            let title = r.get::<_, Option<String>>(4)?.unwrap_or_else(|| r.get::<_, String>(3).unwrap_or_default());
                            json!({
                                "my_share_cents": r.get::<_, Option<i64>>(20)?,
                                "total_cents": total,
                                // Who owes what (saved splits only), with text to copy into Splitwise.
                                "breakdown": total.map(|t| super::split_api::breakdown_json(&title, &super::fmt::day_label(&date, today), t, &owed)),
                            })
                        } else {
                            Value::Null
                        },
                    }))
                },
            )
            .optional()?)
        })
        .await?;
    match row {
        Some(v) => ok(v),
        None => Err(ApiError::not_found("transaction")),
    }
}

#[derive(Deserialize)]
pub struct TxnEdit {
    category_id: i64,
    note: Option<String>,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    make_rule: bool,
}

pub async fn transaction_save(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(e): Json<TxnEdit>) -> ApiResult {
    let valid: bool = {
        let cat = e.category_id;
        state.db.call(move |c| Ok(c.query_row("SELECT 1 FROM categories WHERE id = ?1", [cat], |_| Ok(())).optional()?.is_some())).await?
    };
    if !valid {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "Unknown category."));
    }
    match pages::save_transaction(&state, id, e.category_id, e.note, e.hidden, e.make_rule).await? {
        None => Err(ApiError::not_found("transaction")),
        Some((others, _)) => ok(json!({ "ok": true, "rule_updated": others })),
    }
}

// ------------------------------------------------------------------ accounts

fn account_json(a: &reports::AccountView) -> Value {
    json!({
        "id": a.id,
        "name": a.name,
        "label": a.label,
        "institution": a.institution,
        "type": a.account_type,
        "subtype": a.subtype,
        "type_label": type_label(&a.account_type, a.subtype.as_deref()),
        "balance_cents": a.balance,
        "liability": a.liability,
        "is_manual": a.is_manual,
        "hidden": a.hidden,
        "needs_relogin": a.item_status.as_deref() == Some("login_required"),
        "balance_updated_at": a.balance_updated_at,
    })
}

pub async fn accounts(_: AuthUser, State(state): State<AppState>) -> ApiResult {
    let (nw, list) = state.db.call(|c| Ok((reports::net_worth(c)?, reports::accounts(c)?))).await?;
    ok(json!({ "net_worth": NetWorthJson::from(nw), "accounts": list.iter().map(account_json).collect::<Vec<_>>() }))
}

pub async fn account(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let first = month_start(state.today());
    let data = state
        .db
        .call(move |c| {
            let Some(a) = reports::accounts(c)?.into_iter().find(|a| a.id == id) else { return Ok(None) };
            let flow = reports::account_month_flow(c, id, first)?;
            let mut s = c.prepare(
                "SELECT t.id, t.date, t.name, c.name, c.color, t.amount_cents, t.pending
                 FROM transactions t JOIN categories c ON c.id = t.category_id
                 WHERE t.account_id = ?1 ORDER BY t.date DESC, t.id DESC LIMIT 15",
            )?;
            let recent: Vec<Value> = s
                .query_map([id], |r| {
                    Ok(json!({
                        "id": r.get::<_, i64>(0)?, "date": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?,
                        "category": r.get::<_, String>(3)?, "color": r.get::<_, String>(4)?,
                        "amount_cents": r.get::<_, i64>(5)?, "pending": r.get::<_, bool>(6)?,
                    }))
                })?
                .collect::<Result<_, _>>()?;
            Ok(Some((a, flow, recent)))
        })
        .await?;
    let Some((a, (month_in, month_out), recent)) = data else { return Err(ApiError::not_found("account")) };
    let mut v = account_json(&a);
    v["month_in_cents"] = json!(month_in);
    v["month_out_cents"] = json!(month_out);
    v["recent"] = json!(recent);
    ok(v)
}

#[derive(Deserialize)]
pub struct NewAccount {
    name: String,
    account_type: String,
    balance: String,
}

pub async fn account_create(_: AuthUser, State(state): State<AppState>, Json(n): Json<NewAccount>) -> ApiResult {
    match pages::create_manual_account(&state, &n.name, &n.account_type, &n.balance).await? {
        Ok(id) => Ok((StatusCode::CREATED, Json(json!({ "id": id }))).into_response()),
        Err(msg) => Err(ApiError::new(StatusCode::BAD_REQUEST, msg)),
    }
}

#[derive(Deserialize)]
pub struct AccountEdit {
    name: Option<String>,
    balance: Option<String>,
    #[serde(default)]
    hidden: bool,
}

pub async fn account_save(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(e): Json<AccountEdit>) -> ApiResult {
    let name: Option<String> = e.name.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(|s| s.chars().take(60).collect());
    let balance = match e.balance.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(b) => Some(money::parse(b).ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "Enter the balance as a number, like 1250.00."))?),
    };
    if !pages::update_account(&state, id, name, balance, e.hidden).await? {
        return Err(ApiError::not_found("account"));
    }
    ok(json!({ "ok": true }))
}

pub async fn account_delete(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let n = state.db.call(move |c| Ok(c.execute("DELETE FROM accounts WHERE id = ?1 AND is_manual = 1", [id])?)).await?;
    if n == 1 { Ok(StatusCode::NO_CONTENT.into_response()) } else { Err(ApiError::new(StatusCode::BAD_REQUEST, "Only manual accounts can be deleted.")) }
}

// ------------------------------------------------------------------ digests

pub async fn digests(_: AuthUser, State(state): State<AppState>) -> ApiResult {
    let rows = state
        .db
        .call(|c| {
            let mut s = c.prepare("SELECT id, created_at, txn_count, out_cents, in_cents, pushed FROM digests ORDER BY id DESC LIMIT 100")?;
            let v: Vec<Value> = s
                .query_map([], |r| {
                    Ok(json!({
                        "id": r.get::<_, i64>(0)?, "created_at": r.get::<_, String>(1)?, "count": r.get::<_, i64>(2)?,
                        "out_cents": r.get::<_, i64>(3)?, "in_cents": r.get::<_, i64>(4)?, "pushed": r.get::<_, bool>(5)?,
                    }))
                })?
                .collect::<Result<_, _>>()?;
            Ok(v)
        })
        .await?;
    ok(json!({ "digests": rows, "next_sync": pages::next_sync_label(&state) }))
}

/// One update, grouped by account like the web page (spent excludes transfers).
pub async fn digest(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let data = state
        .db
        .call(move |c| {
            let head: Option<(String, i64, i64, i64, Option<String>)> = c
                .query_row("SELECT created_at, txn_count, out_cents, in_cents, push_error FROM digests WHERE id = ?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .optional()?;
            let Some(head) = head else { return Ok(None) };
            let mut s = c.prepare(
                "SELECT d.transaction_id, d.account_label, d.date, d.name, d.amount_cents, d.pending, d.category_name,
                        COALESCE(c.kind, 'expense') = 'transfer', COALESCE(c.color, '#9e9e9e')
                 FROM digest_items d LEFT JOIN categories c ON c.name = d.category_name WHERE d.digest_id = ?1 ORDER BY d.id",
            )?;
            let items: Vec<(Option<i64>, String, String, String, i64, bool, String, bool, String)> = s
                .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?)))?
                .collect::<Result<_, _>>()?;
            Ok(Some((head, items)))
        })
        .await?;
    let Some(((at, n, out, inc, push_error), items)) = data else { return Err(ApiError::not_found("update")) };
    let mut order: Vec<String> = vec![];
    let mut groups: HashMap<String, (Vec<Value>, i64)> = HashMap::new();
    for (tid, account, date, name, amount, pending, category, is_transfer, color) in items {
        let g = groups.entry(account.clone()).or_insert_with(|| {
            order.push(account.clone());
            (vec![], 0)
        });
        if amount > 0 && !is_transfer {
            g.1 += amount;
        }
        g.0.push(json!({ "transaction_id": tid, "date": date, "name": name, "amount_cents": amount, "pending": pending, "category": category, "color": color }));
    }
    let groups: Vec<Value> = order
        .into_iter()
        .map(|a| {
            let (rows, spent) = groups.remove(&a).unwrap_or_default();
            json!({ "account": a, "spent_cents": spent, "items": rows })
        })
        .collect();
    ok(json!({ "id": id, "created_at": at, "count": n, "out_cents": out, "in_cents": inc, "push_error": push_error, "groups": groups }))
}

// ------------------------------------------------------------------ rules & sync

pub async fn rules(_: AuthUser, State(state): State<AppState>) -> ApiResult {
    let rows = state
        .db
        .call(|c| {
            let mut s = c.prepare("SELECT r.id, r.merchant_key, c.name, c.color FROM rules r JOIN categories c ON c.id = r.category_id ORDER BY r.merchant_key")?;
            let v: Vec<Value> = s
                .query_map([], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "merchant": r.get::<_, String>(1)?, "category": r.get::<_, String>(2)?, "color": r.get::<_, String>(3)? })))?
                .collect::<Result<_, _>>()?;
            Ok(v)
        })
        .await?;
    ok(rows)
}

pub async fn rule_delete(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let now = crate::db::now_rfc3339();
    state.db.call(move |c| crate::categorize::delete_rule(c, id, &now)).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Run a sync now and report what it found (can take a while).
pub async fn sync_now(_: AuthUser, State(state): State<AppState>) -> ApiResult {
    match crate::sync::run(&state, "app").await {
        Ok(r) => ok(json!({
            "ok": r.errors.is_empty(),
            "added": r.added,
            "modified": r.modified,
            "new_transactions": r.new_transaction_ids.len(),
            "digest_id": r.digest_id,
            "errors": r.errors,
        })),
        Err(e) => Err(ApiError::new(StatusCode::BAD_GATEWAY, format!("Sync failed: {e:#}"))),
    }
}

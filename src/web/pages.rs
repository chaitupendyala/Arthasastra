//! HTML pages.

use std::collections::HashMap;

use askama::Template;
use axum::extract::{Form, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use chrono::{Duration, Months, NaiveDate};
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, OptionalExtension};
use serde::Deserialize;

use super::fmt::{ago, day_label, days_until, local_time, pct, short_date, short_date_str, type_label};
use super::{chrome, redirect_with, render, Chrome, WebResult};
use crate::auth::{self, AuthUser, MIN_PASSWORD_LEN};
use crate::money;
use crate::notify::Push;
use crate::recurring;
use crate::reports::{self, month_start};
use crate::sync::account_label;
use crate::AppState;

fn non_empty(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

fn signed_amount(cents: i64) -> (String, bool) {
    // Plaid sign: positive = money out. Money in is shown with a plus.
    if cents < 0 { (format!("+{}", money::fmt(-cents)), true) } else { (money::fmt(cents), false) }
}

// ------------------------------------------------------------------ auth

#[derive(Template)]
#[template(path = "auth.html")]
struct AuthTpl {
    setup: bool,
    username: String,
    error: Option<String>,
    next: String,
    min_len: usize,
}

#[derive(Deserialize)]
pub struct NextQ {
    next: Option<String>,
}

#[derive(Deserialize)]
pub struct PasswordForm {
    username: Option<String>,
    password: String,
    confirm: Option<String>,
    next: Option<String>,
}

fn with_cookie(mut resp: Response, cookie: &str) -> Response {
    if let Ok(v) = HeaderValue::from_str(cookie) {
        resp.headers_mut().append(header::SET_COOKIE, v);
    }
    resp
}

fn auth_page(setup: bool, username: &str, error: Option<String>, next: Option<&str>, status: StatusCode) -> WebResult {
    let tpl = AuthTpl { setup, username: username.to_string(), error, next: auth::safe_next(next), min_len: MIN_PASSWORD_LEN };
    let mut resp = render(&tpl, false)?;
    *resp.status_mut() = status;
    Ok(resp)
}

pub async fn setup_page(State(state): State<AppState>, Query(q): Query<NextQ>) -> WebResult {
    if auth::password_hash(&state).await?.is_some() {
        return Ok(Redirect::to("/login").into_response());
    }
    auth_page(true, auth::DEFAULT_USERNAME, None, q.next.as_deref(), StatusCode::OK)
}

pub async fn setup_submit(State(state): State<AppState>, Form(f): Form<PasswordForm>) -> WebResult {
    if auth::password_hash(&state).await?.is_some() {
        return Ok(Redirect::to("/login").into_response());
    }
    let typed = f.username.clone().unwrap_or_default();
    let Some(username) = auth::clean_username(&typed) else {
        return auth_page(true, &typed, Some(USERNAME_RULE.into()), f.next.as_deref(), StatusCode::BAD_REQUEST);
    };
    if let Some(err) = password_problem(&f.password, f.confirm.as_deref()) {
        return auth_page(true, &username, Some(err), f.next.as_deref(), StatusCode::BAD_REQUEST);
    }
    auth::set_username(&state, &username).await?;
    auth::set_password(&state, &f.password).await?;
    let cookie = auth::start_session(&state).await?;
    Ok(with_cookie(Redirect::to(&auth::safe_next(f.next.as_deref())).into_response(), &cookie))
}

pub(super) const USERNAME_RULE: &str = "Choose a username: up to 40 letters, digits or . _ - @ (no spaces).";

pub(super) fn password_problem(password: &str, confirm: Option<&str>) -> Option<String> {
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Some(format!("Use at least {MIN_PASSWORD_LEN} characters."));
    }
    if confirm != Some(password) {
        return Some("The two passwords do not match.".into());
    }
    None
}

pub async fn login_page(State(state): State<AppState>, Query(q): Query<NextQ>) -> WebResult {
    if auth::password_hash(&state).await?.is_none() {
        return Ok(Redirect::to("/setup").into_response());
    }
    auth_page(false, "", None, q.next.as_deref(), StatusCode::OK)
}

pub async fn login_submit(State(state): State<AppState>, Form(f): Form<PasswordForm>) -> WebResult {
    let typed = f.username.clone().unwrap_or_default();
    match auth::check_credentials(&state, &typed, &f.password).await? {
        auth::Credentials::NoAccount => return Ok(Redirect::to("/setup").into_response()),
        auth::Credentials::Locked => {
            return auth_page(false, &typed, Some("Too many wrong attempts. Wait 15 minutes and try again.".into()), f.next.as_deref(), StatusCode::TOO_MANY_REQUESTS);
        }
        auth::Credentials::Wrong => {
            return auth_page(false, &typed, Some("Wrong username or password.".into()), f.next.as_deref(), StatusCode::UNAUTHORIZED);
        }
        auth::Credentials::Ok => {}
    }
    let cookie = auth::start_session(&state).await?;
    Ok(with_cookie(Redirect::to(&auth::safe_next(f.next.as_deref())).into_response(), &cookie))
}

pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> WebResult {
    let cookie = auth::end_session(&state, &headers).await?;
    Ok(with_cookie(Redirect::to("/login").into_response(), &cookie))
}

// ------------------------------------------------------------------ home

struct CatRow {
    id: i64,
    name: String,
    color: String,
    amount: String,
    share: String,
    pct: u32,
}

struct PayRow {
    date: String,
    name: String,
    amount: String,
    account: String,
}

struct RecRow {
    name: String,
    frequency: &'static str,
    amount: String,
    next: String,
    until: String,
    due_soon: bool,
}

struct AcctRow {
    id: i64,
    label: String,
    institution: String,
    balance: String,
    liability: bool,
}

#[derive(Template)]
#[template(path = "home.html")]
struct HomeTpl {
    chrome: Chrome,
    month_label: String,
    prev_month: String,
    next_month: Option<String>,
    month_from: String,
    month_to: String,
    has_accounts: bool,
    spent: String,
    income: String,
    left: String,
    left_negative: bool,
    spent_pct: u32,
    income_pct: u32,
    prev_note: Option<String>,
    categories: Vec<CatRow>,
    paychecks: Vec<PayRow>,
    next_pay: Option<String>,
    recurring: Vec<RecRow>,
    recurring_total: String,
    accounts: Vec<AcctRow>,
    last_sync: String,
    budgets: super::budget_pages::BudgetCard,
    pace: super::trend_pages::ChartCard,
}

#[derive(Deserialize)]
pub struct MonthQ {
    month: Option<String>,
}

fn parse_month(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(&format!("{}-01", s.trim()), "%Y-%m-%d").ok()
}

pub async fn home(_: AuthUser, State(state): State<AppState>, headers: HeaderMap, Query(q): Query<MonthQ>) -> WebResult {
    let today = state.today();
    let current = month_start(today);
    let first = q.month.as_deref().and_then(parse_month).filter(|d| *d <= current).unwrap_or(current);
    let prev_first = first - Months::new(1);

    let (summary, prev, inputs, paychecks, accounts, last_sync, month_budgets, pace) = state
        .db
        .call(move |c| {
            let month_budgets = crate::budgets::month_budgets(c, first, today)?;
            let pace = crate::trends::pace(c, first, today)?;
            let summary = reports::month_summary(c, first)?;
            let prev = reports::month_summary(c, prev_first)?;
            let inputs = reports::recurring_inputs(c, today - Duration::days(400))?;
            let paychecks = reports::recent_paychecks(c, 3)?;
            let accounts = reports::accounts(c)?;
            let last_sync: Option<String> =
                c.query_row("SELECT MAX(finished_at) FROM sync_runs WHERE status IN ('ok', 'partial')", [], |r| r.get(0))?;
            Ok((summary, prev, inputs, paychecks, accounts, last_sync, month_budgets, pace))
        })
        .await?;

    let series = recurring::detect(&inputs, today);
    let max_cat = summary.by_category.first().map(|c| c.cents).unwrap_or(0);
    let categories = summary
        .by_category
        .iter()
        .map(|c| CatRow {
            id: c.id,
            name: c.name.clone(),
            color: c.color.clone(),
            amount: money::fmt(c.cents),
            share: if summary.spent > 0 && c.cents > 0 { format!("{}%", (c.cents as f64 * 100.0 / summary.spent as f64).round()) } else { String::new() },
            pct: pct(c.cents, max_cat),
        })
        .collect();

    let expense_series: Vec<&recurring::Series> = series.iter().filter(|s| !s.is_income).collect();
    let recurring_total = money::fmt(expense_series.iter().map(|s| s.monthly_cents).sum());
    let recurring_rows = expense_series
        .iter()
        .map(|s| RecRow {
            name: s.name.clone(),
            frequency: s.frequency.label(),
            amount: money::fmt(s.typical_cents),
            next: short_date(s.next_date, today),
            until: days_until(s.next_date, today),
            due_soon: (s.next_date - today).num_days() <= 7,
        })
        .collect();

    let pay_series = series
        .iter()
        .filter(|s| s.is_income)
        .max_by_key(|s| (s.category_name == "Paycheck", s.monthly_cents));
    let next_pay = pay_series.map(|s| format!("Next around {}", short_date(s.next_date, today)));

    let io_max = summary.income.max(summary.spent);
    let left = summary.income - summary.spent;
    let chrome = chrome(&state, "home", &headers).await?;
    let flash = chrome.flash.is_some();
    let tpl = HomeTpl {
        month_label: first.format("%B %Y").to_string(),
        prev_month: prev_first.format("%Y-%m").to_string(),
        next_month: if first < current { Some((first + Months::new(1)).format("%Y-%m").to_string()) } else { None },
        month_from: first.to_string(),
        month_to: (reports::next_month(first) - Duration::days(1)).to_string(),
        has_accounts: !accounts.is_empty(),
        spent: money::fmt(summary.spent),
        income: money::fmt(summary.income),
        left: money::fmt(left),
        left_negative: left < 0,
        spent_pct: pct(summary.spent, io_max),
        income_pct: pct(summary.income, io_max),
        prev_note: (prev.spent != 0).then(|| format!("{} spent in {}.", money::fmt(prev.spent), prev_first.format("%B"))),
        categories,
        paychecks: paychecks
            .into_iter()
            .map(|p| PayRow { date: short_date_str(&p.date, today), name: p.name, amount: money::fmt(p.cents), account: p.account })
            .collect(),
        next_pay,
        recurring: recurring_rows,
        recurring_total,
        accounts: accounts
            .into_iter()
            .filter(|a| !a.hidden)
            .map(|a| AcctRow {
                id: a.id,
                label: a.label,
                institution: a.institution,
                balance: a.balance.map(money::fmt).unwrap_or_else(|| "—".into()),
                liability: a.liability,
            })
            .collect(),
        last_sync: last_sync.map(|t| ago(&t, state.now(), state.cfg.timezone)).unwrap_or_else(|| "never".into()),
        budgets: super::budget_pages::card(&month_budgets),
        pace: super::trend_pages::pace_card(&pace, first == current),
        chrome,
    };
    render(&tpl, flash)
}

// ------------------------------------------------------------------ activity

#[derive(Deserialize, Default, Clone)]
pub struct TxnFilter {
    pub(super) q: Option<String>,
    pub(super) account: Option<String>,
    pub(super) category: Option<String>,
    pub(super) from: Option<String>,
    pub(super) to: Option<String>,
    pub(super) min: Option<String>,
    pub(super) max: Option<String>,
    pub(super) page: Option<u32>,
}

/// Filter values echoed back into the form.
struct FilterView {
    q: String,
    account: String,
    category: String,
    from: String,
    to: String,
    min: String,
    max: String,
}

struct TxnRow {
    id: i64,
    name: String,
    category: String,
    color: String,
    account: String,
    note: Option<String>,
    amount: String,
    is_in: bool,
    pending: bool,
    hidden: bool,
    /// "Your share $12.40" for a split bill.
    share: Option<String>,
}

struct DayGroup {
    label: String,
    net: String,
    rows: Vec<TxnRow>,
}

#[derive(Template)]
#[template(path = "transactions.html")]
struct TxnsTpl {
    chrome: Chrome,
    f: FilterView,
    filters_active: bool,
    total_label: String,
    account_options: Vec<(i64, String)>,
    category_options: Vec<(i64, String)>,
    groups: Vec<DayGroup>,
    prev_page: Option<String>,
    next_page: Option<String>,
}

const PAGE_SIZE: u32 = 100;

fn page_url(f: &TxnFilter, page: u32) -> String {
    let mut parts = vec![];
    for (k, v) in [("q", &f.q), ("account", &f.account), ("category", &f.category), ("from", &f.from), ("to", &f.to), ("min", &f.min), ("max", &f.max)] {
        if let Some(v) = non_empty(v) {
            parts.push(format!("{k}={}", auth::encode_component(v)));
        }
    }
    if page > 0 {
        parts.push(format!("page={page}"));
    }
    if parts.is_empty() { "/transactions".into() } else { format!("/transactions?{}", parts.join("&")) }
}

/// SQL `WHERE` clause (empty when no filter) and its values, over `transactions t`.
pub(super) fn txn_where(f: &TxnFilter) -> (String, Vec<Value>) {
    let mut conds: Vec<String> = vec![];
    let mut vals: Vec<Value> = vec![];
    if let Some(q) = non_empty(&f.q) {
        conds.push("(t.name LIKE ? OR t.merchant_name LIKE ? OR t.note LIKE ?)".into());
        let pat = format!("%{}%", q.replace('%', "\\%").replace('_', "\\_"));
        for _ in 0..3 {
            vals.push(Value::Text(pat.clone()));
        }
    }
    if let Some(a) = non_empty(&f.account).and_then(|s| s.parse::<i64>().ok()) {
        conds.push("t.account_id = ?".into());
        vals.push(Value::Integer(a));
    }
    if let Some(cat) = non_empty(&f.category).and_then(|s| s.parse::<i64>().ok()) {
        conds.push("t.category_id = ?".into());
        vals.push(Value::Integer(cat));
    }
    if let Some(d) = non_empty(&f.from).and_then(|s| s.parse::<NaiveDate>().ok()) {
        conds.push("t.date >= ?".into());
        vals.push(Value::Text(d.to_string()));
    }
    if let Some(d) = non_empty(&f.to).and_then(|s| s.parse::<NaiveDate>().ok()) {
        conds.push("t.date <= ?".into());
        vals.push(Value::Text(d.to_string()));
    }
    if let Some(m) = non_empty(&f.min).and_then(money::parse) {
        conds.push("ABS(t.amount_cents) >= ?".into());
        vals.push(Value::Integer(m.abs()));
    }
    if let Some(m) = non_empty(&f.max).and_then(money::parse) {
        conds.push("ABS(t.amount_cents) <= ?".into());
        vals.push(Value::Integer(m.abs()));
    }
    let where_sql = if conds.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conds.iter().map(|c| c.replace("LIKE ?", "LIKE ? ESCAPE '\\'")).collect::<Vec<_>>().join(" AND "))
    };
    (where_sql, vals)
}

pub async fn transactions(_: AuthUser, State(state): State<AppState>, headers: HeaderMap, Query(f): Query<TxnFilter>) -> WebResult {
    let (where_sql, vals) = txn_where(&f);
    let filters_active = !where_sql.is_empty();
    let page = f.page.unwrap_or(0);
    let offset = page as i64 * PAGE_SIZE as i64;

    let (rows, total, account_options, category_options) = state
        .db
        .call(move |c| {
            let sql = format!(
                "SELECT t.id, t.date, t.name, c.name, c.color, c.kind, a.name, a.mask, t.note, t.amount_cents, t.pending, t.hidden, sp.my_share_cents
                 FROM transactions t JOIN categories c ON c.id = t.category_id JOIN accounts a ON a.id = t.account_id {}
                 {where_sql} ORDER BY t.date DESC, t.id DESC LIMIT {} OFFSET {offset}",
                crate::split::SPLIT_JOIN,
                PAGE_SIZE + 1
            );
            let mut stmt = c.prepare(&sql)?;
            let rows: Vec<(i64, String, String, String, String, String, String, Option<String>, Option<String>, i64, bool, bool, Option<i64>)> = stmt
                .query_map(params_from_iter(vals.iter()), |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?, r.get(12)?))
                })?
                .collect::<Result<_, _>>()?;
            let total: i64 = c.query_row(
                &format!("SELECT count(*) FROM transactions t {where_sql}"),
                params_from_iter(vals.iter()),
                |r| r.get(0),
            )?;
            let mut s = c.prepare("SELECT id, name, mask FROM accounts ORDER BY name")?;
            let accts: Vec<(i64, String)> = s
                .query_map([], |r| {
                    let (n, m): (String, Option<String>) = (r.get(1)?, r.get(2)?);
                    Ok((r.get(0)?, account_label(&n, m.as_deref())))
                })?
                .collect::<Result<_, _>>()?;
            let mut s = c.prepare("SELECT id, name FROM categories ORDER BY kind DESC, name")?;
            let cats: Vec<(i64, String)> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
            Ok((rows, total, accts, cats))
        })
        .await?;

    let today = state.today();
    let has_more = rows.len() > PAGE_SIZE as usize;
    let mut groups: Vec<DayGroup> = vec![];
    let mut day_out: Vec<i64> = vec![];
    for (id, date, name, cat, color, kind, acct, mask, note, amount, pending, hidden, share) in rows.into_iter().take(PAGE_SIZE as usize) {
        let label = day_label(&date, today);
        if groups.last().map(|g| g.label != label).unwrap_or(true) {
            groups.push(DayGroup { label, net: String::new(), rows: vec![] });
            day_out.push(0);
        }
        if kind == "expense" && !hidden {
            *day_out.last_mut().unwrap() += share.unwrap_or(amount);
        }
        let (amount_s, is_in) = signed_amount(amount);
        groups.last_mut().unwrap().rows.push(TxnRow {
            id,
            name,
            category: cat,
            color,
            account: account_label(&acct, mask.as_deref()),
            note: note.filter(|n| !n.trim().is_empty()),
            amount: amount_s,
            is_in,
            pending,
            hidden,
            share: share.map(|s| format!("Your share {}", money::fmt(s))),
        });
    }
    for (g, out) in groups.iter_mut().zip(day_out) {
        g.net = if out > 0 { format!("{} spent", money::fmt(out)) } else { String::new() };
    }

    let chrome = chrome(&state, "activity", &headers).await?;
    let flash = chrome.flash.is_some();
    let s = |v: &Option<String>| v.clone().unwrap_or_default();
    let tpl = TxnsTpl {
        f: FilterView { q: s(&f.q), account: s(&f.account), category: s(&f.category), from: s(&f.from), to: s(&f.to), min: s(&f.min), max: s(&f.max) },
        filters_active,
        total_label: format!("{total} {}", if total == 1 { "transaction" } else { "transactions" }),
        account_options,
        category_options,
        groups,
        prev_page: (page > 0).then(|| page_url(&f, page - 1)),
        next_page: has_more.then(|| page_url(&f, page + 1)),
        chrome,
    };
    render(&tpl, flash)
}

#[derive(Template)]
#[template(path = "transaction.html")]
struct TxnTpl {
    chrome: Chrome,
    id: i64,
    name: String,
    amount: String,
    is_in: bool,
    date: String,
    pending: bool,
    account_id: i64,
    account: String,
    merchant: Option<String>,
    merchant_key: String,
    plaid_category: Option<String>,
    category_id: i64,
    categories: Vec<(i64, String)>,
    note: String,
    hidden: bool,
    /// Money out can be split with friends.
    can_split: bool,
    split: Option<SplitSummary>,
}

struct SplitSummary {
    saved: bool,
    my_share: String,
    total: String,
    /// Everyone's amount, to copy into Splitwise.
    owed: Vec<OwedRow>,
    share_text: String,
    /// The charge changed after the split was saved (e.g. a tip posted).
    mismatch: Option<String>,
    has_receipt: bool,
}

struct OwedRow {
    id: String,
    name: String,
    amount: String,
    /// What gets copied: a plain number, as Splitwise wants it.
    plain: String,
    me: bool,
    done: bool,
}

pub async fn transaction_page(_: AuthUser, State(state): State<AppState>, headers: HeaderMap, Path(id): Path<i64>) -> WebResult {
    let row = state
        .db
        .call(move |c| {
            let row = c
                .query_row(
                    "SELECT t.name, t.amount_cents, t.date, t.pending, t.account_id, a.name, a.mask, t.merchant_name, t.merchant_key,
                            t.plaid_category_detailed, t.category_id, t.note, t.hidden
                     FROM transactions t JOIN accounts a ON a.id = t.account_id WHERE t.id = ?1",
                    [id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, bool>(3)?,
                            r.get::<_, i64>(4)?,
                            r.get::<_, String>(5)?,
                            r.get::<_, Option<String>>(6)?,
                            r.get::<_, Option<String>>(7)?,
                            r.get::<_, String>(8)?,
                            r.get::<_, Option<String>>(9)?,
                            r.get::<_, i64>(10)?,
                            r.get::<_, Option<String>>(11)?,
                            r.get::<_, bool>(12)?,
                        ))
                    },
                )
                .optional()?;
            let mut s = c.prepare("SELECT id, name FROM categories ORDER BY kind DESC, name")?;
            let cats: Vec<(i64, String)> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
            let split = crate::split::load(c, id)?;
            Ok((row, cats, split))
        })
        .await?;
    let (Some(r), categories, split) = row else { return Ok(not_found()) };
    let charge = r.1;
    let title = r.7.clone().unwrap_or_else(|| r.0.clone());
    let date_label = day_label(&r.2, state.today());
    let split = split.map(|s| SplitSummary {
        saved: s.saved_at.is_some(),
        my_share: s.my_share.map(money::fmt).unwrap_or_default(),
        total: s.total.map(money::fmt).unwrap_or_default(),
        owed: s
            .breakdown
            .iter()
            .map(|o| OwedRow {
                id: o.id.clone(),
                name: if o.id == crate::split::ME { "You".into() } else { o.name.clone() },
                amount: money::fmt(o.cents),
                plain: money::fmt(o.cents).replace(['$', ','], ""),
                me: o.id == crate::split::ME,
                done: o.done,
            })
            .collect(),
        share_text: crate::split::share_text(&title, &date_label, s.total.unwrap_or(0), &s.breakdown),
        mismatch: s.total.filter(|t| *t != charge).map(|t| {
            format!("Your card was charged {} but the split covers {}. Update the split to match.", money::fmt(charge), money::fmt(t))
        }),
        has_receipt: s.has_receipt,
    });
    let (name, amount, date, pending, account_id, acct, mask, merchant, _merchant_key, pfc, category_id, note, hidden) = r;
    let (amount, is_in) = signed_amount(amount);
    let chrome = chrome(&state, "activity", &headers).await?;
    let flash = chrome.flash.is_some();
    let rule_label = merchant.clone().unwrap_or_else(|| name.clone());
    let tpl = TxnTpl {
        id,
        name,
        amount,
        is_in,
        date: day_label(&date, state.today()),
        pending,
        account_id,
        account: account_label(&acct, mask.as_deref()),
        merchant_key: rule_label,
        merchant,
        plaid_category: pfc.map(|p| p.replace('_', " ").to_lowercase()),
        category_id,
        categories,
        note: note.unwrap_or_default(),
        hidden,
        can_split: charge > 0,
        split,
        chrome,
    };
    render(&tpl, flash)
}

#[derive(Template)]
#[template(path = "split.html")]
struct SplitTpl {
    chrome: Chrome,
    id: i64,
}

/// The split editor; the page itself is drawn by static/split.js from
/// `/api/v1/transactions/{id}/split`.
pub async fn split_page(_: AuthUser, State(state): State<AppState>, headers: HeaderMap, Path(id): Path<i64>) -> WebResult {
    let exists = state
        .db
        .call(move |c| Ok(c.query_row("SELECT 1 FROM transactions WHERE id = ?1 AND amount_cents > 0", [id], |_| Ok(())).optional()?.is_some()))
        .await?;
    if !exists {
        return Ok(not_found());
    }
    let chrome = chrome(&state, "activity", &headers).await?;
    let flash = chrome.flash.is_some();
    render(&SplitTpl { chrome, id }, flash)
}

#[derive(Deserialize)]
pub struct TxnForm {
    category_id: i64,
    note: Option<String>,
    hidden: Option<String>,
    make_rule: Option<String>,
}

pub async fn transaction_save(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Form(f): Form<TxnForm>) -> WebResult {
    let result = save_transaction(&state, id, f.category_id, f.note.clone(), f.hidden.is_some(), f.make_rule.is_some()).await?;
    match result {
        None => Ok(not_found()),
        Some((0, _)) => Ok(redirect_with(&format!("/transactions/{id}"), "Saved.")),
        Some((n, name)) => Ok(redirect_with(
            &format!("/transactions/{id}"),
            &format!("Saved. Rule added; {n} other {} from {name} updated.", if n == 1 { "transaction" } else { "transactions" }),
        )),
    }
}

/// Save a transaction's category, note and hidden flag, optionally making a
/// merchant rule. `None` = no such transaction; otherwise (other rows the
/// rule changed, transaction name).
pub(super) async fn save_transaction(state: &AppState, id: i64, cat: i64, note: Option<String>, hidden: bool, make_rule: bool) -> anyhow::Result<Option<(usize, String)>> {
    let now = crate::db::now_rfc3339();
    let note: Option<String> = non_empty(&note).map(|s| s.chars().take(200).collect());
    state
        .db
        .call(move |c| {
            let tx = c.transaction()?;
            let row: Option<(i64, String, String)> = tx
                .query_row("SELECT category_id, merchant_key, name FROM transactions WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()?;
            let Some((old_cat, key, name)) = row else { return Ok(None) };
            let valid: bool = tx.query_row("SELECT 1 FROM categories WHERE id = ?1", [cat], |_| Ok(())).optional()?.is_some();
            if !valid {
                anyhow::bail!("unknown category");
            }
            if old_cat != cat {
                tx.execute(
                    "UPDATE transactions SET category_id = ?2, category_source = 'user', updated_at = ?3 WHERE id = ?1",
                    params![id, cat, now],
                )?;
            }
            tx.execute("UPDATE transactions SET note = ?2, hidden = ?3, updated_at = ?4 WHERE id = ?1", params![id, note, hidden, now])?;
            let others = if make_rule { crate::categorize::save_rule(&tx, &key, cat, &now)? } else { 0 };
            tx.commit()?;
            Ok(Some((others, name)))
        })
        .await
}

// ------------------------------------------------------------------ accounts

struct AcctListRow {
    id: i64,
    label: String,
    institution: String,
    kind: String,
    balance: String,
    liability: bool,
    hidden: bool,
    broken: bool,
}

struct AcctGroup {
    title: &'static str,
    total: String,
    rows: Vec<AcctListRow>,
}

#[derive(Template)]
#[template(path = "accounts.html")]
struct AccountsTpl {
    chrome: Chrome,
    assets: String,
    liabilities: String,
    net: String,
    net_negative: bool,
    groups: Vec<AcctGroup>,
}

fn group_of(account_type: &str, hidden: bool) -> usize {
    if hidden {
        return 5;
    }
    match account_type {
        "depository" => 0,
        "investment" => 1,
        "credit" => 3,
        "loan" => 4,
        _ => 2,
    }
}

pub async fn accounts(_: AuthUser, State(state): State<AppState>, headers: HeaderMap) -> WebResult {
    let (nw, list) = state.db.call(|c| Ok((reports::net_worth(c)?, reports::accounts(c)?))).await?;
    const TITLES: [&str; 6] = ["Cash", "Investments", "Property and other", "Credit cards", "Loans", "Hidden"];
    let mut buckets: Vec<(Vec<AcctListRow>, i64)> = (0..6).map(|_| (vec![], 0)).collect();
    for a in list {
        let g = group_of(&a.account_type, a.hidden);
        buckets[g].1 += a.balance.unwrap_or(0);
        buckets[g].0.push(AcctListRow {
            id: a.id,
            kind: type_label(&a.account_type, a.subtype.as_deref()),
            balance: a.balance.map(money::fmt).unwrap_or_else(|| "—".into()),
            liability: a.liability,
            hidden: a.hidden,
            broken: a.item_status.as_deref() == Some("login_required"),
            label: a.label,
            institution: a.institution,
        });
    }
    let groups = buckets
        .into_iter()
        .enumerate()
        .filter(|(_, (rows, _))| !rows.is_empty())
        .map(|(i, (rows, total))| AcctGroup { title: TITLES[i], total: if i == 5 { String::new() } else { money::fmt(total) }, rows })
        .collect();
    let chrome = chrome(&state, "accounts", &headers).await?;
    let flash = chrome.flash.is_some();
    let tpl = AccountsTpl {
        assets: money::fmt(nw.assets),
        liabilities: money::fmt(nw.liabilities),
        net: money::fmt(nw.total),
        net_negative: nw.total < 0,
        groups,
        chrome,
    };
    render(&tpl, flash)
}

const MANUAL_TYPES: &[&str] = &["depository", "investment", "property", "credit", "loan"];

#[derive(Deserialize)]
pub struct ManualForm {
    name: String,
    account_type: String,
    balance: String,
}

pub async fn manual_account_create(_: AuthUser, State(state): State<AppState>, Form(f): Form<ManualForm>) -> WebResult {
    Ok(match create_manual_account(&state, &f.name, &f.account_type, &f.balance).await? {
        Ok(id) => redirect_with(&format!("/accounts/{id}"), "Account added."),
        Err(msg) => redirect_with("/accounts", msg),
    })
}

/// Outer error = database failure; inner error = a message for the user.
pub(super) async fn create_manual_account(state: &AppState, name: &str, account_type: &str, balance: &str) -> anyhow::Result<Result<i64, &'static str>> {
    let name: String = name.trim().chars().take(60).collect();
    if name.is_empty() || !MANUAL_TYPES.contains(&account_type) {
        return Ok(Err("Give the account a name and pick a type."));
    }
    let Some(balance) = money::parse(balance) else {
        return Ok(Err("Enter the balance as a number, like 1250.00."));
    };
    let balance = if reports::is_liability(account_type) { balance.abs() } else { balance };
    let now = crate::db::now_rfc3339();
    let ty = account_type.to_string();
    let id = state
        .db
        .call(move |c| {
            c.execute(
                "INSERT INTO accounts (name, type, current_cents, is_manual, balance_updated_at) VALUES (?1, ?2, ?3, 1, ?4)",
                params![name, ty, balance, now],
            )?;
            Ok(c.last_insert_rowid())
        })
        .await?;
    Ok(Ok(id))
}

struct RecentRow {
    id: i64,
    name: String,
    date: String,
    category: String,
    color: String,
    amount: String,
    is_in: bool,
    pending: bool,
}

#[derive(Template)]
#[template(path = "account.html")]
struct AccountTpl {
    chrome: Chrome,
    id: i64,
    name: String,
    label: String,
    institution: String,
    kind: String,
    balance: String,
    balance_input: String,
    liability: bool,
    is_manual: bool,
    hidden: bool,
    updated: Option<String>,
    month_in: String,
    month_out: String,
    recent: Vec<RecentRow>,
}

pub async fn account_page(_: AuthUser, State(state): State<AppState>, headers: HeaderMap, Path(id): Path<i64>) -> WebResult {
    let first = month_start(state.today());
    let data = state
        .db
        .call(move |c| {
            let Some(a) = reports::accounts(c)?.into_iter().find(|a| a.id == id) else { return Ok(None) };
            let flow = reports::account_month_flow(c, id, first)?;
            let mut s = c.prepare(
                "SELECT t.id, t.name, t.date, c.name, c.color, t.amount_cents, t.pending
                 FROM transactions t JOIN categories c ON c.id = t.category_id
                 WHERE t.account_id = ?1 ORDER BY t.date DESC, t.id DESC LIMIT 15",
            )?;
            let recent: Vec<(i64, String, String, String, String, i64, bool)> = s
                .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?
                .collect::<Result<_, _>>()?;
            Ok(Some((a, flow, recent)))
        })
        .await?;
    let Some((a, (month_in, month_out), recent)) = data else { return Ok(not_found()) };
    let today = state.today();
    let chrome = chrome(&state, "accounts", &headers).await?;
    let flash = chrome.flash.is_some();
    let tpl = AccountTpl {
        id,
        kind: type_label(&a.account_type, a.subtype.as_deref()),
        balance: a.balance.map(money::fmt).unwrap_or_else(|| "—".into()),
        balance_input: a.balance.map(|b| format!("{}.{:02}", b / 100, (b % 100).abs())).unwrap_or_default(),
        liability: a.liability,
        is_manual: a.is_manual,
        hidden: a.hidden,
        updated: a.balance_updated_at.map(|t| ago(&t, state.now(), state.cfg.timezone)),
        month_in: money::fmt(month_in),
        month_out: money::fmt(month_out),
        recent: recent
            .into_iter()
            .map(|(id, name, date, category, color, amt, pending)| {
                let (amount, is_in) = signed_amount(amt);
                RecentRow { id, name, date: short_date_str(&date, today), category, color, amount, is_in, pending }
            })
            .collect(),
        name: a.name,
        label: a.label,
        institution: a.institution,
        chrome,
    };
    render(&tpl, flash)
}

#[derive(Deserialize)]
pub struct AccountForm {
    name: Option<String>,
    balance: Option<String>,
    hidden: Option<String>,
}

pub async fn account_save(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Form(f): Form<AccountForm>) -> WebResult {
    let hidden = f.hidden.is_some();
    let name: Option<String> = non_empty(&f.name).map(|s| s.chars().take(60).collect());
    let balance = match non_empty(&f.balance) {
        None => None,
        Some(b) => match money::parse(b) {
            Some(v) => Some(v),
            None => return Ok(redirect_with(&format!("/accounts/{id}"), "Enter the balance as a number, like 1250.00.")),
        },
    };
    if !update_account(&state, id, name, balance, hidden).await? {
        return Ok(not_found());
    }
    Ok(redirect_with(&format!("/accounts/{id}"), "Saved."))
}

/// Hide/show any account; rename and set the balance of manual ones only.
/// `false` = no such account.
pub(super) async fn update_account(state: &AppState, id: i64, name: Option<String>, balance: Option<i64>, hidden: bool) -> anyhow::Result<bool> {
    let now = crate::db::now_rfc3339();
    state
        .db
        .call(move |c| {
            let row: Option<(bool, String)> =
                c.query_row("SELECT is_manual, type FROM accounts WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
            let Some((manual, ty)) = row else { return Ok(false) };
            c.execute("UPDATE accounts SET hidden = ?2 WHERE id = ?1", params![id, hidden])?;
            if manual {
                if let Some(n) = name {
                    c.execute("UPDATE accounts SET name = ?2 WHERE id = ?1", params![id, n])?;
                }
                if let Some(b) = balance {
                    let b = if reports::is_liability(&ty) { b.abs() } else { b };
                    c.execute("UPDATE accounts SET current_cents = ?2, balance_updated_at = ?3 WHERE id = ?1", params![id, b, now])?;
                }
            }
            Ok(true)
        })
        .await
}

pub async fn account_delete(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> WebResult {
    let n = state.db.call(move |c| Ok(c.execute("DELETE FROM accounts WHERE id = ?1 AND is_manual = 1", [id])?)).await?;
    Ok(if n == 1 { redirect_with("/accounts", "Account deleted.") } else { redirect_with(&format!("/accounts/{id}"), "Only manual accounts can be deleted.") })
}

// ------------------------------------------------------------------ digests

struct DigestRow {
    id: i64,
    title: String,
    when: String,
    spent: String,
    pushed: bool,
}

#[derive(Template)]
#[template(path = "digests.html")]
struct DigestsTpl {
    chrome: Chrome,
    digests: Vec<DigestRow>,
    next_sync: String,
}

fn digest_title(n: i64) -> String {
    format!("{n} new {}", if n == 1 { "transaction" } else { "transactions" })
}

pub fn next_sync_label(state: &AppState) -> String {
    if state.plaid.is_none() {
        return "never (Plaid is not configured)".into();
    }
    let next = crate::scheduler::next_slot(state.now(), state.cfg.timezone, &state.cfg.sync_hours);
    next.with_timezone(&state.cfg.timezone).format("%a %-I:%M %p").to_string()
}

pub async fn digests(_: AuthUser, State(state): State<AppState>, headers: HeaderMap) -> WebResult {
    let rows = state
        .db
        .call(|c| {
            let mut s = c.prepare("SELECT id, created_at, txn_count, out_cents, pushed FROM digests ORDER BY id DESC LIMIT 100")?;
            let rows: Vec<(i64, String, i64, i64, bool)> =
                s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<Result<_, _>>()?;
            Ok(rows)
        })
        .await?;
    let tz = state.cfg.timezone;
    let chrome = chrome(&state, "updates", &headers).await?;
    let flash = chrome.flash.is_some();
    let tpl = DigestsTpl {
        digests: rows
            .into_iter()
            .map(|(id, at, n, out, pushed)| DigestRow { id, title: digest_title(n), when: local_time(&at, tz), spent: money::fmt(out), pushed })
            .collect(),
        next_sync: next_sync_label(&state),
        chrome,
    };
    render(&tpl, flash)
}

struct DigestTxn {
    transaction_id: Option<i64>,
    name: String,
    date: String,
    category: String,
    amount: String,
    is_in: bool,
    pending: bool,
}

struct DigestGroup {
    account: String,
    count: String,
    subtotal: String,
    rows: Vec<DigestTxn>,
}

#[derive(Template)]
#[template(path = "digest.html")]
struct DigestTpl {
    chrome: Chrome,
    title: String,
    when: String,
    spent: String,
    received: String,
    push_error: Option<String>,
    groups: Vec<DigestGroup>,
}

pub async fn digest_page(_: AuthUser, State(state): State<AppState>, headers: HeaderMap, Path(id): Path<i64>) -> WebResult {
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
                        COALESCE(c.kind, 'expense') = 'transfer'
                 FROM digest_items d LEFT JOIN categories c ON c.name = d.category_name WHERE d.digest_id = ?1 ORDER BY d.id",
            )?;
            let items: Vec<(Option<i64>, String, String, String, i64, bool, String, bool)> = s
                .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))?
                .collect::<Result<_, _>>()?;
            Ok(Some((head, items)))
        })
        .await?;
    let Some(((at, n, out, inc, push_error), items)) = data else { return Ok(not_found()) };
    let today = state.today();
    let mut order: Vec<String> = vec![];
    let mut by_account: HashMap<String, (Vec<DigestTxn>, i64)> = HashMap::new();
    for (tid, account, date, name, amount, pending, category, is_transfer) in items {
        let entry = by_account.entry(account.clone()).or_insert_with(|| {
            order.push(account.clone());
            (vec![], 0)
        });
        if amount > 0 && !is_transfer {
            entry.1 += amount;
        }
        let (amount_s, is_in) = signed_amount(amount);
        entry.0.push(DigestTxn { transaction_id: tid, name, date: short_date_str(&date, today), category, amount: amount_s, is_in, pending });
    }
    let groups = order
        .into_iter()
        .map(|acct| {
            let (rows, out) = by_account.remove(&acct).unwrap_or_default();
            DigestGroup {
                count: format!("{} {}", rows.len(), if rows.len() == 1 { "transaction" } else { "transactions" }),
                subtotal: format!("{} spent", money::fmt(out)),
                account: acct,
                rows,
            }
        })
        .collect();
    let chrome = chrome(&state, "updates", &headers).await?;
    let flash = chrome.flash.is_some();
    let tpl = DigestTpl {
        title: digest_title(n),
        when: local_time(&at, state.cfg.timezone),
        spent: money::fmt(out),
        received: money::fmt(inc),
        push_error,
        groups,
        chrome,
    };
    render(&tpl, flash)
}

// ------------------------------------------------------------------ connections

struct ItemView {
    id: i64,
    name: String,
    status_label: &'static str,
    status_class: &'static str,
    needs_fix: bool,
    importing: bool,
    detail: Option<String>,
    accounts: String,
    synced: String,
}

struct RunView {
    when: String,
    trigger: String,
    summary: String,
    status_class: &'static str,
    error: Option<String>,
}

#[derive(Template)]
#[template(path = "connections.html")]
struct ConnectionsTpl {
    chrome: Chrome,
    plaid_ready: bool,
    sandbox: bool,
    slots_used: i64,
    items: Vec<ItemView>,
    runs: Vec<RunView>,
    next_sync: String,
}

pub async fn connections(_: AuthUser, State(state): State<AppState>, headers: HeaderMap) -> WebResult {
    let (items, runs, slots) = state
        .db
        .call(|c| {
            let mut s = c.prepare(
                "SELECT i.id, i.institution_name, i.status, i.status_detail, i.last_synced_at,
                        (SELECT count(*) FROM accounts a WHERE a.item_id = i.id), i.history_complete
                 FROM items i ORDER BY i.institution_name",
            )?;
            let items: Vec<(i64, String, String, Option<String>, Option<String>, i64, bool)> = s
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?
                .collect::<Result<_, _>>()?;
            let mut s = c.prepare("SELECT started_at, trigger, status, added, modified, removed, error FROM sync_runs ORDER BY id DESC LIMIT 10")?;
            let runs: Vec<(String, String, String, i64, i64, i64, Option<String>)> =
                s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?.collect::<Result<_, _>>()?;
            let slots: i64 = c
                .query_row("SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'items_linked_total'", [], |r| r.get(0))
                .optional()?
                .unwrap_or(0);
            Ok((items, runs, slots))
        })
        .await?;
    let tz = state.cfg.timezone;
    let now = state.now();
    let chrome = chrome(&state, "settings", &headers).await?;
    let flash = chrome.flash.is_some();
    let tpl = ConnectionsTpl {
        plaid_ready: state.plaid.is_some(),
        sandbox: state.plaid.as_ref().is_some_and(|p| p.is_sandbox()),
        slots_used: slots,
        items: items
            .into_iter()
            .map(|(id, name, status, detail, synced, n, history_complete)| {
                let (status_label, status_class) = match status.as_str() {
                    "healthy" => ("Connected", "ok"),
                    "login_required" => ("Needs sign-in", "warn"),
                    _ => ("Error", "bad"),
                };
                ItemView {
                    id,
                    name,
                    status_label,
                    status_class,
                    importing: status == "healthy" && !history_complete,
                    needs_fix: status != "healthy",
                    detail: if status == "healthy" { None } else { detail },
                    accounts: format!("{n} {}", if n == 1 { "account" } else { "accounts" }),
                    synced: synced.map(|t| ago(&t, now, tz)).unwrap_or_else(|| "not yet".into()),
                }
            })
            .collect(),
        runs: runs
            .into_iter()
            .map(|(at, trigger, status, added, modified, removed, error)| RunView {
                when: local_time(&at, tz),
                trigger,
                summary: match status.as_str() {
                    "running" => "running".into(),
                    "failed" => "failed".into(),
                    s => format!("{s} · +{added} ~{modified} -{removed}"),
                },
                status_class: match status.as_str() {
                    "ok" => "ok",
                    "partial" | "running" => "warn",
                    _ => "bad",
                },
                error,
            })
            .collect(),
        next_sync: next_sync_label(&state),
        chrome,
    };
    render(&tpl, flash)
}

pub async fn connection_remove(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> WebResult {
    let row = state
        .db
        .call(move |c| {
            Ok(c.query_row("SELECT access_token, institution_name FROM items WHERE id = ?1", [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .optional()?)
        })
        .await?;
    let Some((token, name)) = row else { return Ok(redirect_with("/connections", "That bank was already removed.")) };
    if let Some(plaid) = &state.plaid
        && let Err(e) = plaid.item_remove(&token).await {
            tracing::warn!("Plaid item/remove failed (removing locally anyway): {e}");
        }
    state.db.call(move |c| Ok(c.execute("DELETE FROM items WHERE id = ?1", [id])?)).await?;
    Ok(redirect_with("/connections", &format!("Removed {name} and its transactions.")))
}

pub async fn sync_now(_: AuthUser, State(state): State<AppState>) -> WebResult {
    let msg = match crate::sync::run(&state, "manual").await {
        Ok(r) if r.errors.is_empty() => match r.new_transaction_ids.len() {
            0 => format!("Sync finished. {} added, {} updated; nothing new to notify.", r.added, r.modified),
            n => format!("Sync finished. {n} new {} sent as an update.", if n == 1 { "transaction" } else { "transactions" }),
        },
        Ok(r) => format!("Sync finished with problems: {}", r.errors.join("; ")),
        Err(e) => format!("Sync failed: {e:#}"),
    };
    Ok(redirect_with("/connections", &msg))
}

// ------------------------------------------------------------------ settings

#[derive(Template)]
#[template(path = "settings.html")]
struct SettingsTpl {
    chrome: Chrome,
    username: String,
    bank_summary: String,
    push_enabled: bool,
    push_topic: String,
    schedule: String,
    timezone: String,
    next_sync: String,
    backup_note: String,
    rules: Vec<(i64, String, String)>,
    min_len: usize,
}

fn hour_label(h: u32) -> String {
    match h {
        0 => "12 AM".into(),
        12 => "12 PM".into(),
        h if h < 12 => format!("{h} AM"),
        h => format!("{} PM", h - 12),
    }
}

fn latest_backup(dir: &std::path::Path) -> Option<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("arthasastr-") && n.ends_with(".db"))
        .collect();
    names.sort();
    names.pop()
}

pub async fn settings(_: AuthUser, State(state): State<AppState>, headers: HeaderMap) -> WebResult {
    let (n_items, n_broken, rules) = state
        .db
        .call(|c| {
            let n: i64 = c.query_row("SELECT count(*) FROM items", [], |r| r.get(0))?;
            let b: i64 = c.query_row("SELECT count(*) FROM items WHERE status != 'healthy'", [], |r| r.get(0))?;
            let mut s = c.prepare("SELECT r.id, r.merchant_key, c.name FROM rules r JOIN categories c ON c.id = r.category_id ORDER BY r.merchant_key")?;
            let rules: Vec<(i64, String, String)> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
            Ok((n, b, rules))
        })
        .await?;
    let bank_summary = match (n_items, n_broken) {
        (0, _) => "No banks linked yet".to_string(),
        (n, 0) => format!("{n} linked, all connected"),
        (n, b) => format!("{n} linked, {b} need attention"),
    };
    let backup_note = match &state.cfg.backup_dir {
        None => "off (set ARTHA_BACKUP_DIR)".into(),
        Some(dir) => match latest_backup(dir) {
            Some(name) => format!("nightly at {}, keeping {}. Latest: {name}", hour_label(state.cfg.backup_hour), state.cfg.backup_keep),
            None => format!("nightly at {}, none written yet", hour_label(state.cfg.backup_hour)),
        },
    };
    let chrome = chrome(&state, "settings", &headers).await?;
    let flash = chrome.flash.is_some();
    let tpl = SettingsTpl {
        username: auth::username(&state).await?,
        bank_summary,
        push_enabled: state.notifier.enabled(),
        push_topic: state.cfg.ntfy.as_ref().map(|n| n.topic.clone()).unwrap_or_default(),
        schedule: state.cfg.sync_hours.iter().map(|h| hour_label(*h)).collect::<Vec<_>>().join(", "),
        timezone: state.cfg.timezone.name().to_string(),
        next_sync: next_sync_label(&state),
        backup_note,
        rules,
        min_len: MIN_PASSWORD_LEN,
        chrome,
    };
    render(&tpl, flash)
}

#[derive(Deserialize)]
pub struct ChangePasswordForm {
    current: String,
    password: String,
    confirm: String,
}

pub async fn change_password(_: AuthUser, State(state): State<AppState>, Form(f): Form<ChangePasswordForm>) -> WebResult {
    let Some(phc) = auth::password_hash(&state).await? else { return Ok(Redirect::to("/setup").into_response()) };
    let current = f.current.clone();
    let ok = tokio::task::spawn_blocking(move || auth::verify_password(&current, &phc)).await.unwrap_or(false);
    if !ok {
        return Ok(redirect_with("/settings", "Current password is wrong; nothing changed."));
    }
    if let Some(err) = password_problem(&f.password, Some(&f.confirm)) {
        return Ok(redirect_with("/settings", &err));
    }
    auth::set_password(&state, &f.password).await?;
    auth::end_all_sessions(&state).await?;
    let cookie = auth::start_session(&state).await?;
    Ok(with_cookie(redirect_with("/settings", "Password changed. Other devices are signed out."), &cookie))
}

#[derive(Deserialize)]
pub struct UsernameForm {
    current: String,
    username: String,
}

pub async fn change_username(_: AuthUser, State(state): State<AppState>, Form(f): Form<UsernameForm>) -> WebResult {
    let Some(phc) = auth::password_hash(&state).await? else { return Ok(Redirect::to("/setup").into_response()) };
    let current = f.current.clone();
    let ok = tokio::task::spawn_blocking(move || auth::verify_password(&current, &phc)).await.unwrap_or(false);
    if !ok {
        return Ok(redirect_with("/settings", "Current password is wrong; nothing changed."));
    }
    let Some(name) = auth::clean_username(&f.username) else { return Ok(redirect_with("/settings", USERNAME_RULE)) };
    auth::set_username(&state, &name).await?;
    Ok(redirect_with("/settings", &format!("Username changed to {name}.")))
}

pub async fn test_push(_: AuthUser, State(state): State<AppState>) -> WebResult {
    let push = Push {
        title: "Test notification".into(),
        message: "Notifications from Arthaśāstṛ reach this device.".into(),
        click: Some(format!("{}/digests", state.cfg.notify_link_base)),
        priority: 3,
        tags: vec!["white_check_mark"],
    };
    let msg = match state.notifier.send(&push).await {
        Ok(true) => "Test notification sent.".to_string(),
        Ok(false) => "Notifications are off; set NTFY_TOPIC.".to_string(),
        Err(e) => format!("Could not send: {e}"),
    };
    Ok(redirect_with("/settings", &msg))
}

pub async fn rule_delete(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> WebResult {
    let now = crate::db::now_rfc3339();
    state.db.call(move |c| crate::categorize::delete_rule(c, id, &now)).await?;
    Ok(redirect_with("/settings", "Rule deleted. Those transactions use Plaid's category again."))
}

#[derive(Template)]
#[template(path = "oauth.html")]
struct OauthTpl {
    chrome: Chrome,
}

pub async fn oauth_return(_: AuthUser, State(state): State<AppState>, headers: HeaderMap) -> WebResult {
    let chrome = chrome(&state, "settings", &headers).await?;
    render(&OauthTpl { chrome }, false)
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, axum::response::Html("<!doctype html><link rel=stylesheet href=/static/app.css><main class=narrow><div class=card><h1>Not found</h1><p><a href=/>Home</a></p></div></main>")).into_response()
}

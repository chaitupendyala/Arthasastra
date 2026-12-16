//! Budgets on the website: the card on the home page and the page that sets
//! the limits.

use std::collections::HashMap;

use askama::Template;
use axum::extract::{Form, State};
use axum::http::HeaderMap;

use super::{chrome, redirect_with, render, Chrome, WebResult};
use crate::auth::AuthUser;
use crate::budgets::{self, Line, MonthBudgets, Status};
use crate::money;
use crate::reports::month_start;
use crate::AppState;

pub struct BudgetRow {
    pub id: i64,
    pub name: String,
    pub color: String,
    /// "$120 left" / "$40 over".
    pub headline: String,
    /// "$280 of $400 · $12/day".
    pub detail: String,
    pub pct: u32,
    pub pace_pct: Option<u32>,
    pub status: &'static str,
}

pub struct BudgetCard {
    pub any: bool,
    pub headline: String,
    pub detail: String,
    pub pct: u32,
    pub pace_pct: Option<u32>,
    pub status: &'static str,
    pub rows: Vec<BudgetRow>,
    pub unbudgeted: Option<String>,
}

pub fn headline(left: i64) -> String {
    if left < 0 { format!("{} over", money::fmt_whole(-left)) } else { format!("{} left", money::fmt_whole(left)) }
}

fn row(l: &Line) -> BudgetRow {
    let mut detail = format!("{} of {}", money::fmt_whole(l.spent), money::fmt_whole(l.available));
    if let Some(per_day) = l.per_day {
        detail.push_str(&format!(" · {}/day", money::fmt_whole(per_day)));
    }
    if l.status == Status::Ahead {
        detail.push_str(" · ahead of pace");
    }
    if l.rollover && l.carry != 0 {
        let sign = if l.carry > 0 { "+" } else { "−" };
        detail.push_str(&format!(" · {sign}{} rolled over", money::fmt_whole(l.carry.abs())));
    }
    BudgetRow {
        id: l.category_id,
        name: l.name.clone(),
        color: l.color.clone(),
        headline: headline(l.left),
        detail,
        pct: l.used_pct(),
        pace_pct: l.pace_pct(),
        status: l.status.as_str(),
    }
}

pub fn card(mb: &MonthBudgets) -> BudgetCard {
    let total_pct = if mb.total_available > 0 {
        (mb.total_spent.max(0) as f64 * 100.0 / mb.total_available as f64).round().clamp(0.0, 100.0) as u32
    } else {
        0
    };
    let total_pace_pct = mb
        .total_pace()
        .filter(|_| mb.total_available > 0)
        .map(|p| (p as f64 * 100.0 / mb.total_available as f64).round().clamp(0.0, 100.0) as u32);
    let mut detail = format!("{} of {} spent", money::fmt_whole(mb.total_spent), money::fmt_whole(mb.total_available));
    if mb.is_current && mb.days_left > 0 {
        detail.push_str(&format!(" · {} {} left", mb.days_left, if mb.days_left == 1 { "day" } else { "days" }));
    }
    BudgetCard {
        any: mb.any(),
        headline: headline(mb.total_left),
        detail,
        pct: total_pct,
        pace_pct: total_pace_pct,
        status: mb.total_status().as_str(),
        rows: mb.budgeted().map(row).collect(),
        unbudgeted: (mb.unbudgeted_spent > 0).then(|| format!("{} spent in categories without a budget.", money::fmt_whole(mb.unbudgeted_spent))),
    }
}

// ------------------------------------------------------------------ edit page

struct EditRow {
    id: i64,
    name: String,
    color: String,
    value: String,
    rollover: bool,
    average: Option<String>,
    average_value: String,
    spent: String,
    status: Option<BudgetRow>,
}

#[derive(Template)]
#[template(path = "budgets.html")]
struct BudgetsTpl {
    chrome: Chrome,
    month_label: String,
    total: String,
    rows: Vec<EditRow>,
}

pub async fn budgets_page(_: AuthUser, State(state): State<AppState>, headers: HeaderMap) -> WebResult {
    let today = state.today();
    let mb = state.db.call(move |c| budgets::month_budgets(c, today, today)).await?;
    let mut lines = mb.lines.clone();
    // Keep the list stable while editing: alphabetical.
    lines.sort_by(|a, b| a.name.cmp(&b.name));
    let rows = lines
        .iter()
        .map(|l| EditRow {
            id: l.category_id,
            name: l.name.clone(),
            color: l.color.clone(),
            value: l.limit.map(|c| plain(c)).unwrap_or_default(),
            rollover: l.rollover,
            average: (l.average > 0).then(|| money::fmt_whole(l.average)),
            average_value: plain(l.average),
            spent: money::fmt_whole(l.spent.max(0)),
            status: l.budgeted().then(|| row(l)),
        })
        .collect();
    let total: i64 = mb.budgeted().filter_map(|l| l.limit).sum();
    let chrome = chrome(&state, "home", &headers).await?;
    let flash = chrome.flash.is_some();
    let tpl = BudgetsTpl { month_label: month_start(today).format("%B").to_string(), total: money::fmt_whole(total), rows, chrome };
    render(&tpl, flash)
}

/// `400` for whole dollars, `412.50` otherwise.
fn plain(cents: i64) -> String {
    if cents % 100 == 0 { (cents / 100).to_string() } else { format!("{}.{:02}", cents / 100, (cents % 100).abs()) }
}

pub async fn budgets_save(_: AuthUser, State(state): State<AppState>, Form(form): Form<HashMap<String, String>>) -> WebResult {
    let today = state.today();
    let now = crate::db::now_rfc3339();
    let result = state
        .db
        .call(move |c| {
            let mb = budgets::month_budgets(c, today, today)?;
            // Check every field before changing anything.
            let mut wanted = Vec::with_capacity(mb.lines.len());
            for l in &mb.lines {
                let raw = form.get(&format!("limit_{}", l.category_id)).map(|s| s.trim()).unwrap_or("");
                let limit = if raw.is_empty() {
                    None
                } else {
                    match money::parse(raw) {
                        Some(v) if v >= 0 => Some(v),
                        _ => return Ok(Err(format!("“{raw}” for {} is not an amount. Nothing was saved.", l.name))),
                    }
                };
                let rollover = limit.is_some() && form.contains_key(&format!("rollover_{}", l.category_id));
                wanted.push((l, limit, rollover));
            }
            let mut changed = 0;
            for (l, limit, rollover) in wanted {
                if limit != l.limit {
                    budgets::set_limit(c, l.category_id, limit, today, &now)?;
                    changed += 1;
                }
                if rollover != l.rollover {
                    budgets::set_rollover(c, l.category_id, rollover, today)?;
                    changed += 1;
                }
            }
            Ok(Ok(changed))
        })
        .await?;
    Ok(match result {
        Err(msg) => redirect_with("/budgets", &msg),
        Ok(0) => redirect_with("/budgets", "No changes."),
        Ok(_) => redirect_with("/", "Budgets saved."),
    })
}

//! The Trends page, and the spending-pace card on Home. The charts are drawn
//! in the browser by static/charts.js from the JSON in `data-json`.

use askama::Template;
use axum::extract::State;
use axum::http::HeaderMap;
use chrono::NaiveDate;

use super::{chrome, render, Chrome, WebResult};
use crate::auth::AuthUser;
use crate::trends::{self, Pace};
use crate::{money, AppState};

pub struct ChartCard {
    pub any: bool,
    pub json: String,
    /// The number the chart leads with.
    pub headline: String,
    /// A sentence with one amount in the middle, so only the amount is hidden.
    pub before: String,
    pub amount: String,
    pub after: String,
}

fn more_or_less(cents: i64) -> &'static str {
    if cents < 0 { "less" } else { "more" }
}

pub fn pace_card(p: &Pace, is_current: bool) -> ChartCard {
    let total = p.this.last().copied().unwrap_or(0);
    let (amount, after) = if !p.comparable {
        (String::new(), format!("Nothing in {} to compare with yet.", p.prev_label))
    } else if is_current {
        (money::fmt_whole(p.diff_cents.abs()), format!(" {} than at this point in {}", more_or_less(p.diff_cents), p.prev_label))
    } else {
        (money::fmt_whole(p.diff_cents.abs()), format!(" {} than {}", more_or_less(p.diff_cents), p.prev_label))
    };
    ChartCard {
        any: p.comparable || p.this.iter().any(|c| *c != 0),
        json: serde_json::to_string(p).unwrap_or_default(),
        headline: money::fmt_whole(total),
        before: String::new(),
        amount,
        after,
    }
}

#[derive(Template)]
#[template(path = "trends.html")]
struct TrendsTpl {
    chrome: Chrome,
    pace: ChartCard,
    months: ChartCard,
    categories: ChartCard,
    net_worth: ChartCard,
}

pub async fn trends_page(_: AuthUser, State(state): State<AppState>, headers: HeaderMap) -> WebResult {
    let today = state.today();
    let t = state.db.call(move |c| trends::trends(c, today)).await?;
    let chrome = chrome(&state, "home", &headers).await?;
    let flash = chrome.flash.is_some();

    let months = ChartCard {
        any: !t.months.is_empty(),
        json: serde_json::to_string(&t.months)?,
        headline: String::new(),
        before: match t.kept_per_month_cents {
            Some(k) if k < 0 => "Over by ".into(),
            Some(_) => "You keep ".into(),
            None => String::new(),
        },
        amount: t.kept_per_month_cents.map(|k| money::fmt_whole(k.abs())).unwrap_or_default(),
        after: match t.kept_per_month_cents {
            Some(_) => " in an average month".into(),
            None => "An average shows once a full month has passed.".into(),
        },
    };
    let categories = ChartCard {
        any: !t.categories.is_empty(),
        json: serde_json::to_string(&t.categories)?,
        headline: String::new(),
        before: String::new(),
        amount: String::new(),
        after: "This month so far, against your 3-month average by the same day".into(),
    };
    let first = t.net_worth.first();
    let last = t.net_worth.last();
    let change = first.zip(last).map_or(0, |(a, b)| b.cents - a.cents);
    let since = first.and_then(|p| p.date.parse::<NaiveDate>().ok()).unwrap_or(today);
    let net_worth = ChartCard {
        any: t.net_worth.len() >= 2,
        json: serde_json::to_string(&t.net_worth)?,
        headline: last.map(|p| money::fmt_whole(p.cents)).unwrap_or_default(),
        before: if change < 0 { "Down ".into() } else { "Up ".into() },
        amount: money::fmt_whole(change.abs()),
        after: format!(" since {}", since.format("%b %-d, %Y")),
    };
    render(&TrendsTpl { pace: pace_card(&t.pace, true), months, categories, net_worth, chrome }, flash)
}

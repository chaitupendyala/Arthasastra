//! The numbers behind the charts (website, Android app and widgets). Money
//! counts the same way as in `reports`: refunds net against spending, only
//! your share of a split bill counts, transfers count as neither.

use std::collections::HashMap;

use anyhow::Result;
use chrono::{Datelike, Duration, Months, NaiveDate};
use rusqlite::{params, Connection};
use serde::Serialize;

use crate::budgets::month_key;
use crate::reports::{self, month_start, next_month};
use crate::split::{SPENT, SPLIT_JOIN};

/// Months in the income-against-spending chart.
const MONTHS: u32 = 12;
/// Months a category's "usual" is averaged over.
const USUAL_MONTHS: u32 = 3;
/// Most categories shown in the "against your usual" chart.
const MAX_CATEGORIES: usize = 6;
/// Days of net worth history charted.
const NET_WORTH_DAYS: i64 = 365;

/// Running spending total by day of the month, against the month before.
#[derive(Debug, Clone, Serialize)]
pub struct Pace {
    /// "December"
    pub label: String,
    pub prev_label: String,
    /// `this[0]` is the total after day 1. Stops at today in the current month.
    #[serde(rename = "this_cents")]
    pub this: Vec<i64>,
    #[serde(rename = "prev_cents")]
    pub prev: Vec<i64>,
    /// Spending so far minus the month before at the same day.
    pub diff_cents: i64,
    /// False when there is nothing in the month before to compare with.
    pub comparable: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Month {
    /// "2026-12"
    pub month: String,
    /// "Dec"
    pub label: String,
    pub income_cents: i64,
    pub spent_cents: i64,
}

/// One category this month so far, against the average of the last three
/// months up to the same day.
#[derive(Debug, Clone, Serialize)]
pub struct Change {
    pub id: i64,
    pub name: String,
    pub spent_cents: i64,
    pub usual_cents: i64,
    pub diff_cents: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Point {
    pub date: String,
    pub cents: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Trends {
    pub pace: Pace,
    /// Oldest first; the last one is the current month so far.
    pub months: Vec<Month>,
    /// What an average finished month left over; `None` until one has finished.
    pub kept_per_month_cents: Option<i64>,
    /// Biggest increase first.
    pub categories: Vec<Change>,
    /// Oldest first; the last one is today's.
    pub net_worth: Vec<Point>,
}

pub fn trends(conn: &Connection, today: NaiveDate) -> Result<Trends> {
    let months = months(conn, today)?;
    let done = &months[..months.len().saturating_sub(1)];
    let kept = (!done.is_empty()).then(|| done.iter().map(|m| m.income_cents - m.spent_cents).sum::<i64>() / done.len() as i64);
    Ok(Trends {
        pace: pace(conn, month_start(today), today)?,
        kept_per_month_cents: kept,
        months,
        categories: categories(conn, today)?,
        net_worth: net_worth(conn, today)?,
    })
}

fn days_in(first: NaiveDate) -> u32 {
    (next_month(first) - Duration::days(1)).day()
}

/// The first month whose transactions start at its beginning. A bank's
/// history often begins mid-month, and half a month would skew averages.
fn first_full_month(conn: &Connection) -> Result<Option<NaiveDate>> {
    let earliest: Option<String> = conn.query_row("SELECT MIN(date) FROM transactions", [], |r| r.get(0))?;
    Ok(earliest.and_then(|d| d.parse::<NaiveDate>().ok()).map(|d| if d.day() <= 5 { month_start(d) } else { next_month(month_start(d)) }))
}

/// Running totals for each day up to `upto`; anything dated later in the
/// month counts on the last day, so the end matches the month's total.
fn running(conn: &Connection, first: NaiveDate, upto: u32) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT CAST(substr(t.date, 9, 2) AS INTEGER), SUM({SPENT})
         FROM transactions t JOIN categories c ON c.id = t.category_id JOIN accounts a ON a.id = t.account_id {SPLIT_JOIN}
         WHERE c.kind = 'expense' AND t.hidden = 0 AND a.hidden = 0 AND t.date >= ?1 AND t.date < ?2
         GROUP BY t.date"
    ))?;
    let mut days = vec![0i64; upto as usize];
    for row in stmt.query_map(params![first.to_string(), next_month(first).to_string()], |r| Ok((r.get::<_, u32>(0)?, r.get::<_, i64>(1)?)))? {
        let (day, cents) = row?;
        days[(day.clamp(1, upto) - 1) as usize] += cents;
    }
    let mut total = 0;
    Ok(days
        .into_iter()
        .map(|d| {
            total += d;
            total
        })
        .collect())
}

pub fn pace(conn: &Connection, first: NaiveDate, today: NaiveDate) -> Result<Pace> {
    let prev_first = first - Months::new(1);
    let is_current = first == month_start(today);
    let this = running(conn, first, if is_current { today.day() } else { days_in(first) })?;
    let prev = running(conn, prev_first, days_in(prev_first))?;
    // On the last day of a month, compare with the whole month before.
    let at = if this.len() as u32 == days_in(first) { prev.len() } else { this.len().min(prev.len()) };
    Ok(Pace {
        label: first.format("%B").to_string(),
        prev_label: prev_first.format("%B").to_string(),
        diff_cents: this.last().copied().unwrap_or(0) - prev[at - 1],
        comparable: prev.iter().any(|c| *c != 0),
        this,
        prev,
    })
}

fn months(conn: &Connection, today: NaiveDate) -> Result<Vec<Month>> {
    let current = month_start(today);
    let from = current - Months::new(MONTHS - 1);
    let mut stmt = conn.prepare(&format!(
        "SELECT substr(t.date, 1, 7), c.kind, SUM(CASE c.kind WHEN 'income' THEN -t.amount_cents ELSE {SPENT} END)
         FROM transactions t JOIN categories c ON c.id = t.category_id JOIN accounts a ON a.id = t.account_id {SPLIT_JOIN}
         WHERE c.kind IN ('income', 'expense') AND t.hidden = 0 AND a.hidden = 0 AND t.date >= ?1 AND t.date < ?2
         GROUP BY 1, 2"
    ))?;
    let mut sums: HashMap<(String, String), i64> = HashMap::new();
    for row in stmt.query_map(params![from.to_string(), next_month(current).to_string()], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))? {
        let (k, v) = row?;
        sums.insert(k, v);
    }
    let all = (0..MONTHS).rev().map(|back| {
        let first = current - Months::new(back);
        let key = month_key(first);
        let get = |kind: &str| sums.get(&(key.clone(), kind.to_string())).copied().unwrap_or(0);
        Month { label: first.format("%b").to_string(), income_cents: get("income"), spent_cents: get("expense"), month: key.clone() }
    });
    // Skip months from before there was any data, but always keep this one.
    let Some(start) = first_full_month(conn)?.map(|m| month_key(m.min(current))) else { return Ok(vec![]) };
    Ok(all.filter(|m| m.month >= start).collect())
}

fn categories(conn: &Connection, today: NaiveDate) -> Result<Vec<Change>> {
    let current = month_start(today);
    // A new install has fewer than three months to average.
    let Some(earliest) = first_full_month(conn)? else { return Ok(vec![]) };
    let past: Vec<NaiveDate> = (1..=USUAL_MONTHS).map(|n| current - Months::new(n)).filter(|m| *m >= earliest).collect();
    if past.is_empty() {
        return Ok(vec![]);
    }

    let mut stmt = conn.prepare(&format!(
        "SELECT c.id, c.name, SUM({SPENT})
         FROM transactions t JOIN categories c ON c.id = t.category_id JOIN accounts a ON a.id = t.account_id {SPLIT_JOIN}
         WHERE c.kind = 'expense' AND t.hidden = 0 AND a.hidden = 0 AND t.date >= ?1 AND t.date < ?2
         GROUP BY c.id"
    ))?;
    let whole_month = today.day() == days_in(current);
    let mut sums = |first: NaiveDate, whole: bool| -> Result<Vec<(i64, String, i64)>> {
        let end = if whole { next_month(first) } else { (first + Duration::days(today.day() as i64)).min(next_month(first)) };
        Ok(stmt
            .query_map(params![first.to_string(), end.to_string()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?)
    };

    let mut by_id: HashMap<i64, (String, i64, i64)> = HashMap::new();
    for (id, name, cents) in sums(current, true)? {
        by_id.entry(id).or_insert((name, 0, 0)).1 = cents;
    }
    for m in &past {
        for (id, name, cents) in sums(*m, whole_month)? {
            by_id.entry(id).or_insert((name, 0, 0)).2 += cents;
        }
    }
    let mut out: Vec<Change> = by_id
        .into_iter()
        .map(|(id, (name, spent, past_total))| {
            let usual = past_total / past.len() as i64;
            Change { id, name, spent_cents: spent, usual_cents: usual, diff_cents: spent - usual }
        })
        .filter(|c| c.diff_cents.abs() >= 100)
        .collect();
    out.sort_by(|a, b| b.diff_cents.abs().cmp(&a.diff_cents.abs()).then(a.name.cmp(&b.name)));
    out.truncate(MAX_CATEGORIES);
    out.sort_by(|a, b| b.diff_cents.cmp(&a.diff_cents).then(a.name.cmp(&b.name)));
    Ok(out)
}

/// Save today's net worth, replacing an earlier reading from today.
pub fn record_net_worth(conn: &Connection, today: NaiveDate) -> Result<()> {
    let any: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM accounts WHERE hidden = 0)", [], |r| r.get(0))?;
    if !any {
        return Ok(());
    }
    let nw = reports::net_worth(conn)?;
    conn.execute(
        "INSERT INTO net_worth_history (date, assets_cents, liabilities_cents) VALUES (?1, ?2, ?3)
         ON CONFLICT(date) DO UPDATE SET assets_cents = excluded.assets_cents, liabilities_cents = excluded.liabilities_cents",
        params![today.to_string(), nw.assets, nw.liabilities],
    )?;
    Ok(())
}

fn net_worth(conn: &Connection, today: NaiveDate) -> Result<Vec<Point>> {
    let mut stmt = conn.prepare("SELECT date, assets_cents - liabilities_cents FROM net_worth_history WHERE date > ?1 AND date < ?2 ORDER BY date")?;
    let mut points: Vec<Point> = stmt
        .query_map(params![(today - Duration::days(NET_WORTH_DAYS)).to_string(), today.to_string()], |r| Ok(Point { date: r.get(0)?, cents: r.get(1)? }))?
        .collect::<Result<_, _>>()?;
    let any: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM accounts WHERE hidden = 0)", [], |r| r.get(0))?;
    if any {
        // Today's is live, so the chart ends on the number shown everywhere else.
        points.push(Point { date: today.to_string(), cents: reports::net_worth(conn)?.total });
    }
    Ok(points)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn add(c: &Connection, cat: &str, date: &str, cents: i64) {
        c.execute(
            "INSERT INTO transactions (account_id, date, name, merchant_key, amount_cents, category_id, category_source, created_at, updated_at)
             VALUES (1, ?1, 'x', 'x', ?2, (SELECT id FROM categories WHERE name = ?3), 'plaid', '', '')",
            params![date, cents, cat],
        )
        .unwrap();
    }

    fn db() -> Db {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| Ok(c.execute("INSERT INTO accounts (name, type, current_cents) VALUES ('Checking', 'depository', 100000)", [])?)).unwrap();
        db
    }

    #[test]
    fn pace_compares_the_same_day() {
        db().with(|c| {
            add(c, "Groceries", "2026-11-02", 5_000);
            add(c, "Groceries", "2026-11-25", 9_000);
            add(c, "Groceries", "2026-12-01", 2_000);
            add(c, "Shopping", "2026-12-10", 7_000);
            add(c, "Shopping", "2026-12-10", -1_000); // refund
            add(c, "Transfers", "2026-12-05", 99_999);
            let p = pace(c, d("2026-12-01"), d("2026-12-10"))?;
            assert_eq!((p.this.len(), p.prev.len()), (10, 30));
            assert_eq!((p.this[0], p.this[9], p.prev[9], p.prev[29]), (2_000, 8_000, 5_000, 14_000));
            assert_eq!(p.diff_cents, 3_000);
            assert!(p.comparable);
            // A finished month is compared with all of the one before.
            let p = pace(c, d("2026-12-01"), d("2026-12-31"))?;
            assert_eq!(p.diff_cents, 8_000 - 14_000);
            assert!(!pace(c, d("2026-11-01"), d("2026-12-10"))?.comparable);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn months_start_with_the_data() {
        db().with(|c| {
            add(c, "Groceries", "2026-09-20", 777); // half a month: left out
            add(c, "Paycheck", "2026-10-15", -300_000);
            add(c, "Groceries", "2026-10-20", 100_000);
            add(c, "Groceries", "2026-12-02", 50_000);
            let t = trends(c, d("2026-12-10"))?;
            let m: Vec<_> = t.months.iter().map(|m| (m.month.as_str(), m.income_cents, m.spent_cents)).collect();
            assert_eq!(m, [("2026-10", 300_000, 100_000), ("2026-11", 0, 0), ("2026-12", 0, 50_000)]);
            assert_eq!(t.kept_per_month_cents, Some(100_000), "October and November; December isn't over");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn categories_against_the_usual_by_this_day() {
        db().with(|c| {
            add(c, "Travel", "2026-09-20", 777); // half a month: left out
            for m in ["2026-10", "2026-11"] {
                add(c, "Groceries", &format!("{m}-05"), 10_000);
                add(c, "Groceries", &format!("{m}-28"), 90_000); // later in the month: not compared yet
                add(c, "Travel", &format!("{m}-03"), 6_000);
            }
            add(c, "Groceries", "2026-12-04", 14_000);
            let got: Vec<_> = categories(c, d("2026-12-10"))?.into_iter().map(|c| (c.name, c.usual_cents, c.diff_cents)).collect();
            assert_eq!(got, [("Groceries".to_string(), 10_000, 4_000), ("Travel".to_string(), 6_000, -6_000)]);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn net_worth_keeps_one_reading_a_day() {
        db().with(|c| {
            record_net_worth(c, d("2026-12-08"))?;
            c.execute("UPDATE accounts SET current_cents = 120000", [])?;
            record_net_worth(c, d("2026-12-09"))?;
            c.execute("UPDATE accounts SET current_cents = 130000", [])?;
            record_net_worth(c, d("2026-12-09"))?;
            c.execute("UPDATE accounts SET current_cents = 140000", [])?;
            let got: Vec<_> = net_worth(c, d("2026-12-10"))?.into_iter().map(|p| p.cents).collect();
            assert_eq!(got, [100_000, 130_000, 140_000]);
            Ok(())
        })
        .unwrap();
        // Nothing linked yet: nothing to record.
        let empty = Db::open_in_memory().unwrap();
        let n: i64 = empty.with(|c| { record_net_worth(c, d("2026-12-08"))?; Ok(c.query_row("SELECT COUNT(*) FROM net_worth_history", [], |r| r.get(0))?) }).unwrap();
        assert_eq!(n, 0);
    }
}

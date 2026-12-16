//! Monthly spending limits per expense category ("budgets").
//!
//! The model follows what Copilot, Monarch and YNAB converged on:
//! - a limit is set per expense category and repeats every month; changing
//!   it applies from the current month on and leaves past months as they were;
//! - rollover is opt-in per category: from the month it is turned on, what is
//!   left unspent carries into the next month and overspending comes out of it;
//! - each budget is judged against a straight-line pace for the month, so it
//!   can say "spending faster than planned" before it is actually over;
//! - spending is counted exactly like the home page (expense categories,
//!   refunds net against them, hidden transactions and accounts left out,
//!   only your share of a split bill).

use std::collections::HashMap;

use anyhow::{bail, Result};
use chrono::{Datelike, NaiveDate};
use rusqlite::{params, Connection, OptionalExtension};

use crate::money;
use crate::reports::{month_start, next_month};

/// A category is "ahead of pace" once spending runs this share of the
/// month's limit above the straight-line pace (10 percentage points).
const PACE_TOLERANCE_PCT: i64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// No limit set.
    None,
    /// Within budget and not spending faster than the month allows.
    Ok,
    /// Still within budget, but spending is running ahead of pace.
    Ahead,
    /// Spent more than this month's budget.
    Over,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::None => "none",
            Status::Ok => "ok",
            Status::Ahead => "ahead",
            Status::Over => "over",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Line {
    pub category_id: i64,
    pub name: String,
    pub color: String,
    /// The limit set for this month, if any.
    pub limit: Option<i64>,
    pub rollover: bool,
    /// What earlier months carried in (negative after overspending).
    pub carry: i64,
    /// Limit plus carry: what this month may spend.
    pub available: i64,
    pub spent: i64,
    /// `available - spent` (negative when over).
    pub left: i64,
    /// How much "should" be spent by today on a straight line (current month only).
    pub pace: Option<i64>,
    pub status: Status,
    /// What can be spent per remaining day, including today (current month only).
    pub per_day: Option<i64>,
    /// Average monthly spending over the three months before this one,
    /// rounded to whole dollars; offered as a starting limit.
    pub average: i64,
}

impl Line {
    pub fn budgeted(&self) -> bool {
        self.limit.is_some()
    }

    /// Share of `available` spent, 0–100 (for bars).
    pub fn used_pct(&self) -> u32 {
        if self.available <= 0 {
            return if self.spent > 0 { 100 } else { 0 };
        }
        (self.spent.max(0) as f64 * 100.0 / self.available as f64).round().clamp(0.0, 100.0) as u32
    }

    /// Where today's pace sits along the bar, 0–100.
    pub fn pace_pct(&self) -> Option<u32> {
        let pace = self.pace?;
        if self.available <= 0 {
            return None;
        }
        Some((pace as f64 * 100.0 / self.available as f64).round().clamp(0.0, 100.0) as u32)
    }

    /// Unrounded share for sorting ("most used first").
    pub fn used_ratio(&self) -> f64 {
        if self.available <= 0 {
            if self.spent > 0 { f64::INFINITY } else { 0.0 }
        } else {
            self.spent as f64 / self.available as f64
        }
    }
}

#[derive(Debug, Clone)]
pub struct MonthBudgets {
    pub first: NaiveDate,
    pub is_current: bool,
    pub days_in_month: u32,
    /// Days left including today (0 for past months).
    pub days_left: u32,
    /// Every expense category, budgeted first (most used first), then the rest by spending.
    pub lines: Vec<Line>,
    pub total_available: i64,
    pub total_spent: i64,
    pub total_left: i64,
    /// Spending in categories without a limit.
    pub unbudgeted_spent: i64,
}

impl MonthBudgets {
    pub fn budgeted(&self) -> impl Iterator<Item = &Line> {
        self.lines.iter().filter(|l| l.budgeted())
    }

    pub fn any(&self) -> bool {
        self.lines.iter().any(|l| l.budgeted())
    }

    /// Straight-line pace for the total, for the current month.
    pub fn total_pace(&self) -> Option<i64> {
        self.is_current.then(|| pace_for(self.total_available, self.days_in_month - self.days_left + 1, self.days_in_month))
    }

    pub fn total_status(&self) -> Status {
        status_for(self.total_available, self.total_spent, self.total_pace())
    }
}

pub fn month_key(first: NaiveDate) -> String {
    first.format("%Y-%m").to_string()
}

pub fn parse_month_key(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(&format!("{}-01", s.trim()), "%Y-%m-%d").ok()
}

fn days_in_month(first: NaiveDate) -> u32 {
    (next_month(first) - first).num_days() as u32
}

fn pace_for(available: i64, day: u32, days: u32) -> i64 {
    (available as i128 * day as i128 / days.max(1) as i128) as i64
}

fn status_for(available: i64, spent: i64, pace: Option<i64>) -> Status {
    if spent > available {
        return Status::Over;
    }
    match pace {
        Some(p) if available > 0 && spent > p + available * PACE_TOLERANCE_PCT / 100 => Status::Ahead,
        _ => Status::Ok,
    }
}

/// Limit rows for one category, oldest first: (month key, limit).
type Schedule = Vec<(String, Option<i64>)>;

fn limit_in(schedule: &Schedule, key: &str) -> Option<i64> {
    schedule.iter().rev().find(|(m, _)| m.as_str() <= key).and_then(|(_, l)| *l)
}

/// Every expense category's budget for the month starting `first`, judged as
/// of `today`.
pub fn month_budgets(conn: &Connection, first: NaiveDate, today: NaiveDate) -> Result<MonthBudgets> {
    let first = month_start(first);
    let key = month_key(first);
    let current = month_start(today);
    let is_current = first == current;
    let days = days_in_month(first);
    let (day, days_left) = if is_current {
        (today.day(), days - today.day() + 1)
    } else if first < current {
        (days, 0)
    } else {
        (0, days)
    };

    // Categories and their rollover start.
    let mut stmt = conn.prepare("SELECT id, name, color, rollover_since FROM categories WHERE kind = 'expense' ORDER BY name")?;
    let cats: Vec<(i64, String, String, Option<String>)> =
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;

    let mut schedules: HashMap<i64, Schedule> = HashMap::new();
    let mut stmt = conn.prepare("SELECT category_id, month, limit_cents FROM budgets ORDER BY month")?;
    for row in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?)))? {
        let (cat, month, limit) = row?;
        schedules.entry(cat).or_default().push((month, limit));
    }

    // Spending per category per month, from the earliest month anything needs.
    let avg_from = first - chrono::Months::new(3);
    let earliest = cats
        .iter()
        .filter_map(|c| c.3.as_deref().and_then(parse_month_key))
        .filter(|d| *d < first)
        .min()
        .map_or(avg_from, |d| d.min(avg_from));
    let mut spent: HashMap<(i64, String), i64> = HashMap::new();
    let mut stmt = conn.prepare(&format!(
        "SELECT t.category_id, substr(t.date, 1, 7), SUM({})
         FROM transactions t JOIN categories c ON c.id = t.category_id JOIN accounts a ON a.id = t.account_id {}
         WHERE c.kind = 'expense' AND t.hidden = 0 AND a.hidden = 0 AND t.date >= ?1 AND t.date < ?2
         GROUP BY t.category_id, substr(t.date, 1, 7)",
        crate::split::SPENT,
        crate::split::SPLIT_JOIN
    ))?;
    for row in stmt.query_map(params![earliest.to_string(), next_month(first).to_string()], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
    })? {
        let (cat, month, cents) = row?;
        spent.insert((cat, month), cents);
    }
    let spent_in = |cat: i64, m: &str| spent.get(&(cat, m.to_string())).copied().unwrap_or(0);

    let empty: Schedule = vec![];
    let mut lines = Vec::with_capacity(cats.len());
    for (id, name, color, rollover_since) in cats {
        let schedule = schedules.get(&id).unwrap_or(&empty);
        let limit = limit_in(schedule, &key);
        let rollover_start = rollover_since.as_deref().and_then(parse_month_key);

        // Carry: every month from the rollover start up to (not including)
        // this one that had a limit adds what it left (or overspent).
        let mut carry = 0i64;
        if let Some(start) = rollover_start {
            let mut m = start;
            while m < first {
                let mk = month_key(m);
                if let Some(l) = limit_in(schedule, &mk) {
                    carry += l - spent_in(id, &mk);
                }
                m = next_month(m);
            }
        }

        let this_spent = spent_in(id, &key);
        let avg_total: i64 = (1..=3).map(|n| spent_in(id, &month_key(first - chrono::Months::new(n)))).sum();
        let average = ((avg_total.max(0) as f64 / 3.0 / 100.0).round() as i64) * 100;

        let line = match limit {
            None => Line {
                category_id: id,
                name,
                color,
                limit: None,
                rollover: rollover_start.is_some(),
                carry: 0,
                available: 0,
                spent: this_spent,
                left: 0,
                pace: None,
                status: Status::None,
                per_day: None,
                average,
            },
            Some(l) => {
                let available = l + carry;
                let left = available - this_spent;
                let pace = is_current.then(|| pace_for(available, day, days));
                Line {
                    category_id: id,
                    name,
                    color,
                    limit: Some(l),
                    rollover: rollover_start.is_some(),
                    carry,
                    available,
                    spent: this_spent,
                    left,
                    pace,
                    status: status_for(available, this_spent, pace),
                    per_day: (is_current && left > 0).then(|| left / days_left.max(1) as i64),
                    average,
                }
            }
        };
        lines.push(line);
    }

    lines.sort_by(|a, b| match (a.budgeted(), b.budgeted()) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (true, true) => b.used_ratio().partial_cmp(&a.used_ratio()).unwrap_or(std::cmp::Ordering::Equal).then(a.name.cmp(&b.name)),
        (false, false) => b.spent.cmp(&a.spent).then(a.name.cmp(&b.name)),
    });

    let total_available = lines.iter().filter(|l| l.budgeted()).map(|l| l.available).sum();
    let total_spent = lines.iter().filter(|l| l.budgeted()).map(|l| l.spent).sum();
    let unbudgeted_spent = lines.iter().filter(|l| !l.budgeted()).map(|l| l.spent.max(0)).sum();
    Ok(MonthBudgets {
        first,
        is_current,
        days_in_month: days,
        days_left,
        lines,
        total_available,
        total_spent,
        total_left: total_available - total_spent,
        unbudgeted_spent,
    })
}

/// Set (or with `None`, remove) a category's limit from the month of `today`
/// on. Earlier months keep the limit they had; any limits already planned for
/// later months are replaced.
pub fn set_limit(conn: &mut Connection, category_id: i64, limit: Option<i64>, today: NaiveDate, now: &str) -> Result<()> {
    let kind: Option<String> = conn.query_row("SELECT kind FROM categories WHERE id = ?1", [category_id], |r| r.get(0)).optional()?;
    match kind.as_deref() {
        None => bail!("unknown category"),
        Some("expense") => {}
        Some(_) => bail!("only spending categories can have a budget"),
    }
    if let Some(l) = limit
        && l < 0 {
            bail!("a budget cannot be negative");
        }
    let key = month_key(month_start(today));
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM budgets WHERE category_id = ?1 AND month > ?2", params![category_id, key])?;
    // Removing a budget that never existed before this month: just drop the row.
    let earlier: Option<Option<i64>> = tx
        .query_row(
            "SELECT limit_cents FROM budgets WHERE category_id = ?1 AND month < ?2 ORDER BY month DESC LIMIT 1",
            params![category_id, key],
            |r| r.get(0),
        )
        .optional()?;
    if limit.is_none() && earlier.flatten().is_none() {
        tx.execute("DELETE FROM budgets WHERE category_id = ?1 AND month = ?2", params![category_id, key])?;
    } else {
        tx.execute(
            "INSERT INTO budgets (category_id, month, limit_cents, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (category_id, month) DO UPDATE SET limit_cents = excluded.limit_cents, updated_at = excluded.updated_at",
            params![category_id, key, limit, now],
        )?;
    }
    if limit.is_none() {
        tx.execute("UPDATE categories SET rollover_since = NULL WHERE id = ?1", [category_id])?;
    }
    tx.commit()?;
    Ok(())
}

/// Turn rollover on (counting from the month of `today`) or off. Turning it
/// on again later starts fresh.
pub fn set_rollover(conn: &Connection, category_id: i64, on: bool, today: NaiveDate) -> Result<()> {
    if on {
        conn.execute(
            "UPDATE categories SET rollover_since = COALESCE(rollover_since, ?2) WHERE id = ?1",
            params![category_id, month_key(month_start(today))],
        )?;
    } else {
        conn.execute("UPDATE categories SET rollover_since = NULL WHERE id = ?1", [category_id])?;
    }
    Ok(())
}

/// Budgets that crossed 80% used or went over since the last check this
/// month, as notification lines. Each level is reported once per category
/// per month.
pub fn new_alerts(conn: &Connection, today: NaiveDate, now: &str) -> Result<Vec<String>> {
    let mb = month_budgets(conn, today, today)?;
    let key = month_key(mb.first);
    let mut out = vec![];
    for l in mb.budgeted() {
        if l.available <= 0 && l.spent <= 0 {
            continue;
        }
        let level = if l.spent > l.available {
            100
        } else if l.available > 0 && l.spent * 100 >= l.available * 80 {
            80
        } else {
            continue;
        };
        let sent: bool = conn
            .query_row(
                "SELECT 1 FROM budget_alerts WHERE category_id = ?1 AND month = ?2 AND level >= ?3",
                params![l.category_id, key, level],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if sent {
            continue;
        }
        conn.execute(
            "INSERT OR IGNORE INTO budget_alerts (category_id, month, level, sent_at) VALUES (?1, ?2, ?3, ?4)",
            params![l.category_id, key, level, now],
        )?;
        out.push(if level == 100 {
            format!("Over budget: {} by {}", l.name, money::fmt_whole(-l.left))
        } else {
            format!("{}: {}% of budget used, {} left", l.name, l.used_pct(), money::fmt_whole(l.left))
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn setup(c: &Connection) -> (i64, i64, i64) {
        let cat = |name: &str| -> i64 { c.query_row("SELECT id FROM categories WHERE name = ?1", [name], |r| r.get(0)).unwrap() };
        c.execute("INSERT INTO accounts (name, type, current_cents) VALUES ('Card', 'credit', 0)", []).unwrap();
        (c.last_insert_rowid(), cat("Groceries"), cat("Restaurants & coffee"))
    }

    fn spend(c: &Connection, acct: i64, cat: i64, date: &str, cents: i64) {
        c.execute(
            "INSERT INTO transactions (account_id, date, name, merchant_key, amount_cents, category_id, category_source, created_at, updated_at)
             VALUES (?1, ?2, 'x', 'x', ?3, ?4, 'plaid', 'now', 'now')",
            params![acct, date, cents, cat],
        )
        .unwrap();
    }

    fn line(mb: &MonthBudgets, cat: i64) -> Line {
        mb.lines.iter().find(|l| l.category_id == cat).unwrap().clone()
    }

    #[test]
    fn limits_apply_from_the_month_they_are_set() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let (acct, groc, _) = setup(c);
            spend(c, acct, groc, "2026-10-05", 30_000);
            set_limit(c, groc, Some(40_000), d("2026-10-10"), "t")?;
            set_limit(c, groc, Some(50_000), d("2026-12-01"), "t")?;
            spend(c, acct, groc, "2026-12-03", 12_000);
            spend(c, acct, groc, "2026-12-04", -2_000); // refund nets against it

            let oct = month_budgets(c, d("2026-10-01"), d("2026-12-15"))?;
            assert_eq!(line(&oct, groc).limit, Some(40_000), "the October limit is kept");
            assert_eq!(line(&oct, groc).status, Status::Ok);
            assert_eq!(line(&oct, groc).pace, None, "no pace for past months");

            let sep = month_budgets(c, d("2026-09-01"), d("2026-12-15"))?;
            assert_eq!(line(&sep, groc).limit, None, "nothing before it was set");

            let dec = month_budgets(c, d("2026-12-01"), d("2026-12-15"))?;
            let g = line(&dec, groc);
            assert_eq!((g.limit, g.spent, g.left), (Some(50_000), 10_000, 40_000));
            assert_eq!(dec.days_left, 17);
            assert_eq!(g.per_day, Some(40_000 / 17));
            assert_eq!(g.pace, Some(50_000 * 15 / 31));
            assert_eq!(dec.lines[0].category_id, groc, "budgeted categories come first");
            assert_eq!(dec.total_available, 50_000);

            // Removing it this month leaves earlier months alone.
            set_limit(c, groc, None, d("2026-12-20"), "t")?;
            assert_eq!(line(&month_budgets(c, d("2026-12-01"), d("2026-12-20"))?, groc).limit, None);
            assert_eq!(line(&month_budgets(c, d("2026-11-01"), d("2026-12-20"))?, groc).limit, Some(40_000));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn pace_and_over() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let (acct, groc, food) = setup(c);
            set_limit(c, groc, Some(60_000), d("2026-11-01"), "t")?;
            set_limit(c, food, Some(20_000), d("2026-11-01"), "t")?;
            // Day 10 of 30: pace is a third. Groceries at 50% is ahead of pace.
            spend(c, acct, groc, "2026-11-02", 30_000);
            spend(c, acct, food, "2026-11-03", 25_000);
            let mb = month_budgets(c, d("2026-11-01"), d("2026-11-10"))?;
            assert_eq!(line(&mb, groc).status, Status::Ahead);
            assert_eq!(line(&mb, food).status, Status::Over);
            assert_eq!(line(&mb, food).left, -5_000);
            assert_eq!(line(&mb, food).per_day, None);
            assert_eq!(line(&mb, food).used_pct(), 100);
            assert_eq!(mb.lines[0].category_id, food, "most used first");
            // Late in the month the same spending is on pace.
            let mb = month_budgets(c, d("2026-11-01"), d("2026-11-25"))?;
            assert_eq!(line(&mb, groc).status, Status::Ok);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn rollover_carries_leftovers_and_overspending() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let (acct, _, food) = setup(c);
            set_limit(c, food, Some(20_000), d("2026-09-15"), "t")?;
            spend(c, acct, food, "2026-09-10", 50_000); // before rollover: ignored
            set_rollover(c, food, true, d("2026-10-01"))?;
            spend(c, acct, food, "2026-10-10", 15_000); // leaves 50
            spend(c, acct, food, "2026-11-10", 22_000); // overspends 20
            let dec = month_budgets(c, d("2026-12-01"), d("2026-12-02"))?;
            let f = line(&dec, food);
            assert!(f.rollover);
            assert_eq!(f.carry, 5_000 - 2_000);
            assert_eq!(f.available, 23_000);
            // Turning it off and on again starts fresh.
            set_rollover(c, food, false, d("2026-12-02"))?;
            set_rollover(c, food, true, d("2026-12-02"))?;
            assert_eq!(line(&month_budgets(c, d("2026-12-01"), d("2026-12-02"))?, food).carry, 0);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn average_and_alerts_once() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let (acct, groc, _) = setup(c);
            for m in ["2026-09-04", "2026-10-04", "2026-11-04"] {
                spend(c, acct, groc, m, 40_049);
            }
            let mb = month_budgets(c, d("2026-12-01"), d("2026-12-05"))?;
            assert_eq!(line(&mb, groc).average, 40_000);
            assert!(new_alerts(c, d("2026-12-05"), "t")?.is_empty(), "no budget, no alert");

            set_limit(c, groc, Some(50_000), d("2026-12-05"), "t")?;
            spend(c, acct, groc, "2026-12-05", 41_000);
            let a = new_alerts(c, d("2026-12-05"), "t")?;
            assert_eq!(a, vec!["Groceries: 82% of budget used, $90 left".to_string()]);
            assert!(new_alerts(c, d("2026-12-06"), "t")?.is_empty(), "sent once");
            spend(c, acct, groc, "2026-12-06", 10_000);
            assert_eq!(new_alerts(c, d("2026-12-06"), "t")?, vec!["Over budget: Groceries by $10".to_string()]);
            assert!(new_alerts(c, d("2026-12-07"), "t")?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn only_expense_categories() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let pay: i64 = c.query_row("SELECT id FROM categories WHERE name = 'Paycheck'", [], |r| r.get(0))?;
            assert!(set_limit(c, pay, Some(100), d("2026-12-01"), "t").is_err());
            assert!(set_limit(c, 9999, Some(100), d("2026-12-01"), "t").is_err());
            Ok(())
        })
        .unwrap();
    }
}

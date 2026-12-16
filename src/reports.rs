//! Read-side queries behind the pages. Rules that decide every number:
//! - spending = expense-category transactions (refunds net against them),
//!   counting only your share of a bill you split;
//! - income = income-category transactions;
//! - transfers and card payments count as neither;
//! - hidden transactions and hidden accounts are left out.

use anyhow::Result;
use chrono::{Datelike, Months, NaiveDate};
use rusqlite::{params, Connection};

use crate::recurring;
use crate::sync::account_label;

pub fn is_liability(account_type: &str) -> bool {
    matches!(account_type, "credit" | "loan")
}

/// The balance that counts toward net worth, before sign.
pub fn effective_balance(account_type: &str, current: Option<i64>, available: Option<i64>) -> Option<i64> {
    if account_type == "depository" { current.or(available) } else { current }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetWorth {
    pub total: i64,
    pub assets: i64,
    pub liabilities: i64,
}

pub fn net_worth(conn: &Connection) -> Result<NetWorth> {
    let mut stmt = conn.prepare("SELECT type, current_cents, available_cents FROM accounts WHERE hidden = 0")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<i64>>(2)?)))?;
    let mut nw = NetWorth::default();
    for row in rows {
        let (ty, cur, avail) = row?;
        let Some(bal) = effective_balance(&ty, cur, avail) else { continue };
        if is_liability(&ty) {
            nw.liabilities += bal;
        } else {
            nw.assets += bal;
        }
    }
    nw.total = nw.assets - nw.liabilities;
    Ok(nw)
}

pub fn month_start(d: NaiveDate) -> NaiveDate {
    d.with_day(1).expect("day 1 exists")
}

pub fn next_month(first: NaiveDate) -> NaiveDate {
    first + Months::new(1)
}

#[derive(Debug, Clone)]
pub struct CategoryTotal {
    pub id: i64,
    pub name: String,
    pub color: String,
    pub cents: i64,
}

#[derive(Debug, Clone)]
pub struct MonthSummary {
    pub first: NaiveDate,
    pub spent: i64,
    pub income: i64,
    pub by_category: Vec<CategoryTotal>,
}

pub fn month_summary(conn: &Connection, first: NaiveDate) -> Result<MonthSummary> {
    let (from, to) = (first.to_string(), next_month(first).to_string());
    let mut stmt = conn.prepare(&format!(
        "SELECT c.id, c.name, c.color, SUM({}) AS total
         FROM transactions t
         JOIN categories c ON c.id = t.category_id
         JOIN accounts a ON a.id = t.account_id
         {}
         WHERE c.kind = 'expense' AND t.hidden = 0 AND a.hidden = 0 AND t.date >= ?1 AND t.date < ?2
         GROUP BY c.id HAVING total != 0 ORDER BY total DESC",
        crate::split::SPENT,
        crate::split::SPLIT_JOIN
    ))?;
    let by_category: Vec<CategoryTotal> = stmt
        .query_map(params![from, to], |r| Ok(CategoryTotal { id: r.get(0)?, name: r.get(1)?, color: r.get(2)?, cents: r.get(3)? }))?
        .collect::<Result<_, _>>()?;
    let spent = by_category.iter().map(|c| c.cents).sum();
    let income: i64 = conn.query_row(
        "SELECT COALESCE(-SUM(t.amount_cents), 0)
         FROM transactions t JOIN categories c ON c.id = t.category_id JOIN accounts a ON a.id = t.account_id
         WHERE c.kind = 'income' AND t.hidden = 0 AND a.hidden = 0 AND t.date >= ?1 AND t.date < ?2",
        params![from, to],
        |r| r.get(0),
    )?;
    Ok(MonthSummary { first, spent, income, by_category })
}

/// Posted, visible transactions since `since`, shaped for recurring detection.
pub fn recurring_inputs(conn: &Connection, since: NaiveDate) -> Result<Vec<recurring::Txn>> {
    let mut stmt = conn.prepare(
        "SELECT t.merchant_key, t.name, t.date, t.amount_cents, c.name, c.kind
         FROM transactions t JOIN categories c ON c.id = t.category_id JOIN accounts a ON a.id = t.account_id
         WHERE t.pending = 0 AND t.hidden = 0 AND a.hidden = 0 AND t.date >= ?1",
    )?;
    let rows = stmt.query_map([since.to_string()], |r| {
        let date: String = r.get(2)?;
        Ok(recurring::Txn {
            merchant_key: r.get(0)?,
            name: r.get(1)?,
            date: date.parse().unwrap_or_default(),
            amount_cents: r.get(3)?,
            category_name: r.get(4)?,
            category_kind: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[derive(Debug, Clone)]
pub struct Paycheck {
    pub date: String,
    pub name: String,
    pub cents: i64,
    pub account: String,
}

pub fn recent_paychecks(conn: &Connection, limit: i64) -> Result<Vec<Paycheck>> {
    let mut stmt = conn.prepare(
        "SELECT t.date, t.name, -t.amount_cents, a.name, a.mask
         FROM transactions t JOIN categories c ON c.id = t.category_id JOIN accounts a ON a.id = t.account_id
         WHERE c.name = 'Paycheck' AND t.hidden = 0 AND t.amount_cents < 0
         ORDER BY t.date DESC, t.id DESC LIMIT ?1",
    )?;
    let rows = stmt.query_map([limit], |r| {
        let (name, mask): (String, Option<String>) = (r.get(3)?, r.get(4)?);
        Ok(Paycheck { date: r.get(0)?, name: r.get(1)?, cents: r.get(2)?, account: account_label(&name, mask.as_deref()) })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[derive(Debug, Clone)]
pub struct AccountView {
    pub id: i64,
    pub name: String,
    pub label: String,
    pub institution: String,
    pub account_type: String,
    pub subtype: Option<String>,
    pub balance: Option<i64>,
    pub liability: bool,
    pub is_manual: bool,
    pub hidden: bool,
    pub item_status: Option<String>,
    pub balance_updated_at: Option<String>,
}

pub fn accounts(conn: &Connection) -> Result<Vec<AccountView>> {
    let mut stmt = conn.prepare(
        "SELECT a.id, a.name, a.mask, COALESCE(i.institution_name, 'Manual'), a.type, a.subtype,
                a.current_cents, a.available_cents, a.is_manual, a.hidden, i.status, a.balance_updated_at
         FROM accounts a LEFT JOIN items i ON i.id = a.item_id
         ORDER BY a.hidden, CASE WHEN a.type IN ('credit','loan') THEN 1 ELSE 0 END, a.is_manual, i.institution_name, a.name",
    )?;
    let rows = stmt.query_map([], |r| {
        let name: String = r.get(1)?;
        let mask: Option<String> = r.get(2)?;
        let ty: String = r.get(4)?;
        Ok(AccountView {
            id: r.get(0)?,
            label: account_label(&name, mask.as_deref()),
            name,
            institution: r.get(3)?,
            balance: effective_balance(&ty, r.get(6)?, r.get(7)?),
            liability: is_liability(&ty),
            account_type: ty,
            subtype: r.get(5)?,
            is_manual: r.get(8)?,
            hidden: r.get(9)?,
            item_status: r.get(10)?,
            balance_updated_at: r.get(11)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Money in and out for one account over a month (transfers included, since
/// for a single account they are real movement).
pub fn account_month_flow(conn: &Connection, account_id: i64, first: NaiveDate) -> Result<(i64, i64)> {
    let (from, to) = (first.to_string(), next_month(first).to_string());
    Ok(conn.query_row(
        "SELECT COALESCE(SUM(CASE WHEN amount_cents < 0 THEN -amount_cents END), 0),
                COALESCE(SUM(CASE WHEN amount_cents > 0 THEN amount_cents END), 0)
         FROM transactions WHERE account_id = ?1 AND hidden = 0 AND date >= ?2 AND date < ?3",
        params![account_id, from, to],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[test]
    fn net_worth_subtracts_debts_and_skips_hidden() {
        let db = Db::open_in_memory().unwrap();
        let nw = db
            .with(|c| {
                for (name, ty, cur, avail, hidden) in [
                    ("Checking", "depository", Some(250_000), Some(240_000), 0),
                    ("Savings", "depository", None, Some(1_000_000), 0),
                    ("Brokerage", "investment", Some(5_000_000), None, 0),
                    ("Card", "credit", Some(120_000), Some(880_000), 0),
                    ("Car loan", "loan", Some(1_500_000), None, 0),
                    ("Old account", "depository", Some(99_999_999), None, 1),
                ] {
                    c.execute(
                        "INSERT INTO accounts (name, type, current_cents, available_cents, hidden) VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![name, ty, cur, avail, hidden],
                    )?;
                }
                net_worth(c)
            })
            .unwrap();
        assert_eq!(nw.assets, 250_000 + 1_000_000 + 5_000_000);
        assert_eq!(nw.liabilities, 120_000 + 1_500_000);
        assert_eq!(nw.total, 6_250_000 - 1_620_000);
    }
}

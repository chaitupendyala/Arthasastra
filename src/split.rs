//! Splitting a bill between you and friends.
//!
//! A *sheet* is the bill as a table: item lines, each shared between people
//! by weight (1× = one share, 2× = two shares, 0.5× = half a share), and
//! extras (tax, tip, fees, discounts) that are spread in proportion to what
//! each person's items came to. That is how Splitwise's itemised split and
//! most people's napkin maths handle tax and tip.
//!
//! Every person's total is rounded to cents with the largest-remainder
//! method, so the shares always add up to the bill exactly.
//!
//! Once saved, only *your* share of the charge counts toward spending and
//! budgets (see [`SPENT`]).

use std::collections::BTreeMap;

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// The id of the person who paid (you) in a sheet.
pub const ME: &str = "me";

/// SQL for "what this transaction costs you": your saved share of a split
/// bill, otherwise the full amount. Needs [`SPLIT_JOIN`] in the query.
pub const SPENT: &str = "COALESCE(sp.my_share_cents, t.amount_cents)";
pub const SPLIT_JOIN: &str = "LEFT JOIN splits sp ON sp.transaction_id = t.id";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Shared by weight between the people ticked on it.
    Item,
    Tax,
    Tip,
    Fee,
    /// Stored negative.
    Discount,
}

impl Kind {
    pub fn is_item(self) -> bool {
        self == Kind::Item
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Person {
    /// `"me"` for you, otherwise the Splitwise user id as text.
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub splitwise_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub kind: Kind,
    #[serde(default)]
    pub name: String,
    pub cents: i64,
    /// Person id -> weight. Only items use this; a missing or zero weight
    /// means "not sharing this".
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shares: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Sheet {
    /// Shown on Splitwise; defaults to the merchant.
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub people: Vec<Person>,
    #[serde(default)]
    pub lines: Vec<Line>,
}

impl Sheet {
    /// A fresh sheet with just you on it.
    pub fn new(description: &str, lines: Vec<Line>) -> Sheet {
        Sheet { description: description.to_string(), people: vec![me()], lines }
    }

    pub fn total(&self) -> i64 {
        self.lines.iter().map(|l| l.cents).sum()
    }

    /// Tidy user input: discounts negative, weights finite and positive,
    /// weights only for people on the sheet, you always first.
    pub fn normalize(mut self) -> Sheet {
        if !self.people.iter().any(|p| p.id == ME) {
            self.people.insert(0, me());
        }
        let mut seen = std::collections::HashSet::new();
        self.people.retain(|p| seen.insert(p.id.clone()));
        if let Some(i) = self.people.iter().position(|p| p.id == ME)
            && i != 0 {
                let p = self.people.remove(i);
                self.people.insert(0, p);
            }
        let ids: std::collections::HashSet<String> = self.people.iter().map(|p| p.id.clone()).collect();
        for l in &mut self.lines {
            l.name = l.name.trim().chars().take(120).collect();
            if l.kind == Kind::Discount {
                l.cents = -l.cents.abs();
            }
            if l.kind.is_item() {
                l.shares.retain(|id, w| ids.contains(id) && w.is_finite() && *w > 0.0);
            } else {
                l.shares.clear();
            }
        }
        self.description = self.description.trim().chars().take(100).collect();
        self
    }
}

pub fn me() -> Person {
    Person { id: ME.into(), name: "You".into(), splitwise_id: None }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PersonTotal {
    pub id: String,
    pub name: String,
    pub items: i64,
    pub tax: i64,
    pub tip: i64,
    /// Fees and discounts.
    pub other: i64,
    pub total: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Computed {
    /// Sum of every line.
    pub total: i64,
    pub subtotal: i64,
    pub tax: i64,
    pub tip: i64,
    pub other: i64,
    pub people: Vec<PersonTotal>,
    /// Per line, per person (sheet order), rounded for display.
    pub cells: Vec<Vec<i64>>,
    /// Indexes of item lines nobody is sharing.
    pub unassigned: Vec<usize>,
    pub my_share: i64,
    /// Reasons the split cannot be saved yet; empty when it can.
    pub problems: Vec<String>,
}

impl Computed {
    pub fn ready(&self) -> bool {
        self.problems.is_empty()
    }
}

/// Work out everyone's share of a (normalized) sheet.
pub fn compute(sheet: &Sheet) -> Computed {
    let n = sheet.people.len();
    let index: BTreeMap<&str, usize> = sheet.people.iter().enumerate().map(|(i, p)| (p.id.as_str(), i)).collect();
    let mut out = Computed { total: sheet.total(), ..Default::default() };

    // Exact (unrounded) amounts per person, by bucket.
    let mut items = vec![0f64; n];
    let mut tax = vec![0f64; n];
    let mut tip = vec![0f64; n];
    let mut other = vec![0f64; n];
    let mut cells = vec![vec![0f64; n]; sheet.lines.len()];

    for (li, l) in sheet.lines.iter().enumerate().filter(|(_, l)| l.kind.is_item()) {
        out.subtotal += l.cents;
        let weights: Vec<(usize, f64)> = l.shares.iter().filter_map(|(id, w)| index.get(id.as_str()).map(|&i| (i, *w))).filter(|(_, w)| *w > 0.0).collect();
        let sum: f64 = weights.iter().map(|(_, w)| w).sum();
        if sum <= 0.0 {
            if l.cents != 0 {
                out.unassigned.push(li);
            }
            continue;
        }
        for (i, w) in weights {
            let amt = l.cents as f64 * w / sum;
            items[i] += amt;
            cells[li][i] = amt;
        }
    }

    // Extras follow each person's share of the assigned items.
    let assigned: f64 = items.iter().sum();
    for (li, l) in sheet.lines.iter().enumerate().filter(|(_, l)| !l.kind.is_item()) {
        match l.kind {
            Kind::Tax => out.tax += l.cents,
            Kind::Tip => out.tip += l.cents,
            _ => out.other += l.cents,
        }
        if assigned == 0.0 {
            continue;
        }
        for i in 0..n {
            let amt = l.cents as f64 * items[i] / assigned;
            cells[li][i] = amt;
            match l.kind {
                Kind::Tax => tax[i] += amt,
                Kind::Tip => tip[i] += amt,
                _ => other[i] += amt,
            }
        }
    }

    let exact: Vec<f64> = (0..n).map(|i| items[i] + tax[i] + tip[i] + other[i]).collect();
    let target = exact.iter().sum::<f64>().round() as i64;
    let totals = allocate(&exact, target);

    out.people = sheet
        .people
        .iter()
        .enumerate()
        .map(|(i, p)| PersonTotal {
            id: p.id.clone(),
            name: p.name.clone(),
            items: items[i].round() as i64,
            tax: tax[i].round() as i64,
            tip: tip[i].round() as i64,
            other: other[i].round() as i64,
            total: totals[i],
        })
        .collect();
    out.cells = cells.iter().map(|row| row.iter().map(|v| v.round() as i64).collect()).collect();
    out.my_share = out.people.iter().find(|p| p.id == ME).map_or(0, |p| p.total);

    // What still stands in the way of saving.
    if sheet.lines.is_empty() {
        out.problems.push("Add the bill's items first.".into());
    }
    if !out.unassigned.is_empty() {
        let names: Vec<String> = out.unassigned.iter().map(|&i| label(&sheet.lines[i], i)).collect();
        out.problems.push(format!("Pick who had {}.", join_names(&names)));
    }
    let extras = out.tax + out.tip + out.other;
    if extras != 0 && assigned == 0.0 {
        out.problems.push("Tax, tip and fees are split by what each person had, so share at least one item.".into());
    }
    for p in &sheet.people {
        if p.id != ME && p.splitwise_id.is_none() && out.people.iter().any(|t| t.id == p.id && t.total != 0) {
            out.problems.push(format!("{} isn't a Splitwise friend.", p.name));
        }
    }
    out
}

fn label(l: &Line, i: usize) -> String {
    if l.name.is_empty() { format!("line {}", i + 1) } else { format!("“{}”", l.name) }
}

fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [first @ .., last] if first.len() < 3 => format!("{} and {last}", first.join(", ")),
        _ => format!("{}, and {} more", names[..2].join(", "), names.len() - 2),
    }
}

/// Round `exact` to whole cents that sum to `target`: floor everything, then
/// hand the leftover cents to the largest fractions (earlier people win ties).
pub fn allocate(exact: &[f64], target: i64) -> Vec<i64> {
    let mut out: Vec<i64> = exact.iter().map(|v| v.floor() as i64).collect();
    let mut left = target - out.iter().sum::<i64>();
    let mut order: Vec<usize> = (0..exact.len()).collect();
    order.sort_by(|&a, &b| {
        let fa = exact[a] - exact[a].floor();
        let fb = exact[b] - exact[b].floor();
        fb.partial_cmp(&fa).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(&b))
    });
    let mut k = 0;
    while left > 0 && !order.is_empty() {
        out[order[k % order.len()]] += 1;
        left -= 1;
        k += 1;
    }
    while left < 0 && !order.is_empty() {
        // Only reachable through float noise: take back from the smallest fractions.
        out[order[order.len() - 1 - (k % order.len())]] -= 1;
        left += 1;
        k += 1;
    }
    out
}

// ------------------------------------------------------------------ storage

#[derive(Debug, Clone)]
pub struct Stored {
    pub sheet: Sheet,
    pub has_receipt: bool,
    pub receipt_type: Option<String>,
    pub receipt_text: Option<String>,
    pub parser: Option<String>,
    pub my_share: Option<i64>,
    pub total: Option<i64>,
    pub splitwise_expense_id: Option<i64>,
    pub saved_at: Option<String>,
    pub updated_at: String,
}

pub fn load(conn: &Connection, txn_id: i64) -> Result<Option<Stored>> {
    let row = conn
        .query_row(
            "SELECT sheet, receipt IS NOT NULL, receipt_type, receipt_text, parser, my_share_cents, total_cents,
                    splitwise_expense_id, saved_at, updated_at
             FROM splits WHERE transaction_id = ?1",
            [txn_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    Stored {
                        sheet: Sheet::default(),
                        has_receipt: r.get(1)?,
                        receipt_type: r.get(2)?,
                        receipt_text: r.get(3)?,
                        parser: r.get(4)?,
                        my_share: r.get(5)?,
                        total: r.get(6)?,
                        splitwise_expense_id: r.get(7)?,
                        saved_at: r.get(8)?,
                        updated_at: r.get(9)?,
                    },
                ))
            },
        )
        .optional()?;
    Ok(row.map(|(json, mut s)| {
        s.sheet = serde_json::from_str(&json).unwrap_or_default();
        s
    }))
}

/// The uploaded bill: (bytes, content type).
pub fn receipt(conn: &Connection, txn_id: i64) -> Result<Option<(Vec<u8>, String)>> {
    Ok(conn
        .query_row(
            "SELECT receipt, COALESCE(receipt_type, 'application/octet-stream') FROM splits WHERE transaction_id = ?1 AND receipt IS NOT NULL",
            [txn_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// Keep work in progress. A saved split stays counted as it was until it is
/// saved again.
pub fn save_draft(conn: &Connection, txn_id: i64, sheet: &Sheet, now: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO splits (transaction_id, sheet, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)
         ON CONFLICT (transaction_id) DO UPDATE SET sheet = excluded.sheet, updated_at = excluded.updated_at",
        params![txn_id, serde_json::to_string(sheet)?, now],
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn store_receipt(conn: &Connection, txn_id: i64, bytes: &[u8], content_type: &str, text: &str, parser: &str, sheet: &Sheet, now: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO splits (transaction_id, receipt, receipt_type, receipt_text, parser, sheet, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
         ON CONFLICT (transaction_id) DO UPDATE SET receipt = excluded.receipt, receipt_type = excluded.receipt_type,
             receipt_text = excluded.receipt_text, parser = excluded.parser, sheet = excluded.sheet, updated_at = excluded.updated_at",
        params![txn_id, bytes, content_type, text, parser, serde_json::to_string(sheet)?, now],
    )?;
    Ok(())
}

pub fn mark_saved(conn: &Connection, txn_id: i64, sheet: &Sheet, c: &Computed, expense_id: Option<i64>, now: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO splits (transaction_id, sheet, my_share_cents, total_cents, splitwise_expense_id, saved_at, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?6)
         ON CONFLICT (transaction_id) DO UPDATE SET sheet = excluded.sheet, my_share_cents = excluded.my_share_cents,
             total_cents = excluded.total_cents, splitwise_expense_id = excluded.splitwise_expense_id,
             saved_at = excluded.saved_at, updated_at = excluded.updated_at",
        params![txn_id, serde_json::to_string(sheet)?, c.my_share, c.total, expense_id, now],
    )?;
    Ok(())
}

pub fn remove(conn: &Connection, txn_id: i64) -> Result<bool> {
    Ok(conn.execute("DELETE FROM splits WHERE transaction_id = ?1", [txn_id])? > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: &str, sw: i64) -> Person {
        Person { id: id.into(), name: id.to_uppercase(), splitwise_id: Some(sw) }
    }

    fn item(name: &str, cents: i64, shares: &[(&str, f64)]) -> Line {
        Line { kind: Kind::Item, name: name.into(), cents, shares: shares.iter().map(|(k, v)| (k.to_string(), *v)).collect() }
    }

    fn extra(kind: Kind, cents: i64) -> Line {
        Line { kind, name: format!("{kind:?}"), cents, shares: BTreeMap::new() }
    }

    fn sheet(lines: Vec<Line>) -> Sheet {
        Sheet { description: "Dinner".into(), people: vec![me(), person("a", 11), person("b", 12)], lines }.normalize()
    }

    fn totals(c: &Computed) -> Vec<i64> {
        c.people.iter().map(|p| p.total).collect()
    }

    #[test]
    fn itemised_with_tax_and_tip_by_share() {
        // You: 20, A: 10 + half of 10, B: half of 10. Subtotal 40.
        let s = sheet(vec![
            item("Curry", 2000, &[("me", 1.0)]),
            item("Naan", 1000, &[("a", 1.0)]),
            item("Starter", 1000, &[("a", 1.0), ("b", 1.0)]),
            extra(Kind::Tax, 330),
            extra(Kind::Tip, 800),
        ]);
        let c = compute(&s);
        assert!(c.ready(), "{:?}", c.problems);
        assert_eq!(c.total, 5130);
        assert_eq!(c.subtotal, 4000);
        // Tax+tip (1130) by share: you 1/2, A 3/8, B 1/8.
        assert_eq!(totals(&c), vec![2565, 1924, 641]);
        assert_eq!(totals(&c).iter().sum::<i64>(), c.total);
        assert_eq!(c.my_share, 2565);
        assert_eq!(c.people[1].items, 1500);
        assert_eq!(c.cells[2], vec![0, 500, 500]);
    }

    #[test]
    fn weights_are_ratios() {
        let s = sheet(vec![item("Pitcher", 3000, &[("me", 1.0), ("a", 2.0)])]);
        assert_eq!(totals(&compute(&s)), vec![1000, 2000, 0]);
        let s = sheet(vec![item("Cake", 1000, &[("me", 0.5), ("a", 1.0), ("b", 1.0)])]);
        assert_eq!(totals(&compute(&s)), vec![200, 400, 400]);
    }

    #[test]
    fn rounding_always_adds_up() {
        let s = sheet(vec![item("Pizza", 1000, &[("me", 1.0), ("a", 1.0), ("b", 1.0)]), extra(Kind::Tax, 83)]);
        let c = compute(&s);
        assert_eq!(totals(&c).iter().sum::<i64>(), 1083);
        assert_eq!(totals(&c), vec![361, 361, 361]);
        for cents in [1, 7, 99, 1001, 99_999] {
            let s = sheet(vec![item("x", cents, &[("me", 1.0), ("a", 1.0), ("b", 1.0)]), extra(Kind::Tip, cents / 7)]);
            let c = compute(&s);
            assert_eq!(totals(&c).iter().sum::<i64>(), c.total, "{cents}");
        }
    }

    #[test]
    fn discounts_and_problems() {
        let mut s = sheet(vec![
            item("A", 2000, &[("me", 1.0)]),
            item("B", 2000, &[]),
            Line { kind: Kind::Discount, name: "Happy hour".into(), cents: 400, shares: BTreeMap::new() },
        ]);
        s = s.normalize();
        assert_eq!(s.lines[2].cents, -400, "discounts are negative");
        let c = compute(&s);
        assert_eq!(c.unassigned, vec![1]);
        assert!(!c.ready());
        assert!(c.problems[0].contains("“B”"), "{:?}", c.problems);
        s.lines[1].shares.insert("b".into(), 1.0);
        let c = compute(&s);
        assert!(c.ready());
        assert_eq!(totals(&c), vec![1800, 0, 1800]);
    }

    #[test]
    fn people_without_splitwise_block_save() {
        let mut s = sheet(vec![item("A", 1000, &[("me", 1.0), ("x", 1.0)])]);
        s.people.push(Person { id: "x".into(), name: "Sam".into(), splitwise_id: None });
        let s = s.normalize();
        // "x" was added after normalize removed its weight; re-add.
        let mut s = s;
        s.lines[0].shares.insert("x".into(), 1.0);
        let c = compute(&s);
        assert!(c.problems.iter().any(|p| p.contains("Sam")));
    }

    #[test]
    fn normalize_puts_you_first_and_drops_strangers() {
        let s = Sheet {
            description: "  x ".into(),
            people: vec![person("a", 1), person("a", 1)],
            lines: vec![item("A", 100, &[("zz", 1.0), ("a", f64::NAN), ("me", 2.0)])],
        }
        .normalize();
        assert_eq!(s.people.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["me", "a"]);
        assert_eq!(s.lines[0].shares.len(), 1);
        assert_eq!(s.description, "x");
    }

    #[test]
    fn allocate_handles_negatives() {
        assert_eq!(allocate(&[-0.5, -0.5], -1), vec![0, -1]);
        assert_eq!(allocate(&[333.4, 333.3, 333.3], 1000), vec![334, 333, 333]);
    }
}

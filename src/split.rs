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
//! budgets (see [`SPENT`]), and everyone else's amount is listed so it can be
//! copied into Splitwise (or anywhere else) by hand.
//!
//! People are just names. Everyone you've split with is remembered in the
//! `people` table so their name comes up as you type next time.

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
    /// `"me"` for you; anyone else gets any id that's unique on this sheet
    /// (the apps make one up when you add them).
    pub id: String,
    pub name: String,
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
    /// The title in the shared breakdown; defaults to the merchant.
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
        for p in &mut self.people {
            p.id = p.id.trim().chars().take(64).collect();
            p.name = p.name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
            if p.id == ME {
                p.name = "You".into();
            }
        }
        // One entry per id and per name; nameless people are dropped.
        let mut ids = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        self.people.retain(|p| !p.id.is_empty() && !p.name.is_empty() && ids.insert(p.id.clone()) && names.insert(name_key(&p.name)));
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
    Person { id: ME.into(), name: "You".into() }
}

/// How names are compared: case and spacing don't matter.
pub fn name_key(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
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

// ------------------------------------------------------------------ breakdown

/// One person's part of a saved split, for entering in Splitwise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Owed {
    pub id: String,
    pub name: String,
    pub cents: i64,
    /// Ticked once you've entered it in Splitwise (never set for you).
    #[serde(default)]
    pub done: bool,
}

/// Everyone's amount, you first, then the others as on the sheet. People
/// with nothing to pay are left out. Ticks carry over from `before` for
/// anyone whose amount didn't change.
pub fn breakdown(sheet: &Sheet, c: &Computed, before: &[Owed]) -> Vec<Owed> {
    sheet
        .people
        .iter()
        .zip(&c.people)
        .filter(|(p, t)| p.id == ME || t.total != 0)
        .map(|(p, t)| Owed {
            id: p.id.clone(),
            name: p.name.clone(),
            cents: t.total,
            done: p.id != ME && before.iter().any(|b| b.id == p.id && b.cents == t.total && b.done),
        })
        .collect()
}

/// The breakdown as text to paste into Splitwise, a chat or a note.
pub fn share_text(title: &str, date_label: &str, total: i64, owed: &[Owed]) -> String {
    let mut out = format!("{title} · {date_label} · {} total", crate::money::fmt(total));
    for o in owed {
        out.push('\n');
        out.push_str(&format!("{}: {}", if o.id == ME { "Me" } else { o.name.as_str() }, crate::money::fmt(o.cents)));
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
    pub breakdown: Vec<Owed>,
    pub saved_at: Option<String>,
    pub updated_at: String,
}

pub fn load(conn: &Connection, txn_id: i64) -> Result<Option<Stored>> {
    let row = conn
        .query_row(
            "SELECT sheet, receipt IS NOT NULL, receipt_type, receipt_text, parser, my_share_cents, total_cents,
                    breakdown, saved_at, updated_at
             FROM splits WHERE transaction_id = ?1",
            [txn_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(7)?,
                    Stored {
                        sheet: Sheet::default(),
                        has_receipt: r.get(1)?,
                        receipt_type: r.get(2)?,
                        receipt_text: r.get(3)?,
                        parser: r.get(4)?,
                        my_share: r.get(5)?,
                        total: r.get(6)?,
                        breakdown: vec![],
                        saved_at: r.get(8)?,
                        updated_at: r.get(9)?,
                    },
                ))
            },
        )
        .optional()?;
    Ok(row.map(|(json, owed, mut s)| {
        s.sheet = serde_json::from_str(&json).unwrap_or_default();
        s.breakdown = owed.and_then(|o| serde_json::from_str(&o).ok()).unwrap_or_default();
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

/// Save the split: from now on only your share counts. Everyone on it is
/// remembered for next time. Returns the breakdown.
pub fn mark_saved(conn: &mut Connection, txn_id: i64, sheet: &Sheet, c: &Computed, now: &str) -> Result<Vec<Owed>> {
    let tx = conn.transaction()?;
    let before = load(&tx, txn_id)?.map(|s| s.breakdown).unwrap_or_default();
    let owed = breakdown(sheet, c, &before);
    tx.execute(
        "INSERT INTO splits (transaction_id, sheet, my_share_cents, total_cents, breakdown, saved_at, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?6)
         ON CONFLICT (transaction_id) DO UPDATE SET sheet = excluded.sheet, my_share_cents = excluded.my_share_cents,
             total_cents = excluded.total_cents, breakdown = excluded.breakdown,
             saved_at = excluded.saved_at, updated_at = excluded.updated_at",
        params![txn_id, serde_json::to_string(sheet)?, c.my_share, c.total, serde_json::to_string(&owed)?, now],
    )?;
    for p in sheet.people.iter().filter(|p| p.id != ME) {
        remember(&tx, &p.name, now)?;
    }
    tx.commit()?;
    Ok(owed)
}

/// Tick (or untick) someone as entered in Splitwise. Returns the new
/// breakdown, or `None` if there's no saved split.
pub fn set_done(conn: &Connection, txn_id: i64, person: &str, done: bool) -> Result<Option<Vec<Owed>>> {
    let Some(s) = load(conn, txn_id)?.filter(|s| s.saved_at.is_some()) else { return Ok(None) };
    let mut owed = s.breakdown;
    for o in owed.iter_mut().filter(|o| o.id == person && o.id != ME) {
        o.done = done;
    }
    // Deliberately leaves updated_at alone: ticking isn't an edit to the split.
    conn.execute("UPDATE splits SET breakdown = ?2 WHERE transaction_id = ?1", params![txn_id, serde_json::to_string(&owed)?])?;
    Ok(Some(owed))
}

pub fn remove(conn: &Connection, txn_id: i64) -> Result<bool> {
    Ok(conn.execute("DELETE FROM splits WHERE transaction_id = ?1", [txn_id])? > 0)
}

// ------------------------------------------------------------------ people

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Known {
    pub id: i64,
    pub name: String,
    pub uses: i64,
}

/// Add a name to the people you split with, or count another use of it.
pub fn remember(conn: &Connection, name: &str, now: &str) -> Result<()> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO people (name, name_key, uses, last_used_at, created_at) VALUES (?1, ?2, 1, ?3, ?3)
         ON CONFLICT (name_key) DO UPDATE SET name = excluded.name, uses = uses + 1, last_used_at = excluded.last_used_at",
        params![name, name_key(&name), now],
    )?;
    Ok(())
}

/// People whose name matches what's typed so far: names starting with it
/// first, then any word starting with it, then anywhere; most used first
/// within each. An empty query gives the most used.
pub fn search_people(conn: &Connection, query: &str, limit: usize) -> Result<Vec<Known>> {
    let q = name_key(query);
    let mut stmt = conn.prepare("SELECT id, name, name_key, uses FROM people ORDER BY uses DESC, last_used_at DESC, name")?;
    let all: Vec<(Known, String)> = stmt
        .query_map([], |r| Ok((Known { id: r.get(0)?, name: r.get(1)?, uses: r.get(3)? }, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let rank = |key: &str| -> Option<u8> {
        if q.is_empty() || key.starts_with(&q) {
            Some(0)
        } else if key.split(' ').any(|w| w.starts_with(&q)) {
            Some(1)
        } else if key.contains(&q) {
            Some(2)
        } else {
            None
        }
    };
    let mut hits: Vec<(u8, Known)> = all.into_iter().filter_map(|(k, key)| rank(&key).map(|r| (r, k))).collect();
    hits.sort_by_key(|(r, _)| *r); // stable: keeps most-used order within a rank
    Ok(hits.into_iter().take(limit).map(|(_, k)| k).collect())
}

/// Stop suggesting someone. Splits that include them are unchanged.
pub fn forget(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn.execute("DELETE FROM people WHERE id = ?1", [id])? > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: &str) -> Person {
        Person { id: id.into(), name: id.to_uppercase() }
    }

    fn item(name: &str, cents: i64, shares: &[(&str, f64)]) -> Line {
        Line { kind: Kind::Item, name: name.into(), cents, shares: shares.iter().map(|(k, v)| (k.to_string(), *v)).collect() }
    }

    fn extra(kind: Kind, cents: i64) -> Line {
        Line { kind, name: format!("{kind:?}"), cents, shares: BTreeMap::new() }
    }

    fn sheet(lines: Vec<Line>) -> Sheet {
        Sheet { description: "Dinner".into(), people: vec![me(), person("a"), person("b")], lines }.normalize()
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
    fn normalize_puts_you_first_and_drops_strangers() {
        let s = Sheet {
            description: "  x ".into(),
            people: vec![person("a"), person("a"), Person { id: "c".into(), name: "  ".into() }, Person { id: "d".into(), name: "a".into() }],
            lines: vec![item("A", 100, &[("zz", 1.0), ("a", f64::NAN), ("me", 2.0)])],
        }
        .normalize();
        assert_eq!(s.people.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["me", "a"]);
        assert_eq!(s.lines[0].shares.len(), 1);
        assert_eq!(s.description, "x");
    }

    #[test]
    fn breakdown_and_text() {
        let s = sheet(vec![item("Pizza", 3000, &[("me", 1.0), ("a", 2.0)])]);
        let c = compute(&s);
        let owed = breakdown(&s, &c, &[]);
        assert_eq!(owed.iter().map(|o| (o.id.as_str(), o.cents)).collect::<Vec<_>>(), vec![("me", 1000), ("a", 2000)], "b had nothing");
        let mut ticked = owed.clone();
        ticked[1].done = true;
        assert!(breakdown(&s, &c, &ticked)[1].done, "a tick survives a re-save");
        let s2 = sheet(vec![item("Pizza", 3300, &[("me", 1.0), ("a", 2.0)])]);
        assert!(!breakdown(&s2, &compute(&s2), &ticked)[1].done, "but not a changed amount");
        assert_eq!(share_text("Pizza Place", "Today", 3000, &owed), "Pizza Place · Today · $30.00 total\nMe: $10.00\nA: $20.00");
    }

    #[test]
    fn people_are_remembered_and_suggested() {
        let db = crate::db::Db::open_in_memory().unwrap();
        db.with(|c| {
            for (n, t) in [("Ravi Kumar", "1"), ("ravi  kumar", "2"), ("Priya", "3"), ("Arvind", "4"), ("Sam Ravindran", "5")] {
                remember(c, n, t)?;
            }
            remember(c, "Priya", "6")?;
            let names = |q: &str| -> Vec<String> { search_people(c, q, 10).unwrap().into_iter().map(|k| k.name).collect() };
            assert_eq!(names("ra"), vec!["ravi kumar", "Sam Ravindran"], "prefix, then word start; one Ravi");
            assert_eq!(names("vi"), vec!["ravi kumar", "Sam Ravindran", "Arvind"], "anywhere; most used, then most recent");
            assert_eq!(names("")[0], "Priya", "most used first");
            assert_eq!(search_people(c, "ravi", 10)?[0].uses, 2);
            let id = search_people(c, "priya", 1)?[0].id;
            assert!(forget(c, id)?);
            assert!(names("pri").is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn allocate_handles_negatives() {
        assert_eq!(allocate(&[-0.5, -0.5], -1), vec![0, -1]);
        assert_eq!(allocate(&[333.4, 333.3, 333.3], 1000), vec![334, 333, 333]);
    }
}

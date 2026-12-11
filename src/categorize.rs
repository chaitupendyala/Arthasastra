//! Category resolution: your rules first, then Plaid's category mapped onto
//! ours, then "Other".

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};

/// Stable key used to group a merchant's transactions, for rules and
/// recurring detection. Card-processor prefixes, store numbers and
/// punctuation are stripped: "SQ *BLUE BOTTLE #1234" -> "blue bottle".
pub fn merchant_key(merchant_name: Option<&str>, name: &str) -> String {
    let raw = merchant_name.filter(|m| !m.trim().is_empty()).unwrap_or(name).to_lowercase();
    let mut s = raw.trim();
    for prefix in ["sq *", "sq*", "tst* ", "tst*", "pp*", "paypal *", "sp * ", "sp *", "dd *", "py *"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim();
            break;
        }
    }
    let cleaned: String = s.chars().map(|c| if c.is_alphabetic() { c } else { ' ' }).collect();
    // "h e b" (from H-E-B) becomes "heb"; a stray letter such as the "s" of
    // "Joe's" is dropped unless it starts the name ("t mobile").
    let mut words: Vec<String> = vec![];
    let mut letters = String::new();
    let raw_words: Vec<&str> = cleaned.split_whitespace().collect();
    for (i, w) in raw_words.iter().enumerate() {
        if w.chars().count() == 1 {
            letters.push_str(w);
            continue;
        }
        if letters.chars().count() > 1 || (letters.chars().count() == 1 && words.is_empty() && i == 1) {
            words.push(std::mem::take(&mut letters));
        }
        letters.clear();
        words.push(w.to_string());
    }
    if letters.chars().count() > 1 || (words.is_empty() && !letters.is_empty()) {
        words.push(letters);
    }
    let key = words.join(" ");
    let key: String = key.chars().take(40).collect();
    if key.is_empty() {
        "unknown".into()
    } else {
        key
    }
}

pub fn category_id_by_name(conn: &Connection, name: &str) -> Result<i64> {
    Ok(conn.query_row("SELECT id FROM categories WHERE name = ?1", [name], |r| r.get(0))?)
}

/// Returns (category_id, source) for a new transaction.
pub fn resolve(conn: &Connection, merchant_key: &str, detailed: Option<&str>, primary: Option<&str>) -> Result<(i64, &'static str)> {
    if let Some(id) = conn
        .query_row("SELECT category_id FROM rules WHERE merchant_key = ?1", [merchant_key], |r| r.get(0))
        .optional()?
    {
        return Ok((id, "rule"));
    }
    for code in [detailed, primary].into_iter().flatten() {
        if let Some(id) = conn
            .query_row("SELECT category_id FROM category_map WHERE plaid_code = ?1", [code], |r| r.get(0))
            .optional()?
        {
            return Ok((id, "plaid"));
        }
    }
    Ok((category_id_by_name(conn, "Other")?, "plaid"))
}

/// Create or replace a merchant rule and apply it to every transaction of
/// that merchant you have not categorised by hand. Returns rows changed.
pub fn save_rule(conn: &Connection, merchant_key: &str, category_id: i64, now: &str) -> Result<usize> {
    conn.execute(
        "INSERT INTO rules (merchant_key, category_id, created_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(merchant_key) DO UPDATE SET category_id = excluded.category_id",
        params![merchant_key, category_id, now],
    )?;
    Ok(conn.execute(
        "UPDATE transactions SET category_id = ?2, category_source = 'rule', updated_at = ?3
         WHERE merchant_key = ?1 AND category_source != 'user'",
        params![merchant_key, category_id, now],
    )?)
}

/// Delete a rule; affected transactions fall back to Plaid's category.
pub fn delete_rule(conn: &Connection, rule_id: i64, now: &str) -> Result<()> {
    let key: Option<String> = conn.query_row("SELECT merchant_key FROM rules WHERE id = ?1", [rule_id], |r| r.get(0)).optional()?;
    let Some(key) = key else { return Ok(()) };
    conn.execute("DELETE FROM rules WHERE id = ?1", [rule_id])?;
    let mut stmt = conn.prepare(
        "SELECT id, plaid_category_detailed, plaid_category_primary FROM transactions
         WHERE merchant_key = ?1 AND category_source = 'rule'",
    )?;
    let rows: Vec<(i64, Option<String>, Option<String>)> =
        stmt.query_map([&key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    for (id, detailed, primary) in rows {
        let (cat, src) = resolve(conn, &key, detailed.as_deref(), primary.as_deref())?;
        conn.execute(
            "UPDATE transactions SET category_id = ?2, category_source = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, cat, src, now],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[test]
    fn merchant_keys() {
        assert_eq!(merchant_key(None, "SQ *BLUE BOTTLE #1234"), "blue bottle");
        assert_eq!(merchant_key(Some("Uber"), "Uber 072515 SF**POOL**"), "uber");
        assert_eq!(merchant_key(None, "NETFLIX.COM 866-579-7172 CA"), "netflix com ca");
        assert_eq!(merchant_key(Some("  "), "TST* Joe's Pizza 22"), "joe pizza");
        assert_eq!(merchant_key(None, "1234 5678"), "unknown");
        assert_eq!(merchant_key(Some("H-E-B"), "H-E-B #455"), "heb");
        assert_eq!(merchant_key(Some("T-Mobile"), "T-MOBILE"), "t mobile");
        assert_eq!(merchant_key(None, "AT&T BILL"), "at bill");
        assert_eq!(merchant_key(Some("CVS"), "CVS/PHARMACY #1"), "cvs");
    }

    #[test]
    fn resolves_by_rule_then_detailed_then_primary_then_other() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            let groceries = category_id_by_name(c, "Groceries")?;
            let dining = category_id_by_name(c, "Restaurants & coffee")?;
            let other = category_id_by_name(c, "Other")?;
            assert_eq!(resolve(c, "heb", Some("FOOD_AND_DRINK_GROCERIES"), Some("FOOD_AND_DRINK"))?, (groceries, "plaid"));
            assert_eq!(resolve(c, "cafe", Some("FOOD_AND_DRINK_COFFEE"), Some("FOOD_AND_DRINK"))?, (dining, "plaid"));
            assert_eq!(resolve(c, "x", None, None)?, (other, "plaid"));
            save_rule(c, "cafe", groceries, "now")?;
            assert_eq!(resolve(c, "cafe", Some("FOOD_AND_DRINK_COFFEE"), Some("FOOD_AND_DRINK"))?, (groceries, "rule"));
            Ok(())
        })
        .unwrap();
    }
}

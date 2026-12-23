//! One sync run: pull every bank login's changes from Plaid, write them,
//! and turn genuinely new transactions into a digest + push notification.

use std::collections::HashMap;

use anyhow::{anyhow, bail, Context, Result};
use chrono::{Duration, NaiveDate};
use rusqlite::{params, Connection, OptionalExtension};

use crate::categorize;
use crate::money::{self, dollars_to_cents};
use crate::notify::Push;
use crate::plaid::{Account, PlaidClient, PlaidError, Transaction};
use crate::AppState;

const MAX_PAGES: usize = 200;
const MAX_PAGINATION_RESTARTS: usize = 3;
/// Only transactions dated within this many days count as "new" for a
/// digest; older ones arriving late (Plaid's historical backfill) are filed
/// silently.
pub const DIGEST_WINDOW_DAYS: i64 = 7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStatus {
    Ok,
    Partial,
    Failed,
}

impl RunStatus {
    fn as_str(&self) -> &'static str {
        match self {
            RunStatus::Ok => "ok",
            RunStatus::Partial => "partial",
            RunStatus::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RunReport {
    pub run_id: i64,
    pub status: RunStatus,
    pub added: usize,
    pub modified: usize,
    pub removed: usize,
    pub new_transaction_ids: Vec<i64>,
    pub digest_id: Option<i64>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone)]
struct ItemRow {
    id: i64,
    access_token: String,
    institution_name: String,
    cursor: Option<String>,
    status: String,
}

#[derive(Debug, Default)]
pub struct Fetched {
    pub added: Vec<Transaction>,
    pub modified: Vec<Transaction>,
    pub removed: Vec<String>,
    pub accounts: Vec<Account>,
    pub next_cursor: String,
    /// Plaid's `transactions_update_status` from the last page.
    pub update_status: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Applied {
    pub added: usize,
    pub modified: usize,
    pub removed: usize,
    pub new_for_digest: Vec<i64>,
}

/// Pull all pages for one item. Plaid requires restarting from the original
/// cursor if data changes while paging.
pub async fn fetch_all(plaid: &PlaidClient, access_token: &str, cursor: Option<&str>) -> Result<Fetched, PlaidError> {
    let mut last_err = None;
    for _ in 0..MAX_PAGINATION_RESTARTS {
        let mut acc = Fetched::default();
        let mut cur = cursor.map(str::to_string);
        let mut restart = false;
        for page_no in 0.. {
            if page_no >= MAX_PAGES {
                return Err(PlaidError::Transport(format!("gave up after {MAX_PAGES} pages")));
            }
            match plaid.transactions_sync(access_token, cur.as_deref()).await {
                Ok(page) => {
                    acc.added.extend(page.added);
                    acc.modified.extend(page.modified);
                    acc.removed.extend(page.removed.into_iter().map(|r| r.transaction_id));
                    if !page.accounts.is_empty() {
                        acc.accounts = page.accounts;
                    }
                    acc.next_cursor = page.next_cursor.clone();
                    acc.update_status = page.transactions_update_status.clone();
                    cur = Some(page.next_cursor);
                    if !page.has_more {
                        break;
                    }
                }
                Err(e) if e.is_mutation_during_pagination() => {
                    last_err = Some(e);
                    restart = true;
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        if !restart {
            return Ok(acc);
        }
    }
    Err(last_err.unwrap_or_else(|| PlaidError::Transport("pagination kept changing".into())))
}

pub fn upsert_accounts(conn: &Connection, item_id: i64, accounts: &[Account], now: &str) -> Result<()> {
    for a in accounts {
        conn.execute(
            "INSERT INTO accounts (item_id, plaid_account_id, name, official_name, type, subtype, mask,
                                   current_cents, available_cents, currency, balance_updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(plaid_account_id) DO UPDATE SET
                 name = excluded.name, official_name = excluded.official_name, type = excluded.type,
                 subtype = excluded.subtype, mask = excluded.mask, current_cents = excluded.current_cents,
                 available_cents = excluded.available_cents, currency = excluded.currency,
                 balance_updated_at = excluded.balance_updated_at",
            params![
                item_id,
                a.account_id,
                a.name,
                a.official_name,
                a.account_type,
                a.subtype,
                a.mask,
                a.balances.current.map(dollars_to_cents),
                a.balances.available.map(dollars_to_cents),
                a.balances.iso_currency_code.clone().unwrap_or_else(|| "USD".into()),
                now,
            ],
        )?;
    }
    Ok(())
}

/// Write one item's fetched changes atomically, cursor included.
///
/// `history_ready` is false for the first pull after linking: that is two
/// years of backfill, not news.
pub fn apply(conn: &mut Connection, item_id: i64, f: &Fetched, history_ready: bool, window_start: NaiveDate, now: &str) -> Result<Applied> {
    let tx = conn.transaction()?;
    upsert_accounts(&tx, item_id, &f.accounts, now)?;

    let account_ids: HashMap<String, i64> = {
        let mut stmt = tx.prepare("SELECT plaid_account_id, id FROM accounts WHERE item_id = ?1 AND plaid_account_id IS NOT NULL")?;
        let rows = stmt.query_map([item_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<Result<_, _>>()?
    };

    let mut out = Applied::default();

    for t in &f.added {
        let Some(&account_id) = account_ids.get(&t.account_id) else {
            tracing::warn!(account = %t.account_id, "transaction for unknown account skipped");
            continue;
        };
        let existing: Option<i64> =
            tx.query_row("SELECT id FROM transactions WHERE plaid_transaction_id = ?1", [&t.transaction_id], |r| r.get(0)).optional()?;
        if existing.is_some() {
            update_txn(&tx, t, account_id, now)?;
            out.modified += 1;
            continue;
        }

        // A posted transaction replacing a pending one inherits your edits.
        let predecessor: Option<(i64, i64, String, Option<String>, i64)> = match &t.pending_transaction_id {
            Some(pid) => tx
                .query_row(
                    "SELECT id, category_id, category_source, note, hidden FROM transactions WHERE plaid_transaction_id = ?1",
                    [pid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?,
            None => None,
        };

        let key = categorize::merchant_key(t.merchant_name.as_deref(), &t.display_name());
        let (pfc_primary, pfc_detailed) = pfc(t);
        let (category_id, source, note, hidden) = match &predecessor {
            Some((_, cat, src, note, hidden)) if src != "plaid" => (*cat, src.clone(), note.clone(), *hidden),
            Some((_, _, _, note, hidden)) => {
                let (c, s) = categorize::resolve(&tx, &key, pfc_detailed.as_deref(), pfc_primary.as_deref())?;
                (c, s.to_string(), note.clone(), *hidden)
            }
            None => {
                let (c, s) = categorize::resolve(&tx, &key, pfc_detailed.as_deref(), pfc_primary.as_deref())?;
                (c, s.to_string(), None, 0)
            }
        };

        tx.execute(
            "INSERT INTO transactions (plaid_transaction_id, account_id, date, authorized_date, name, merchant_name,
                 merchant_key, amount_cents, currency, pending, pending_transaction_id, plaid_category_primary,
                 plaid_category_detailed, category_id, category_source, note, hidden, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?18)",
            params![
                t.transaction_id,
                account_id,
                t.date.to_string(),
                t.authorized_date.map(|d| d.to_string()),
                t.display_name(),
                t.merchant_name,
                key,
                dollars_to_cents(t.amount),
                t.iso_currency_code.clone().unwrap_or_else(|| "USD".into()),
                t.pending,
                t.pending_transaction_id,
                pfc_primary,
                pfc_detailed,
                category_id,
                source,
                note,
                hidden,
                now,
            ],
        )?;
        let new_id = tx.last_insert_rowid();
        out.added += 1;

        match predecessor {
            Some((old_id, ..)) => {
                tx.execute("UPDATE digest_items SET transaction_id = ?1 WHERE transaction_id = ?2", params![new_id, old_id])?;
                // A bill split while the charge was pending stays split.
                tx.execute("UPDATE splits SET transaction_id = ?1 WHERE transaction_id = ?2", params![new_id, old_id])?;
                tx.execute("DELETE FROM transactions WHERE id = ?1", [old_id])?;
            }
            None => {
                if history_ready && t.date >= window_start {
                    out.new_for_digest.push(new_id);
                }
            }
        }
    }

    for t in &f.modified {
        let Some(&account_id) = account_ids.get(&t.account_id) else { continue };
        if update_txn(&tx, t, account_id, now)? {
            out.modified += 1;
        }
    }

    for id in &f.removed {
        out.removed += tx.execute("DELETE FROM transactions WHERE plaid_transaction_id = ?1", [id])?;
    }

    tx.execute(
        "UPDATE items SET cursor = ?2, status = 'healthy', status_detail = NULL, last_synced_at = ?3 WHERE id = ?1",
        params![item_id, f.next_cursor, now],
    )?;
    if history_is_complete(f.update_status.as_deref()) {
        tx.execute("UPDATE items SET history_complete = 1 WHERE id = ?1", [item_id])?;
    }
    tx.commit()?;
    Ok(out)
}

fn pfc(t: &Transaction) -> (Option<String>, Option<String>) {
    match &t.personal_finance_category {
        Some(p) => (Some(p.primary.clone()), Some(p.detailed.clone())),
        None => (None, None),
    }
}

/// Refresh Plaid-owned fields, keep your category, note and hidden flag.
fn update_txn(conn: &Connection, t: &Transaction, account_id: i64, now: &str) -> Result<bool> {
    let row: Option<(i64, String)> = conn
        .query_row("SELECT id, category_source FROM transactions WHERE plaid_transaction_id = ?1", [&t.transaction_id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    let Some((id, source)) = row else { return Ok(false) };
    let key = categorize::merchant_key(t.merchant_name.as_deref(), &t.display_name());
    let (pfc_primary, pfc_detailed) = pfc(t);
    conn.execute(
        "UPDATE transactions SET account_id = ?2, date = ?3, authorized_date = ?4, name = ?5, merchant_name = ?6,
             merchant_key = ?7, amount_cents = ?8, currency = ?9, pending = ?10, pending_transaction_id = ?11,
             plaid_category_primary = ?12, plaid_category_detailed = ?13, updated_at = ?14
         WHERE id = ?1",
        params![
            id,
            account_id,
            t.date.to_string(),
            t.authorized_date.map(|d| d.to_string()),
            t.display_name(),
            t.merchant_name,
            key,
            dollars_to_cents(t.amount),
            t.iso_currency_code.clone().unwrap_or_else(|| "USD".into()),
            t.pending,
            t.pending_transaction_id,
            pfc_primary,
            pfc_detailed,
            now,
        ],
    )?;
    if source != "user" {
        let (cat, src) = categorize::resolve(conn, &key, pfc_detailed.as_deref(), pfc_primary.as_deref())?;
        conn.execute("UPDATE transactions SET category_id = ?2, category_source = ?3 WHERE id = ?1", params![id, cat, src])?;
    }
    Ok(true)
}

/// Register a freshly linked item and its accounts. Returns the item row id.
pub async fn register_item(state: &AppState, public_token: &str, institution_name: &str) -> Result<i64> {
    let plaid = state.plaid.clone().ok_or_else(|| anyhow!("Plaid is not configured"))?;
    let ex = plaid.exchange_public_token(public_token).await.map_err(|e| anyhow!(e.user_message()))?;
    let accounts = plaid.accounts_get(&ex.access_token).await.map_err(|e| anyhow!(e.user_message()))?;
    let name = if institution_name.trim().is_empty() { "Bank".to_string() } else { institution_name.trim().chars().take(80).collect() };
    let now = crate::db::now_rfc3339();
    let counts_toward_limit = !plaid.is_sandbox();
    state
        .db
        .call(move |c| {
            let tx = c.transaction()?;
            let known: bool = tx.query_row("SELECT 1 FROM items WHERE plaid_item_id = ?1", [&ex.item_id], |_| Ok(())).optional()?.is_some();
            if !known && counts_toward_limit {
                // Plaid's free plan counts every item ever created, so keep our own tally.
                tx.execute(
                    "INSERT INTO settings (key, value) VALUES ('items_linked_total', '1')
                     ON CONFLICT(key) DO UPDATE SET value = CAST(value AS INTEGER) + 1",
                    [],
                )?;
            }
            tx.execute(
                "INSERT INTO items (plaid_item_id, access_token, institution_name, created_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(plaid_item_id) DO UPDATE SET access_token = excluded.access_token, status = 'healthy', status_detail = NULL",
                params![ex.item_id, ex.access_token, name, now],
            )?;
            let id: i64 = tx.query_row("SELECT id FROM items WHERE plaid_item_id = ?1", [&ex.item_id], |r| r.get(0))?;
            upsert_accounts(&tx, id, &accounts, &now)?;
            tx.commit()?;
            Ok(id)
        })
        .await
}

/// Plaid fills in history in stages; only this status means all of it is in.
/// A missing status (older API responses) is treated as complete so the
/// catch-up never polls forever.
pub fn history_is_complete(status: Option<&str>) -> bool {
    status.is_none_or(|s| s == "HISTORICAL_UPDATE_COMPLETE")
}

/// Run a full sync across all items. Only one run happens at a time.
pub async fn run(state: &AppState, trigger: &str) -> Result<RunReport> {
    run_for(state, trigger, None).await
}

/// Sync all items, or just one when `only_item` is set.
pub async fn run_for(state: &AppState, trigger: &str, only_item: Option<i64>) -> Result<RunReport> {
    let _guard = state.sync_lock.lock().await;
    let Some(plaid) = state.plaid.clone() else { bail!("Plaid is not configured: set PLAID_CLIENT_ID and PLAID_SECRET") };

    let started = crate::db::now_rfc3339();
    let trig = trigger.to_string();
    let (run_id, items) = state
        .db
        .call(move |c| {
            c.execute("INSERT INTO sync_runs (trigger, started_at) VALUES (?1, ?2)", params![trig, started])?;
            let run_id = c.last_insert_rowid();
            let mut stmt = c.prepare(
                "SELECT id, access_token, institution_name, cursor, status FROM items
                 WHERE status != 'login_required' AND (?1 IS NULL OR id = ?1) ORDER BY id",
            )?;
            let items = stmt
                .query_map([only_item], |r| Ok(ItemRow { id: r.get(0)?, access_token: r.get(1)?, institution_name: r.get(2)?, cursor: r.get(3)?, status: r.get(4)? }))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok((run_id, items))
        })
        .await?;

    let window_start = state.today() - Duration::days(DIGEST_WINDOW_DAYS);
    let mut report = RunReport {
        run_id,
        status: RunStatus::Ok,
        added: 0,
        modified: 0,
        removed: 0,
        new_transaction_ids: vec![],
        digest_id: None,
        errors: vec![],
    };
    let mut failed_items = 0usize;

    for item in &items {
        let history_ready = item.cursor.as_deref().is_some_and(|c| !c.is_empty());
        match fetch_all(&plaid, &item.access_token, item.cursor.as_deref()).await {
            Ok(fetched) => {
                let now = crate::db::now_rfc3339();
                let item_id = item.id;
                let result = state.db.call(move |c| apply(c, item_id, &fetched, history_ready, window_start, &now)).await;
                match result {
                    Ok(a) => {
                        report.added += a.added;
                        report.modified += a.modified;
                        report.removed += a.removed;
                        report.new_transaction_ids.extend(a.new_for_digest);
                    }
                    Err(e) => {
                        failed_items += 1;
                        report.errors.push(format!("{}: {e:#}", item.institution_name));
                    }
                }
            }
            Err(e) if e.needs_relogin() => {
                mark_item(state, item.id, "login_required", &e.user_message()).await?;
                if item.status != "login_required" {
                    let push = Push {
                        title: format!("{} needs you to sign in again", item.institution_name),
                        message: "Syncing is paused for this bank until you re-authenticate. Tap to fix.".into(),
                        click: Some(format!("{}/connections", state.cfg.notify_link_base)),
                        priority: 4,
                        tags: vec!["warning"],
                    };
                    if let Err(err) = state.notifier.send(&push).await {
                        tracing::warn!(%err, "could not send re-login alert");
                    }
                }
            }
            Err(e) => {
                failed_items += 1;
                let msg = e.user_message();
                mark_item(state, item.id, "error", &msg).await?;
                report.errors.push(format!("{}: {msg}", item.institution_name));
            }
        }
    }

    report.status = if failed_items == 0 {
        RunStatus::Ok
    } else if failed_items == items.len() {
        RunStatus::Failed
    } else {
        RunStatus::Partial
    };

    let finished = crate::db::now_rfc3339();
    let (status, added, modified, removed) = (report.status.as_str(), report.added as i64, report.modified as i64, report.removed as i64);
    let today = state.today();
    let err_text = if report.errors.is_empty() { None } else { Some(report.errors.join("; ")) };
    state
        .db
        .call(move |c| {
            c.execute(
                "UPDATE sync_runs SET finished_at = ?2, status = ?3, added = ?4, modified = ?5, removed = ?6, error = ?7 WHERE id = ?1",
                params![run_id, finished, status, added, modified, removed, err_text],
            )?;
            crate::trends::record_net_worth(c, today)?;
            Ok(())
        })
        .await?;

    if !report.new_transaction_ids.is_empty() {
        report.digest_id = Some(create_and_send_digest(state, run_id, report.new_transaction_ids.clone()).await?);
    }

    if report.status != RunStatus::Ok {
        alert_if_failing_repeatedly(state, &report).await;
    }
    tracing::info!(run_id, status = report.status.as_str(), added = report.added, new = report.new_transaction_ids.len(), "sync finished");
    Ok(report)
}

async fn mark_item(state: &AppState, item_id: i64, status: &str, detail: &str) -> Result<()> {
    let (status, detail) = (status.to_string(), detail.to_string());
    state
        .db
        .call(move |c| {
            c.execute("UPDATE items SET status = ?2, status_detail = ?3 WHERE id = ?1", params![item_id, status, detail])?;
            Ok(())
        })
        .await
}

async fn alert_if_failing_repeatedly(state: &AppState, report: &RunReport) {
    let n = state.cfg.failure_alert_after as i64;
    let streak = state
        .db
        .call(move |c| {
            let mut stmt = c.prepare("SELECT status FROM sync_runs WHERE finished_at IS NOT NULL ORDER BY id DESC LIMIT ?1")?;
            let statuses: Vec<String> = stmt.query_map([n + 1], |r| r.get(0))?.collect::<Result<_, _>>()?;
            Ok(statuses.iter().take_while(|s| *s != "ok").count() as i64)
        })
        .await
        .unwrap_or(0);
    // Alert exactly when the streak reaches the threshold, not on every run after.
    if streak == n {
        let push = Push {
            title: format!("Sync has failed {n} times in a row"),
            message: report.errors.first().cloned().unwrap_or_else(|| "See the Connections page.".into()),
            click: Some(format!("{}/connections", state.cfg.notify_link_base)),
            priority: 4,
            tags: vec!["rotating_light"],
        };
        if let Err(err) = state.notifier.send(&push).await {
            tracing::warn!(%err, "could not send failure alert");
        }
    }
}

pub struct DigestSummary {
    pub count: usize,
    pub out_cents: i64,
    pub in_cents: i64,
    /// (account label, count, spent cents), in display order.
    pub per_account: Vec<(String, usize, i64)>,
}

impl DigestSummary {
    pub fn push(&self, click: String) -> Push {
        let noun = if self.count == 1 { "transaction" } else { "transactions" };
        let mut lines = vec![match (self.out_cents, self.in_cents) {
            (o, 0) => format!("{} spent", money::fmt(o)),
            (0, i) => format!("{} received", money::fmt(i)),
            (o, i) => format!("{} spent, {} received", money::fmt(o), money::fmt(i)),
        }];
        for (label, n, spent) in &self.per_account {
            lines.push(format!("{label}: {n} ({})", money::fmt(*spent)));
        }
        Push { title: format!("{} new {noun}", self.count), message: lines.join("\n"), click: Some(click), priority: 3, tags: vec!["moneybag"] }
    }
}

pub fn account_label(name: &str, mask: Option<&str>) -> String {
    match mask {
        Some(m) if !m.is_empty() => format!("{name} ••{m}"),
        _ => name.to_string(),
    }
}

/// Snapshot the new transactions into a digest. Spending and income exclude
/// transfers and card payments, matching the home page.
pub fn create_digest(conn: &mut Connection, run_id: Option<i64>, txn_ids: &[i64], now: &str) -> Result<(i64, DigestSummary)> {
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO digests (sync_run_id, created_at, txn_count, out_cents, in_cents) VALUES (?1, ?2, 0, 0, 0)",
        params![run_id, now],
    )?;
    let digest_id = tx.last_insert_rowid();
    let mut summary = DigestSummary { count: 0, out_cents: 0, in_cents: 0, per_account: vec![] };
    let mut order: Vec<String> = vec![];
    let mut per: HashMap<String, (usize, i64)> = HashMap::new();
    {
        let mut stmt = tx.prepare(
            "SELECT t.id, t.account_id, a.name, a.mask, t.date, t.name, t.amount_cents, t.pending, c.name, c.kind
             FROM transactions t JOIN accounts a ON a.id = t.account_id JOIN categories c ON c.id = t.category_id
             WHERE t.id = ?1",
        )?;
        for id in txn_ids {
            let row = stmt
                .query_row([id], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, bool>(7)?,
                        r.get::<_, String>(8)?,
                        r.get::<_, String>(9)?,
                    ))
                })
                .optional()?;
            let Some((tid, account_id, acct, mask, date, name, amount, pending, cat, kind)) = row else { continue };
            let label = account_label(&acct, mask.as_deref());
            tx.execute(
                "INSERT INTO digest_items (digest_id, transaction_id, account_id, account_label, date, name, amount_cents, pending, category_name)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![digest_id, tid, account_id, label, date, name, amount, pending, cat],
            )?;
            summary.count += 1;
            let entry = per.entry(label.clone()).or_insert_with(|| {
                order.push(label.clone());
                (0, 0)
            });
            entry.0 += 1;
            if kind != "transfer" {
                if amount > 0 {
                    summary.out_cents += amount;
                    entry.1 += amount;
                } else {
                    summary.in_cents += -amount;
                }
            }
        }
    }
    summary.per_account = order.into_iter().map(|l| {
        let (n, s) = per[&l];
        (l, n, s)
    }).collect();
    tx.execute(
        "UPDATE digests SET txn_count = ?2, out_cents = ?3, in_cents = ?4 WHERE id = ?1",
        params![digest_id, summary.count as i64, summary.out_cents, summary.in_cents],
    )?;
    tx.commit()?;
    Ok((digest_id, summary))
}

async fn create_and_send_digest(state: &AppState, run_id: i64, ids: Vec<i64>) -> Result<i64> {
    let now = crate::db::now_rfc3339();
    let today = state.today();
    let (digest_id, summary, alerts) = state
        .db
        .call(move |c| {
            let (id, summary) = create_digest(c, Some(run_id), &ids, &now)?;
            let alerts = crate::budgets::new_alerts(c, today, &now).unwrap_or_else(|e| {
                tracing::warn!("could not check budgets: {e:#}");
                vec![]
            });
            Ok((id, summary, alerts))
        })
        .await
        .context("creating digest")?;
    let mut push = summary.push(format!("{}/digests/{digest_id}", state.cfg.notify_link_base));
    if !alerts.is_empty() {
        push.message.push('\n');
        push.message.push_str(&alerts.join("\n"));
        push.tags.push("warning");
    }
    let result = state.notifier.send(&push).await;
    let (pushed, err) = match result {
        Ok(true) => (1, None),
        Ok(false) => (0, Some("notifications are not configured (NTFY_TOPIC)".to_string())),
        Err(e) => (0, Some(e)),
    };
    state
        .db
        .call(move |c| {
            c.execute("UPDATE digests SET pushed = ?2, push_error = ?3 WHERE id = ?1", params![digest_id, pushed, err])?;
            Ok(())
        })
        .await?;
    Ok(digest_id)
}

/// After a new bank is linked, Plaid delivers up to two years of history in
/// the background over minutes to hours. Without webhooks the app cannot be
/// told when it is ready, so it polls just that bank every `interval` until
/// Plaid reports the history complete, then leaves it to the normal schedule.
/// The first check runs immediately.
pub async fn catch_up_history(state: AppState, item_id: i64, first_trigger: &'static str) {
    let interval = std::time::Duration::from_secs(state.cfg.history_poll_secs.max(1));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6 * 3600);
    let mut trigger = first_trigger;
    loop {
        if let Err(e) = run_for(&state, trigger, Some(item_id)).await {
            tracing::error!(item_id, "history catch-up sync failed: {e:#}");
        }
        let status: Option<(bool, String)> = state
            .db
            .call(move |c| {
                Ok(c.query_row("SELECT history_complete, status FROM items WHERE id = ?1", [item_id], |r| Ok((r.get(0)?, r.get(1)?)))
                    .optional()?)
            })
            .await
            .unwrap_or(None);
        match status {
            None => return, // bank removed
            Some((true, _)) => {
                tracing::info!(item_id, "full transaction history received");
                return;
            }
            Some((false, s)) if s == "login_required" => return,
            Some((false, _)) => {}
        }
        if std::time::Instant::now() >= deadline {
            tracing::warn!(item_id, "history still incomplete after 6 hours; the regular schedule will pick up the rest");
            return;
        }
        trigger = "catch-up";
        tokio::time::sleep(interval).await;
    }
}

/// Resume catch-ups interrupted by a restart.
pub async fn resume_catch_ups(state: &AppState) {
    let pending: Vec<i64> = state
        .db
        .call(|c| {
            let mut s = c.prepare("SELECT id FROM items WHERE history_complete = 0 AND status != 'login_required'")?;
            let ids = s.query_map([], |r| r.get(0))?.collect::<Result<Vec<i64>, _>>()?;
            Ok(ids)
        })
        .await
        .unwrap_or_default();
    for id in pending {
        tokio::spawn(catch_up_history(state.clone(), id, "catch-up"));
    }
}

#[cfg(test)]
mod tests {
    use super::history_is_complete;

    #[test]
    fn only_historical_complete_ends_the_catch_up() {
        assert!(history_is_complete(Some("HISTORICAL_UPDATE_COMPLETE")));
        assert!(!history_is_complete(Some("INITIAL_UPDATE_COMPLETE")));
        assert!(!history_is_complete(Some("NOT_READY")));
        assert!(history_is_complete(None));
    }
}

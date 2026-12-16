//! Bill splitting over JSON, shared by the website's split page and the
//! Android app (cookie or bearer sign-in both work):
//!
//! - `GET  /api/v1/transactions/{id}/split`   the sheet, everyone's shares, your Splitwise friends
//! - `POST /api/v1/transactions/{id}/receipt` upload a bill (raw image/PDF body); it is read into lines
//! - `GET  /api/v1/transactions/{id}/receipt` the uploaded bill
//! - `POST /api/v1/transactions/{id}/split/draft` keep an edited sheet and get the new shares back
//! - `POST /api/v1/transactions/{id}/split`   save: count only your share, and add/update the Splitwise expense
//! - `DELETE /api/v1/transactions/{id}/split` undo: the full charge counts again; the Splitwise expense is deleted

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::{json, Value};

use super::v1::ApiError;
use crate::auth::AuthUser;
use crate::config::ReceiptConfig;
use crate::split::{self, Computed, Kind, Line, Sheet, ME};
use crate::splitwise::{Expense, People};
use crate::{money, receipts, AppState};

type ApiResult<T = Response> = Result<T, ApiError>;

fn bad(msg: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, msg)
}

#[derive(Debug, Clone)]
struct Txn {
    id: i64,
    name: String,
    merchant: Option<String>,
    date: String,
    amount: i64,
    currency: String,
    pending: bool,
}

impl Txn {
    fn label(&self) -> String {
        self.merchant.clone().unwrap_or_else(|| self.name.clone())
    }
}

async fn txn(state: &AppState, id: i64) -> ApiResult<Txn> {
    let t = state
        .db
        .call(move |c| {
            Ok(c.query_row(
                "SELECT id, name, merchant_name, date, amount_cents, currency, pending FROM transactions WHERE id = ?1",
                [id],
                |r| {
                    Ok(Txn {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        merchant: r.get(2)?,
                        date: r.get(3)?,
                        amount: r.get(4)?,
                        currency: r.get(5)?,
                        pending: r.get(6)?,
                    })
                },
            )
            .optional()?)
        })
        .await?;
    let t = t.ok_or_else(|| ApiError::not_found("transaction"))?;
    if t.amount <= 0 {
        return Err(bad("Only money you paid out can be split."));
    }
    Ok(t)
}

/// Friends from Splitwise, or why they aren't available.
async fn people(state: &AppState, refresh: bool) -> (Option<People>, Option<String>) {
    match &state.splitwise {
        None => (None, Some("Splitwise isn't connected. Add SPLITWISE_API_KEY to the server's .env to split with friends.".into())),
        Some(sw) => match sw.people(refresh).await {
            Ok(p) => (Some(p), None),
            Err(e) => (None, Some(format!("{e:#}"))),
        },
    }
}

/// Make the sheet's "You" your Splitwise account and refresh friends' names.
fn attach_people(mut sheet: Sheet, people: Option<&People>) -> Sheet {
    if let Some(p) = people {
        for person in &mut sheet.people {
            if person.id == ME {
                person.splitwise_id = Some(p.me.id);
            } else if let Some(f) = p.friends.iter().find(|f| Some(f.id) == person.splitwise_id) {
                person.name = f.name.clone();
            }
        }
    }
    sheet.normalize()
}

/// Everything a split screen shows.
async fn view(state: &AppState, t: &Txn, refresh: bool, notes: Vec<String>) -> ApiResult<Value> {
    let id = t.id;
    let stored = state.db.call(move |c| split::load(c, id)).await?;
    let (people, people_error) = people(state, refresh).await;
    let sheet = match &stored {
        Some(s) => s.sheet.clone(),
        None => Sheet::new(&t.label(), vec![]),
    };
    let sheet = attach_people(sheet, people.as_ref());
    let computed = split::compute(&sheet);
    let saved = stored.as_ref().and_then(|s| {
        s.saved_at.as_ref().map(|at| {
            json!({
                "my_share_cents": s.my_share,
                "total_cents": s.total,
                "splitwise_expense_id": s.splitwise_expense_id,
                "saved_at": at,
                "unsaved_changes": s.updated_at > *at,
            })
        })
    });
    let receipt = stored.as_ref().filter(|s| s.has_receipt).map(|s| {
        json!({
            "url": format!("/api/v1/transactions/{id}/receipt"),
            "type": s.receipt_type,
            "parser": s.parser,
            "text": s.receipt_text,
        })
    });
    Ok(json!({
        "transaction": {
            "id": t.id, "name": t.name, "merchant": t.merchant, "date": t.date,
            "date_label": super::fmt::day_label(&t.date, state.today()),
            "amount_cents": t.amount, "currency": t.currency, "pending": t.pending,
        },
        "splitwise": {
            "configured": state.splitwise.is_some(),
            "error": people_error,
            "me": people.as_ref().map(|p| &p.me),
            "friends": people.as_ref().map(|p| p.friends.clone()).unwrap_or_default(),
        },
        "parser": match state.cfg.receipts { ReceiptConfig::Local => "local", ReceiptConfig::Claude { .. } => "claude" },
        "sheet": sheet,
        "computed": computed,
        "matches_charge": computed.total == t.amount,
        "receipt": receipt,
        "saved": saved,
        "notes": notes,
    }))
}

#[derive(Deserialize)]
pub struct RefreshQ {
    #[serde(default)]
    refresh: Option<u8>,
}

pub async fn get_split(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Query(q): Query<RefreshQ>) -> ApiResult {
    let t = txn(&state, id).await?;
    Ok(Json(view(&state, &t, q.refresh == Some(1), vec![]).await?).into_response())
}

/// What a file really is, from its first bytes (the Content-Type header is
/// only a hint).
fn sniff(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"%PDF") {
        Some("application/pdf")
    } else {
        None
    }
}

/// Lines from a bill, plus a tip line for whatever the card was charged on
/// top of it (restaurant bills are printed before the tip is written in).
pub fn lines_for_charge(parsed: &receipts::Parsed, charge: i64) -> (Vec<Line>, Vec<String>) {
    let mut lines = parsed.lines.clone();
    let mut notes = parsed.notes.clone();
    let sum: i64 = lines.iter().map(|l| l.cents).sum();
    let diff = charge - sum;
    if sum > 0 && diff != 0 {
        if diff > 0 && !parsed.has_tip() && diff * 100 <= sum * 40 {
            lines.push(Line { kind: Kind::Tip, name: "Tip".into(), cents: diff, shares: Default::default() });
            notes.push(format!(
                "Added a {} tip: your card was charged {} and the bill comes to {}.",
                money::fmt(diff),
                money::fmt(charge),
                money::fmt(sum)
            ));
        } else {
            notes.push(format!("The bill comes to {} but your card was charged {}.", money::fmt(sum), money::fmt(charge)));
        }
    }
    (lines, notes)
}

pub async fn upload_receipt(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, headers: HeaderMap, body: Bytes) -> ApiResult {
    let t = txn(&state, id).await?;
    if body.is_empty() {
        return Err(bad("The upload was empty."));
    }
    if body.len() > receipts::MAX_BYTES {
        return Err(ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "That file is over 15 MB."));
    }
    let Some(kind) = sniff(&body) else {
        let said = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("unknown");
        return Err(bad(format!("Upload a JPEG, PNG or WebP photo, or a PDF (got {said}).")));
    };
    let (parsed, parser) = receipts::read(&state.cfg.receipts, &body, kind).await.map_err(|e| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")))?;
    let (lines, notes) = lines_for_charge(&parsed, t.amount);

    let now = crate::db::now_rfc3339();
    let bytes = body.to_vec();
    let text = parsed.text.clone();
    let label = t.label();
    state
        .db
        .call(move |c| {
            // A new bill replaces the lines but keeps the people.
            let mut sheet = split::load(c, id)?.map(|s| s.sheet).unwrap_or_else(|| Sheet::new(&label, vec![]));
            sheet.lines = lines;
            split::store_receipt(c, id, &bytes, kind, &text, parser, &sheet.normalize(), &now)
        })
        .await?;
    Ok(Json(view(&state, &t, false, notes).await?).into_response())
}

pub async fn get_receipt(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let r = state.db.call(move |c| split::receipt(c, id)).await?;
    let Some((bytes, kind)) = r else { return Err(ApiError::not_found("bill")) };
    Ok((
        [
            (header::CONTENT_TYPE, kind),
            (header::CONTENT_DISPOSITION, "inline".to_string()),
            (header::CONTENT_SECURITY_POLICY, "sandbox; default-src 'none'; img-src 'self'".to_string()),
            (header::CACHE_CONTROL, "private, max-age=300".to_string()),
        ],
        bytes,
    )
        .into_response())
}

#[derive(Deserialize)]
pub struct SheetReq {
    sheet: Sheet,
}

/// Check people against Splitwise and drop any that no longer exist there.
fn checked_sheet(sheet: Sheet, people: Option<&People>) -> ApiResult<Sheet> {
    for p in &sheet.people {
        if p.id != ME && p.splitwise_id.is_none_or(|sid| sid.to_string() != p.id) {
            return Err(bad(format!("{} isn't a Splitwise friend.", p.name)));
        }
        if let (Some(people), Some(sid)) = (people, p.splitwise_id)
            && p.id != ME && !people.friends.iter().any(|f| f.id == sid) {
                return Err(bad(format!("{} isn't one of your Splitwise friends any more.", p.name)));
            }
    }
    if sheet.lines.len() > 300 || sheet.people.len() > 30 {
        return Err(bad("That bill is too big to split here."));
    }
    Ok(attach_people(sheet, people))
}

pub async fn save_draft(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(req): Json<SheetReq>) -> ApiResult {
    let t = txn(&state, id).await?;
    let (people, _) = people(&state, false).await;
    let sheet = checked_sheet(req.sheet.normalize(), people.as_ref())?;
    let now = crate::db::now_rfc3339();
    let s2 = sheet.clone();
    state.db.call(move |c| split::save_draft(c, id, &s2, &now)).await?;
    let computed = split::compute(&sheet);
    Ok(Json(json!({ "sheet": sheet, "computed": computed, "matches_charge": computed.total == t.amount })).into_response())
}

/// Who owes what on Splitwise, or `None` when nobody but you has a share.
fn expense_for(t: &Txn, sheet: &Sheet, c: &Computed, me_id: i64) -> ApiResult<Option<Expense>> {
    let mut owed = vec![(me_id, c.my_share)];
    for (p, total) in sheet.people.iter().zip(&c.people).filter(|(p, _)| p.id != ME) {
        if total.total == 0 {
            continue;
        }
        let sid = p.splitwise_id.ok_or_else(|| bad(format!("{} isn't a Splitwise friend.", p.name)))?;
        owed.push((sid, total.total));
    }
    if owed.len() == 1 {
        return Ok(None);
    }
    Ok(Some(Expense {
        description: if sheet.description.is_empty() { t.label() } else { sheet.description.clone() },
        date: t.date.clone(),
        currency: t.currency.clone(),
        cost_cents: c.total,
        payer_id: me_id,
        owed,
    }))
}

pub async fn save_split(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>, Json(req): Json<SheetReq>) -> ApiResult {
    let t = txn(&state, id).await?;
    let (people, people_error) = people(&state, false).await;
    let sheet = checked_sheet(req.sheet.normalize(), people.as_ref())?;
    let computed = split::compute(&sheet);
    if !computed.ready() {
        return Err(bad(computed.problems.join(" ")));
    }
    if computed.total <= 0 {
        return Err(bad("The bill has to come to more than $0."));
    }
    let existing = state.db.call(move |c| split::load(c, id)).await?.and_then(|s| s.splitwise_expense_id);

    let others = sheet.people.iter().zip(&computed.people).any(|(p, x)| p.id != ME && x.total != 0);
    let expense_id = if others {
        let (Some(sw), Some(people)) = (&state.splitwise, &people) else {
            return Err(ApiError::new(StatusCode::BAD_GATEWAY, people_error.unwrap_or_else(|| "Splitwise isn't available.".into())));
        };
        let expense = expense_for(&t, &sheet, &computed, people.me.id)?.expect("others have shares");
        Some(sw.save_expense(existing, &expense).await.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, format!("{e:#}")))?)
    } else {
        // Everything is yours now: take back an expense saved earlier.
        if let (Some(old), Some(sw)) = (existing, &state.splitwise) {
            sw.delete_expense(old).await.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
        }
        None
    };

    let now = crate::db::now_rfc3339();
    let (s2, c2) = (sheet.clone(), computed.clone());
    state.db.call(move |c| split::mark_saved(c, id, &s2, &c2, expense_id, &now)).await?;
    let mut notes = vec![];
    if computed.total != t.amount {
        notes.push(format!(
            "Saved. The split covers {} and your card was charged {}; only your {} counts toward your budget.",
            money::fmt(computed.total),
            money::fmt(t.amount),
            money::fmt(computed.my_share)
        ));
    }
    Ok(Json(view(&state, &t, false, notes).await?).into_response())
}

pub async fn delete_split(_: AuthUser, State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let stored = state.db.call(move |c| split::load(c, id)).await?;
    let Some(stored) = stored else { return Err(ApiError::not_found("split")) };
    if let (Some(eid), Some(sw)) = (stored.splitwise_expense_id, &state.splitwise) {
        sw.delete_expense(eid).await.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
    }
    state.db.call(move |c| split::remove(c, id)).await?;
    Ok(Json(json!({ "ok": true })).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tip_from_the_card_charge() {
        let parsed = receipts::parse_text("Curry 20.00\nNaan 5.00\nTax 2.00\nTotal 27.00");
        let (lines, notes) = lines_for_charge(&parsed, 3240);
        assert_eq!(lines.last().unwrap().kind, Kind::Tip);
        assert_eq!(lines.last().unwrap().cents, 540);
        assert!(notes[0].contains("$5.40 tip"));
        // Way off: probably a misread, so just say so.
        let (lines, notes) = lines_for_charge(&parsed, 9000);
        assert_eq!(lines.len(), 3);
        assert!(notes[0].contains("charged $90.00"));
        // Exact: nothing to add.
        let (_, notes) = lines_for_charge(&parsed, 2700);
        assert!(notes.is_empty());
    }

    #[test]
    fn sniffs_files() {
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(sniff(b"%PDF-1.7"), Some("application/pdf"));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff(b"<html>"), None);
    }
}

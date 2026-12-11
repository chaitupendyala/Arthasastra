//! Minimal Plaid client: only the endpoints this app uses.

use std::time::Duration;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config::PlaidConfig;

/// Plaid error codes that mean the bank wants the user to sign in again.
/// Retrying these never helps; the item waits for update-mode Link.
const RELOGIN_CODES: &[&str] = &[
    "ITEM_LOGIN_REQUIRED",
    "INVALID_CREDENTIALS",
    "INVALID_MFA",
    "ITEM_LOCKED",
    "USER_SETUP_REQUIRED",
    "INSUFFICIENT_CREDENTIALS",
    "ACCESS_NOT_GRANTED",
    "NO_ACCOUNTS",
    "PASSWORD_RESET_REQUIRED",
    "MFA_NOT_SUPPORTED",
];

#[derive(Debug, thiserror::Error)]
pub enum PlaidError {
    #[error("Plaid {code}: {message}")]
    Api { status: u16, error_type: String, code: String, message: String, display_message: Option<String> },
    #[error("could not reach Plaid: {0}")]
    Transport(String),
}

impl PlaidError {
    pub fn code(&self) -> Option<&str> {
        match self {
            PlaidError::Api { code, .. } => Some(code),
            PlaidError::Transport(_) => None,
        }
    }
    pub fn needs_relogin(&self) -> bool {
        self.code().is_some_and(|c| RELOGIN_CODES.contains(&c))
    }
    pub fn is_mutation_during_pagination(&self) -> bool {
        self.code() == Some("TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION")
    }
    /// A short, human explanation for the UI.
    pub fn user_message(&self) -> String {
        match self {
            PlaidError::Api { display_message: Some(m), .. } if !m.is_empty() => m.clone(),
            PlaidError::Api { code, message, .. } => format!("{code}: {message}"),
            PlaidError::Transport(e) => format!("Could not reach Plaid ({e})"),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Balances {
    pub current: Option<f64>,
    pub available: Option<f64>,
    pub iso_currency_code: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Account {
    pub account_id: String,
    pub name: String,
    pub official_name: Option<String>,
    pub mask: Option<String>,
    #[serde(rename = "type")]
    pub account_type: String,
    pub subtype: Option<String>,
    pub balances: Balances,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PersonalFinanceCategory {
    pub primary: String,
    pub detailed: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Transaction {
    pub transaction_id: String,
    pub account_id: String,
    pub amount: f64,
    pub iso_currency_code: Option<String>,
    pub date: NaiveDate,
    pub authorized_date: Option<NaiveDate>,
    #[serde(default)]
    pub name: Option<String>,
    pub merchant_name: Option<String>,
    #[serde(default)]
    pub original_description: Option<String>,
    pub pending: bool,
    pub pending_transaction_id: Option<String>,
    pub personal_finance_category: Option<PersonalFinanceCategory>,
}

impl Transaction {
    pub fn display_name(&self) -> String {
        self.merchant_name
            .clone()
            .or_else(|| self.name.clone())
            .or_else(|| self.original_description.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Unknown".into())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RemovedTransaction {
    pub transaction_id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SyncPage {
    #[serde(default)]
    pub added: Vec<Transaction>,
    #[serde(default)]
    pub modified: Vec<Transaction>,
    #[serde(default)]
    pub removed: Vec<RemovedTransaction>,
    pub next_cursor: String,
    pub has_more: bool,
    #[serde(default)]
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub transactions_update_status: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Exchange {
    pub access_token: String,
    pub item_id: String,
}

#[derive(Debug, Clone, Deserialize)]
struct AccountsGet {
    accounts: Vec<Account>,
}

#[derive(Debug, Clone, Deserialize)]
struct LinkTokenCreate {
    link_token: String,
}

pub struct PlaidClient {
    cfg: PlaidConfig,
    http: reqwest::Client,
}

impl PlaidClient {
    pub fn new(cfg: PlaidConfig) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(15))
            .build()
            .expect("building HTTP client");
        PlaidClient { cfg, http }
    }

    pub fn is_sandbox(&self) -> bool {
        self.cfg.env == crate::config::PlaidEnv::Sandbox
    }

    async fn post<T: for<'de> Deserialize<'de>>(&self, path: &str, mut body: Value) -> Result<T, PlaidError> {
        body["client_id"] = json!(self.cfg.client_id);
        body["secret"] = json!(self.cfg.secret);
        let resp = self
            .http
            .post(format!("{}{}", self.cfg.base_url, path))
            .json(&body)
            .send()
            .await
            .map_err(|e| PlaidError::Transport(e.to_string()))?;
        let status = resp.status();
        let text = resp.text().await.map_err(|e| PlaidError::Transport(e.to_string()))?;
        if !status.is_success() {
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
            return Err(PlaidError::Api {
                status: status.as_u16(),
                error_type: s("error_type").unwrap_or_else(|| "UNKNOWN".into()),
                code: s("error_code").unwrap_or_else(|| format!("HTTP_{}", status.as_u16())),
                message: s("error_message").unwrap_or_else(|| text.chars().take(200).collect()),
                display_message: s("display_message"),
            });
        }
        serde_json::from_str(&text).map_err(|e| PlaidError::Transport(format!("unexpected response from {path}: {e}")))
    }

    /// `access_token` set = update mode (re-authenticate an existing item).
    pub async fn link_token_create(&self, redirect_uri: Option<&str>, access_token: Option<&str>) -> Result<String, PlaidError> {
        let mut body = json!({
            "client_name": "Arthasastr",
            "language": "en",
            "country_codes": ["US"],
            "user": { "client_user_id": "arthasastr-owner" },
        });
        match access_token {
            Some(token) => body["access_token"] = json!(token),
            None => {
                body["products"] = json!(["transactions"]);
                body["transactions"] = json!({ "days_requested": 730 });
            }
        }
        if let Some(uri) = redirect_uri {
            body["redirect_uri"] = json!(uri);
        }
        let r: LinkTokenCreate = self.post("/link/token/create", body).await?;
        Ok(r.link_token)
    }

    pub async fn exchange_public_token(&self, public_token: &str) -> Result<Exchange, PlaidError> {
        self.post("/item/public_token/exchange", json!({ "public_token": public_token })).await
    }

    pub async fn accounts_get(&self, access_token: &str) -> Result<Vec<Account>, PlaidError> {
        let r: AccountsGet = self.post("/accounts/get", json!({ "access_token": access_token })).await?;
        Ok(r.accounts)
    }

    pub async fn transactions_sync(&self, access_token: &str, cursor: Option<&str>) -> Result<SyncPage, PlaidError> {
        let mut body = json!({ "access_token": access_token, "count": 500 });
        if let Some(c) = cursor.filter(|c| !c.is_empty()) {
            body["cursor"] = json!(c);
        }
        self.post("/transactions/sync", body).await
    }

    pub async fn item_remove(&self, access_token: &str) -> Result<(), PlaidError> {
        let _: Value = self.post("/item/remove", json!({ "access_token": access_token })).await?;
        Ok(())
    }

    /// Sandbox only: create an item without the Link UI.
    pub async fn sandbox_public_token(&self, institution_id: &str) -> Result<String, PlaidError> {
        let v: Value = self
            .post(
                "/sandbox/public_token/create",
                json!({ "institution_id": institution_id, "initial_products": ["transactions"],
                        "options": { "override_username": "user_transactions_dynamic", "override_password": "pass_good" } }),
            )
            .await?;
        v.get("public_token")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| PlaidError::Transport("no public_token in sandbox response".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_real_shaped_sync_page() {
        let page: SyncPage = serde_json::from_value(json!({
            "accounts": [{"account_id": "a1", "balances": {"available": 100.0, "current": 110.5, "iso_currency_code": "USD", "limit": null},
                          "mask": "0000", "name": "Plaid Checking", "official_name": "Plaid Gold Standard 0% Interest Checking",
                          "subtype": "checking", "type": "depository"}],
            "added": [{"account_id": "a1", "amount": 6.33, "iso_currency_code": "USD", "date": "2026-11-10",
                       "authorized_date": "2026-11-09", "name": "Uber 072515 SF**POOL**", "merchant_name": "Uber",
                       "pending": false, "pending_transaction_id": null, "transaction_id": "t1",
                       "personal_finance_category": {"primary": "TRANSPORTATION", "detailed": "TRANSPORTATION_TAXIS_AND_RIDE_SHARES", "confidence_level": "VERY_HIGH"},
                       "payment_channel": "online", "logo_url": null}],
            "modified": [], "removed": [{"account_id": "a1", "transaction_id": "t0"}],
            "next_cursor": "c2", "has_more": false, "request_id": "r", "transactions_update_status": "HISTORICAL_UPDATE_COMPLETE"
        }))
        .unwrap();
        assert_eq!(page.added[0].display_name(), "Uber");
        assert_eq!(page.added[0].date, NaiveDate::from_ymd_opt(2026, 11, 10).unwrap());
        assert_eq!(page.accounts[0].account_type, "depository");
        assert_eq!(page.removed[0].transaction_id, "t0");
    }

    #[test]
    fn classifies_errors() {
        let e = PlaidError::Api { status: 400, error_type: "ITEM_ERROR".into(), code: "ITEM_LOGIN_REQUIRED".into(), message: "m".into(), display_message: None };
        assert!(e.needs_relogin());
        assert!(!PlaidError::Transport("x".into()).needs_relogin());
        let m = PlaidError::Api { status: 400, error_type: "TRANSACTIONS_ERROR".into(), code: "TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION".into(), message: "m".into(), display_message: None };
        assert!(m.is_mutation_during_pagination());
    }
}

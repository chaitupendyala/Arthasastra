//! Splitwise: your friends list, and the expense for a split bill.
//!
//! Uses a personal API key (Splitwise → Your apps → Register an app → API
//! key), sent as a bearer token. Splitwise answers 200 even when it rejects
//! an expense, so success means an empty `errors` object.

use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::config::SplitwiseConfig;

const FRIENDS_TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Friend {
    pub id: i64,
    pub name: String,
    pub email: Option<String>,
    pub picture: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct People {
    pub me: Friend,
    pub friends: Vec<Friend>,
}

/// One expense: you paid `cost_cents`; each listed person owes their share.
#[derive(Debug, Clone, PartialEq)]
pub struct Expense {
    pub description: String,
    pub date: String,
    pub currency: String,
    pub cost_cents: i64,
    pub payer_id: i64,
    /// (Splitwise user id, owed cents), the payer included.
    pub owed: Vec<(i64, i64)>,
}

pub struct Splitwise {
    cfg: SplitwiseConfig,
    http: reqwest::Client,
    cache: tokio::sync::Mutex<Option<(Instant, People)>>,
}

fn dollars(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    format!("{sign}{}.{:02}", cents.unsigned_abs() / 100, cents.unsigned_abs() % 100)
}

fn person(v: &Value) -> Option<Friend> {
    let id = v["id"].as_i64()?;
    let first = v["first_name"].as_str().unwrap_or("").trim();
    let last = v["last_name"].as_str().unwrap_or("").trim();
    let email = v["email"].as_str().map(str::to_string);
    let name = match (first, last) {
        ("", "") => email.clone().unwrap_or_else(|| format!("Friend {id}")),
        (f, "") => f.to_string(),
        ("", l) => l.to_string(),
        (f, l) => format!("{f} {l}"),
    };
    Some(Friend { id, name, email, picture: v["picture"]["medium"].as_str().map(str::to_string) })
}

/// Every message in Splitwise's `errors` object (it nests lists under keys).
fn error_messages(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a.iter().flat_map(error_messages).collect(),
        Value::Object(o) => o.values().flat_map(error_messages).collect(),
        _ => vec![],
    }
}

/// The flattened form fields Splitwise wants for an expense.
pub fn expense_body(e: &Expense) -> Value {
    let mut m = Map::new();
    m.insert("cost".into(), json!(dollars(e.cost_cents)));
    m.insert("description".into(), json!(e.description));
    // Noon UTC keeps the date the same in every time zone.
    m.insert("date".into(), json!(format!("{}T12:00:00Z", e.date)));
    m.insert("currency_code".into(), json!(e.currency));
    m.insert("group_id".into(), json!(0));
    m.insert("split_equally".into(), json!(false));
    for (i, (user, owed)) in e.owed.iter().enumerate() {
        let paid = if *user == e.payer_id { e.cost_cents } else { 0 };
        m.insert(format!("users__{i}__user_id"), json!(user));
        m.insert(format!("users__{i}__paid_share"), json!(dollars(paid)));
        m.insert(format!("users__{i}__owed_share"), json!(dollars(*owed)));
    }
    Value::Object(m)
}

impl Splitwise {
    pub fn new(cfg: SplitwiseConfig) -> Splitwise {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build().expect("http client");
        Splitwise { cfg, http, cache: tokio::sync::Mutex::new(None) }
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<(u16, Value)> {
        let mut req = self.http.request(method, format!("{}/{path}", self.cfg.base_url)).bearer_auth(&self.cfg.api_key);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let resp = req.send().await.map_err(|e| anyhow!("Couldn't reach Splitwise: {e}"))?;
        let status = resp.status().as_u16();
        if status == 401 {
            bail!("Splitwise rejected the API key. Check SPLITWISE_API_KEY.");
        }
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        Ok((status, v))
    }

    /// You and your friends; cached for ten minutes unless `refresh`.
    pub async fn people(&self, refresh: bool) -> Result<People> {
        let mut cache = self.cache.lock().await;
        if !refresh
            && let Some((at, p)) = cache.as_ref()
            && at.elapsed() < FRIENDS_TTL {
                return Ok(p.clone());
            }
        let (s1, me) = self.call(reqwest::Method::GET, "get_current_user", None).await?;
        let (s2, friends) = self.call(reqwest::Method::GET, "get_friends", None).await?;
        if s1 >= 400 || s2 >= 400 {
            bail!("Splitwise answered HTTP {}", s1.max(s2));
        }
        let me = person(&me["user"]).ok_or_else(|| anyhow!("Splitwise didn't say who you are"))?;
        let mut friends: Vec<Friend> = friends["friends"].as_array().into_iter().flatten().filter_map(person).collect();
        friends.sort_by_key(|f| f.name.to_lowercase());
        let p = People { me, friends };
        *cache = Some((Instant::now(), p.clone()));
        Ok(p)
    }

    /// Create the expense, or update it if it already exists (one that was
    /// deleted on Splitwise is created again). Returns its id.
    pub async fn save_expense(&self, existing: Option<i64>, e: &Expense) -> Result<i64> {
        let body = expense_body(e);
        if let Some(id) = existing {
            let (status, v) = self.call(reqwest::Method::POST, &format!("update_expense/{id}"), Some(body.clone())).await?;
            let errors = error_messages(&v["errors"]);
            let gone = status == 404 || errors.iter().any(|m| m.to_lowercase().contains("not found")) || v["expenses"][0]["deleted_at"].is_string();
            if !gone {
                if status >= 400 || !errors.is_empty() {
                    bail!("Splitwise didn't update the expense: {}", if errors.is_empty() { format!("HTTP {status}") } else { errors.join("; ") });
                }
                return Ok(id);
            }
        }
        let (status, v) = self.call(reqwest::Method::POST, "create_expense", Some(body)).await?;
        let errors = error_messages(&v["errors"]);
        if status >= 400 || !errors.is_empty() {
            bail!("Splitwise didn't add the expense: {}", if errors.is_empty() { format!("HTTP {status}") } else { errors.join("; ") });
        }
        v["expenses"][0]["id"].as_i64().ok_or_else(|| anyhow!("Splitwise didn't return the new expense"))
    }

    pub async fn delete_expense(&self, id: i64) -> Result<()> {
        let (status, v) = self.call(reqwest::Method::POST, &format!("delete_expense/{id}"), None).await?;
        if status == 404 || v["success"].as_bool() == Some(true) {
            return Ok(());
        }
        let errors = error_messages(&v["errors"]);
        bail!("Splitwise didn't delete the expense: {}", if errors.is_empty() { format!("HTTP {status}") } else { errors.join("; ") })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_has_flattened_shares() {
        let b = expense_body(&Expense {
            description: "Taj Palace".into(),
            date: "2026-12-14".into(),
            currency: "USD".into(),
            cost_cents: 5411,
            payer_id: 1,
            owed: vec![(1, 2000), (7, 3411)],
        });
        assert_eq!(b["cost"], "54.11");
        assert_eq!(b["date"], "2026-12-14T12:00:00Z");
        assert_eq!(b["group_id"], 0);
        assert_eq!(b["users__0__paid_share"], "54.11");
        assert_eq!(b["users__0__owed_share"], "20.00");
        assert_eq!(b["users__1__user_id"], 7);
        assert_eq!(b["users__1__paid_share"], "0.00");
        assert_eq!(b["users__1__owed_share"], "34.11");
    }

    #[test]
    fn names_and_errors() {
        assert_eq!(person(&json!({"id": 3, "first_name": "Ravi", "last_name": null})).unwrap().name, "Ravi");
        assert_eq!(person(&json!({"id": 3, "first_name": "Ravi", "last_name": "K"})).unwrap().name, "Ravi K");
        assert_eq!(person(&json!({"id": 3, "email": "r@x.io"})).unwrap().name, "r@x.io");
        assert_eq!(error_messages(&json!({"base": ["a", "b"], "shares": {"x": ["c"]}})), vec!["a", "b", "c"]);
        assert!(error_messages(&json!({})).is_empty());
        assert_eq!(dollars(-5), "-0.05");
    }
}

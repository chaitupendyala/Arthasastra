//! Configuration, read once at startup from environment variables.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use chrono_tz::Tz;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlaidEnv {
    Sandbox,
    Production,
}

#[derive(Clone, Debug)]
pub struct PlaidConfig {
    pub client_id: String,
    pub secret: String,
    pub env: PlaidEnv,
    /// Defaults to Plaid's host for `env`; overridable for tests.
    pub base_url: String,
    /// OAuth return address registered in the Plaid dashboard, e.g.
    /// `https://pi.tailnet.ts.net/oauth-return`. Needed for OAuth banks.
    pub redirect_uri: Option<String>,
}

#[derive(Clone, Debug)]
pub struct NtfyConfig {
    /// Server root, e.g. `http://ntfy:80` or `https://ntfy.sh`.
    pub url: String,
    pub topic: String,
    pub token: Option<String>,
}

/// How uploaded bills are read (see `receipts`).
#[derive(Clone, Debug, PartialEq)]
pub enum ReceiptConfig {
    /// Tesseract and pdftotext on the Pi; nothing leaves your network.
    Local,
    /// Anthropic's API. Much better at messy photos; the bill leaves your network.
    Claude { api_key: String, model: String, base_url: String },
}

#[derive(Clone, Debug)]
pub struct SplitwiseConfig {
    /// Personal API key from secure.splitwise.com/apps.
    pub api_key: String,
    /// Defaults to Splitwise's API; overridable for tests.
    pub base_url: String,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub bind: String,
    pub db_path: PathBuf,
    pub db_key: String,
    /// Origin the phone uses to reach the app (notification links, Plaid
    /// OAuth redirect). No trailing slash.
    pub public_url: String,
    /// Base of the links in push notifications: `public_url` (open the
    /// website) or `arthasastra://open` (open the Android app).
    pub notify_link_base: String,
    pub timezone: Tz,
    /// Local hours (0-23) at which a scheduled sync runs.
    pub sync_hours: Vec<u32>,
    pub plaid: Option<PlaidConfig>,
    pub ntfy: Option<NtfyConfig>,
    pub splitwise: Option<SplitwiseConfig>,
    pub receipts: ReceiptConfig,
    pub backup_dir: Option<PathBuf>,
    pub backup_hour: u32,
    pub backup_keep: usize,
    /// Consecutive failed runs before a "sync is failing" alert.
    pub failure_alert_after: u32,
    /// How often to poll a newly linked bank until its history is in.
    pub history_poll_secs: u64,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty()))
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let db_key = get("ARTHA_DB_KEY").context("ARTHA_DB_KEY is required (the database encryption passphrase)")?;
        if db_key.chars().count() < 16 {
            bail!("ARTHA_DB_KEY must be at least 16 characters");
        }

        let public_url = get("ARTHA_PUBLIC_URL").unwrap_or_else(|| "http://localhost:8080".into());
        let public_url = public_url.trim_end_matches('/').to_string();
        if !(public_url.starts_with("http://") || public_url.starts_with("https://")) {
            bail!("ARTHA_PUBLIC_URL must start with http:// or https://");
        }

        let notify_link_base = match get("ARTHA_NOTIFY_OPENS").as_deref().unwrap_or("web") {
            "web" => public_url.clone(),
            "app" => "arthasastra://open".to_string(),
            other => bail!("ARTHA_NOTIFY_OPENS must be web or app, got '{other}'"),
        };

        let tz_name = get("ARTHA_TIMEZONE").unwrap_or_else(|| "America/Chicago".into());
        let timezone: Tz = tz_name.parse().map_err(|_| anyhow::anyhow!("ARTHA_TIMEZONE '{tz_name}' is not a known IANA zone"))?;

        let sync_hours = parse_hours(&get("ARTHA_SYNC_HOURS").unwrap_or_else(|| "0,4,8,12,16,20".into()))?;

        let plaid = match (get("PLAID_CLIENT_ID"), get("PLAID_SECRET")) {
            (None, None) => None,
            (Some(client_id), Some(secret)) => {
                let env = match get("PLAID_ENV").as_deref().unwrap_or("sandbox") {
                    "sandbox" => PlaidEnv::Sandbox,
                    "production" => PlaidEnv::Production,
                    other => bail!("PLAID_ENV must be sandbox or production, got '{other}'"),
                };
                let default_url = match env {
                    PlaidEnv::Sandbox => "https://sandbox.plaid.com",
                    PlaidEnv::Production => "https://production.plaid.com",
                };
                let base_url = get("PLAID_BASE_URL").unwrap_or_else(|| default_url.into());
                let redirect_uri = get("PLAID_REDIRECT_URI");
                if let Some(uri) = &redirect_uri
                    && !uri.starts_with("https://") {
                        bail!("PLAID_REDIRECT_URI must be an https:// address (Plaid rejects http)");
                    }
                Some(PlaidConfig { client_id, secret, env, base_url: base_url.trim_end_matches('/').into(), redirect_uri })
            }
            _ => bail!("set both PLAID_CLIENT_ID and PLAID_SECRET, or neither"),
        };

        let ntfy = get("NTFY_TOPIC").map(|topic| NtfyConfig {
                url: get("NTFY_URL").unwrap_or_else(|| "http://ntfy".into()).trim_end_matches('/').into(),
                topic,
                token: get("NTFY_TOKEN"),
            });

        let splitwise = get("SPLITWISE_API_KEY").map(|api_key| SplitwiseConfig {
            api_key: api_key.trim().to_string(),
            base_url: get("SPLITWISE_BASE_URL").unwrap_or_else(|| "https://secure.splitwise.com/api/v3.0".into()).trim_end_matches('/').into(),
        });

        let receipts = match get("ARTHA_RECEIPT_PARSER").as_deref().unwrap_or("local") {
            "local" | "tesseract" => ReceiptConfig::Local,
            "claude" => ReceiptConfig::Claude {
                api_key: get("ANTHROPIC_API_KEY").context("ARTHA_RECEIPT_PARSER=claude needs ANTHROPIC_API_KEY")?,
                model: get("ARTHA_RECEIPT_MODEL").unwrap_or_else(|| "claude-haiku-5-5".into()),
                base_url: get("ANTHROPIC_BASE_URL").unwrap_or_else(|| "https://api.anthropic.com".into()).trim_end_matches('/').into(),
            },
            other => bail!("ARTHA_RECEIPT_PARSER must be local or claude, got '{other}'"),
        };

        let backup_hour = parse_num(get("ARTHA_BACKUP_HOUR"), 3, "ARTHA_BACKUP_HOUR")?;
        if backup_hour > 23 {
            bail!("ARTHA_BACKUP_HOUR must be 0-23");
        }

        Ok(Config {
            bind: get("ARTHA_BIND").unwrap_or_else(|| "0.0.0.0:8080".into()),
            db_path: get("ARTHA_DB_PATH").unwrap_or_else(|| "data/arthasastr.db".into()).into(),
            db_key,
            public_url,
            notify_link_base,
            timezone,
            sync_hours,
            plaid,
            ntfy,
            splitwise,
            receipts,
            backup_dir: get("ARTHA_BACKUP_DIR").map(PathBuf::from),
            backup_hour,
            backup_keep: parse_num(get("ARTHA_BACKUP_KEEP"), 14, "ARTHA_BACKUP_KEEP")? as usize,
            failure_alert_after: parse_num(get("ARTHA_FAILURE_ALERT_AFTER"), 3, "ARTHA_FAILURE_ALERT_AFTER")?.max(1),
            history_poll_secs: parse_num(get("ARTHA_HISTORY_POLL_SECS"), 300, "ARTHA_HISTORY_POLL_SECS")?.max(1) as u64,
        })
    }

    pub fn secure_cookies(&self) -> bool {
        self.public_url.starts_with("https://")
    }
}

fn parse_num(v: Option<String>, default: u32, name: &str) -> Result<u32> {
    match v {
        None => Ok(default),
        Some(s) => s.trim().parse().with_context(|| format!("{name} must be a whole number")),
    }
}

fn parse_hours(s: &str) -> Result<Vec<u32>> {
    let mut hours = Vec::new();
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let h: u32 = part.parse().with_context(|| format!("ARTHA_SYNC_HOURS: '{part}' is not an hour"))?;
        if h > 23 {
            bail!("ARTHA_SYNC_HOURS: {h} is not between 0 and 23");
        }
        hours.push(h);
    }
    hours.sort_unstable();
    hours.dedup();
    if hours.is_empty() {
        bail!("ARTHA_SYNC_HOURS must list at least one hour");
    }
    Ok(hours)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(pairs: &[(&str, &str)]) -> Result<Config> {
        let m: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Config::from_lookup(|k| m.get(k).cloned())
    }

    #[test]
    fn defaults() {
        let c = cfg(&[("ARTHA_DB_KEY", "0123456789abcdef")]).unwrap();
        assert_eq!(c.sync_hours, vec![0, 4, 8, 12, 16, 20]);
        assert_eq!(c.timezone, chrono_tz::America::Chicago);
        assert!(c.plaid.is_none());
        assert!(c.ntfy.is_none());
        assert!(c.splitwise.is_none());
        assert_eq!(c.receipts, ReceiptConfig::Local);
        assert!(!c.secure_cookies());
        assert_eq!(c.notify_link_base, "http://localhost:8080");
        let app = cfg(&[("ARTHA_DB_KEY", "0123456789abcdef"), ("ARTHA_NOTIFY_OPENS", "app")]).unwrap();
        assert_eq!(app.notify_link_base, "arthasastra://open");
        assert!(cfg(&[("ARTHA_DB_KEY", "0123456789abcdef"), ("ARTHA_NOTIFY_OPENS", "both")]).is_err());
    }

    #[test]
    fn rejects_short_key_and_bad_values() {
        assert!(cfg(&[("ARTHA_DB_KEY", "short")]).is_err());
        assert!(cfg(&[]).is_err());
        let k = ("ARTHA_DB_KEY", "0123456789abcdef");
        assert!(cfg(&[k, ("ARTHA_SYNC_HOURS", "1,25")]).is_err());
        assert!(cfg(&[k, ("ARTHA_TIMEZONE", "Mars/Olympus")]).is_err());
        assert!(cfg(&[k, ("PLAID_CLIENT_ID", "x")]).is_err());
        assert!(cfg(&[k, ("PLAID_CLIENT_ID", "x"), ("PLAID_SECRET", "y"), ("PLAID_ENV", "development")]).is_err());
        assert!(cfg(&[k, ("ARTHA_PUBLIC_URL", "pi.local")]).is_err());
        assert!(cfg(&[k, ("ARTHA_RECEIPT_PARSER", "claude")]).is_err(), "needs a key");
        assert!(cfg(&[k, ("ARTHA_RECEIPT_PARSER", "gpt")]).is_err());
        let c = cfg(&[k, ("ARTHA_RECEIPT_PARSER", "claude"), ("ANTHROPIC_API_KEY", "sk")]).unwrap();
        assert!(matches!(c.receipts, ReceiptConfig::Claude { ref model, .. } if model == "claude-haiku-5-5"));
        let c = cfg(&[k, ("SPLITWISE_API_KEY", " key ")]).unwrap();
        assert_eq!(c.splitwise.unwrap().api_key, "key");
    }

    #[test]
    fn plaid_and_ntfy() {
        let c = cfg(&[
            ("ARTHA_DB_KEY", "0123456789abcdef"),
            ("PLAID_CLIENT_ID", "id"),
            ("PLAID_SECRET", "sec"),
            ("PLAID_ENV", "production"),
            ("NTFY_TOPIC", "money"),
            ("ARTHA_PUBLIC_URL", "https://pi.tail1234.ts.net/"),
            ("ARTHA_SYNC_HOURS", "20, 8,8"),
        ])
        .unwrap();
        let p = c.plaid.clone().unwrap();
        assert_eq!(p.env, PlaidEnv::Production);
        assert_eq!(p.base_url, "https://production.plaid.com");
        assert_eq!(c.ntfy.as_ref().unwrap().url, "http://ntfy");
        assert_eq!(c.public_url, "https://pi.tail1234.ts.net");
        assert_eq!(c.sync_hours, vec![8, 20]);
        assert!(c.secure_cookies());
    }
}

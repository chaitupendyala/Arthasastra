//! Push notifications through ntfy (self-hosted or ntfy.sh). One publish
//! reaches every device subscribed to the topic: phone, tablet, desktop.

use std::time::Duration;

use serde_json::json;

use crate::config::NtfyConfig;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Push {
    pub title: String,
    pub message: String,
    /// Opened when the notification is tapped.
    pub click: Option<String>,
    /// ntfy priority 1 (min) to 5 (max).
    pub priority: u8,
    pub tags: Vec<&'static str>,
}

#[derive(Clone)]
pub struct Notifier {
    cfg: Option<NtfyConfig>,
    http: reqwest::Client,
}

impl Notifier {
    pub fn new(cfg: Option<NtfyConfig>) -> Self {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(20)).build().expect("building HTTP client");
        Notifier { cfg, http }
    }

    pub fn enabled(&self) -> bool {
        self.cfg.is_some()
    }

    /// Ok(true) = delivered to ntfy, Ok(false) = notifications not configured.
    pub async fn send(&self, push: &Push) -> Result<bool, String> {
        let Some(cfg) = &self.cfg else { return Ok(false) };
        // JSON publishing keeps UTF-8 titles intact (headers would not).
        let mut body = json!({
            "topic": cfg.topic,
            "title": push.title,
            "message": push.message,
            "priority": push.priority,
            "tags": push.tags,
        });
        if let Some(click) = &push.click {
            body["click"] = json!(click);
        }
        let mut req = self.http.post(&cfg.url).json(&body);
        if let Some(token) = &cfg.token {
            req = req.bearer_auth(token);
        }
        let resp = req.send().await.map_err(|e| format!("could not reach ntfy at {}: {e}", cfg.url))?;
        if resp.status().is_success() {
            Ok(true)
        } else {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            Err(format!("ntfy returned {status}: {}", text.chars().take(200).collect::<String>()))
        }
    }
}

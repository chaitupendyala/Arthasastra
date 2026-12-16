#![allow(clippy::type_complexity)]
pub mod auth;
pub mod backup;
pub mod budgets;
pub mod categorize;
pub mod config;
pub mod db;
pub mod money;
pub mod notify;
pub mod plaid;
pub mod receipts;
pub mod recurring;
pub mod reports;
pub mod scheduler;
pub mod split;
pub mod splitwise;
pub mod sync;
pub mod web;

use std::sync::Arc;

use chrono::{DateTime, NaiveDate, Utc};

pub use config::Config;
pub use db::Db;

/// Injectable clock so tests can pin "now".
pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub db: Db,
    pub plaid: Option<Arc<plaid::PlaidClient>>,
    pub notifier: notify::Notifier,
    pub splitwise: Option<Arc<splitwise::Splitwise>>,
    /// Held for the whole of a sync run so manual and scheduled runs never overlap.
    pub sync_lock: Arc<tokio::sync::Mutex<()>>,
    pub throttle: Arc<auth::LoginThrottle>,
    pub clock: Clock,
}

impl AppState {
    pub fn new(cfg: Config, db: Db) -> Self {
        let plaid = cfg.plaid.clone().map(|p| Arc::new(plaid::PlaidClient::new(p)));
        let notifier = notify::Notifier::new(cfg.ntfy.clone());
        let splitwise = cfg.splitwise.clone().map(|s| Arc::new(splitwise::Splitwise::new(s)));
        AppState {
            cfg: Arc::new(cfg),
            db,
            plaid,
            notifier,
            splitwise,
            sync_lock: Arc::new(tokio::sync::Mutex::new(())),
            throttle: Arc::new(auth::LoginThrottle::default()),
            clock: Arc::new(Utc::now),
        }
    }

    pub fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    /// Today's date in the configured time zone.
    pub fn today(&self) -> NaiveDate {
        self.now().with_timezone(&self.cfg.timezone).date_naive()
    }
}

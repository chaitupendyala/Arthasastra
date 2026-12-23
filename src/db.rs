//! Encrypted SQLite (SQLCipher) behind one mutex. A single user generates
//! very little concurrent load, so one connection is plenty and keeps every
//! write strictly ordered.

use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Context, Result};
use rusqlite::Connection;

const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/001_init.sql"),
    include_str!("../migrations/002_history_catch_up.sql"),
    include_str!("../migrations/003_budgets.sql"),
    include_str!("../migrations/004_splits.sql"),
    include_str!("../migrations/005_people.sql"),
    include_str!("../migrations/006_net_worth_history.sql"),
];

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

impl Db {
    pub fn open(path: &Path, key: &str) -> Result<Db> {
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
            }
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        Self::init(conn, key, true)
    }

    pub fn open_in_memory() -> Result<Db> {
        Self::init(Connection::open_in_memory()?, "test-key-0123456789", false)
    }

    fn init(conn: Connection, key: &str, wal: bool) -> Result<Db> {
        apply_key(&conn, key)?;
        if wal {
            conn.pragma_update(None, "journal_mode", "WAL")?;
        }
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        let mut conn = conn;
        migrate(&mut conn)?;
        Ok(Db { conn: Arc::new(Mutex::new(conn)) })
    }

    /// Run blocking database work off the async runtime.
    pub async fn call<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let mut guard = conn.lock().unwrap_or_else(|e| e.into_inner());
            f(&mut guard)
        })
        .await
        .map_err(|e| anyhow!("database task panicked: {e}"))?
    }

    /// Synchronous access for startup code and tests.
    pub fn with<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut guard)
    }
}

/// Set the SQLCipher key and prove it decrypts the file.
pub fn apply_key(conn: &Connection, key: &str) -> Result<()> {
    conn.pragma_update(None, "key", key)?;
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))
        .map_err(|_| anyhow!("cannot read the database: wrong ARTHA_DB_KEY, or the file is not an Arthaśāstṛ database"))?;
    Ok(())
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let current: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    for (i, sql) in MIGRATIONS.iter().enumerate() {
        let version = i as i64 + 1;
        if version <= current {
            continue;
        }
        let tx = conn.transaction()?;
        tx.execute_batch(sql).with_context(|| format!("migration {version}"))?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
        tracing::info!(version, "applied migration");
    }
    Ok(())
}

pub fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_and_seeds() {
        let db = Db::open_in_memory().unwrap();
        let n: i64 = db.with(|c| Ok(c.query_row("SELECT count(*) FROM categories", [], |r| r.get(0))?)).unwrap();
        assert!(n >= 19);
        let unmapped: i64 = db
            .with(|c| Ok(c.query_row("SELECT count(*) FROM category_map WHERE category_id IS NULL", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(unmapped, 0);
    }

    #[test]
    fn file_is_encrypted_and_wrong_key_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        {
            let db = Db::open(&path, "correct horse battery").unwrap();
            db.with(|c| {
                c.execute("INSERT INTO settings (key, value) VALUES ('probe', 'SECRET-MARKER')", [])?;
                Ok(())
            })
            .unwrap();
        }
        let raw = std::fs::read(&path).unwrap();
        assert!(!raw.windows(13).any(|w| w == b"SECRET-MARKER"), "plaintext found in database file");
        assert!(!raw.starts_with(b"SQLite format 3"));
        assert!(Db::open(&path, "wrong key entirely!").is_err());
        let db = Db::open(&path, "correct horse battery").unwrap();
        let v: String = db.with(|c| Ok(c.query_row("SELECT value FROM settings WHERE key='probe'", [], |r| r.get(0))?)).unwrap();
        assert_eq!(v, "SECRET-MARKER");
    }
}

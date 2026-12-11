//! Nightly encrypted backup: an online copy of the database, re-opened and
//! integrity-checked before it counts, with old copies rotated out.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use rusqlite::backup::Backup;
use rusqlite::Connection;

use crate::db::{apply_key, Db};

const PREFIX: &str = "arthasastr-";
const SUFFIX: &str = ".db";

pub fn backup_now(db: &Db, dir: &Path, key: &str, keep: usize) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let final_path = dir.join(format!("{PREFIX}{stamp}{SUFFIX}"));
    let tmp_path = dir.join(format!(".{PREFIX}{stamp}{SUFFIX}.partial"));
    let _ = std::fs::remove_file(&tmp_path);

    let source_counts = db.with(|src| {
        let mut dst = Connection::open(&tmp_path)?;
        dst.pragma_update(None, "key", key)?;
        {
            let b = Backup::new(src, &mut dst)?;
            b.run_to_completion(256, std::time::Duration::from_millis(5), None)?;
        }
        counts(src)
    })?;

    verify(&tmp_path, key, source_counts)?;
    std::fs::rename(&tmp_path, &final_path)?;
    rotate(dir, keep)?;
    Ok(final_path)
}

fn counts(c: &Connection) -> Result<(i64, i64)> {
    let t = c.query_row("SELECT count(*) FROM transactions", [], |r| r.get(0))?;
    let a = c.query_row("SELECT count(*) FROM accounts", [], |r| r.get(0))?;
    Ok((t, a))
}

/// Open a backup with the key and prove it is complete and consistent.
pub fn verify(path: &Path, key: &str, expected: (i64, i64)) -> Result<()> {
    let c = Connection::open(path)?;
    apply_key(&c, key).context("backup cannot be decrypted with the current key")?;
    let integrity: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if integrity != "ok" {
        bail!("backup integrity check failed: {integrity}");
    }
    let got = counts(&c)?;
    if got != expected {
        bail!("backup row counts {got:?} differ from the live database {expected:?}");
    }
    Ok(())
}

fn rotate(dir: &Path, keep: usize) -> Result<()> {
    let mut backups: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(PREFIX) && n.ends_with(SUFFIX))
        })
        .collect();
    backups.sort();
    let excess = backups.len().saturating_sub(keep.max(1));
    for old in backups.into_iter().take(excess) {
        std::fs::remove_file(&old).with_context(|| format!("removing {}", old.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_is_encrypted_verified_and_rotated() {
        let dir = tempfile::tempdir().unwrap();
        let key = "backup test key 1234";
        let db = Db::open(&dir.path().join("live.db"), key).unwrap();
        db.with(|c| {
            c.execute("INSERT INTO accounts (name, type, is_manual, current_cents) VALUES ('Cash', 'depository', 1, 5000)", [])?;
            Ok(())
        })
        .unwrap();
        let bdir = dir.path().join("backups");
        let p = backup_now(&db, &bdir, key, 2).unwrap();
        let raw = std::fs::read(&p).unwrap();
        assert!(!raw.starts_with(b"SQLite format 3"), "backup must be encrypted");

        // Restore: copy the backup into place and open it as the live database.
        let restored_path = dir.path().join("restored.db");
        std::fs::copy(&p, &restored_path).unwrap();
        let restored = Db::open(&restored_path, key).unwrap();
        let n: i64 = restored.with(|c| Ok(c.query_row("SELECT count(*) FROM accounts", [], |r| r.get(0))?)).unwrap();
        assert_eq!(n, 1);
        let version = |d: &Db| -> i64 { d.with(|c| Ok(c.pragma_query_value(None, "user_version", |r| r.get(0))?)).unwrap() };
        assert_eq!(version(&restored), version(&db), "schema version survives the backup");
        assert!(Db::open(&restored_path, "some other key 12345").is_err());

        // Rotation keeps the newest two.
        for _ in 0..3 {
            std::thread::sleep(std::time::Duration::from_millis(1100));
            backup_now(&db, &bdir, key, 2).unwrap();
        }
        let left = std::fs::read_dir(&bdir).unwrap().count();
        assert_eq!(left, 2);
    }
}

//! Background jobs: syncs at fixed local hours, and the nightly backup.

use chrono::{DateTime, Duration, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;

use crate::AppState;

/// The first configured local hour strictly after `now`, as a UTC instant.
/// Hours that do not exist on a DST-change day move to the next real time.
pub fn next_slot(now: DateTime<Utc>, tz: Tz, hours: &[u32]) -> DateTime<Utc> {
    let local_today = now.with_timezone(&tz).date_naive();
    for day_offset in 0..3 {
        let date = local_today + Duration::days(day_offset);
        for &h in hours {
            let naive = date.and_time(NaiveTime::from_hms_opt(h, 0, 0).expect("hour validated in config"));
            let instant = tz
                .from_local_datetime(&naive)
                .earliest()
                .or_else(|| tz.from_local_datetime(&(naive + Duration::hours(1))).earliest());
            if let Some(t) = instant {
                let t = t.with_timezone(&Utc);
                if t > now {
                    return t;
                }
            }
        }
    }
    now + Duration::hours(24)
}

async fn sleep_until(target: DateTime<Utc>) {
    // Sleep in chunks so a suspended/resumed Pi or a clock correction is
    // noticed within a minute instead of oversleeping.
    loop {
        let now = Utc::now();
        if now >= target {
            return;
        }
        let wait = (target - now).to_std().unwrap_or_default().min(std::time::Duration::from_secs(60));
        tokio::time::sleep(wait).await;
    }
}

pub fn spawn(state: AppState) {
    // Syncs save the day's net worth too; this covers manual accounts and
    // days without a sync.
    let nw_state = state.clone();
    tokio::spawn(async move {
        loop {
            let today = nw_state.today();
            if let Err(e) = nw_state.db.call(move |c| crate::trends::record_net_worth(c, today)).await {
                tracing::error!("saving net worth failed: {e:#}");
            }
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        }
    });

    let sync_state = state.clone();
    tokio::spawn(async move {
        if sync_state.plaid.is_none() {
            tracing::warn!("Plaid is not configured; scheduled sync is off");
            return;
        }
        crate::sync::resume_catch_ups(&sync_state).await;
        // Catch up after a reboot or outage that skipped a scheduled run.
        let last_ok: Option<String> = sync_state
            .db
            .call(|c| Ok(c.query_row("SELECT MAX(finished_at) FROM sync_runs WHERE status IN ('ok', 'partial')", [], |r| r.get(0))?))
            .await
            .unwrap_or(None);
        let stale = last_ok
            .and_then(|t| DateTime::parse_from_rfc3339(&t).ok())
            .is_none_or(|t| Utc::now() - t.with_timezone(&Utc) > Duration::hours(6));
        if stale {
            tokio::time::sleep(std::time::Duration::from_secs(20)).await;
            tracing::info!("last successful sync is over 6 hours old; catching up");
            if let Err(e) = crate::sync::run(&sync_state, "catch-up").await {
                tracing::error!("catch-up sync failed: {e:#}");
            }
        }
        loop {
            let next = next_slot(Utc::now(), sync_state.cfg.timezone, &sync_state.cfg.sync_hours);
            tracing::info!(next = %next.with_timezone(&sync_state.cfg.timezone), "next scheduled sync");
            sleep_until(next).await;
            if let Err(e) = crate::sync::run(&sync_state, "schedule").await {
                tracing::error!("scheduled sync failed: {e:#}");
            }
        }
    });

    if let Some(dir) = state.cfg.backup_dir.clone() {
        tokio::spawn(async move {
            loop {
                let next = next_slot(Utc::now(), state.cfg.timezone, &[state.cfg.backup_hour]);
                sleep_until(next).await;
                let (db, key, keep, dir) = (state.db.clone(), state.cfg.db_key.clone(), state.cfg.backup_keep, dir.clone());
                let result = tokio::task::spawn_blocking(move || crate::backup::backup_now(&db, &dir, &key, keep)).await;
                match result {
                    Ok(Ok(path)) => tracing::info!(path = %path.display(), "backup written and verified"),
                    Ok(Err(e)) => backup_failed(&state, format!("{e:#}")).await,
                    Err(e) => backup_failed(&state, e.to_string()).await,
                }
            }
        });
    }
}

async fn backup_failed(state: &AppState, err: String) {
    tracing::error!("backup failed: {err}");
    let push = crate::notify::Push {
        title: "Nightly backup failed".into(),
        message: err,
        click: None,
        priority: 4,
        tags: vec!["floppy_disk"],
    };
    let _ = state.notifier.send(&push).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::America::Chicago;

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn picks_next_local_slot() {
        let hours = [0, 4, 8, 12, 16, 20];
        // 09:30 CST (UTC-6) -> 12:00 CST = 18:00 UTC
        assert_eq!(next_slot(utc("2026-11-12T15:30:00Z"), Chicago, &hours), utc("2026-11-12T18:00:00Z"));
        // exactly on a slot -> the following one
        assert_eq!(next_slot(utc("2026-11-12T18:00:00Z"), Chicago, &hours), utc("2026-11-12T22:00:00Z"));
        // 21:00 CST -> midnight CST next day = 06:00 UTC
        assert_eq!(next_slot(utc("2026-11-13T03:00:00Z"), Chicago, &hours), utc("2026-11-13T06:00:00Z"));
    }

    #[test]
    fn six_runs_per_local_day() {
        let hours = [0, 4, 8, 12, 16, 20];
        let mut t = utc("2026-11-12T06:00:00Z"); // local midnight
        let mut n = 0;
        while t < utc("2026-11-13T06:00:00Z") {
            n += 1;
            t = next_slot(t, Chicago, &hours);
        }
        assert_eq!(n, 6);
    }

    #[test]
    fn survives_dst_gap() {
        // 2027-03-14 02:00 does not exist in Chicago; it becomes 03:00 CDT = 08:00 UTC.
        assert_eq!(next_slot(utc("2027-03-14T07:00:00Z"), Chicago, &[2]), utc("2027-03-14T08:00:00Z"));
    }
}

use anyhow::{Context, Result};
use tracing_subscriber::EnvFilter;

use arthasastr::{scheduler, web, AppState, Config, Db};

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,arthasastr=info")))
        .init();

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version") {
        println!("arthasastr {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let cfg = Config::from_env()?;
    let db = Db::open(&cfg.db_path, &cfg.db_key)?;
    tracing::info!(db = %cfg.db_path.display(), plaid = cfg.plaid.is_some(), push = cfg.ntfy.is_some(), "starting");

    // `arthasastr backup` writes one verified backup and exits (for testing restores).
    if args.get(1).map(String::as_str) == Some("backup") {
        let dir = cfg.backup_dir.clone().context("set ARTHA_BACKUP_DIR")?;
        let path = arthasastr::backup::backup_now(&db, &dir, &cfg.db_key, cfg.backup_keep)?;
        println!("backup written and verified: {}", path.display());
        return Ok(());
    }

    // `arthasastr sandbox-link` links Plaid's test bank without the browser
    // and runs one sync: a quick way to prove the keys and network work.
    if args.get(1).map(String::as_str) == Some("sandbox-link") {
        let state = AppState::new(cfg, db);
        let plaid = state.plaid.clone().context("set PLAID_CLIENT_ID and PLAID_SECRET")?;
        anyhow::ensure!(plaid.is_sandbox(), "sandbox-link only works with PLAID_ENV=sandbox");
        let public = plaid.sandbox_public_token("ins_109508").await.map_err(|e| anyhow::anyhow!(e.user_message()))?;
        let item = arthasastr::sync::register_item(&state, &public, "First Platypus Bank (sandbox)").await?;
        println!("linked sandbox item {item}; syncing (Plaid can take a minute to prepare test data)…");
        for attempt in 1..=6 {
            let r = arthasastr::sync::run(&state, "manual").await?;
            println!("sync {attempt}: status {:?}, {} added, errors {:?}", r.status, r.added, r.errors);
            if r.added > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        }
        return Ok(());
    }

    let bind = cfg.bind.clone();
    let state = AppState::new(cfg, db);
    scheduler::spawn(state.clone());

    let listener = tokio::net::TcpListener::bind(&bind).await.with_context(|| format!("binding {bind}"))?;
    tracing::info!("listening on http://{bind}");
    axum::serve(listener, web::router(state))
        .with_graceful_shutdown(async {
            let ctrl_c = tokio::signal::ctrl_c();
            #[cfg(unix)]
            {
                let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal handler");
                tokio::select! { _ = ctrl_c => {}, _ = term.recv() => {} }
            }
            #[cfg(not(unix))]
            {
                let _ = ctrl_c.await;
            }
            tracing::info!("shutting down");
        })
        .await?;
    Ok(())
}

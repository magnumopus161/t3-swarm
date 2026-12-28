use std::time::Duration;

use t3_swarm_core::{config::configured_port, generate_auth_token, now_rfc3339, DaemonDiscovery, RuntimePaths, SwarmDb};
use t3_swarm_server::run_server;
use tokio_util::sync::CancellationToken;

use crate::daemon::{ensure_daemon, is_daemon_healthy, read_discovery, remove_discovery_if_owner, try_acquire_daemon_lock, write_discovery_atomic};

pub async fn cmd_serve(
    paths: &RuntimePaths,
    port_override: Option<u16>,
    daemon_mode: bool,
    no_idle_exit: bool,
) -> Result<(), String> {
    paths.ensure_dir().map_err(|e| e.to_string())?;
    let Some(_lock_guard) = try_acquire_daemon_lock(paths).map_err(|e| e.to_string())? else {
        if let Some(disc) = read_discovery(paths) {
            if is_daemon_healthy(disc.port).await {
                tracing::info!(port = disc.port, pid = disc.pid, "t3-swarm daemon already running");
                return Ok(());
            }
        }
        return Err("another t3-swarm daemon holds daemon.lock".into());
    };

    let db = SwarmDb::open(&paths.db_path).map_err(|e| e.to_string())?;
    let auth_token = generate_auth_token();
    let idle_timeout_secs = if no_idle_exit {
        0
    } else if daemon_mode {
        std::env::var("T3_SWARM_IDLE_TIMEOUT_SECS")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(1800)
    } else {
        0
    };
    let port = port_override.unwrap_or_else(configured_port);
    let shutdown = CancellationToken::new();

    // Forward Ctrl+C to graceful shutdown token
    let shutdown_sig = shutdown.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        shutdown_sig.cancel();
    });

    let pid = std::process::id();
    let paths_disc = paths.clone();
    let token_disc = auth_token.clone();

    let result = run_server(db, port, auth_token, idle_timeout_secs, shutdown, move |actual_port| {
        let disc = DaemonDiscovery {
            pid,
            port: actual_port,
            token: token_disc,
            started_at: now_rfc3339(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        };
        if let Err(e) = write_discovery_atomic(&paths_disc, &disc) {
            tracing::error!(error = %e, "failed to write daemon.json");
        }
        tracing::info!(port = actual_port, pid = pid, home = %paths_disc.home.display(), "t3-swarm daemon listening");
    })
    .await
    .map_err(|e| e.to_string());

    remove_discovery_if_owner(paths, pid);
    result
}

pub async fn cmd_status(paths: &RuntimePaths) -> Result<(), String> {
    let Some(disc) = read_discovery(paths) else {
        println!("{}", serde_json::json!({ "running": false, "home": paths.home }));
        return Ok(());
    };
    let healthy = is_daemon_healthy(disc.port).await;
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "running": healthy,
            "pid": disc.pid,
            "port": disc.port,
            "url": format!("http://127.0.0.1:{}/", disc.port),
            "version": disc.version,
            "started_at": disc.started_at,
            "home": paths.home,
        }))
        .unwrap()
    );
    Ok(())
}

pub async fn cmd_open(paths: &RuntimePaths, swarm_id: Option<String>, print_only: bool) -> Result<(), String> {
    let disc = ensure_daemon(paths).await?;
    let url = match swarm_id {
        Some(sid) => format!("http://127.0.0.1:{}/swarm/{sid}", disc.port),
        None => format!("http://127.0.0.1:{}/", disc.port),
    };
    println!("{url}");
    if !print_only {
        #[cfg(windows)]
        let _ = std::process::Command::new("cmd").args(["/C", "start", "", &url]).spawn();
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("open").arg(&url).spawn();
        #[cfg(all(unix, not(target_os = "macos")))]
        let _ = std::process::Command::new("xdg-open").arg(&url).spawn();
    }
    Ok(())
}

pub async fn cmd_stop(paths: &RuntimePaths) -> Result<(), String> {
    let Some(disc) = read_discovery(paths) else {
        println!("t3-swarm daemon is not running.");
        return Ok(());
    };
    if !is_daemon_healthy(disc.port).await {
        remove_discovery_if_owner(paths, disc.pid);
        println!("Removed stale daemon.json.");
        return Ok(());
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!("http://127.0.0.1:{}/_internal/shutdown", disc.port);
    let resp = client
        .post(&url)
        .header("Authorization", format!("Bearer {}", disc.token))
        .send()
        .await
        .map_err(|e| format!("failed to send shutdown request: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("shutdown returned HTTP {}", resp.status()));
    }
    for _ in 0..30 {
        if !is_daemon_healthy(disc.port).await {
            println!("t3-swarm daemon stopped cleanly.");
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err("daemon did not exit within timeout".into())
}

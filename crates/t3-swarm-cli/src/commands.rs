use std::path::PathBuf;
use std::time::Duration;

use t3_swarm_core::{config::configured_port, generate_auth_token, now_rfc3339, repo, DaemonDiscovery, RuntimePaths, SwarmDb};
use t3_swarm_server::run_server;
use tokio_util::sync::CancellationToken;

use crate::daemon::{ensure_daemon, is_daemon_healthy, read_discovery, remove_discovery_if_owner, try_acquire_daemon_lock, write_discovery_atomic};

pub const EMBEDDED_SKILL_MD: &str = include_str!("../../../skill/SKILL.md");

fn default_skill_dirs() -> Vec<(&'static str, PathBuf)> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    vec![
        ("claude", home.join(".claude").join("skills")),
        ("codex", home.join(".codex").join("skills")),
        ("agents", home.join(".agents").join("skills")),
    ]
}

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

pub fn install_skill_to_dirs(
    dirs: &[PathBuf],
    force: bool,
) -> Result<Vec<serde_json::Value>, String> {
    let mut results = Vec::with_capacity(dirs.len());
    for base in dirs {
        let skill_dir = base.join("t3-swarm");
        let target = skill_dir.join("SKILL.md");
        let status = if target.exists() {
            let existing = std::fs::read_to_string(&target).unwrap_or_default();
            if existing == EMBEDDED_SKILL_MD {
                "already_up_to_date"
            } else if force {
                std::fs::write(&target, EMBEDDED_SKILL_MD)
                    .map_err(|e| format!("failed to write {}: {e}", target.display()))?;
                "updated"
            } else {
                "skipped_existing"
            }
        } else {
            std::fs::create_dir_all(&skill_dir)
                .map_err(|e| format!("failed to create {}: {e}", skill_dir.display()))?;
            std::fs::write(&target, EMBEDDED_SKILL_MD)
                .map_err(|e| format!("failed to write {}: {e}", target.display()))?;
            "installed"
        };
        results.push(serde_json::json!({
            "path": target,
            "status": status,
            "bytes": EMBEDDED_SKILL_MD.len(),
        }));
    }
    Ok(results)
}

pub fn cmd_install_skill(dir: Option<PathBuf>, force: bool) -> Result<(), String> {
    let targets: Vec<PathBuf> = match dir {
        Some(custom) => vec![custom],
        None => default_skill_dirs().into_iter().map(|(_, p)| p).collect(),
    };
    if targets.is_empty() {
        return Err("could not determine user home directory for skill installation".into());
    }
    let installed = install_skill_to_dirs(&targets, force)?;
    let binary_path = std::env::current_exe().ok();
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "ok": true,
            "binary_path": binary_path,
            "installed": installed,
            "mcp_hint": {
                "name": "t3-swarm",
                "command": binary_path,
                "args": ["mcp"],
            },
        }))
        .unwrap()
    );
    Ok(())
}

pub fn collect_doctor_report(
    paths: &RuntimePaths,
    daemon_running: bool,
    daemon_port: Option<u16>,
    daemon_pid: Option<u32>,
    skill_dirs: &[(&str, PathBuf)],
) -> serde_json::Value {
    let db_exists = paths.db_path.exists();
    let mut db_readable = false;
    let mut db_wal_mode: Option<String> = None;
    let mut swarm_count: Option<usize> = None;
    if db_exists {
        if let Ok(db) = SwarmDb::open(&paths.db_path) {
            if let Ok(mode) = db.journal_mode() {
                db_wal_mode = Some(mode);
            }
            if let Ok(swarms) = repo::list_swarms(&db, None) {
                db_readable = true;
                swarm_count = Some(swarms.len());
            }
        }
    }

    let wake_mode = std::env::var("T3_SWARM_WAKE_MODE")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "coordinator".to_string());
    let has_env = |key: &str| {
        std::env::var(key)
            .ok()
            .is_some_and(|v| !v.trim().is_empty())
    };

    let skills: Vec<serde_json::Value> = skill_dirs
        .iter()
        .map(|(provider, base)| {
            let path = base.join("t3-swarm").join("SKILL.md");
            let installed = path.exists();
            let up_to_date = if installed {
                std::fs::read_to_string(&path)
                    .map(|content| content == EMBEDDED_SKILL_MD)
                    .unwrap_or(false)
            } else {
                false
            };
            serde_json::json!({
                "provider": provider,
                "path": path,
                "installed": installed,
                "up_to_date": up_to_date,
            })
        })
        .collect();

    serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "binary_path": std::env::current_exe().ok(),
        "home": paths.home,
        "daemon_running": daemon_running,
        "daemon_port": daemon_port,
        "daemon_pid": daemon_pid,
        "db_exists": db_exists,
        "db_readable": db_readable,
        "db_wal_mode": db_wal_mode,
        "swarm_count": swarm_count,
        "wake_mode": wake_mode,
        "wake_rpc_url_set": has_env("T3_SWARM_WAKE_RPC_URL"),
        "wake_rpc_token_set": has_env("T3_SWARM_WAKE_RPC_TOKEN"),
        "acp_mcp_call_set": has_env("T3_ACP_MCP_CALL"),
        "acp_mcp_node_set": has_env("T3_ACP_MCP_NODE"),
        "skills": skills,
    })
}

pub async fn cmd_doctor(paths: &RuntimePaths) -> Result<(), String> {
    let (running, port, pid) = match read_discovery(paths) {
        Some(disc) => (
            is_daemon_healthy(disc.port).await,
            Some(disc.port),
            Some(disc.pid),
        ),
        None => (false, None, None),
    };
    let skill_dirs = default_skill_dirs();
    let report = collect_doctor_report(paths, running, port, pid, &skill_dirs);
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_skill_and_doctor_report_work_on_temp_dirs() {
        let root = std::env::temp_dir().join(format!(
            "t3-swarm-cli-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let home = root.join("home");
        let skills_root = root.join("skills");
        let paths = RuntimePaths::from_home(home.clone());
        paths.ensure_dir().unwrap();
        let _db = SwarmDb::open(&paths.db_path).unwrap();

        let installed = install_skill_to_dirs(&[skills_root.clone()], false).unwrap();
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0]["status"], "installed");
        let skill_file = skills_root.join("t3-swarm").join("SKILL.md");
        assert_eq!(std::fs::read_to_string(&skill_file).unwrap(), EMBEDDED_SKILL_MD);

        // Re-running without force detects already up to date
        let second = install_skill_to_dirs(&[skills_root.clone()], false).unwrap();
        assert_eq!(second[0]["status"], "already_up_to_date");

        // Doctor reports DB readable in WAL mode and skill installed & up to date
        let report = collect_doctor_report(
            &paths,
            true,
            Some(4731),
            Some(1234),
            &[("test", skills_root.clone())],
        );
        assert_eq!(report["daemon_running"], true);
        assert_eq!(report["daemon_port"], 4731);
        assert_eq!(report["db_exists"], true);
        assert_eq!(report["db_readable"], true);
        assert_eq!(report["db_wal_mode"].as_str(), Some("wal"));
        assert_eq!(report["swarm_count"], 0);
        assert_eq!(report["skills"][0]["installed"], true);
        assert_eq!(report["skills"][0]["up_to_date"], true);

        // Overwrite with stale content -> doctor flags up_to_date false; force repairs it
        std::fs::write(&skill_file, "stale").unwrap();
        let stale_report = collect_doctor_report(&paths, false, None, None, &[("test", skills_root.clone())]);
        assert_eq!(stale_report["skills"][0]["installed"], true);
        assert_eq!(stale_report["skills"][0]["up_to_date"], false);

        let updated = install_skill_to_dirs(&[skills_root.clone()], true).unwrap();
        assert_eq!(updated[0]["status"], "updated");
        assert_eq!(std::fs::read_to_string(&skill_file).unwrap(), EMBEDDED_SKILL_MD);

        let _ = std::fs::remove_dir_all(&root);
    }
}

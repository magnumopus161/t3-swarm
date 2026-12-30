use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use t3_swarm_core::{
    config::configured_port,
    generate_auth_token, now_rfc3339, repo, resource_governor,
    skill_harvester, transcript_sync,
    v2_repo::{self, MemoryPutRequest, RecordUsageRequest, UpsertSkillRequest},
    DaemonDiscovery, MemberRole, RuntimePaths, SkillSourceType, SwarmDb, SwarmStatus,
};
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
        if let Some(disc) = read_discovery(paths)
            && is_daemon_healthy(disc.port).await
        {
            tracing::info!(port = disc.port, pid = disc.pid, "t3-swarm daemon already running");
            return Ok(());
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

pub fn detect_wake_effective_mode<F>(lookup: F) -> &'static str
where
    F: Fn(&str) -> Option<String>,
{
    let non_empty = |key: &str| {
        lookup(key)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let has_bridge_transport = non_empty("T3_SWARM_WAKE_RPC_URL").is_some()
        || non_empty("T3_ACP_MCP_CALL").is_some()
        || non_empty("T3_ACP_MCP_NODE").is_some();
    match non_empty("T3_SWARM_WAKE_MODE")
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("coordinator") | Some("mode_a") | Some("off") | Some("disabled") => "mode_a",
        None | Some("auto") | Some("bridge") | Some("mode_b") => {
            if has_bridge_transport {
                "mode_b"
            } else {
                "mode_a"
            }
        }
        Some(_) => "mode_a",
    }
}

fn is_executable_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_binary_in_dirs(
    dirs: &[PathBuf],
    candidates: &[&str],
    extensions: &[String],
) -> bool {
    for dir in dirs {
        for cand in candidates {
            let direct = dir.join(cand);
            if is_executable_file(&direct) {
                return true;
            }
            for ext in extensions {
                let with_ext = dir.join(format!("{cand}{ext}"));
                if is_executable_file(&with_ext) {
                    return true;
                }
            }
        }
    }
    false
}

pub fn detect_pdd_and_math_backends_in_path(
    path_var: Option<&OsStr>,
    pathext_var: Option<&OsStr>,
) -> BTreeMap<&'static str, bool> {
    let dirs: Vec<PathBuf> = path_var
        .map(|p| std::env::split_paths(p).filter(|d| !d.as_os_str().is_empty()).collect())
        .unwrap_or_default();

    #[cfg(windows)]
    let extensions: Vec<String> = pathext_var
        .and_then(|v| v.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(".COM;.EXE;.BAT;.CMD")
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .flat_map(|ext| {
            let lower = ext.to_ascii_lowercase();
            let upper = ext.to_ascii_uppercase();
            if lower == upper {
                vec![lower]
            } else {
                vec![lower, upper]
            }
        })
        .collect();

    #[cfg(not(windows))]
    let extensions: Vec<String> = {
        let _ = pathext_var;
        Vec::new()
    };

    let specs: &[(&'static str, &[&str])] = &[
        ("pdd", &["pdd"]),
        ("verus", &["verus"]),
        ("lean", &["lean"]),
        ("tlc", &["tlc"]),
        ("python", &["python", "python3"]),
        ("ast-grep", &["ast-grep"]),
    ];

    let mut map = BTreeMap::new();
    for (name, cands) in specs {
        map.insert(*name, find_binary_in_dirs(&dirs, cands, &extensions));
    }
    map
}

pub fn detect_pdd_and_math_backends() -> BTreeMap<&'static str, bool> {
    detect_pdd_and_math_backends_in_path(
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("PATHEXT").as_deref(),
    )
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
    if db_exists
        && let Ok(db) = SwarmDb::open(&paths.db_path)
    {
        if let Ok(mode) = db.journal_mode() {
            db_wal_mode = Some(mode);
        }
        if let Ok(swarms) = repo::list_swarms(&db, None) {
            db_readable = true;
            swarm_count = Some(swarms.len());
        }
    }

    let wake_mode = std::env::var("T3_SWARM_WAKE_MODE")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "auto".to_string());
    let wake_effective_mode = detect_wake_effective_mode(|k| std::env::var(k).ok());
    let pdd_and_math_backends = detect_pdd_and_math_backends();
    let host_resources = resource_governor::probe_host_resources_report();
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
        "wake_effective_mode": wake_effective_mode,
        "wake_rpc_url_set": has_env("T3_SWARM_WAKE_RPC_URL"),
        "wake_rpc_token_set": has_env("T3_SWARM_WAKE_RPC_TOKEN"),
        "acp_mcp_call_set": has_env("T3_ACP_MCP_CALL"),
        "acp_mcp_node_set": has_env("T3_ACP_MCP_NODE"),
        "pdd_and_math_backends": pdd_and_math_backends,
        "host_resources": host_resources,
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

fn slug(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(48).collect()
}

pub fn harvest_skills_with_roots(
    paths: &RuntimePaths,
    repo_root: &Path,
    local_skill_roots: &[PathBuf],
    dry_run: bool,
) -> Result<serde_json::Value, String> {
    if !repo_root.exists() {
        return Err(format!("repository path does not exist: {}", repo_root.display()));
    }
    let report = skill_harvester::harvest_repo(repo_root, local_skill_roots);
    let skills_found = report.skills.len();
    let memories_found = report.memories.len();
    let mut skills_upserted = 0usize;
    let mut memories_inserted = 0usize;
    let mut memories_skipped_existing = 0usize;

    if !dry_run {
        paths.ensure_dir().map_err(|e| e.to_string())?;
        let db = SwarmDb::open(&paths.db_path).map_err(|e| e.to_string())?;
        for sk in &report.skills {
            v2_repo::skill_upsert(
                &db,
                &UpsertSkillRequest {
                    skill_id: sk.skill_id.clone(),
                    domain: sk.domain.clone(),
                    title: sk.title.clone(),
                    source_type: sk.source_type,
                    source_uri: sk.source_uri.clone(),
                    content_md: sk.content_md.clone(),
                    tags: sk.tags.clone(),
                    recommended_role: sk.recommended_role.clone(),
                    recommended_model_tier: sk.recommended_model_tier.clone(),
                    installed_path: sk.installed_path.clone(),
                },
            )
            .map_err(|e| e.to_string())?;
            skills_upserted += 1;
        }

        for mem in &report.memories {
            let existing = v2_repo::memory_search(
                &db,
                &mem.title,
                Some(&mem.repo_scope),
                Some(mem.tier),
                20,
            )
            .map_err(|e| e.to_string())?;
            let duplicate = existing.iter().any(|entry| {
                entry.repo_scope == mem.repo_scope
                    && entry.tier == mem.tier
                    && entry.title == mem.title
                    && entry.content == mem.content
            });
            if duplicate {
                memories_skipped_existing += 1;
                continue;
            }
            v2_repo::memory_put(
                &db,
                &MemoryPutRequest {
                    repo_scope: Some(mem.repo_scope.clone()),
                    tier: mem.tier,
                    title: mem.title.clone(),
                    content: mem.content.clone(),
                    tags: mem.tags.clone(),
                    touched_paths: Vec::new(),
                    verified_commit: None,
                    confidence: Some(0.85),
                    source_swarm_id: None,
                },
            )
            .map_err(|e| e.to_string())?;
            memories_inserted += 1;
        }
    }

    Ok(serde_json::json!({
        "ok": true,
        "dry_run": dry_run,
        "repo_root": report.repo_root,
        "skills_found": skills_found,
        "skills_upserted": skills_upserted,
        "memories_found": memories_found,
        "memories_inserted": memories_inserted,
        "memories_skipped_existing": memories_skipped_existing,
        "skills": report.skills,
        "memories": report.memories,
    }))
}

pub fn cmd_harvest_skills(
    paths: &RuntimePaths,
    path: Option<PathBuf>,
    dry_run: bool,
) -> Result<(), String> {
    let repo_root = match path {
        Some(p) => p,
        None => std::env::current_dir().map_err(|e| format!("failed to get cwd: {e}"))?,
    };
    let local_roots: Vec<PathBuf> = default_skill_dirs().into_iter().map(|(_, p)| p).collect();
    let result = harvest_skills_with_roots(paths, &repo_root, &local_roots, dry_run)?;
    println!("{}", serde_json::to_string_pretty(&result).unwrap());
    Ok(())
}

fn default_transcript_dirs() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    vec![
        home.join(".claude").join("projects"),
        home.join(".codex").join("sessions"),
        home.join(".t3").join("userdata").join("providers").join("antigravity"),
        home.join(".gemini").join("antigravity").join("brain"),
    ]
}

pub fn sync_usage_from_paths(
    paths: &RuntimePaths,
    swarm: Option<&str>,
    member: Option<&str>,
    scan_paths: &[PathBuf],
    dry_run: bool,
) -> Result<serde_json::Value, String> {
    let mut raw_turns = Vec::new();
    let mut scanned_roots = Vec::new();
    for target in scan_paths {
        if !target.exists() {
            continue;
        }
        scanned_roots.push(target.to_string_lossy().to_string());
        if target.is_file() {
            raw_turns.extend(transcript_sync::scan_usage_file(target)?);
        } else if target.is_dir() {
            raw_turns.extend(transcript_sync::scan_usage_dir(target, 200));
        }
    }

    let mut seen_refs = HashSet::new();
    let mut turns = Vec::with_capacity(raw_turns.len());
    for turn in raw_turns {
        if seen_refs.insert(turn.turn_ref.clone()) {
            turns.push(turn);
        }
    }

    let total_input: i64 = turns.iter().map(|t| t.input_tokens).sum();
    let total_cache_read: i64 = turns.iter().map(|t| t.cache_read_tokens).sum();
    let total_cache_write: i64 = turns.iter().map(|t| t.cache_write_tokens).sum();
    let total_output: i64 = turns.iter().map(|t| t.output_tokens).sum();
    let total_reasoning: i64 = turns.iter().map(|t| t.reasoning_tokens).sum();

    if dry_run {
        return Ok(serde_json::json!({
            "ok": true,
            "dry_run": true,
            "swarm_id": swarm,
            "member": member,
            "scanned_paths": scanned_roots,
            "turns_scanned": turns.len(),
            "turns_inserted": 0,
            "turns_skipped_duplicate": 0,
            "input_tokens": total_input,
            "cache_read_tokens": total_cache_read,
            "cache_write_tokens": total_cache_write,
            "output_tokens": total_output,
            "reasoning_tokens": total_reasoning,
        }));
    }

    paths.ensure_dir().map_err(|e| e.to_string())?;
    let db = SwarmDb::open(&paths.db_path).map_err(|e| e.to_string())?;

    let swarm_id = if let Some(sid) = swarm.map(str::trim).filter(|s| !s.is_empty()) {
        repo::get_snapshot(&db, sid).map_err(|e| e.to_string())?;
        sid.to_string()
    } else {
        let active = repo::list_swarms(&db, Some(SwarmStatus::Active)).map_err(|e| e.to_string())?;
        if let Some(first) = active.first() {
            first.swarm.swarm_id.clone()
        } else {
            let all = repo::list_swarms(&db, None).map_err(|e| e.to_string())?;
            all.first()
                .map(|s| s.swarm.swarm_id.clone())
                .ok_or_else(|| "no swarms found in SwarmDb; pass --swarm <id> after creating a swarm".to_string())?
        }
    };

    let snap = repo::get_snapshot(&db, &swarm_id).map_err(|e| e.to_string())?;
    let effective_member: Option<String> = match member.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let key = raw.trim_start_matches('@');
            let matched = snap
                .members
                .iter()
                .find(|m| m.name == key || m.member_id == key)
                .ok_or_else(|| format!("member '{raw}' not found in swarm '{swarm_id}'"))?;
            Some(matched.name.clone())
        }
        None => snap
            .members
            .iter()
            .find(|m| m.role == MemberRole::Coordinator)
            .map(|m| m.name.clone()),
    };

    let before_turns = v2_repo::get_swarm_telemetry(&db, &swarm_id)
        .map_err(|e| e.to_string())?
        .turns;

    for turn in &turns {
        v2_repo::record_usage(
            &db,
            &RecordUsageRequest {
                swarm_id: swarm_id.clone(),
                member: effective_member.clone(),
                task_id: None,
                provider: Some(turn.provider.clone()),
                model: turn.model.clone(),
                source: Some(turn.source.clone()),
                turn_ref: Some(turn.turn_ref.clone()),
                input_tokens: turn.input_tokens,
                cache_read_tokens: turn.cache_read_tokens,
                cache_write_tokens: turn.cache_write_tokens,
                output_tokens: turn.output_tokens,
                reasoning_tokens: turn.reasoning_tokens,
                cost_usd: None,
            },
        )
        .map_err(|e| e.to_string())?;
    }

    let after_turns = v2_repo::get_swarm_telemetry(&db, &swarm_id)
        .map_err(|e| e.to_string())?
        .turns;
    let turns_inserted = after_turns.saturating_sub(before_turns) as usize;
    let turns_skipped_duplicate = turns.len().saturating_sub(turns_inserted);

    Ok(serde_json::json!({
        "ok": true,
        "dry_run": false,
        "swarm_id": swarm_id,
        "member": effective_member,
        "scanned_paths": scanned_roots,
        "turns_scanned": turns.len(),
        "turns_inserted": turns_inserted,
        "turns_skipped_duplicate": turns_skipped_duplicate,
        "input_tokens": total_input,
        "cache_read_tokens": total_cache_read,
        "cache_write_tokens": total_cache_write,
        "output_tokens": total_output,
        "reasoning_tokens": total_reasoning,
    }))
}

pub fn cmd_sync_usage(
    paths: &RuntimePaths,
    swarm: Option<String>,
    member: Option<String>,
    path: Option<PathBuf>,
    dry_run: bool,
) -> Result<(), String> {
    let targets = match path {
        Some(p) => {
            if !p.exists() {
                return Err(format!("transcript path does not exist: {}", p.display()));
            }
            vec![p]
        }
        None => default_transcript_dirs(),
    };
    let result = sync_usage_from_paths(
        paths,
        swarm.as_deref(),
        member.as_deref(),
        &targets,
        dry_run,
    )?;
    println!("{}", serde_json::to_string_pretty(&result).unwrap());
    Ok(())
}

#[derive(Default)]
struct SkillFrontmatter {
    name: Option<String>,
    domain: Option<String>,
    tags: Vec<String>,
}

fn parse_skill_frontmatter(content: &str) -> (SkillFrontmatter, &str) {
    let mut fm = SkillFrontmatter::default();
    let trimmed = content.strip_prefix('\u{feff}').unwrap_or(content);
    let Some(after_open) = trimmed
        .strip_prefix("---\r\n")
        .or_else(|| trimmed.strip_prefix("---\n"))
    else {
        return (fm, trimmed);
    };
    let close_pos = after_open
        .find("\n---\r\n")
        .map(|i| (i, i + 6))
        .or_else(|| after_open.find("\n---\n").map(|i| (i, i + 5)));
    let Some((header_end, body_start)) = close_pos else {
        return (fm, trimmed);
    };
    let header = &after_open[..header_end];
    let body = &after_open[body_start..];

    let mut in_tags_list = false;
    for line in header.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if in_tags_list {
            if let Some(item) = t.strip_prefix("- ") {
                let cleaned = item.trim().trim_matches('"').trim_matches('\'');
                if !cleaned.is_empty() {
                    fm.tags.push(cleaned.to_string());
                }
                continue;
            }
            in_tags_list = false;
        }
        let Some((k, v)) = t.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
            "name" => {
                let cleaned = val.trim_matches('"').trim_matches('\'');
                if !cleaned.is_empty() {
                    fm.name = Some(cleaned.to_string());
                }
            }
            "domain" => {
                let cleaned = val.trim_matches('"').trim_matches('\'');
                if !cleaned.is_empty() {
                    fm.domain = Some(cleaned.to_string());
                }
            }
            "tags" => {
                if val.is_empty() {
                    in_tags_list = true;
                } else {
                    let inner = val.trim_start_matches('[').trim_end_matches(']');
                    for part in inner.split(',') {
                        let cleaned = part.trim().trim_matches('"').trim_matches('\'');
                        if !cleaned.is_empty() {
                            fm.tags.push(cleaned.to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    (fm, body)
}

fn collect_skill_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_skill_files(&p, depth + 1, out);
            continue;
        }
        if !p.is_file() {
            continue;
        }
        let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if fname.eq_ignore_ascii_case("SKILL.md")
            || (depth == 0
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("md"))
                && !fname.eq_ignore_ascii_case("README.md"))
        {
            out.push(p);
        }
    }
}

pub fn import_skills_from_path(
    paths: &RuntimePaths,
    input_path: &Path,
    domain_override: Option<&str>,
    extra_tags: &[String],
) -> Result<serde_json::Value, String> {
    if !input_path.exists() {
        return Err(format!("skill path does not exist: {}", input_path.display()));
    }

    let mut files = Vec::new();
    if input_path.is_file() {
        files.push(input_path.to_path_buf());
    } else if input_path.is_dir() {
        collect_skill_files(input_path, 0, &mut files);
        files.sort();
    }
    if files.is_empty() {
        return Err(format!(
            "no SKILL.md or markdown skill files found in {}",
            input_path.display()
        ));
    }

    paths.ensure_dir().map_err(|e| e.to_string())?;
    let db = SwarmDb::open(&paths.db_path).map_err(|e| e.to_string())?;
    let mut imported = Vec::with_capacity(files.len());

    for file in files {
        let content = std::fs::read_to_string(&file)
            .map_err(|e| format!("failed to read {}: {e}", file.display()))?;
        let (fm, body) = parse_skill_frontmatter(&content);
        let fname = file
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("SKILL.md");
        let raw_name = if fname.eq_ignore_ascii_case("SKILL.md") {
            file.parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("imported-skill")
                .to_string()
        } else {
            file.file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("imported-skill")
                .to_string()
        };

        let name_slug = {
            let s = slug(&raw_name);
            if s.is_empty() {
                "imported-skill".to_string()
            } else {
                s
            }
        };
        let skill_id = format!("local-{name_slug}");
        let domain = domain_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(fm.domain.as_deref())
            .unwrap_or("local")
            .to_string();

        let title = body
            .lines()
            .map(str::trim)
            .find_map(|line| {
                line.strip_prefix("# ")
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
            })
            .or_else(|| fm.name.clone())
            .unwrap_or_else(|| format!("Local Skill: {raw_name}"));

        let mut tags = Vec::new();
        let mut seen = HashSet::new();
        for tag in extra_tags
            .iter()
            .map(String::as_str)
            .chain(fm.tags.iter().map(String::as_str))
            .chain([domain.as_str(), name_slug.as_str()])
        {
            let cleaned = tag.trim();
            if !cleaned.is_empty() && seen.insert(cleaned.to_ascii_lowercase()) {
                tags.push(cleaned.to_string());
            }
        }

        let path_str = file.to_string_lossy().to_string();
        let entry = v2_repo::skill_upsert(
            &db,
            &UpsertSkillRequest {
                skill_id,
                domain,
                title,
                source_type: SkillSourceType::LocalSkill,
                source_uri: Some(path_str.clone()),
                content_md: content,
                tags,
                recommended_role: None,
                recommended_model_tier: None,
                installed_path: Some(path_str),
            },
        )
        .map_err(|e| e.to_string())?;
        imported.push(entry);
    }

    Ok(serde_json::json!({
        "ok": true,
        "imported_count": imported.len(),
        "skills": imported,
    }))
}

pub fn cmd_skill_import(
    paths: &RuntimePaths,
    path: PathBuf,
    domain: Option<String>,
    tags: Vec<String>,
) -> Result<(), String> {
    let result = import_skills_from_path(paths, &path, domain.as_deref(), &tags)?;
    println!("{}", serde_json::to_string_pretty(&result).unwrap());
    Ok(())
}

pub fn cmd_set_human_passphrase(paths: &RuntimePaths, clear: bool) -> Result<(), String> {
    paths.ensure_dir().map_err(|e| e.to_string())?;
    let db = SwarmDb::open(&paths.db_path).map_err(|e| e.to_string())?;
    if clear {
        v2_repo::delete_meta(&db, t3_swarm_core::config::HUMAN_PASSPHRASE_META_KEY)
            .map_err(|e| e.to_string())?;
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "human_passphrase_required": false,
                "note": "Restart the daemon for the change to take effect."
            })
        );
        return Ok(());
    }
    eprint!("Enter human approval passphrase (read from stdin): ");
    use std::io::Write;
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| format!("failed to read passphrase: {e}"))?;
    let pass = line.trim_end_matches(&['\r', '\n'][..]).trim();
    if pass.is_empty() {
        return Err("passphrase must not be empty (use --clear to remove)".into());
    }
    if pass.chars().count() < 8 {
        return Err("passphrase must be at least 8 characters long".into());
    }
    if !pass.is_ascii() {
        return Err("passphrase must contain only ASCII characters for HTTP header compatibility".into());
    }
    let hashed = t3_swarm_core::config::hash_human_passphrase(pass);
    v2_repo::set_meta(&db, t3_swarm_core::config::HUMAN_PASSPHRASE_META_KEY, &hashed)
        .map_err(|e| e.to_string())?;
    println!(
        "{}",
        serde_json::json!({
            "ok": true,
            "human_passphrase_required": true,
            "note": "Restart the daemon for the change to take effect."
        })
    );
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

        let installed = install_skill_to_dirs(std::slice::from_ref(&skills_root), false).unwrap();
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0]["status"], "installed");
        let skill_file = skills_root.join("t3-swarm").join("SKILL.md");
        assert_eq!(std::fs::read_to_string(&skill_file).unwrap(), EMBEDDED_SKILL_MD);

        // Re-running without force detects already up to date
        let second = install_skill_to_dirs(std::slice::from_ref(&skills_root), false).unwrap();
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
        assert!(matches!(
            report["wake_effective_mode"].as_str(),
            Some("mode_a" | "mode_b")
        ));
        let backends = report["pdd_and_math_backends"]
            .as_object()
            .expect("pdd_and_math_backends object");
        for key in ["pdd", "verus", "lean", "tlc", "python", "ast-grep"] {
            assert!(backends.contains_key(key), "missing backend key {key}");
        }
        let hr = report["host_resources"]
            .as_object()
            .expect("host_resources object");
        for key in [
            "logical_cpus",
            "physical_cpus",
            "total_ram_mb",
            "available_ram_mb",
            "ram_used_pct",
            "load_avg_1m",
            "recommended_slots",
            "recommended_env",
            "pressure",
        ] {
            assert!(hr.contains_key(key), "missing host_resources key {key}");
        }
        assert!(hr["logical_cpus"].as_u64().unwrap_or(0) >= 1);
        assert!(hr["recommended_slots"]["max_total_agents"].as_u64().unwrap_or(0) >= 1);
        assert!(hr["recommended_env"]["CARGO_BUILD_JOBS"].is_string());
        assert!(hr["recommended_env"]["RAYON_NUM_THREADS"].is_string());
        assert!(hr["recommended_env"]["NODE_OPTIONS"].is_string());

        // Overwrite with stale content -> doctor flags up_to_date false; force repairs it
        std::fs::write(&skill_file, "stale").unwrap();
        let stale_report = collect_doctor_report(&paths, false, None, None, &[("test", skills_root.clone())]);
        assert_eq!(stale_report["skills"][0]["installed"], true);
        assert_eq!(stale_report["skills"][0]["up_to_date"], false);

        let updated = install_skill_to_dirs(std::slice::from_ref(&skills_root), true).unwrap();
        assert_eq!(updated[0]["status"], "updated");
        assert_eq!(std::fs::read_to_string(&skill_file).unwrap(), EMBEDDED_SKILL_MD);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn doctor_wake_effective_mode_auto_and_override() {
        let lookup_from = |pairs: &[(&'static str, &'static str)]| {
            let pairs = pairs.to_vec();
            move |key: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| (*v).to_string())
            }
        };

        assert_eq!(detect_wake_effective_mode(lookup_from(&[])), "mode_a");
        assert_eq!(
            detect_wake_effective_mode(lookup_from(&[("T3_SWARM_WAKE_MODE", "")])),
            "mode_a"
        );
        assert_eq!(
            detect_wake_effective_mode(lookup_from(&[("T3_SWARM_WAKE_MODE", "auto")])),
            "mode_a"
        );
        assert_eq!(
            detect_wake_effective_mode(lookup_from(&[(
                "T3_SWARM_WAKE_RPC_URL",
                "http://127.0.0.1:9999/rpc"
            )])),
            "mode_b"
        );
        assert_eq!(
            detect_wake_effective_mode(lookup_from(&[
                ("T3_SWARM_WAKE_MODE", "auto"),
                ("T3_ACP_MCP_CALL", "acp-call.exe"),
            ])),
            "mode_b"
        );
        assert_eq!(
            detect_wake_effective_mode(lookup_from(&[
                ("T3_SWARM_WAKE_MODE", ""),
                ("T3_ACP_MCP_NODE", "node"),
            ])),
            "mode_b"
        );
        assert_eq!(
            detect_wake_effective_mode(lookup_from(&[
                ("T3_SWARM_WAKE_MODE", "coordinator"),
                ("T3_SWARM_WAKE_RPC_URL", "http://127.0.0.1:9999/rpc"),
                ("T3_ACP_MCP_CALL", "acp-call.exe"),
            ])),
            "mode_a"
        );
        assert_eq!(
            detect_wake_effective_mode(lookup_from(&[("T3_SWARM_WAKE_MODE", "bridge")])),
            "mode_a"
        );
    }

    #[test]
    fn doctor_pdd_and_math_backends_detects_path_binaries() {
        let root = std::env::temp_dir().join(format!(
            "t3-swarm-cli-path-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).unwrap();

        #[cfg(windows)]
        let (pdd_name, py_name, pathext) = ("pdd.exe", "python3.cmd", Some(OsStr::new(".EXE;.CMD")));
        #[cfg(not(windows))]
        let (pdd_name, py_name, pathext) = ("pdd", "python3", None::<&OsStr>);

        for name in [pdd_name, py_name] {
            let p = root.join(name);
            std::fs::write(&p, "stub").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = std::fs::metadata(&p).unwrap().permissions();
                perms.set_mode(0o755);
                std::fs::set_permissions(&p, perms).unwrap();
            }
        }

        let detected = detect_pdd_and_math_backends_in_path(Some(root.as_os_str()), pathext);
        assert_eq!(detected.get("pdd"), Some(&true));
        assert_eq!(detected.get("python"), Some(&true));
        assert_eq!(detected.get("verus"), Some(&false));
        assert_eq!(detected.get("lean"), Some(&false));
        assert_eq!(detected.get("tlc"), Some(&false));
        assert_eq!(detected.get("ast-grep"), Some(&false));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn harvest_skills_dry_run_and_idempotent_upsert() {
        let root = std::env::temp_dir().join(format!(
            "t3-swarm-cli-harvest-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let home = root.join("home");
        let repo_dir = root.join("sample-app");
        let skill_root = root.join("skills");
        std::fs::create_dir_all(&repo_dir).unwrap();
        std::fs::create_dir_all(skill_root.join("alpha-skill")).unwrap();
        std::fs::write(repo_dir.join("Cargo.toml"), "[package]\nname = \"sample\"\n").unwrap();
        std::fs::write(
            skill_root.join("alpha-skill/SKILL.md"),
            "# Alpha Skill\nRun cargo test.\n",
        )
        .unwrap();

        let paths = RuntimePaths::from_home(home);
        let dry = harvest_skills_with_roots(&paths, &repo_dir, std::slice::from_ref(&skill_root), true).unwrap();
        assert_eq!(dry["dry_run"], true);
        assert!(dry["skills_found"].as_u64().unwrap() >= 2);
        assert_eq!(dry["skills_upserted"], 0);
        assert!(!paths.db_path.exists());

        let first =
            harvest_skills_with_roots(&paths, &repo_dir, std::slice::from_ref(&skill_root), false).unwrap();
        assert!(first["skills_upserted"].as_u64().unwrap() >= 2);
        assert_eq!(first["memories_inserted"], 1);
        assert_eq!(first["memories_skipped_existing"], 0);

        let second =
            harvest_skills_with_roots(&paths, &repo_dir, &[skill_root], false).unwrap();
        assert_eq!(second["memories_inserted"], 0);
        assert_eq!(second["memories_skipped_existing"], 1);

        let db = SwarmDb::open(&paths.db_path).unwrap();
        assert!(!v2_repo::skill_search(&db, Some("alpha-skill"), None).unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sync_usage_parses_and_deduplicates_idempotently() {
        let root = std::env::temp_dir().join(format!(
            "t3-swarm-cli-sync-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let home = root.join("home");
        let transcript = root.join("mixed.jsonl");
        let content = [
            r#"{"uuid":"msg-c1","message":{"model":"claude-sonnet-4","usage":{"input_tokens":1000,"cache_read_input_tokens":4000,"cache_creation_input_tokens":200,"output_tokens":300}}}"#,
            r#"{"timestamp":"2026-12-29T00:00:00Z","payload":{"model":"gpt-5-codex","info":{"last_token_usage":{"input_tokens":5000,"cached_input_tokens":3000,"output_tokens":250,"reasoning_output_tokens":100}}}}"#,
            r#"{"model":"gemini-2.5-pro","usageMetadata":{"promptTokenCount":2000,"cachedContentTokenCount":1200,"candidatesTokenCount":150,"thoughtsTokenCount":50}}"#,
        ]
        .join("\n");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&transcript, content).unwrap();

        let paths = RuntimePaths::from_home(home);
        paths.ensure_dir().unwrap();
        let db = SwarmDb::open(&paths.db_path).unwrap();
        let sw = repo::init_swarm(
            &db,
            &repo::InitSwarmRequest {
                title: "Usage Sync Test".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .data;
        repo::add_members(
            &db,
            &repo::AddMemberRequest {
                swarm_id: sw.swarm_id.clone(),
                name: "coordinator".into(),
                role: MemberRole::Coordinator,
                group_name: None,
                count: None,
                tasks: None,
                workspace_mode: None,
                worktree_path: None,
                worktree_branch: None,
                provider: Some("anthropic".into()),
                model: Some("claude-sonnet-4".into()),
                model_options: None,
                t3_thread_id: None,
                t3_task_id: None,
                brief: String::new(),
                post_brief: Some(false),
                metadata: None,
                client_request_id: None,
                parent_member: None,
                can_spawn_helpers: None,
                profile_id: None,
                forked_from_member: None,
            },
        )
        .unwrap();
        drop(db);

        let dry = sync_usage_from_paths(
            &paths,
            Some(&sw.swarm_id),
            None,
            std::slice::from_ref(&transcript),
            true,
        )
        .unwrap();
        assert_eq!(dry["dry_run"], true);
        assert_eq!(dry["turns_scanned"], 3);
        assert_eq!(dry["turns_inserted"], 0);

        let first = sync_usage_from_paths(
            &paths,
            Some(&sw.swarm_id),
            None,
            std::slice::from_ref(&transcript),
            false,
        )
        .unwrap();
        assert_eq!(first["turns_scanned"], 3);
        assert_eq!(first["turns_inserted"], 3);
        assert_eq!(first["turns_skipped_duplicate"], 0);

        let second = sync_usage_from_paths(
            &paths,
            Some(&sw.swarm_id),
            None,
            &[transcript],
            false,
        )
        .unwrap();
        assert_eq!(second["turns_scanned"], 3);
        assert_eq!(second["turns_inserted"], 0);
        assert_eq!(second["turns_skipped_duplicate"], 3);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn skill_import_handles_file_and_directory() {
        let root = std::env::temp_dir().join(format!(
            "t3-swarm-cli-import-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let home = root.join("home");
        let dir = root.join("catalog");
        let nested = dir.join("threat-model");
        std::fs::create_dir_all(&nested).unwrap();

        let single_skill = nested.join("SKILL.md");
        std::fs::write(
            &single_skill,
            "---\nname: Threat Model\ndomain: security\ntags: [appsec, stride]\n---\n# Threat Modeling Guide\nReview trust boundaries.\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("README.md"),
            "# Ignore this README\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("perf-tuning.md"),
            "# Performance Tuning\nMeasure before optimizing.\n",
        )
        .unwrap();

        let paths = RuntimePaths::from_home(home);
        let one = import_skills_from_path(
            &paths,
            &single_skill,
            None,
            &["review".to_string()],
        )
        .unwrap();
        assert_eq!(one["imported_count"], 1);
        assert_eq!(one["skills"][0]["skill_id"], "local-threat-model");
        assert_eq!(one["skills"][0]["domain"], "security");
        assert_eq!(one["skills"][0]["title"], "Threat Modeling Guide");
        let tags = one["skills"][0]["tags"].as_array().unwrap();
        assert!(tags.iter().any(|t| t == "review"));
        assert!(tags.iter().any(|t| t == "appsec"));

        let many = import_skills_from_path(
            &paths,
            &dir,
            Some("engineering"),
            &["imported".to_string()],
        )
        .unwrap();
        assert_eq!(many["imported_count"], 2);
        let db = SwarmDb::open(&paths.db_path).unwrap();
        let found = v2_repo::skill_search(&db, None, Some("engineering")).unwrap();
        assert_eq!(found.len(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }
}

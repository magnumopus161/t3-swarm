use std::path::PathBuf;

use serde_json::{json, Value};
use t3_swarm_core::{
    repo::{self, AddMemberRequest, InitSwarmRequest},
    v2_repo::{
        self, AddArtifactRequest, MemoryPutRequest, PostCritiqueRequest, QuotaReportRequest,
        RecordUsageRequest, SaveCheckpointRequest,
    },
    ArtifactKind, CoreError, CritiqueSeverity, CritiqueStance, MemberRole, MemoryTier, QuotaStatus,
    StageGateStatus, SwarmDb, WorkspaceMode,
};
use t3_swarm_server::run_server;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "t3-swarm-v2-http-{label}-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn v2_http_endpoints_end_to_end() {
    let temp = TempDirGuard::new("e2e");
    let png_bytes: Vec<u8> = vec![
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D',
        b'R',
    ];
    let svg_bytes = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"></svg>"#;

    let png_path = temp.path().join("shot.png");
    let svg_path = temp.path().join("chart.svg");
    let log_txt_path = temp.path().join("output.txt");
    let bad_txt_path = temp.path().join("evil.txt");
    let bad_html_path = temp.path().join("page.html");
    let bad_exe_path = temp.path().join("bin.exe");
    let dir_named_png = temp.path().join("folder.png");
    let missing_png = temp.path().join("missing.png");

    std::fs::write(&png_path, &png_bytes).unwrap();
    std::fs::write(&svg_path, svg_bytes).unwrap();
    std::fs::write(&log_txt_path, "plain log output").unwrap();
    std::fs::write(&bad_txt_path, "disallowed txt").unwrap();
    std::fs::write(&bad_html_path, "<html><body>nope</body></html>").unwrap();
    std::fs::write(&bad_exe_path, b"MZ").unwrap();
    std::fs::create_dir_all(&dir_named_png).unwrap();

    let db = SwarmDb::open_in_memory().unwrap();
    let seeded = v2_repo::seed_builtin_profiles(&db).unwrap();
    assert_eq!(seeded, t3_swarm_core::profiles::BUILTIN_PROFILES.len());

    let main_swarm = repo::init_swarm(
        &db,
        &InitSwarmRequest {
            title: "v2 HTTP Main Swarm".into(),
            goal: "Exercise all v2 REST endpoints".into(),
            repo_root: Some(temp.path().to_string_lossy().to_string()),
            ..Default::default()
        },
    )
    .unwrap()
    .data;
    let sid = main_swarm.swarm_id.clone();

    repo::add_members(
        &db,
        &AddMemberRequest {
            swarm_id: sid.clone(),
            name: "coordinator".into(),
            role: MemberRole::Coordinator,
            group_name: None,
            count: None,
            tasks: None,
            workspace_mode: Some(WorkspaceMode::Shared),
            worktree_path: None,
            worktree_branch: None,
            provider: Some("anthropic".into()),
            model: Some("claude-sonnet-4".into()),
            model_options: None,
            t3_thread_id: Some("thr_main".into()),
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

    let art_png = v2_repo::add_artifact(
        &db,
        &AddArtifactRequest {
            swarm_id: sid.clone(),
            task_id: None,
            member: Some("coordinator".into()),
            kind: ArtifactKind::Screenshot,
            title: "Dashboard screenshot".into(),
            path_or_url: png_path.to_string_lossy().to_string(),
            mime_type: Some("image/png".into()),
            caption: Some("Initial view".into()),
            metadata: None,
            event_seq: None,
            slot: None,
            viewport: None,
            comparison_group: None,
            how_to_test: None,
            scope_summary: None,
            implementation_notes: None,
        },
    )
    .unwrap();
    let art_svg = v2_repo::add_artifact(
        &db,
        &AddArtifactRequest {
            swarm_id: sid.clone(),
            task_id: None,
            member: Some("coordinator".into()),
            kind: ArtifactKind::Screenshot,
            title: "Latency chart".into(),
            path_or_url: svg_path.to_string_lossy().to_string(),
            mime_type: Some("image/svg+xml".into()),
            caption: None,
            metadata: None,
            event_seq: None,
            slot: None,
            viewport: None,
            comparison_group: None,
            how_to_test: None,
            scope_summary: None,
            implementation_notes: None,
        },
    )
    .unwrap();
    let art_log = v2_repo::add_artifact(
        &db,
        &AddArtifactRequest {
            swarm_id: sid.clone(),
            task_id: None,
            member: Some("coordinator".into()),
            kind: ArtifactKind::Log,
            title: "Build log".into(),
            path_or_url: log_txt_path.to_string_lossy().to_string(),
            mime_type: Some("text/plain".into()),
            caption: None,
            metadata: None,
            event_seq: None,
            slot: None,
            viewport: None,
            comparison_group: None,
            how_to_test: None,
            scope_summary: None,
            implementation_notes: None,
        },
    )
    .unwrap();
    let art_bad_txt = v2_repo::add_artifact(
        &db,
        &AddArtifactRequest {
            swarm_id: sid.clone(),
            task_id: None,
            member: Some("coordinator".into()),
            kind: ArtifactKind::Screenshot,
            title: "Bad txt".into(),
            path_or_url: bad_txt_path.to_string_lossy().to_string(),
            mime_type: None,
            caption: None,
            metadata: None,
            event_seq: None,
            slot: None,
            viewport: None,
            comparison_group: None,
            how_to_test: None,
            scope_summary: None,
            implementation_notes: None,
        },
    )
    .unwrap();
    let art_bad_html = v2_repo::add_artifact(
        &db,
        &AddArtifactRequest {
            swarm_id: sid.clone(),
            task_id: None,
            member: Some("coordinator".into()),
            kind: ArtifactKind::Screenshot,
            title: "Bad html".into(),
            path_or_url: bad_html_path.to_string_lossy().to_string(),
            mime_type: None,
            caption: None,
            metadata: None,
            event_seq: None,
            slot: None,
            viewport: None,
            comparison_group: None,
            how_to_test: None,
            scope_summary: None,
            implementation_notes: None,
        },
    )
    .unwrap();
    let art_bad_exe = v2_repo::add_artifact(
        &db,
        &AddArtifactRequest {
            swarm_id: sid.clone(),
            task_id: None,
            member: Some("coordinator".into()),
            kind: ArtifactKind::Screenshot,
            title: "Bad exe".into(),
            path_or_url: bad_exe_path.to_string_lossy().to_string(),
            mime_type: None,
            caption: None,
            metadata: None,
            event_seq: None,
            slot: None,
            viewport: None,
            comparison_group: None,
            how_to_test: None,
            scope_summary: None,
            implementation_notes: None,
        },
    )
    .unwrap();
    let art_dir = v2_repo::add_artifact(
        &db,
        &AddArtifactRequest {
            swarm_id: sid.clone(),
            task_id: None,
            member: Some("coordinator".into()),
            kind: ArtifactKind::Screenshot,
            title: "Directory masquerading as PNG".into(),
            path_or_url: dir_named_png.to_string_lossy().to_string(),
            mime_type: Some("image/png".into()),
            caption: None,
            metadata: None,
            event_seq: None,
            slot: None,
            viewport: None,
            comparison_group: None,
            how_to_test: None,
            scope_summary: None,
            implementation_notes: None,
        },
    )
    .unwrap();
    let art_missing = v2_repo::add_artifact(
        &db,
        &AddArtifactRequest {
            swarm_id: sid.clone(),
            task_id: None,
            member: Some("coordinator".into()),
            kind: ArtifactKind::Screenshot,
            title: "Missing file".into(),
            path_or_url: missing_png.to_string_lossy().to_string(),
            mime_type: Some("image/png".into()),
            caption: None,
            metadata: None,
            event_seq: None,
            slot: None,
            viewport: None,
            comparison_group: None,
            how_to_test: None,
            scope_summary: None,
            implementation_notes: None,
        },
    )
    .unwrap();

    v2_repo::record_usage(
        &db,
        &RecordUsageRequest {
            swarm_id: sid.clone(),
            member: Some("coordinator".into()),
            task_id: None,
            provider: Some("anthropic".into()),
            model: Some("claude-sonnet-4".into()),
            source: Some("manual".into()),
            turn_ref: Some("turn-1".into()),
            input_tokens: 4_000,
            cache_read_tokens: 6_000,
            cache_write_tokens: 0,
            output_tokens: 400,
            reasoning_tokens: 0,
            cost_usd: None,
        },
    )
    .unwrap();

    v2_repo::post_critique(
        &db,
        &PostCritiqueRequest {
            swarm_id: sid.clone(),
            task_id: None,
            author: Some("coordinator".into()),
            target: Some("coordinator".into()),
            stance: CritiqueStance::Critique,
            severity: CritiqueSeverity::Minor,
            evidence_ref: "src/http/api.rs:1".into(),
            claim: "Ensure nosniff header is always returned".into(),
            repro_or_fix: None,
            round: Some(1),
            parent_critique_id: None,
            resolution_status: None,
        },
    )
    .unwrap();

    v2_repo::save_checkpoint(
        &db,
        &SaveCheckpointRequest {
            swarm_id: sid.clone(),
            member: Some("coordinator".into()),
            task_id: None,
            reason: Some("manual".into()),
            summary: "Seeded v2 HTTP test state".into(),
            touched_files: vec!["crates/t3-swarm-server/src/http/api.rs".into()],
            verified_cmds: vec![],
            next_steps: vec!["Run integration tests".into()],
            git_branch: Some("feat/v2-http-and-cli".into()),
            git_head_sha: None,
            est_context_tokens: Some(12_000),
        },
    )
    .unwrap();

    v2_repo::kv_set(&db, &sid, "api_version", json!("v2"), Some("coordinator")).unwrap();
    v2_repo::init_factory_pipeline(&db, &sid, None, None).unwrap();

    v2_repo::memory_put(
        &db,
        &MemoryPutRequest {
            repo_scope: Some("t3-swarm".into()),
            tier: MemoryTier::Lesson,
            title: "PowerShell 5.1 chaining".into(),
            content: "Use semicolons instead of && on Windows PowerShell 5.1.".into(),
            tags: vec!["windows".into(), "powershell".into()],
            touched_paths: vec![],
            verified_commit: None,
            confidence: Some(0.95),
            source_swarm_id: Some(sid.clone()),
        },
    )
    .unwrap();

    let trade_swarm = repo::init_swarm(
        &db,
        &InitSwarmRequest {
            title: "Trading Quant Approval Swarm".into(),
            goal: "Verify human approval gate".into(),
            ..Default::default()
        },
    )
    .unwrap()
    .data;
    let trade_sid = trade_swarm.swarm_id.clone();
    let trade_gates =
        v2_repo::init_factory_pipeline(&db, &trade_sid, Some("trading_quant"), None).unwrap();
    let human_gate = trade_gates
        .iter()
        .find(|g| g.stage == "human_approval_gate")
        .expect("trading_quant pipeline must include human_approval_gate")
        .clone();
    assert!(human_gate.requires_human_approval);

    // Non-human update must return CoreError::Conflict (HTTP 409)
    let conflict_err = v2_repo::update_stage_gate(
        &db,
        &trade_sid,
        &human_gate.gate_id,
        StageGateStatus::Passed,
        None,
        None,
        Some("agent attempt"),
        false,
    )
    .unwrap_err();
    assert!(matches!(conflict_err, CoreError::Conflict(_)));
    assert_eq!(conflict_err.http_status(), 409);

    v2_repo::memory_put(
        &db,
        &MemoryPutRequest {
            repo_scope: Some("other-repo".into()),
            tier: MemoryTier::Semantic,
            title: "PowerShell quoting note".into(),
            content: "Unrelated swarm PowerShell memory entry.".into(),
            tags: vec!["powershell".into()],
            touched_paths: vec![],
            verified_commit: None,
            confidence: Some(0.8),
            source_swarm_id: Some(trade_sid.clone()),
        },
    )
    .unwrap();

    let future_reset = (chrono::Utc::now() + chrono::Duration::minutes(30))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    v2_repo::quota_report(
        &db,
        &QuotaReportRequest {
            provider: "openai".into(),
            model: "gpt-5".into(),
            status: QuotaStatus::Exhausted,
            reason: Some("rate_limit".into()),
            reset_at: Some(future_reset),
            scheduled_resume_task_id: None,
        },
    )
    .unwrap();

    let token = "test-v2-http-token-0123456789abcdef0123456789".to_string();
    let shutdown = CancellationToken::new();
    let (port_tx, port_rx) = oneshot::channel::<u16>();

    let srv_shutdown = shutdown.clone();
    let srv_token = token.clone();
    let handle = tokio::spawn(async move {
        run_server(db, 0, srv_token, 0, srv_shutdown, move |actual_port| {
            let _ = port_tx.send(actual_port);
        })
        .await
        .unwrap();
    });

    let port = port_rx.await.unwrap();
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::new();

    // 1. GET /api/v1/swarms/{id}/v2
    let bundle_resp = client
        .get(format!("{base}/api/v1/swarms/{sid}/v2"))
        .send()
        .await
        .unwrap();
    assert_eq!(bundle_resp.status(), reqwest::StatusCode::OK);
    let bundle: Value = bundle_resp.json().await.unwrap();
    assert_eq!(bundle["swarm_id"], sid);
    assert_eq!(bundle["telemetry"]["turns"], 1);
    assert_eq!(bundle["artifacts"].as_array().unwrap().len(), 8);
    assert_eq!(bundle["critiques"].as_array().unwrap().len(), 1);
    assert_eq!(bundle["checkpoints"].as_array().unwrap().len(), 1);
    assert_eq!(bundle["kv"].as_array().unwrap().len(), 1);
    assert_eq!(bundle["stage_gates"].as_array().unwrap().len(), 8);
    assert_eq!(bundle["quotas"].as_array().unwrap().len(), 1);

    let missing_bundle = client
        .get(format!("{base}/api/v1/swarms/swm_missing/v2"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_bundle.status(), reqwest::StatusCode::NOT_FOUND);

    // 2. GET /api/v1/artifacts/{artifact_id}/file
    let png_resp = client
        .get(format!("{base}/api/v1/artifacts/{}/file", art_png.artifact_id))
        .send()
        .await
        .unwrap();
    assert_eq!(png_resp.status(), reqwest::StatusCode::OK);
    assert_eq!(
        png_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("image/png")
    );
    assert_eq!(
        png_resp
            .headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(png_resp.bytes().await.unwrap().as_ref(), png_bytes.as_slice());

    let svg_resp = client
        .get(format!("{base}/api/v1/artifacts/{}/file", art_svg.artifact_id))
        .send()
        .await
        .unwrap();
    assert_eq!(svg_resp.status(), reqwest::StatusCode::OK);
    assert_eq!(
        svg_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("image/svg+xml")
    );
    assert_eq!(
        svg_resp
            .headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );

    for (label, id, expected_status) in [
        ("non-screenshot log artifact", art_log.artifact_id.as_str(), reqwest::StatusCode::FORBIDDEN),
        ("disallowed .txt", art_bad_txt.artifact_id.as_str(), reqwest::StatusCode::FORBIDDEN),
        ("disallowed .html", art_bad_html.artifact_id.as_str(), reqwest::StatusCode::FORBIDDEN),
        ("disallowed .exe", art_bad_exe.artifact_id.as_str(), reqwest::StatusCode::FORBIDDEN),
        ("directory named .png", art_dir.artifact_id.as_str(), reqwest::StatusCode::FORBIDDEN),
        ("missing .png file", art_missing.artifact_id.as_str(), reqwest::StatusCode::NOT_FOUND),
        ("unknown artifact id", "art_nonexistent", reqwest::StatusCode::NOT_FOUND),
    ] {
        let resp = client
            .get(format!("{base}/api/v1/artifacts/{id}/file"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), expected_status, "case: {label}");
    }

    // 3. POST /api/v1/swarms/{id}/gates/{gate_id}/approve
    let no_header = client
        .post(format!(
            "{base}/api/v1/swarms/{trade_sid}/gates/{}/approve",
            human_gate.gate_id
        ))
        .header("Origin", format!("http://127.0.0.1:{port}"))
        .json(&json!({ "status": "passed", "notes": "Missing human header" }))
        .send()
        .await
        .unwrap();
    assert_eq!(no_header.status(), reqwest::StatusCode::FORBIDDEN);

    let missing_token = client
        .post(format!(
            "{base}/api/v1/swarms/{trade_sid}/gates/{}/approve",
            human_gate.gate_id
        ))
        .header("Origin", format!("http://127.0.0.1:{port}"))
        .header("X-T3-Swarm-Human", "1")
        .json(&json!({ "status": "passed", "notes": "Bare header without session token" }))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_token.status(), reqwest::StatusCode::FORBIDDEN);

    // Fetch per-daemon human approval token from dashboard HTML
    let index_resp = client.get(format!("{base}/")).send().await.unwrap();
    assert_eq!(index_resp.status(), reqwest::StatusCode::OK);
    assert_eq!(
        index_resp
            .headers()
            .get(reqwest::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let index_html = index_resp.text().await.unwrap();
    let marker = r#"<meta name="t3-swarm-human-token" content=""#;
    let start = index_html.find(marker).expect("human token meta tag present") + marker.len();
    let end = index_html[start..].find('"').expect("closing quote") + start;
    let human_token = &index_html[start..end];
    assert!(!human_token.is_empty());

    let cross_origin = client
        .post(format!(
            "{base}/api/v1/swarms/{trade_sid}/gates/{}/approve",
            human_gate.gate_id
        ))
        .header("Origin", "https://evil.example")
        .header("X-T3-Swarm-Human", "1")
        .header("X-T3-Swarm-Human-Token", human_token)
        .json(&json!({ "status": "passed" }))
        .send()
        .await
        .unwrap();
    assert_eq!(cross_origin.status(), reqwest::StatusCode::FORBIDDEN);

    let wrong_port_origin = client
        .post(format!(
            "{base}/api/v1/swarms/{trade_sid}/gates/{}/approve",
            human_gate.gate_id
        ))
        .header("Origin", format!("http://127.0.0.1:{}", port.saturating_add(1)))
        .header("X-T3-Swarm-Human", "1")
        .header("X-T3-Swarm-Human-Token", human_token)
        .json(&json!({ "status": "passed" }))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_port_origin.status(), reqwest::StatusCode::FORBIDDEN);

    let same_site = client
        .post(format!(
            "{base}/api/v1/swarms/{trade_sid}/gates/{}/approve",
            human_gate.gate_id
        ))
        .header("Sec-Fetch-Site", "same-site")
        .header("X-T3-Swarm-Human", "1")
        .header("X-T3-Swarm-Human-Token", human_token)
        .json(&json!({ "status": "passed" }))
        .send()
        .await
        .unwrap();
    assert_eq!(same_site.status(), reqwest::StatusCode::FORBIDDEN);

    let bad_status = client
        .post(format!(
            "{base}/api/v1/swarms/{trade_sid}/gates/{}/approve",
            human_gate.gate_id
        ))
        .header("Origin", format!("http://127.0.0.1:{port}"))
        .header("X-T3-Swarm-Human", "1")
        .header("X-T3-Swarm-Human-Token", human_token)
        .json(&json!({ "status": "pending" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_status.status(), reqwest::StatusCode::BAD_REQUEST);

    let approved_resp = client
        .post(format!(
            "{base}/api/v1/swarms/{trade_sid}/gates/{}/approve",
            human_gate.gate_id
        ))
        .header("Origin", format!("http://127.0.0.1:{port}"))
        .header("X-T3-Swarm-Human", "1")
        .header("X-T3-Swarm-Human-Token", human_token)
        .json(&json!({
            "status": "passed",
            "notes": "Approved after risk check"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(approved_resp.status(), reqwest::StatusCode::OK);
    let approved_json: Value = approved_resp.json().await.unwrap();
    assert_eq!(approved_json["ok"], true);
    assert_eq!(approved_json["gate"]["status"], "passed");
    assert_eq!(approved_json["gate"]["approved_by_human"], true);
    assert_eq!(approved_json["gate"]["notes"], "Approved after risk check");

    let missing_rel = client
        .get(format!("{base}/api/v1/swarms/nonexistent/reliability"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_rel.status(), reqwest::StatusCode::NOT_FOUND);

    // Separate daemon instance with human passphrase configured: GET / must NOT leak approval token.
    let pass_db = SwarmDb::open_in_memory().unwrap();
    v2_repo::set_meta(
        &pass_db,
        t3_swarm_core::config::HUMAN_PASSPHRASE_META_KEY,
        &t3_swarm_core::config::hash_human_passphrase("correct-horse-battery"),
    )
    .unwrap();
    let pass_sw = repo::init_swarm(
        &pass_db,
        &InitSwarmRequest {
            title: "Passphrase Swarm".into(),
            ..Default::default()
        },
    )
    .unwrap()
    .data;
    let pass_gate = v2_repo::init_factory_pipeline(&pass_db, &pass_sw.swarm_id, Some("trading_quant"), None)
        .unwrap()
        .into_iter()
        .find(|g| g.requires_human_approval)
        .unwrap();
    let (ptx, prx) = oneshot::channel::<u16>();
    let p_shutdown = CancellationToken::new();
    let p_shutdown_srv = p_shutdown.clone();
    let p_handle = tokio::spawn(async move {
        run_server(pass_db, 0, "ptok".into(), 0, p_shutdown_srv, move |p| {
            let _ = ptx.send(p);
        })
        .await
        .unwrap();
    });
    let p_port = prx.await.unwrap();
    let p_base = format!("http://127.0.0.1:{p_port}");
    let p_html = client.get(format!("{p_base}/")).send().await.unwrap().text().await.unwrap();
    assert!(!p_html.contains("t3-swarm-human-token"), "passphrase mode must omit static HTML token");
    assert!(p_html.contains(r#"<meta name="t3-swarm-human-passphrase-required" content="1">"#));

    let p_wrong = client
        .post(format!("{p_base}/api/v1/swarms/{}/gates/{}/approve", pass_sw.swarm_id, pass_gate.gate_id))
        .header("Origin", format!("http://127.0.0.1:{p_port}"))
        .header("X-T3-Swarm-Human", "1")
        .header("X-T3-Swarm-Human-Passphrase", "wrong")
        .json(&json!({ "status": "passed" }))
        .send()
        .await
        .unwrap();
    assert_eq!(p_wrong.status(), reqwest::StatusCode::FORBIDDEN);

    let p_ok = client
        .post(format!("{p_base}/api/v1/swarms/{}/gates/{}/approve", pass_sw.swarm_id, pass_gate.gate_id))
        .header("Origin", format!("http://127.0.0.1:{p_port}"))
        .header("X-T3-Swarm-Human", "1")
        .header("X-T3-Swarm-Human-Passphrase", "correct-horse-battery")
        .json(&json!({ "status": "passed" }))
        .send()
        .await
        .unwrap();
    assert_eq!(p_ok.status(), reqwest::StatusCode::OK);
    p_shutdown.cancel();
    p_handle.await.unwrap();

    let trade_bundle: Value = client
        .get(format!("{base}/api/v1/swarms/{trade_sid}/v2"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let gate_after = trade_bundle["stage_gates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["stage"] == "human_approval_gate")
        .unwrap();
    assert_eq!(gate_after["approved_by_human"], true);
    assert_eq!(gate_after["status"], "passed");

    // 4. GET /api/v1/memory/search
    let mem_resp: Value = client
        .get(format!(
            "{base}/api/v1/memory/search?q=PowerShell&scope=t3-swarm&tier=lesson&limit=5"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(mem_resp["count"], 1);
    assert_eq!(mem_resp["memories"][0]["title"], "PowerShell 5.1 chaining");

    let mem_by_swarm: Value = client
        .get(format!(
            "{base}/api/v1/memory/search?q=PowerShell&swarm_id={sid}"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(mem_by_swarm["count"], 1);
    assert_eq!(mem_by_swarm["memories"][0]["source_swarm_id"], sid);

    let bad_tier = client
        .get(format!("{base}/api/v1/memory/search?q=PowerShell&tier=invalid_tier"))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_tier.status(), reqwest::StatusCode::BAD_REQUEST);

    // 5. GET /api/v1/skills
    let red_team: Value = client
        .get(format!("{base}/api/v1/skills?q=Red%20Team"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(red_team["count"], 1);
    assert_eq!(
        red_team["skills"][0]["title"],
        "Adversarial Critic (Red Team)"
    );

    let finance_limited: Value = client
        .get(format!("{base}/api/v1/skills?domain=finance&limit=1"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(finance_limited["count"], 1);
    assert_eq!(finance_limited["skills"][0]["domain"], "finance");
    assert_eq!(finance_limited["skills"][0]["content_md"], "");

    let first_page: Value = client
        .get(format!("{base}/api/v1/skills?limit=2"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(first_page["next_offset"], 2);
    let second_page: Value = client
        .get(format!("{base}/api/v1/skills?limit=2&offset=2"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    for first_skill in first_page["skills"].as_array().unwrap() {
        assert!(!second_page["skills"].as_array().unwrap().iter().any(|skill|
            skill["skill_id"] == first_skill["skill_id"]));
    }
    let first_id = first_page["skills"][0]["skill_id"].as_str().unwrap();
    let detail: Value = client
        .get(format!("{base}/api/v1/skills?q={first_id}&limit=1"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(detail["skills"][0]["skill_id"], first_id);
    assert!(!detail["skills"][0]["content_md"].as_str().unwrap().is_empty());

    // 6. GET /api/v1/quotas
    let quotas_resp: Value = client
        .get(format!("{base}/api/v1/quotas"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(quotas_resp["count"], 1);
    assert_eq!(quotas_resp["quotas"][0]["provider"], "openai");
    assert_eq!(quotas_resp["quotas"][0]["model"], "gpt-5");
    assert_eq!(quotas_resp["quotas"][0]["status"], "exhausted");

    // 7. GET /api/v1/system/resources
    let sys_resp = client
        .get(format!("{base}/api/v1/system/resources"))
        .send()
        .await
        .unwrap();
    assert_eq!(sys_resp.status(), reqwest::StatusCode::OK);
    let sys: Value = sys_resp.json().await.unwrap();
    let logical = sys["logical_cpus"].as_u64().expect("logical_cpus");
    let physical = sys["physical_cpus"].as_u64().expect("physical_cpus");
    assert!(logical >= 1);
    assert!(physical >= 1 && physical <= logical);
    let total_ram = sys["total_ram_mb"].as_u64().expect("total_ram_mb");
    let avail_ram = sys["available_ram_mb"].as_u64().expect("available_ram_mb");
    assert!(total_ram >= 512);
    assert!(avail_ram <= total_ram);
    let ram_pct = sys["ram_used_pct"].as_f64().expect("ram_used_pct");
    assert!((0.0..=100.0).contains(&ram_pct));
    assert!(sys["load_avg_1m"].is_null() || sys["load_avg_1m"].is_number());
    assert!(matches!(
        sys["pressure"].as_str(),
        Some("low" | "normal" | "high" | "critical")
    ));
    let slots = sys["recommended_slots"].as_object().expect("recommended_slots");
    for key in [
        "light_io",
        "medium_dev",
        "heavy_build",
        "heavy_lto_release",
        "max_total_agents",
    ] {
        assert!(slots.contains_key(key), "missing slot key {key}");
    }
    assert!(slots["max_total_agents"].as_u64().unwrap_or(0) >= 1);
    let env = sys["recommended_env"].as_object().expect("recommended_env");
    assert!(env["CARGO_BUILD_JOBS"].is_string());
    assert!(env["NODE_OPTIONS"].is_string());
    assert!(env["RAYON_NUM_THREADS"].is_string());
    assert!(env["NODE_OPTIONS"]
        .as_str()
        .unwrap()
        .contains("--max-old-space-size="));

    // 8. Public fallback must return 404 (not 401), favicon must return SVG 200,
    // and protected routes must continue requiring bearer auth.
    let missing_route = client
        .get(format!("{base}/does-not-exist"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_route.status(), reqwest::StatusCode::NOT_FOUND);

    let favicon = client
        .get(format!("{base}/favicon.ico"))
        .send()
        .await
        .unwrap();
    assert_eq!(favicon.status(), reqwest::StatusCode::OK);
    assert_eq!(
        favicon
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("image/svg+xml")
    );

    let mcp_no_auth = client
        .post(format!("{base}/mcp"))
        .header("Content-Type", "application/json")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(mcp_no_auth.status(), reqwest::StatusCode::UNAUTHORIZED);

    let shutdown_no_auth = client
        .post(format!("{base}/_internal/shutdown"))
        .send()
        .await
        .unwrap();
    assert_eq!(shutdown_no_auth.status(), reqwest::StatusCode::UNAUTHORIZED);

    shutdown.cancel();
    handle.await.unwrap();
}

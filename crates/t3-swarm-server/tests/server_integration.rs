use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{json, Value};
use t3_swarm_core::{
    repo::{self, AddMemberRequest, InitSwarmRequest, PostBoardRequest},
    MemberRole, PostKind, SwarmDb, WorkspaceMode,
};
use t3_swarm_server::run_server;
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

fn parse_sse_or_json(content_type: &str, body: &str) -> Value {
    if content_type.contains("text/event-stream") {
        let mut last = Value::Null;
        for line in body.lines() {
            if let Some(rest) = line.strip_prefix("data:") {
                let s = rest.trim();
                if !s.is_empty()
                    && let Ok(v) = serde_json::from_str::<Value>(s)
                {
                    last = v;
                }
            }
        }
        last
    } else {
        serde_json::from_str(body).expect("valid JSON response")
    }
}

#[tokio::test]
async fn server_rest_mcp_and_ui_end_to_end() {
    let db = SwarmDb::open_in_memory().unwrap();
    let token = "test-bearer-token-0123456789abcdef0123456789abcdef".to_string();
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

    // 1. Health & embedded UI SPA
    let health: Value = client
        .get(format!("{base}/healthz"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["ok"], true);
    assert_eq!(health["service"], "t3-swarm");

    let spa_html = client.get(format!("{base}/")).send().await.unwrap().text().await.unwrap();
    assert!(spa_html.contains("<!doctype html>") || spa_html.contains("<!DOCTYPE html>"));

    // 2. Unauthorized /mcp rejected with 401
    let unauth = client
        .post(format!("{base}/mcp"))
        .header("Content-Type", "application/json")
        .body(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

    // 3. MCP initialize -> notifications/initialized -> tools/list (30 tools + _meta.ui.resourceUri)
    let init_resp = client
        .post(format!("{base}/mcp"))
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {},
                    "clientInfo": { "name": "test-client", "version": "1.0.0" }
                }
            })
            .to_string(),
        )
        .send()
        .await
        .unwrap();
    assert!(init_resp.status().is_success(), "init status={}", init_resp.status());
    let session_id = init_resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let _ = init_resp.text().await.unwrap();

    // Send notifications/initialized
    let mut notif_req = client
        .post(format!("{base}/mcp"))
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string());
    if let Some(ref sid) = session_id {
        notif_req = notif_req.header("Mcp-Session-Id", sid);
    }
    let _ = notif_req.send().await.unwrap();

    // List tools
    let mut list_req = client
        .post(format!("{base}/mcp"))
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }).to_string());
    if let Some(ref sid) = session_id {
        list_req = list_req.header("Mcp-Session-Id", sid);
    }
    let list_resp = list_req.send().await.unwrap();
    let list_ct = list_resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let list_body = list_resp.text().await.unwrap();
    let list_json = parse_sse_or_json(&list_ct, &list_body);
    let tools = list_json["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 37, "expected 37 MCP tools, got {}", tools.len());
    let tool_names: Vec<&str> = tools
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    for expected_name in [
        "swarm_artifact_add",
        "swarm_usage_report",
        "swarm_telemetry",
        "swarm_critique",
        "swarm_checkpoint",
        "swarm_memory_put",
        "swarm_memory_search",
        "swarm_skill_search",
        "swarm_skill_upsert",
        "swarm_quota_route",
        "swarm_factory_init",
        "swarm_factory_gate",
        "swarm_resource_plan",
        "swarm_apply_plan",
        "swarm_domain_pack",
        "swarm_delivery_route",
        "swarm_skill_evaluate",
        "swarm_score_record",
        "swarm_blind_vote",
        "swarm_leaderboard",
    ] {
        assert!(
            tool_names.contains(&expected_name),
            "expected MCP tool '{expected_name}' to be listed"
        );
    }
    let open_ui_tool = tools.iter().find(|t| t["name"] == "swarm_open_ui").expect("swarm_open_ui present");
    assert_eq!(
        open_ui_tool["_meta"]["ui"]["resourceUri"],
        "ui://t3-swarm/dashboard"
    );

    // 4. Read MCP App resource ui://t3-swarm/dashboard
    let mut res_req = client
        .post(format!("{base}/mcp"))
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "resources/read",
                "params": { "uri": "ui://t3-swarm/dashboard" }
            })
            .to_string(),
        );
    if let Some(ref sid) = session_id {
        res_req = res_req.header("Mcp-Session-Id", sid);
    }
    let res_resp = res_req.send().await.unwrap();
    let res_ct = res_resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let res_body = res_resp.text().await.unwrap();
    let res_json = parse_sse_or_json(&res_ct, &res_body);
    let content0 = &res_json["result"]["contents"][0];
    assert_eq!(content0["mimeType"], "text/html;profile=mcp-app");
    assert!(content0["text"].as_str().unwrap().contains("<html"));

    // 5. Call swarm_init via MCP
    let mut call_req = client
        .post(format!("{base}/mcp"))
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "swarm_init",
                    "arguments": {
                        "title": "Integration Swarm",
                        "goal": "Verify end-to-end"
                    }
                }
            })
            .to_string(),
        );
    if let Some(ref sid) = session_id {
        call_req = call_req.header("Mcp-Session-Id", sid);
    }
    let call_resp = call_req.send().await.unwrap();
    let call_ct = call_resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let call_body = call_resp.text().await.unwrap();
    let call_json = parse_sse_or_json(&call_ct, &call_body);
    let sid = call_json["result"]["structuredContent"]["swarm"]["swarm_id"]
        .as_str()
        .expect("swarm_id returned")
        .to_string();
    assert!(sid.starts_with("swm_"));
    let content_blocks = call_json["result"]["content"]
        .as_array()
        .expect("content blocks array");
    assert!(content_blocks.len() >= 2, "expected summary + JSON text block");
    let json_block_text = content_blocks[1]["text"]
        .as_str()
        .expect("second content block must be text");
    let parsed_text_json: Value = serde_json::from_str(json_block_text)
        .expect("second content block must contain valid JSON");
    assert_eq!(parsed_text_json, call_json["result"]["structuredContent"]);

    // 6. Verify REST snapshot, events, inline-html, control
    let snap: Value = client
        .get(format!("{base}/api/v1/swarms/{sid}/snapshot"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(snap["swarm"]["swarm_id"], sid);
    assert_eq!(snap["latest_event_seq"], 1);

    let inline_html = client
        .get(format!("{base}/api/v1/swarms/{sid}/inline-html"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(inline_html.contains("Integration Swarm"));

    let ctrl_resp = client
        .post(format!("{base}/api/v1/swarms/{sid}/control"))
        .header("Origin", format!("http://127.0.0.1:{port}"))
        .json(&json!({ "action": { "type": "user_post", "body": "Hello from UI" } }))
        .send()
        .await
        .unwrap();
    assert_eq!(ctrl_resp.status(), reqwest::StatusCode::OK);

    let events: Value = client
        .get(format!("{base}/api/v1/swarms/{sid}/events?since_seq=1"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(events["events"].as_array().unwrap().len(), 1);
    assert_eq!(events["events"][0]["event_type"], "board.posted");

    // Cross-origin control request must be rejected with 403
    let evil = client
        .post(format!("{base}/api/v1/swarms/{sid}/control"))
        .header("Origin", "https://evil.example")
        .json(&json!({ "action": { "type": "pause" } }))
        .send()
        .await
        .unwrap();
    assert_eq!(evil.status(), reqwest::StatusCode::FORBIDDEN);

    shutdown.cancel();
    handle.await.unwrap();
}

async fn recv_next_event<S>(stream: &mut S, wait: Duration) -> Option<Value>
where
    S: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return None;
        }
        match tokio::time::timeout(remaining, stream.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => {
                let frame: Value = serde_json::from_str(&text).expect("valid WS JSON frame");
                if frame["type"] == "ping" {
                    continue;
                }
                if frame["type"] == "event" {
                    return Some(frame["event"].clone());
                }
            }
            Ok(Some(Ok(Message::Ping(_)))) | Ok(Some(Ok(Message::Pong(_)))) => continue,
            Ok(Some(Ok(Message::Close(_)))) | Ok(None) => return None,
            Ok(Some(Ok(_))) => continue,
            Ok(Some(Err(e))) => panic!("WebSocket error: {e}"),
            Err(_) => return None,
        }
    }
}

#[tokio::test]
async fn websocket_catchup_and_live_stream_ordered_and_deduplicated() {
    let db = SwarmDb::open_in_memory().unwrap();
    let swarm = repo::init_swarm(
        &db,
        &InitSwarmRequest {
            title: "WS Catchup Swarm".into(),
            goal: "Verify catch-up and live streaming".into(),
            ..Default::default()
        },
    )
    .unwrap()
    .data;
    let sid = swarm.swarm_id.clone();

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
            provider: None,
            model: None,
            model_options: None,
            t3_thread_id: Some("thr_coord".into()),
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

    // Exceed both the SQLite page size and broadcast capacity.
    for i in 1..=5001 {
        repo::post_board(
            &db,
            &PostBoardRequest {
                swarm_id: sid.clone(),
                author: Some("coordinator".into()),
                kind: PostKind::Update,
                body: format!("Catch-up message {i}"),
                task_id: None,
                reply_to_seq: None,
                metadata: None,
                client_request_id: None,
            },
        )
        .unwrap();
    }

    let expected_catchup = repo::get_snapshot(&db, &sid).unwrap().latest_event_seq;
    assert!(expected_catchup >= 4);

    let token = "test-ws-token-0123456789abcdef0123456789abcdef".to_string();
    let shutdown = CancellationToken::new();
    let (port_tx, port_rx) = oneshot::channel::<u16>();

    let srv_shutdown = shutdown.clone();
    let handle = tokio::spawn(async move {
        run_server(db, 0, token, 0, srv_shutdown, move |actual_port| {
            let _ = port_tx.send(actual_port);
        })
        .await
        .unwrap();
    });

    let port = port_rx.await.unwrap();
    let ws_url = format!("ws://127.0.0.1:{port}/api/v1/swarms/{sid}/ws?since_seq=0");
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut rejected = ws_url.clone().into_client_request().unwrap();
    rejected.headers_mut().insert("Origin", "https://untrusted.example".parse().unwrap());
    let rejected = tokio_tungstenite::connect_async(rejected).await.unwrap_err();
    match rejected {
        tokio_tungstenite::tungstenite::Error::Http(response) => assert_eq!(response.status(), 403),
        error => panic!("expected origin rejection, got {error}"),
    }
    let mut allowed = ws_url.clone().into_client_request().unwrap();
    allowed.headers_mut().insert("Origin", format!("http://127.0.0.1:{port}").parse().unwrap());
    let (mut browser_stream, _) = tokio_tungstenite::connect_async(allowed).await.unwrap();
    browser_stream.close(None).await.unwrap();
    // Native loopback clients without Origin remain supported.
    let (mut ws_stream, _) = tokio_tungstenite::connect_async(&ws_url).await.unwrap();

    // Receive all catch-up events in strict event_seq order
    for expected_seq in 1..=expected_catchup {
        let ev = recv_next_event(&mut ws_stream, Duration::from_secs(2))
            .await
            .unwrap_or_else(|| panic!("expected catch-up event_seq={expected_seq}"));
        assert_eq!(ev["event_seq"], expected_seq);
    }

    // Post one live board update via HTTP control endpoint
    let client = reqwest::Client::new();
    let live_body = "Live WS verification message";
    let resp = client
        .post(format!("http://127.0.0.1:{port}/api/v1/swarms/{sid}/control"))
        .header("Origin", format!("http://127.0.0.1:{port}"))
        .json(&json!({ "action": { "type": "user_post", "body": live_body } }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);

    // Live event arrives next with exact seq+1 and matching content
    let live_ev = recv_next_event(&mut ws_stream, Duration::from_secs(2))
        .await
        .expect("expected live board.posted event");
    assert_eq!(live_ev["event_seq"], expected_catchup + 1);
    assert_eq!(live_ev["event_type"], "board.posted");
    assert_eq!(live_ev["payload"]["post"]["body"], live_body);

    // No duplicate event frame should follow
    let dup = recv_next_event(&mut ws_stream, Duration::from_millis(250)).await;
    assert!(dup.is_none(), "unexpected duplicate WS event: {dup:?}");

    let _ = ws_stream.close(None).await;
    shutdown.cancel();
    handle.await.unwrap();
}

async fn mcp_call_tool(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    session_id: Option<&str>,
    id: u64,
    name: &str,
    arguments: Value,
) -> Value {
    let mut req = client
        .post(format!("{base}/mcp"))
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": {
                    "name": name,
                    "arguments": arguments
                }
            })
            .to_string(),
        );
    if let Some(sid) = session_id {
        req = req.header("Mcp-Session-Id", sid);
    }
    let resp = req.send().await.unwrap();
    let ct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let body = resp.text().await.unwrap();
    parse_sse_or_json(&ct, &body)
}

#[tokio::test]
async fn v2_mcp_profiles_factory_human_gate_and_tools_end_to_end() {
    let db = SwarmDb::open_in_memory().unwrap();
    let token = "test-v2-token-0123456789abcdef0123456789abcdef".to_string();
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

    // Initialize MCP session
    let init_resp = client
        .post(format!("{base}/mcp"))
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {},
                    "clientInfo": { "name": "test-v2-client", "version": "1.0.0" }
                }
            })
            .to_string(),
        )
        .send()
        .await
        .unwrap();
    assert!(init_resp.status().is_success());
    let session_id = init_resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let _ = init_resp.text().await.unwrap();
    let sid_opt = session_id.as_deref();

    let mut notif_req = client
        .post(format!("{base}/mcp"))
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string());
    if let Some(sid) = sid_opt {
        notif_req = notif_req.header("Mcp-Session-Id", sid);
    }
    let _ = notif_req.send().await.unwrap();

    // 1. Built-in profiles seeded automatically at startup
    let all_skills = mcp_call_tool(&client, &base, &token, sid_opt, 2, "swarm_skill_search", json!({})).await;
    let skill_list = all_skills["result"]["structuredContent"]["skills"]
        .as_array()
        .expect("skills array");
    for profile in ["profile-product-owner", "profile-business-analyst", "profile-brainstormer"] {
        assert!(skill_list.iter().any(|skill| skill["skill_id"] == profile));
    }
    assert!(skill_list.len() >= t3_swarm_core::profiles::BUILTIN_PROFILES.len());
    assert!(skill_list.iter().all(|skill| skill["content_md"] == ""));

    let prover_res = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        3,
        "swarm_skill_search",
        json!({ "query": "prover" }),
    )
    .await;
    assert!(prover_res["result"]["structuredContent"]["skills"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["skill_id"] == "profile-prover"));

    let quant_res = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        4,
        "swarm_skill_search",
        json!({ "query": "quant-analyst" }),
    )
    .await;
    let quant_entries = quant_res["result"]["structuredContent"]["skills"].as_array().unwrap();
    assert!(quant_entries.iter().any(|s| s["skill_id"] == "profile-quant-analyst"));
    assert_eq!(quant_entries[0]["skill_id"], "profile-quant-analyst");
    // Partial query returns lightweight metadata; exact skill_id returns full content_md.
    assert_eq!(quant_entries[0]["content_md"].as_str().unwrap(), "");

    let quant_detail = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        40,
        "swarm_skill_search",
        json!({ "query": "profile-quant-analyst" }),
    )
    .await;
    let detail_entries = quant_detail["result"]["structuredContent"]["skills"].as_array().unwrap();
    assert_eq!(detail_entries[0]["skill_id"], "profile-quant-analyst");
    assert!(!detail_entries[0]["content_md"].as_str().unwrap().is_empty());

    // 2. swarm_init with v2 options & trading_quant pipeline
    let init_sw = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        5,
        "swarm_init",
        json!({
            "title": "Quant Trading Swarm",
            "goal": "Verify v2 MCP tools and human gate",
            "max_spawn_depth": 3,
            "max_active_members": 6,
            "cost_budget_usd": 25.0,
            "token_budget": 100000,
            "pipeline_template": "trading_quant"
        }),
    )
    .await;
    let sw = &init_sw["result"]["structuredContent"]["swarm"];
    let swarm_id = sw["swarm_id"].as_str().expect("swarm_id").to_string();
    assert_eq!(sw["max_spawn_depth"], 3);
    assert_eq!(sw["max_active_members"], 6);
    assert_eq!(sw["token_budget"], 100000);
    assert_eq!(sw["pipeline_template"], "trading_quant");

    // 3. swarm_factory_init for trading_quant creates 7 gates incl. human_approval_gate
    let finit = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        6,
        "swarm_factory_init",
        json!({ "swarm_id": swarm_id, "template": "trading_quant" }),
    )
    .await;
    let gates = finit["result"]["structuredContent"]["stage_gates"]
        .as_array()
        .expect("stage_gates array");
    assert_eq!(gates.len(), 7);
    let human_gate = gates
        .iter()
        .find(|g| g["stage"] == "human_approval_gate")
        .expect("human_approval_gate present");
    assert_eq!(human_gate["requires_human_approval"], true);
    assert_eq!(human_gate["approved_by_human"], false);

    // 4. Normal stage gate can be passed by agent
    let pass_market = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        7,
        "swarm_factory_gate",
        json!({
            "swarm_id": swarm_id,
            "stage": "market_data",
            "status": "passed",
            "notes": "Ingested historical candles"
        }),
    )
    .await;
    assert_ne!(pass_market["result"]["isError"], true);
    assert_eq!(pass_market["result"]["structuredContent"]["stage_gate"]["status"], "passed");

    // 5. Attempting to approve requires_human_approval gate via MCP is BLOCKED (human_approved=false)
    let self_approve = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        8,
        "swarm_factory_gate",
        json!({
            "swarm_id": swarm_id,
            "stage": "human_approval_gate",
            "status": "passed",
            "notes": "Attempting agent self-approval",
            "human_approved": true
        }),
    )
    .await;
    assert_eq!(self_approve["result"]["isError"], true, "expected self-approval to fail: {self_approve}");
    assert_eq!(
        self_approve["result"]["structuredContent"]["error"]["code"],
        "CONFLICT"
    );
    let err_msg = self_approve["result"]["structuredContent"]["error"]["message"]
        .as_str()
        .unwrap_or("");
    assert!(
        err_msg.to_ascii_lowercase().contains("human approval"),
        "expected human approval error message, got: {err_msg}"
    );

    let list_gates = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        9,
        "swarm_factory_gate",
        json!({ "swarm_id": swarm_id, "action": "list" }),
    )
    .await;
    let listed_human_gate = list_gates["result"]["structuredContent"]["stage_gates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["stage"] == "human_approval_gate")
        .unwrap();
    assert_eq!(listed_human_gate["status"], "pending");
    assert_eq!(listed_human_gate["approved_by_human"], false);

    // 6. Smoke-test remaining v2 MCP tools
    let member_res = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        10,
        "swarm_add_member",
        json!({
            "swarm_id": swarm_id,
            "name": "coordinator",
            "role": "coordinator",
            "profile_id": "profile-quant-analyst",
            "can_spawn_helpers": true,
            "post_brief": false
        }),
    )
    .await;
    assert_ne!(member_res["result"]["isError"], true);
    assert_eq!(
        member_res["result"]["structuredContent"]["members"][0]["profile_id"],
        "profile-quant-analyst"
    );

    let upd_member_res = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        101,
        "swarm_update_member",
        json!({
            "swarm_id": swarm_id,
            "member": "coordinator",
            "profile_id": "profile-backend-general"
        }),
    )
    .await;
    assert_ne!(upd_member_res["result"]["isError"], true);
    assert_eq!(
        upd_member_res["result"]["structuredContent"]["member"]["profile_id"],
        "profile-backend-general"
    );

    let art_res = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        11,
        "swarm_artifact_add",
        json!({
            "swarm_id": swarm_id,
            "member": "coordinator",
            "kind": "proof_report",
            "title": "Backtest Invariant Report",
            "path_or_url": "reports/backtest.md",
            "slot": "After",
            "viewport": "Desktop",
            "comparison_group": "backtest-summary",
            "how_to_test": "cargo test --workspace",
            "scope_summary": "Add dossier metadata fields",
            "implementation_notes": "With @coordinator in v2_repo.rs"
        }),
    )
    .await;
    assert_ne!(art_res["result"]["isError"], true);
    let art_json = &art_res["result"]["structuredContent"]["artifact"];
    assert_eq!(art_json["kind"], "proof_report");
    assert_eq!(art_json["metadata"]["slot"], "after");
    assert_eq!(art_json["metadata"]["viewport"], "desktop");
    assert_eq!(art_json["metadata"]["comparison_group"], "backtest-summary");
    assert_eq!(art_json["metadata"]["how_to_test"], "cargo test --workspace");
    assert_eq!(art_json["metadata"]["scope_summary"], "Add dossier metadata fields");
    assert_eq!(
        art_json["metadata"]["implementation_notes"],
        "With @coordinator in v2_repo.rs"
    );

    let bad_art_res = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        110,
        "swarm_artifact_add",
        json!({
            "swarm_id": swarm_id,
            "kind": "screenshot",
            "title": "Invalid slot capture",
            "path_or_url": "reports/bad.png",
            "slot": "middle"
        }),
    )
    .await;
    assert_eq!(bad_art_res["result"]["isError"], true);

    let usage_res = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        12,
        "swarm_usage_report",
        json!({
            "swarm_id": swarm_id,
            "member": "coordinator",
            "provider": "anthropic",
            "model": "claude-sonnet-4",
            "turn_ref": "v2-t1",
            "input_tokens": 2000,
            "output_tokens": 500,
            "cost_usd": 0.25
        }),
    )
    .await;
    assert_ne!(usage_res["result"]["isError"], true);

    let tel_res = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        13,
        "swarm_telemetry",
        json!({ "swarm_id": swarm_id }),
    )
    .await;
    assert_ne!(tel_res["result"]["isError"], true);
    assert_eq!(tel_res["result"]["structuredContent"]["total_tokens"], 2500);

    let crit_post = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        14,
        "swarm_critique",
        json!({
            "swarm_id": swarm_id,
            "author": "coordinator",
            "stance": "critique",
            "severity": "major",
            "evidence_ref": "reports/backtest.md:12",
            "claim": "Slippage estimate omitted"
        }),
    )
    .await;
    assert_ne!(crit_post["result"]["isError"], true);
    let crit_list = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        15,
        "swarm_critique",
        json!({ "swarm_id": swarm_id, "action": "list" }),
    )
    .await;
    assert_eq!(crit_list["result"]["structuredContent"]["critiques"].as_array().unwrap().len(), 1);

    let ck_save = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        16,
        "swarm_checkpoint",
        json!({
            "swarm_id": swarm_id,
            "member": "coordinator",
            "summary": "Completed initial market data ingestion"
        }),
    )
    .await;
    assert_ne!(ck_save["result"]["isError"], true);
    let ck_list = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        17,
        "swarm_checkpoint",
        json!({ "swarm_id": swarm_id, "action": "list" }),
    )
    .await;
    assert_eq!(ck_list["result"]["structuredContent"]["checkpoints"].as_array().unwrap().len(), 1);

    let mem_put = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        18,
        "swarm_memory_put",
        json!({
            "repo_scope": "quant-lab",
            "tier": "lesson",
            "title": "Slippage modeling rule",
            "content": "Include basis-point slippage in paper simulations."
        }),
    )
    .await;
    assert_ne!(mem_put["result"]["isError"], true);
    let mem_search = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        19,
        "swarm_memory_search",
        json!({ "query": "slippage", "repo_scope": "quant-lab" }),
    )
    .await;
    assert_eq!(mem_search["result"]["structuredContent"]["memories"].as_array().unwrap().len(), 1);

    let skill_upsert = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        20,
        "swarm_skill_upsert",
        json!({
            "skill_id": "custom-risk-check",
            "domain": "finance",
            "title": "Custom Risk Checklist",
            "source_type": "local_skill",
            "content_md": "# Custom Risk Checklist\n- Verify drawdown cap."
        }),
    )
    .await;
    assert_ne!(skill_upsert["result"]["isError"], true);
    assert_eq!(skill_upsert["result"]["structuredContent"]["skill"]["skill_id"], "custom-risk-check");

    let quota_rep = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        21,
        "swarm_quota_route",
        json!({
            "action": "report",
            "provider": "openai",
            "model": "gpt-5",
            "status": "exhausted",
            "reason": "429"
        }),
    )
    .await;
    assert_ne!(quota_rep["result"]["isError"], true);
    let quota_rt = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        22,
        "swarm_quota_route",
        json!({
            "action": "route",
            "swarm_id": swarm_id,
            "role_or_profile": "worker",
            "fallback_candidates": [
                { "provider": "openai", "model": "gpt-5", "options": {} },
                { "provider": "anthropic", "model": "claude-sonnet-4", "options": {} }
            ]
        }),
    )
    .await;
    assert_ne!(quota_rt["result"]["isError"], true);
    assert_eq!(quota_rt["result"]["structuredContent"]["route"]["decision"], "failover");
    assert_eq!(quota_rt["result"]["structuredContent"]["route"]["provider"], "anthropic");

    // 7. Smoke-test swarm_resource_plan with explicit DAG tasks
    let plan_res = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        23,
        "swarm_resource_plan",
        json!({
            "tasks": [
                { "task_id": "spec", "tier": "light_io", "est_duration_secs": 20.0, "depends_on": [] },
                { "task_id": "build", "tier": "heavy_build", "est_duration_secs": 180.0, "depends_on": ["spec"] }
            ]
        }),
    )
    .await;
    assert_ne!(plan_res["result"]["isError"], true);
    let plan_sc = &plan_res["result"]["structuredContent"];
    assert_eq!(plan_sc["source"], "explicit_tasks");
    assert!(plan_sc["logical_cpus"].as_u64().unwrap_or(0) >= 1);
    assert!(plan_sc["recommended_slots"]["max_total_agents"].as_u64().unwrap_or(0) >= 1);
    assert!(plan_sc["recommended_env"]["CARGO_BUILD_JOBS"].is_string());
    assert!(plan_sc["recommended_env"]["NODE_OPTIONS"].is_string());
    assert!(plan_sc["recommended_env"]["RAYON_NUM_THREADS"].is_string());
    let waves = plan_sc["waves"].as_array().expect("waves array");
    assert_eq!(waves.len(), 2);
    assert_eq!(waves[0]["tasks"][0]["task_id"], "spec");
    assert_eq!(waves[1]["tasks"][0]["task_id"], "build");

    // Smoke-test swarm_resource_plan auto-reading open tasks from swarm_id
    let auto_task_res = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        24,
        "swarm_task_create",
        json!({
            "swarm_id": swarm_id,
            "title": "Run cargo test verification",
            "verification_cmd": "cargo test --workspace"
        }),
    )
    .await;
    assert_ne!(auto_task_res["result"]["isError"], true);
    let auto_plan = mcp_call_tool(
        &client,
        &base,
        &token,
        sid_opt,
        25,
        "swarm_resource_plan",
        json!({ "swarm_id": swarm_id }),
    )
    .await;
    assert_ne!(auto_plan["result"]["isError"], true);
    assert_eq!(auto_plan["result"]["structuredContent"]["source"], "swarm_tasks");
    assert_eq!(
        auto_plan["result"]["structuredContent"]["waves"][0]["tasks"][0]["tier"],
        "heavy_build"
    );

    let before = mcp_call_tool(
        &client, &base, &token, sid_opt, 26, "swarm_get", json!({ "swarm_id": swarm_id }),
    ).await;
    let before_snapshot = &before["result"]["structuredContent"];
    let mut delivery = json!({
        "swarm_id": swarm_id,
        "client_request_id": "delivery-test-v1",
        "plan": [
            {
                "key": "verify",
                "title": "Verify output",
                "description": "Check the saved report after it is written.",
                "acceptance_criteria": ["The report has a results table."],
                "depends_on": ["write"],
                "profile_id": "profile-does-not-exist"
            },
            {
                "key": "write",
                "title": "Write report",
                "description": "Save the results in the workspace.",
                "acceptance_criteria": ["The report has a results table."],
                "owned_paths": ["docs/report.md"],
                "profile_id": "profile-backend-rust",
                "workload_tier": "light_io",
                "est_duration_secs": 45
            }
        ]
    });
    let rejected = mcp_call_tool(
        &client, &base, &token, sid_opt, 27, "swarm_apply_plan", delivery.clone(),
    ).await;
    assert_eq!(rejected["result"]["isError"], true);
    let unchanged = mcp_call_tool(
        &client, &base, &token, sid_opt, 28, "swarm_get", json!({ "swarm_id": swarm_id }),
    ).await;
    assert_eq!(unchanged["result"]["structuredContent"]["tasks"], before_snapshot["tasks"]);
    assert_eq!(
        unchanged["result"]["structuredContent"]["latest_event_seq"],
        before_snapshot["latest_event_seq"],
    );

    delivery["plan"][0]["profile_id"] = json!("profile-qa-e2e");
    let mut cyclic = delivery.clone();
    cyclic["plan"][1]["depends_on"] = json!(["verify"]);
    let cycle = mcp_call_tool(
        &client, &base, &token, sid_opt, 29, "swarm_apply_plan", cyclic,
    ).await;
    assert_eq!(cycle["result"]["isError"], true);

    let mut conflict = delivery.clone();
    conflict["plan"][0]["depends_on"] = json!([]);
    conflict["plan"][0]["owned_paths"] = json!(["DOCS"]);
    let overlap = mcp_call_tool(
        &client, &base, &token, sid_opt, 30, "swarm_apply_plan", conflict,
    ).await;
    assert_eq!(overlap["result"]["isError"], true);

    let applied = mcp_call_tool(
        &client, &base, &token, sid_opt, 31, "swarm_apply_plan", delivery.clone(),
    ).await;
    assert_ne!(applied["result"]["isError"], true, "{applied:?}");
    let applied = &applied["result"]["structuredContent"];
    assert_eq!(applied["tasks"].as_array().unwrap().len(), 2);
    assert_eq!(applied["tasks"][0]["metadata"]["workload_tier"], "light_io");
    assert_eq!(applied["tasks"][0]["metadata"]["acceptance_criteria"][0], "The report has a results table.");
    let write_id = &applied["task_ids"]["write"];
    let verify_id = &applied["task_ids"]["verify"];
    let retried = mcp_call_tool(
        &client, &base, &token, sid_opt, 32, "swarm_apply_plan", delivery,
    ).await;
    assert_eq!(retried["result"]["structuredContent"]["idempotent_replay"], true);
    assert_eq!(retried["result"]["structuredContent"]["task_ids"], applied["task_ids"]);

    let ready = mcp_call_tool(
        &client, &base, &token, sid_opt, 33, "swarm_task_ready", json!({ "swarm_id": swarm_id }),
    ).await;
    let ready_tasks = ready["result"]["structuredContent"]["tasks"].as_array().unwrap();
    assert!(ready_tasks.iter().any(|task| task["task_id"] == *write_id));
    assert!(!ready_tasks.iter().any(|task| task["task_id"] == *verify_id));

    let claim_args = |task_id| json!({
        "swarm_id": swarm_id,
        "task_id": task_id,
        "expected_status": "pending",
        "status": "in_progress"
    });
    let not_ready = mcp_call_tool(
        &client, &base, &token, sid_opt, 34, "swarm_task_update", claim_args(verify_id),
    ).await;
    assert_eq!(not_ready["result"]["isError"], true);
    let claimed = mcp_call_tool(
        &client, &base, &token, sid_opt, 35, "swarm_task_update", claim_args(write_id),
    ).await;
    assert_ne!(claimed["result"]["isError"], true, "{claimed:?}");
    let duplicate = mcp_call_tool(
        &client, &base, &token, sid_opt, 36, "swarm_task_update", claim_args(write_id),
    ).await;
    assert_eq!(duplicate["result"]["isError"], true);

    // --- domain packs ---
    let call = |id: u64, tool: &'static str, args: Value| {
        let (client, base, token) = (&client, &base, &token);
        async move {
            mcp_call_tool(client, base, token, sid_opt, id, tool, args).await["result"].clone()
        }
    };

    let listed = call(100, "swarm_domain_pack", json!({})).await;
    let packs = listed["structuredContent"]["packs"].as_array().expect("packs");
    for id in ["economics", "physics", "biology-biomedicine", "chemistry", "earth-climate", "math-science"] {
        assert!(packs.iter().any(|p| p["pack_id"] == id), "missing pack {id}");
    }

    let found = call(101, "swarm_domain_pack", json!({ "task": "chemistry reaction synthesis yield" })).await;
    let found = &found["structuredContent"];
    assert_eq!(found["matched_builtin"], true);
    assert_eq!(found["pack"]["pack_id"], "chemistry");
    assert_eq!(found["candidates"][0]["pack_id"], "chemistry");

    let unseen = call(102, "swarm_domain_pack", json!({ "task": "hydroponic greenhouse nutrient dosing controller" })).await;
    let unseen = &unseen["structuredContent"];
    assert_eq!(unseen["matched_builtin"], false);
    assert_eq!(unseen["pack"]["synthesized"], true);
    assert!(!unseen["custom_stages"].as_array().unwrap().is_empty());

    let unknown = call(103, "swarm_domain_pack", json!({ "pack_id": "nope" })).await;
    assert_eq!(unknown["isError"], true);
    let both_pack_args = call(1031, "swarm_domain_pack", json!({ "pack_id": "chemistry", "task": "Build an app" })).await;
    assert_eq!(both_pack_args["isError"], true, "pack_id and task must be mutually exclusive");

    let sw = call(104, "swarm_init", json!({ "title": "Pack swarm" })).await;
    let pack_swarm = sw["structuredContent"]["swarm"]["swarm_id"].as_str().unwrap().to_string();

    let bad_tpl = call(1041, "swarm_factory_init", json!({ "swarm_id": pack_swarm, "template": "nonexistent_tpl" })).await;
    assert_eq!(bad_tpl["isError"], true, "unknown template must fail loudly");

    let bad = call(105, "swarm_factory_init", json!({ "swarm_id": pack_swarm, "pack_id": "nope" })).await;
    assert_eq!(bad["isError"], true, "unknown pack must not fall back to a preset");
    let both = call(106, "swarm_factory_init", json!({
        "swarm_id": pack_swarm,
        "pack_id": "chemistry",
        "custom_stages": [{ "stage": "a", "name": "A" }]
    })).await;
    assert_eq!(both["isError"], true, "custom stages must not override a pack's gates");

    let init = call(107, "swarm_factory_init", json!({ "swarm_id": pack_swarm, "pack_id": "chemistry" })).await;
    let policy = &init["structuredContent"]["gate_enforcement"];
    assert_eq!(policy["human_approval"], "daemon_enforced_when_required");
    assert_eq!(policy["statistical_checks"], "daemon_enforced_when_eval_present");
    assert_eq!(policy["pack_artifact_requirements"], "coordinator_review");
    let gates = init["structuredContent"]["stage_gates"].as_array().expect("pack gates");
    assert!(gates.iter().any(|g| g["stage"] == "human_approval_gate" && g["requires_human_approval"] == true));

    for (id, status) in [(108, "passed"), (109, "waived")] {
        let res = call(id, "swarm_factory_gate", json!({
            "swarm_id": pack_swarm, "stage": "human_approval_gate", "status": status
        })).await;
        assert_eq!(res["isError"], true, "agent set human gate to {status}: {res}");
    }

    let route = call(110, "swarm_delivery_route", json!({
        "bounded": true,
        "test_plan_known": true,
        "cross_component": false,
        "architecture_or_data_change": false,
        "material_uncertainty": false,
        "requires_approval": false
    })).await;
    assert_eq!(route["structuredContent"]["route"], "quick_flow");

    let delivery = call(111, "swarm_init", json!({ "title": "Quick Flow readiness" })).await;
    let delivery_id = &delivery["structuredContent"]["swarm"]["swarm_id"];
    let reviewer = call(112, "swarm_add_member", json!({
        "swarm_id": delivery_id, "name": "reviewer", "role": "verifier", "post_brief": false
    })).await;
    assert_ne!(reviewer["isError"], true);
    let gate = call(113, "swarm_factory_init", json!({
        "swarm_id": delivery_id,
        "template": "quick_flow",
        "custom_stages": [
            {"stage":"implementation_readiness","name":"Implementation readiness","requires_human_approval":false}
        ]
    })).await;
    assert_ne!(gate["isError"], true);
    let task = call(114, "swarm_task_create", json!({
        "swarm_id": delivery_id, "title": "Fix rendering regression"
    })).await;
    let claim = json!({
        "swarm_id": delivery_id, "task_id": task["structuredContent"]["task"]["task_id"],
        "expected_status": "pending", "status": "in_progress"
    });
    assert_eq!(call(115, "swarm_task_update", claim.clone()).await["isError"], true);
    let mut decision = json!({
        "swarm_id": delivery_id, "stage": "implementation_readiness",
        "status": "passed", "member": "reviewer"
    });
    assert_eq!(call(116, "swarm_factory_gate", decision.clone()).await["isError"], true);
    decision["notes"] = json!("Scope and test command verified against existing rendering fixture.");
    assert_ne!(call(117, "swarm_factory_gate", decision).await["isError"], true);
    assert_ne!(call(118, "swarm_task_update", claim).await["isError"], true);

    let evaluation = call(119, "swarm_skill_evaluate", json!({
        "cases": [
            {"id":"normal","kind":"representative","baseline_passed":true,"candidate_passed":true,"evidence":"fixture 1"},
            {"id":"edge","kind":"boundary","baseline_passed":true,"candidate_passed":true,"evidence":"fixture 2"},
            {"id":"unexpected","kind":"adversarial","baseline_passed":true,"candidate_passed":false,"evidence":"fixture 3"}
        ],
        "review_blockers": []
    })).await;
    assert_eq!(evaluation["structuredContent"]["passed"], false);

    // --- anti-gaming agent scoring & blind commit-reveal ---
    let self_score = call(120, "swarm_score_record", json!({
        "event_ref": "int-self",
        "agent_key": "worker-a",
        "scorer_key": "worker-a",
        "model_family": "anthropic",
        "kind": "task_first_pass",
        "outcome": true,
        "evidence_ref": "test:ok"
    })).await;
    assert_eq!(self_score["isError"], true);

    let scored = call(121, "swarm_score_record", json!({
        "swarm_id": pack_swarm,
        "event_ref": "int-ok-1",
        "agent_key": "worker-a",
        "scorer_key": "verifier-b",
        "domain": "rust",
        "model_family": "anthropic",
        "kind": "task_first_pass",
        "outcome": true,
        "confidence": 0.9,
        "evidence_ref": "cargo test --workspace",
        "tokens_used": 1200,
        "cost_usd": 0.04
    })).await;
    assert_ne!(scored["isError"], true);
    assert_eq!(scored["structuredContent"]["rating"]["sample_count"], 1);

    let board = call(122, "swarm_leaderboard", json!({ "domain": "rust", "include_events_for": "worker-a" })).await;
    assert_eq!(board["structuredContent"]["entries"][0]["agent_key"], "worker-a");
    assert_eq!(board["structuredContent"]["events"].as_array().unwrap().len(), 1);

    let lb_http: Value = client
        .get(format!("{base}/api/v1/scoring/leaderboard?domain=rust"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(lb_http["count"], 1);
    assert_eq!(lb_http["entries"][0]["agent_key"], "worker-a");

    let rel_http: Value = client
        .get(format!("{base}/api/v1/swarms/{pack_swarm}/reliability"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rel_http["swarm_id"], pack_swarm);

    // Cross-swarm event_ref scoping: same event_ref in a second swarm succeeds independently
    let sw2 = call(123, "swarm_init", json!({ "title": "Second scoring swarm" })).await;
    let swarm2 = sw2["structuredContent"]["swarm"]["swarm_id"].as_str().unwrap().to_string();
    let scored_sw2 = call(124, "swarm_score_record", json!({
        "swarm_id": swarm2,
        "event_ref": "int-ok-1",
        "agent_key": "worker-a",
        "scorer_key": "verifier-b",
        "domain": "rust",
        "model_family": "anthropic",
        "kind": "task_first_pass",
        "outcome": true,
        "evidence_ref": "cargo test --workspace"
    })).await;
    assert_ne!(scored_sw2["isError"], true);
    let board_sw1 = call(125, "swarm_leaderboard", json!({
        "domain": "rust",
        "swarm_id": pack_swarm,
        "include_events_for": "worker-a"
    })).await;
    assert_eq!(board_sw1["structuredContent"]["events"].as_array().unwrap().len(), 1);

    // Same event_ref in same swarm with mismatched payload conflicts
    let conflict = call(126, "swarm_score_record", json!({
        "swarm_id": pack_swarm,
        "event_ref": "int-ok-1",
        "agent_key": "worker-a",
        "scorer_key": "verifier-b",
        "domain": "rust",
        "model_family": "anthropic",
        "kind": "task_rework",
        "outcome": false,
        "evidence_ref": "different"
    })).await;
    assert_eq!(conflict["isError"], true);

    // Blind commit-reveal-evaluate round via MCP
    let c1 = t3_swarm_core::reliability::compute_commitment_hash(true, 0.85, "n1", "s1").unwrap();
    let c2 = t3_swarm_core::reliability::compute_commitment_hash(true, 0.90, "n2", "s2").unwrap();
    let commit1 = call(127, "swarm_blind_vote", json!({
        "action": "commit",
        "swarm_id": pack_swarm,
        "target_id": "tsk-bv",
        "round": 1,
        "voter_id": "verifier-a",
        "model_family": "anthropic",
        "commitment_hash": c1
    })).await;
    assert_ne!(commit1["isError"], true, "commit1 failed: {commit1}");
    let commit2 = call(128, "swarm_blind_vote", json!({
        "action": "commit",
        "swarm_id": pack_swarm,
        "target_id": "tsk-bv",
        "round": 1,
        "voter_id": "verifier-b",
        "model_family": "openai",
        "commitment_hash": c2
    })).await;
    assert_ne!(commit2["isError"], true, "commit2 failed: {commit2}");

    // Reveal first vote: incomplete round must redact revealed values in list
    let rev1 = call(129, "swarm_blind_vote", json!({
        "action": "reveal",
        "swarm_id": pack_swarm,
        "target_id": "tsk-bv",
        "round": 1,
        "voter_id": "verifier-a",
        "vote": true,
        "confidence": 0.85,
        "nonce": "n1",
        "salt": "s1"
    })).await;
    assert_ne!(rev1["isError"], true, "rev1 failed: {rev1}");
    let mid_list = call(130, "swarm_blind_vote", json!({
        "action": "list",
        "swarm_id": pack_swarm,
        "target_id": "tsk-bv",
        "round": 1
    })).await;
    let mid_votes = mid_list["structuredContent"]["votes"].as_array().unwrap();
    assert!(mid_votes.iter().all(|v| v["revealed_vote"].is_null()));

    // Reveal second vote & evaluate round
    let rev2 = call(131, "swarm_blind_vote", json!({
        "action": "reveal",
        "swarm_id": pack_swarm,
        "target_id": "tsk-bv",
        "round": 1,
        "voter_id": "verifier-b",
        "vote": true,
        "confidence": 0.90,
        "nonce": "n2",
        "salt": "s2"
    })).await;
    assert_ne!(rev2["isError"], true, "rev2 failed: {rev2}");
    let eval_bv = call(132, "swarm_blind_vote", json!({
        "action": "evaluate",
        "swarm_id": pack_swarm,
        "target_id": "tsk-bv",
        "round": 1,
        "domain": "rust"
    })).await;
    assert_ne!(eval_bv["isError"], true, "evaluate failed: {eval_bv}");
    assert!(eval_bv["structuredContent"]["aggregation"]["posterior_prob"].as_f64().unwrap() > 0.5);

    shutdown.cancel();
    handle.await.unwrap();
}

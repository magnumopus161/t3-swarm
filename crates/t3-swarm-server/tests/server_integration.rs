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
                if !s.is_empty() {
                    if let Ok(v) = serde_json::from_str::<Value>(s) {
                        last = v;
                    }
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

    // 3. MCP initialize -> notifications/initialized -> tools/list (17 tools + _meta.ui.resourceUri)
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
    assert_eq!(tools.len(), 17, "expected 17 MCP tools, got {}", tools.len());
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

    for i in 1..=2 {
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

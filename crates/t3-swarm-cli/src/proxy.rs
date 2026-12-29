use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::daemon::ensure_daemon;
use t3_swarm_core::{DaemonDiscovery, RuntimePaths};

fn sanitize_stdin_line(line: &str) -> &str {
    line.trim_start_matches('\u{feff}').trim()
}

fn is_initialize_request(payload: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(payload)
        .ok()
        .and_then(|v| v.get("method").and_then(|m| m.as_str()).map(|s| s == "initialize"))
        .unwrap_or(false)
}

async fn reinitialize_session(
    client: &reqwest::Client,
    disc: &DaemonDiscovery,
    session_id: &mut Option<String>,
    init_payload: &str,
) -> Result<(), String> {
    let url = format!("http://127.0.0.1:{}/mcp", disc.port);
    let init_resp = client
        .post(&url)
        .header("Authorization", format!("Bearer {}", disc.token))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(init_payload.to_string())
        .send()
        .await
        .map_err(|e| format!("failed re-initializing MCP session: {e}"))?;

    if !init_resp.status().is_success() {
        let status = init_resp.status();
        let body = init_resp.text().await.unwrap_or_default();
        return Err(format!("failed re-initializing MCP session: HTTP {status}: {body}"));
    }

    if let Some(sid) = init_resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        && !sid.is_empty()
    {
        *session_id = Some(sid.to_string());
    }

    // Drain body so the connection returns cleanly to the pool.
    let _ = init_resp.bytes().await;

    let mut notif_req = client
        .post(&url)
        .header("Authorization", format!("Bearer {}", disc.token))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.to_string());
    if let Some(sid) = session_id.as_ref() {
        notif_req = notif_req.header("Mcp-Session-Id", sid);
    }
    let notif_resp = notif_req
        .send()
        .await
        .map_err(|e| format!("failed sending notifications/initialized during session recovery: {e}"))?;
    if !notif_resp.status().is_success() {
        let status = notif_resp.status();
        let body = notif_resp.text().await.unwrap_or_default();
        return Err(format!(
            "failed sending notifications/initialized during session recovery: HTTP {status}: {body}"
        ));
    }
    let _ = notif_resp.bytes().await;
    Ok(())
}

/// Send one JSON-RPC payload, retrying once (and re-initializing the MCP session if cached)
/// after a transport error, rotated bearer token (401), or stale session ID (404).
async fn send_mcp(
    client: &reqwest::Client,
    paths: &RuntimePaths,
    disc: &mut DaemonDiscovery,
    session_id: &mut Option<String>,
    init_payload: Option<&str>,
    payload: &str,
) -> Result<reqwest::Response, String> {
    let mut attempt = 0;
    loop {
        let url = format!("http://127.0.0.1:{}/mcp", disc.port);
        let mut req = client
            .post(&url)
            .header("Authorization", format!("Bearer {}", disc.token))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .body(payload.to_string());
        if let Some(sid) = session_id.as_ref() {
            req = req.header("Mcp-Session-Id", sid);
        }
        match req.send().await {
            // Daemon restarted (new bearer token or lost in-memory session): reload daemon.json and re-init.
            Ok(r) if attempt == 0 && (r.status() == reqwest::StatusCode::UNAUTHORIZED
                || (r.status() == reqwest::StatusCode::NOT_FOUND && session_id.is_some())) =>
            {
                let status = r.status();
                tracing::warn!(%status, "daemon rejected MCP session or token; recovering session");
                *disc = ensure_daemon(paths).await?;
                *session_id = None;
                if let Some(init) = init_payload
                    && !is_initialize_request(payload)
                {
                    reinitialize_session(client, disc, session_id, init).await?;
                }
                attempt += 1;
            }
            Ok(r) => return Ok(r),
            Err(e) if attempt == 0 => {
                tracing::warn!(error = %e, "daemon request failed; ensuring daemon and retrying once");
                *disc = ensure_daemon(paths).await?;
                *session_id = None;
                if let Some(init) = init_payload
                    && !is_initialize_request(payload)
                {
                    reinitialize_session(client, disc, session_id, init).await?;
                }
                attempt += 1;
            }
            Err(e) => return Err(format!("failed forwarding MCP request to daemon: {e}")),
        }
    }
}

/// Thin `stdio` <-> Streamable HTTP `/mcp` proxy.
/// CRITICAL: NEVER write diagnostics/logs to stdout — stdout is reserved exclusively for JSON-RPC 2.0 lines.
pub async fn run_mcp_proxy(paths: &RuntimePaths) -> Result<(), String> {
    let mut disc = ensure_daemon(paths).await?;
    let client = reqwest::Client::builder()
        .build()
        .map_err(|e| format!("failed to build HTTP client: {e}"))?;

    let stdin = tokio::io::stdin();
    let mut lines = BufReader::new(stdin).lines();
    let mut stdout = tokio::io::stdout();
    let mut session_id: Option<String> = None;
    let mut init_payload: Option<String> = None;

    while let Some(line) = lines
        .next_line()
        .await
        .map_err(|e| format!("stdin read error: {e}"))?
    {
        let trimmed = sanitize_stdin_line(&line);
        if trimmed.is_empty() {
            continue;
        }
        if is_initialize_request(trimmed) {
            init_payload = Some(trimmed.to_string());
        }

        let resp = send_mcp(
            &client,
            paths,
            &mut disc,
            &mut session_id,
            init_payload.as_deref(),
            trimmed,
        )
        .await?;

        if let Some(sid) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            && !sid.is_empty()
        {
            session_id = Some(sid.to_string());
        }

        let status = resp.status();
        if status == reqwest::StatusCode::ACCEPTED || status == reqwest::StatusCode::NO_CONTENT {
            continue;
        }

        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();

        let body = resp
            .text()
            .await
            .map_err(|e| format!("failed reading daemon MCP response body: {e}"))?;

        if !status.is_success() {
            tracing::error!(status = %status, body = %body, "daemon returned non-success status for /mcp");
            if let Ok(req_json) = serde_json::from_str::<serde_json::Value>(trimmed)
                && let Some(id) = req_json.get("id")
            {
                let err_rpc = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {
                        "code": -32603,
                        "message": format!("t3-swarm daemon HTTP {status}: {body}")
                    }
                });
                let out = format!("{}\n", serde_json::to_string(&err_rpc).unwrap());
                stdout.write_all(out.as_bytes()).await.map_err(|e| e.to_string())?;
                stdout.flush().await.map_err(|e| e.to_string())?;
            }
            continue;
        }

        if content_type.contains("text/event-stream") {
            // Forward each SSE `data:` JSON payload as one newline-delimited JSON-RPC frame
            let mut data_buf: Vec<&str> = Vec::new();
            for raw_line in body.lines() {
                if raw_line.is_empty() {
                    if !data_buf.is_empty() {
                        let joined = data_buf.join("\n");
                        data_buf.clear();
                        let compact = joined.trim();
                        if !compact.is_empty() {
                            stdout
                                .write_all(format!("{compact}\n").as_bytes())
                                .await
                                .map_err(|e| e.to_string())?;
                            stdout.flush().await.map_err(|e| e.to_string())?;
                        }
                    }
                    continue;
                }
                if let Some(rest) = raw_line.strip_prefix("data:") {
                    data_buf.push(rest.trim_start());
                }
            }
            if !data_buf.is_empty() {
                let joined = data_buf.join("\n");
                let compact = joined.trim();
                if !compact.is_empty() {
                    stdout
                        .write_all(format!("{compact}\n").as_bytes())
                        .await
                        .map_err(|e| e.to_string())?;
                    stdout.flush().await.map_err(|e| e.to_string())?;
                }
            }
        } else {
            let compact = body.trim();
            if !compact.is_empty() {
                stdout
                    .write_all(format!("{compact}\n").as_bytes())
                    .await
                    .map_err(|e| e.to_string())?;
                stdout.flush().await.map_err(|e| e.to_string())?;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_stdin_line_strips_utf8_bom_and_crlf() {
        let raw = "\u{feff}  {\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}  \r\n";
        let cleaned = sanitize_stdin_line(raw);
        assert_eq!(
            cleaned,
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}"
        );
        let parsed: serde_json::Value = serde_json::from_str(cleaned).unwrap();
        assert_eq!(parsed["id"], 1);
        assert_eq!(parsed["method"], "tools/list");
        assert_eq!(sanitize_stdin_line("\u{feff}  \r\n"), "");
    }

    fn stale_discovery() -> DaemonDiscovery {
        DaemonDiscovery {
            pid: 1,
            port: 0,
            token: String::new(),
            started_at: String::new(),
            version: "1.0.0".into(),
        }
    }

    /// A daemon restart rotates the bearer token; a long-lived proxy must pick up the new one.
    #[tokio::test]
    async fn send_mcp_reloads_token_after_401() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (mut sock, _) = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap();
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let (status, body) = if req.starts_with("GET /healthz") {
                        ("200 OK", r#"{"service":"t3-swarm"}"#)
                    } else if req.contains("Bearer new-token") {
                        ("200 OK", "{}")
                    } else {
                        ("401 Unauthorized", "{}")
                    };
                    let res = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    sock.write_all(res.as_bytes()).await.unwrap();
                });
            }
        });

        let home = std::env::temp_dir().join(format!("t3-swarm-401-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let paths = RuntimePaths {
            discovery_path: home.join("daemon.json"),
            lock_path: home.join("daemon.lock"),
            db_path: home.join("swarm.db"),
            home: home.clone(),
        };
        let fresh = DaemonDiscovery {
            port,
            token: "new-token".into(),
            ..stale_discovery()
        };
        crate::daemon::write_discovery_atomic(&paths, &fresh).unwrap();
        let mut disc = DaemonDiscovery {
            port,
            token: "old-token".into(),
            ..stale_discovery()
        };
        let mut session_id = Some("old-session".to_string());

        let resp = send_mcp(&reqwest::Client::new(), &paths, &mut disc, &mut session_id, None, "{}")
            .await
            .unwrap();

        std::fs::remove_dir_all(&home).ok();
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        assert_eq!(disc.token, "new-token");
        assert_eq!(session_id, None);
    }

    /// Both 401 (rotated token) and 404 (lost in-memory session after restart) must replay
    /// initialize + notifications/initialized before retrying the caller's request.
    #[tokio::test]
    async fn send_mcp_reinitializes_session_after_401_and_404() {
        use std::sync::{Arc, Mutex};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        for case in ["401", "404"] {
            let log = Arc::new(Mutex::new(Vec::<String>::new()));
            let log_srv = log.clone();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let case_mode = case;

            let server = tokio::spawn(async move {
                loop {
                    let Ok((mut sock, _)) = listener.accept().await else {
                        break;
                    };
                    let log_conn = log_srv.clone();
                    tokio::spawn(async move {
                        let mut buf = vec![0u8; 8192];
                        let n = sock.read(&mut buf).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        let req = String::from_utf8_lossy(&buf[..n]).to_string();
                        let lower = req.to_ascii_lowercase();
                        let (status, extra_hdr, body) = if req.starts_with("GET /healthz") {
                            ("200 OK", String::new(), r#"{"service":"t3-swarm"}"#.to_string())
                        } else if case_mode == "401" && !req.contains("Bearer new-token") {
                            ("401 Unauthorized", String::new(), "{}".to_string())
                        } else if req.contains("stale-session") {
                            ("404 Not Found", String::new(), "Session not found".to_string())
                        } else if req.contains("\"method\":\"initialize\"") {
                            log_conn.lock().unwrap().push("initialize".into());
                            (
                                "200 OK",
                                "Mcp-Session-Id: fresh-session\r\n".to_string(),
                                r#"{"jsonrpc":"2.0","id":1,"result":{}}"#.to_string(),
                            )
                        } else if req.contains("\"method\":\"notifications/initialized\"") {
                            assert!(lower.contains("mcp-session-id: fresh-session"));
                            log_conn.lock().unwrap().push("initialized".into());
                            ("202 Accepted", String::new(), String::new())
                        } else if req.contains("\"method\":\"tools/list\"")
                            && lower.contains("mcp-session-id: fresh-session")
                        {
                            log_conn.lock().unwrap().push("tools/list".into());
                            ("200 OK", String::new(), r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[]}}"#.to_string())
                        } else {
                            ("400 Bad Request", String::new(), "unexpected request".to_string())
                        };
                        let res = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{extra_hdr}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = sock.write_all(res.as_bytes()).await;
                    });
                }
            });

            let home = std::env::temp_dir().join(format!("t3-swarm-reinit-{case}-{}", std::process::id()));
            std::fs::create_dir_all(&home).unwrap();
            let paths = RuntimePaths {
                discovery_path: home.join("daemon.json"),
                lock_path: home.join("daemon.lock"),
                db_path: home.join("swarm.db"),
                home: home.clone(),
            };
            let fresh = DaemonDiscovery {
                port,
                token: "new-token".into(),
                ..stale_discovery()
            };
            crate::daemon::write_discovery_atomic(&paths, &fresh).unwrap();

            let mut disc = DaemonDiscovery {
                port,
                token: if case == "401" { "old-token" } else { "new-token" }.into(),
                ..stale_discovery()
            };
            let mut session_id = Some("stale-session".to_string());
            let init_payload = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
            let list_payload = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;

            let resp = send_mcp(
                &reqwest::Client::new(),
                &paths,
                &mut disc,
                &mut session_id,
                Some(init_payload),
                list_payload,
            )
            .await
            .unwrap();

            server.abort();
            std::fs::remove_dir_all(&home).ok();

            assert_eq!(resp.status(), reqwest::StatusCode::OK, "case={case}");
            assert_eq!(disc.token, "new-token", "case={case}");
            assert_eq!(session_id.as_deref(), Some("fresh-session"), "case={case}");
            assert_eq!(
                *log.lock().unwrap(),
                vec!["initialize", "initialized", "tools/list"],
                "case={case}"
            );
        }
    }
}

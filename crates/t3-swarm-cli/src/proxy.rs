use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::daemon::ensure_daemon;
use t3_swarm_core::{DaemonDiscovery, RuntimePaths};

fn sanitize_stdin_line(line: &str) -> &str {
    line.trim_start_matches('\u{feff}').trim()
}

/// Send one JSON-RPC payload, retrying once if the daemon went away.
async fn send_mcp(
    client: &reqwest::Client,
    paths: &RuntimePaths,
    disc: &mut DaemonDiscovery,
    session_id: &mut Option<String>,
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
            // Daemon restarted: it issued a new token, so reload daemon.json.
            Ok(r) if attempt == 0 && r.status() == reqwest::StatusCode::UNAUTHORIZED => {
                *disc = ensure_daemon(paths).await?;
                *session_id = None;
                attempt += 1;
            }
            Ok(r) => return Ok(r),
            Err(e) if attempt == 0 => {
                tracing::warn!(error = %e, "daemon request failed; ensuring daemon and retrying once");
                *disc = ensure_daemon(paths).await?;
                *session_id = None;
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

    while let Some(line) = lines
        .next_line()
        .await
        .map_err(|e| format!("stdin read error: {e}"))?
    {
        let trimmed = sanitize_stdin_line(&line);
        if trimmed.is_empty() {
            continue;
        }

        let resp = send_mcp(&client, paths, &mut disc, &mut session_id, trimmed).await?;

        if let Some(sid) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
        {
            if !sid.is_empty() {
                session_id = Some(sid.to_string());
            }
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
            if let Ok(req_json) = serde_json::from_str::<serde_json::Value>(trimmed) {
                if let Some(id) = req_json.get("id") {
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

        let resp = send_mcp(&reqwest::Client::new(), &paths, &mut disc, &mut session_id, "{}")
            .await
            .unwrap();

        std::fs::remove_dir_all(&home).ok();
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        assert_eq!(disc.token, "new-token");
        assert_eq!(session_id, None);
    }
}

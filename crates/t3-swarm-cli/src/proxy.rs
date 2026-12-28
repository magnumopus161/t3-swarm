use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::daemon::ensure_daemon;
use t3_swarm_core::RuntimePaths;

fn sanitize_stdin_line(line: &str) -> &str {
    line.trim_start_matches('\u{feff}').trim()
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

        // Send JSON-RPC payload with one reconnect attempt if daemon restarted
        let mut attempt = 0;
        let resp = loop {
            let url = format!("http://127.0.0.1:{}/mcp", disc.port);
            let mut req = client
                .post(&url)
                .header("Authorization", format!("Bearer {}", disc.token))
                .header("Content-Type", "application/json")
                .header("Accept", "application/json, text/event-stream")
                .body(trimmed.to_string());
            if let Some(ref sid) = session_id {
                req = req.header("Mcp-Session-Id", sid);
            }
            match req.send().await {
                Ok(r) => break r,
                Err(e) if attempt == 0 => {
                    tracing::warn!(error = %e, "daemon request failed; ensuring daemon and retrying once");
                    disc = ensure_daemon(paths).await?;
                    session_id = None;
                    attempt += 1;
                }
                Err(e) => return Err(format!("failed forwarding MCP request to daemon: {e}")),
            }
        };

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
}

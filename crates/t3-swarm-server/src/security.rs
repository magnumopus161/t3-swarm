use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use subtle::ConstantTimeEq;

use crate::state::AppState;

fn is_loopback_host(host: &str) -> bool {
    let bare = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    };
    matches!(
        bare.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

fn is_loopback_origin(origin: &str, expected_port: u16) -> bool {
    if let Ok(url) = reqwest::Url::parse(origin) {
        if expected_port != 0 {
            return url.scheme() == "http"
                && url.port_or_known_default() == Some(expected_port)
                && url.host_str().is_some_and(is_loopback_host);
        }
        if !matches!(url.scheme(), "http" | "https") {
            return false;
        }
        return url.host_str().is_some_and(is_loopback_host);
    }
    false
}

pub const HUMAN_APPROVAL_TOKEN_HEADER: &str = "x-t3-swarm-human-token";
pub const HUMAN_APPROVAL_PASSPHRASE_HEADER: &str = "x-t3-swarm-human-passphrase";

/// Verify human gate approval credentials.
///
/// When `state.human_passphrase_hash` is configured (via `T3_SWARM_HUMAN_PASSPHRASE`
/// or `t3-swarm set-human-passphrase`), `GET /` omits any approval secret and this
/// strictly requires `X-T3-Swarm-Human-Passphrase` matching the salted SHA-256 hash.
///
/// Otherwise (zero-config mode), it verifies the per-daemon `X-T3-Swarm-Human-Token`
/// injected into served dashboard HTML (blocking blind CSRF and static-header approval;
/// note that an agent with unrestricted loopback HTTP access to `GET /` could still
/// read the same-origin HTML meta tag unless a passphrase is configured).
pub fn verify_human_approval_token(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(), Response> {
    if let Some(ref stored_hash) = state.human_passphrase_hash {
        if let Some(retry_after) = state.passphrase_retry_after_secs() {
            let mut resp = (
                StatusCode::TOO_MANY_REQUESTS,
                Json(json!({
                    "error": {
                        "code": "RATE_LIMITED",
                        "message": format!("Too many failed human passphrase attempts; retry in {retry_after}s."),
                        "retryable": true,
                        "details": { "retry_after_secs": retry_after }
                    }
                })),
            )
                .into_response();
            if let Ok(val) = axum::http::HeaderValue::from_str(&retry_after.to_string()) {
                resp.headers_mut().insert(header::RETRY_AFTER, val);
            }
            return Err(resp);
        }
        let ok = headers
            .get(HUMAN_APPROVAL_PASSPHRASE_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .is_some_and(|raw| !raw.is_empty() && t3_swarm_core::config::verify_human_passphrase(stored_hash, raw));
        return if ok {
            state.clear_passphrase_failures();
            Ok(())
        } else {
            state.record_passphrase_failure();
            Err((
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": {
                        "code": "FORBIDDEN",
                        "message": "Human gate approval requires a valid X-T3-Swarm-Human-Passphrase.",
                        "retryable": false,
                        "details": { "required_header": "X-T3-Swarm-Human-Passphrase" }
                    }
                })),
            )
                .into_response())
        };
    }

    let ok = headers
        .get(HUMAN_APPROVAL_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .is_some_and(|tok| !tok.is_empty() && token_matches(&state.human_approval_token, tok));
    if ok {
        Ok(())
    } else {
        Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": {
                    "code": "FORBIDDEN",
                    "message": "Human gate approval requires a valid X-T3-Swarm-Human-Token from the dashboard session.",
                    "retryable": false,
                    "details": { "required_header": "X-T3-Swarm-Human-Token" }
                }
            })),
        )
            .into_response())
    }
}

fn extract_token(headers: &HeaderMap) -> Option<&str> {
    if let Some(auth) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())
        && let Some(tok) = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer "))
    {
        return Some(tok.trim());
    }
    headers
        .get("x-t3-swarm-token")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
}

fn token_matches(expected: &str, supplied: &str) -> bool {
    expected.len() == supplied.len() && expected.as_bytes().ct_eq(supplied.as_bytes()).into()
}

/// Anti-DNS-rebinding guard applied across all daemon endpoints.
pub async fn loopback_host_guard(req: Request, next: Next) -> Response {
    let Some(host) = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": {
                    "code": "FORBIDDEN",
                    "message": "Missing or invalid Host header rejected (DNS rebinding guard).",
                    "retryable": false,
                    "details": {}
                }
            })),
        )
            .into_response();
    };
    if !is_loopback_host(host) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": {
                    "code": "FORBIDDEN",
                    "message": "Non-loopback Host header rejected (DNS rebinding guard).",
                    "retryable": false,
                    "details": { "host": host }
                }
            })),
        )
            .into_response();
    }
    next.run(req).await
}

/// Require matching Bearer token (or X-T3-Swarm-Token) on `/mcp` and `/_internal/shutdown`.
pub async fn require_bearer_token(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let ok = extract_token(req.headers())
        .is_some_and(|tok| token_matches(&state.auth_token, tok));
    if !ok {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "error": {
                    "code": "UNAUTHORIZED",
                    "message": "Missing or invalid bearer token.",
                    "retryable": false,
                    "details": {}
                }
            })),
        )
            .into_response();
    }
    state.touch_activity();
    next.run(req).await
}

/// CSRF guard for browser-facing `POST /api/v1/swarms/:id/control`.
/// Accepts requests carrying valid Bearer token OR loopback `Origin` / `Sec-Fetch-Site: same-origin`
/// OR direct non-browser requests without an Origin header (CLI/tests on loopback).
pub fn verify_control_csrf(state: &AppState, headers: &HeaderMap) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    if let Some(tok) = extract_token(headers) {
        if token_matches(&state.auth_token, tok) {
            return Ok(());
        }
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "error": {
                    "code": "UNAUTHORIZED",
                    "message": "Invalid bearer token.",
                    "retryable": false,
                    "details": {}
                }
            })),
        ));
    }

    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok())
        && !is_loopback_origin(origin, state.port())
    {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": {
                    "code": "FORBIDDEN",
                    "message": "Cross-origin control request rejected.",
                    "retryable": false,
                    "details": { "origin": origin }
                }
            })),
        ));
    }

    if let Some(sfs) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok())
        && !matches!(sfs, "same-origin" | "none")
    {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": {
                    "code": "FORBIDDEN",
                    "message": "Cross-site fetch rejected.",
                    "retryable": false,
                    "details": { "sec_fetch_site": sfs }
                }
            })),
        ));
    }

    Ok(())
}

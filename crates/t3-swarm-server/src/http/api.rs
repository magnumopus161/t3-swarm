use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use t3_swarm_core::{
    repo::{self, ControlRequest},
    resource_governor, scoring_repo, v2_repo, ArtifactKind, ControlAction, CoreError, MemoryTier,
    StageGateStatus, SwarmStatus,
};

const MAX_SCREENSHOT_BYTES: u64 = 32 * 1024 * 1024;
const HUMAN_APPROVAL_HEADER: &str = "x-t3-swarm-human";

use crate::http::inline_html::render_inline_html;
use crate::security::{verify_control_csrf, verify_human_approval_token};
use crate::state::AppState;

fn err_response(err: CoreError) -> Response {
    let status = StatusCode::from_u16(err.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(err.to_error_envelope())).into_response()
}

pub async fn healthz(State(state): State<AppState>) -> impl IntoResponse {
    state.touch_activity();
    Json(json!({
        "ok": true,
        "service": "t3-swarm",
        "version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
        "port": state.port(),
        "started_at": state.started_at,
        "human_passphrase_required": state.human_passphrase_required(),
    }))
}

#[derive(Debug, Deserialize)]
pub struct ListSwarmsQuery {
    pub status: Option<String>,
}

pub async fn list_swarms(
    State(state): State<AppState>,
    Query(q): Query<ListSwarmsQuery>,
) -> Response {
    state.touch_activity();
    let status_filter = match q.status.as_deref() {
        Some(s) => match SwarmStatus::parse(s) {
            Some(st) => Some(st),
            None => {
                return err_response(CoreError::InvalidArgument(format!(
                    "invalid status filter '{s}'"
                )));
            }
        },
        None => None,
    };
    match repo::list_swarms(&state.db, status_filter) {
        Ok(swarms) => (StatusCode::OK, Json(json!({ "swarms": swarms }))).into_response(),
        Err(e) => err_response(e),
    }
}

pub async fn get_snapshot(
    State(state): State<AppState>,
    Path(swarm_id): Path<String>,
) -> Response {
    state.touch_activity();
    match repo::get_snapshot(&state.db, &swarm_id) {
        Ok(snap) => (StatusCode::OK, Json(snap)).into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    #[serde(default)]
    pub since_seq: i64,
    pub limit: Option<usize>,
}

pub async fn get_events(
    State(state): State<AppState>,
    Path(swarm_id): Path<String>,
    Query(q): Query<EventsQuery>,
) -> Response {
    state.touch_activity();
    match repo::get_events_since(&state.db, &swarm_id, q.since_seq, q.limit) {
        Ok((latest_event_seq, events)) => (
            StatusCode::OK,
            Json(json!({
                "swarm_id": swarm_id,
                "since_seq": q.since_seq,
                "latest_event_seq": latest_event_seq,
                "events": events,
            })),
        )
            .into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct HttpControlBody {
    pub client_request_id: Option<String>,
    pub action: ControlAction,
}

pub async fn post_control(
    State(state): State<AppState>,
    Path(swarm_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<HttpControlBody>,
) -> Response {
    if let Err(resp) = verify_control_csrf(&state, &headers) {
        return resp.into_response();
    }
    state.touch_activity();
    let is_user_post = matches!(body.action, ControlAction::UserPost { .. });
    let req = ControlRequest {
        swarm_id,
        action: body.action,
        client_request_id: body.client_request_id,
    };
    match repo::apply_control(&state.db, &req) {
        Ok(outcome) => {
            state.publish_events(&outcome.events);
            if is_user_post
                && !outcome.idempotent_replay
                && let Ok(post_res) =
                    serde_json::from_value::<repo::PostBoardResult>(outcome.data.clone())
            {
                state.wake_dispatcher.enqueue_from_post(
                    &state.db,
                    Some(&state.event_hub),
                    &post_res.post,
                    &post_res.wake_targets,
                );
            }
            (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "result": outcome.data,
                    "events_emitted": outcome.events.len(),
                    "idempotent_replay": outcome.idempotent_replay,
                })),
            )
                .into_response()
        }
        Err(e) => err_response(e),
    }
}

pub async fn get_inline_html(
    State(state): State<AppState>,
    Path(swarm_id): Path<String>,
) -> Response {
    state.touch_activity();
    match repo::get_snapshot(&state.db, &swarm_id) {
        Ok(snap) => {
            let html = render_inline_html(&snap);
            (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                Html(html),
            )
                .into_response()
        }
        Err(e) => err_response(e),
    }
}

pub async fn internal_shutdown(State(state): State<AppState>) -> Json<Value> {
    tracing::info!("received graceful shutdown request via /_internal/shutdown");
    state.shutdown_token.cancel();
    Json(json!({ "ok": true, "shutting_down": true }))
}

fn error_response_with_status(
    status: StatusCode,
    code: &str,
    message: impl Into<String>,
) -> Response {
    (
        status,
        Json(json!({
            "error": {
                "code": code,
                "message": message.into(),
                "retryable": false,
                "details": {},
            }
        })),
    )
        .into_response()
}

fn not_found_response(code: &str, message: impl Into<String>) -> Response {
    error_response_with_status(StatusCode::NOT_FOUND, code, message)
}

fn allowed_screenshot_mime(path: &std::path::Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

fn is_url_like(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("data:")
        || lower.starts_with("file://")
}

fn is_unc_or_device_path(raw: &str) -> bool {
    raw.starts_with(r"\\")
        || raw.starts_with("//")
        || raw.starts_with(r"\/")
        || raw.starts_with(r"/\")
}

fn collect_allowed_artifact_roots(state: &AppState, swarm_id: &str) -> Vec<std::path::PathBuf> {
    let mut roots = Vec::new();
    if let Ok(snap) = repo::get_snapshot(&state.db, swarm_id) {
        if let Some(repo_root) = snap.swarm.repo_root.as_deref()
            && !repo_root.trim().is_empty()
            && let Ok(canon) = std::fs::canonicalize(repo_root.trim())
        {
            roots.push(canon);
        }
        for member in snap.members {
            if let Some(wt) = member.worktree_path.as_deref()
                && !wt.trim().is_empty()
                && let Ok(canon) = std::fs::canonicalize(wt.trim())
            {
                roots.push(canon);
            }
        }
    }
    if let Ok(canon) = std::fs::canonicalize(t3_swarm_core::config::RuntimePaths::resolve().home) {
        roots.push(canon);
    }
    if let Some(home) = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from)
    {
        let t3_dir = home.join(".t3");
        if let Ok(canon) = std::fs::canonicalize(t3_dir) {
            roots.push(canon);
        }
    }
    roots
}

/// Guard human-only stage gate approvals.
///
/// `POST /api/v1/swarms/{id}/gates/{gate_id}/approve` requires ALL THREE:
/// 1. `verify_control_csrf(&state, &headers)` (rejecting cross-origin `Origin`,
///    cross-site/same-site `Sec-Fetch-Site`, or invalid bearer tokens),
/// 2. the explicit non-simple header `X-T3-Swarm-Human: 1` (or `true`,
///    case-insensitive), AND
/// 3. in passphrase mode (`T3_SWARM_HUMAN_PASSPHRASE` or `t3-swarm set-human-passphrase`),
///    a matching `X-T3-Swarm-Human-Passphrase` (with rate limiting on failures);
///    otherwise (zero-config mode), the per-daemon `X-T3-Swarm-Human-Token` injected
///    into served dashboard HTML (`<meta name="t3-swarm-human-token">`, `Cache-Control: no-store`).
fn verify_human_approval_header(headers: &HeaderMap) -> Result<(), (StatusCode, Json<Value>)> {
    let accepted = headers
        .get(HUMAN_APPROVAL_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_ascii_lowercase())
        .is_some_and(|v| matches!(v.as_str(), "1" | "true"));
    if accepted {
        Ok(())
    } else {
        Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": {
                    "code": "FORBIDDEN",
                    "message": "Human gate approval requires explicit X-T3-Swarm-Human: 1 header.",
                    "retryable": false,
                    "details": { "required_header": "X-T3-Swarm-Human" },
                }
            })),
        ))
    }
}

pub async fn get_v2_bundle(
    State(state): State<AppState>,
    Path(swarm_id): Path<String>,
) -> Response {
    state.touch_activity();
    if let Err(e) = repo::get_snapshot(&state.db, &swarm_id) {
        return err_response(e);
    }
    match v2_repo::get_swarm_v2_bundle(&state.db, &swarm_id) {
        Ok(bundle) => (StatusCode::OK, Json(bundle)).into_response(),
        Err(e) => err_response(e),
    }
}

pub async fn get_artifact_file(
    State(state): State<AppState>,
    Path(artifact_id): Path<String>,
) -> Response {
    state.touch_activity();
    let artifact = match v2_repo::get_artifact(&state.db, &artifact_id) {
        Ok(Some(a)) => a,
        Ok(None) => {
            return not_found_response(
                "ARTIFACT_NOT_FOUND",
                format!("Artifact not found: {artifact_id}"),
            );
        }
        Err(e) => return err_response(e),
    };

    if artifact.kind != ArtifactKind::Screenshot {
        return err_response(CoreError::Forbidden(format!(
            "Artifact '{}' has kind '{}'; only 'screenshot' artifacts may be served",
            artifact.artifact_id,
            artifact.kind.as_str()
        )));
    }

    let raw_path = artifact.path_or_url.trim();
    if is_url_like(raw_path) {
        return err_response(CoreError::InvalidArgument(
            "Screenshot artifact path must be a local file path, not a URL".into(),
        ));
    }
    if is_unc_or_device_path(raw_path) {
        return err_response(CoreError::Forbidden(
            "UNC and device paths are not permitted for screenshot artifacts".into(),
        ));
    }

    if allowed_screenshot_mime(std::path::Path::new(raw_path)).is_none() {
        return err_response(CoreError::Forbidden(
            "Unsupported screenshot file extension; allowed: png, jpg, jpeg, webp, svg, gif".into(),
        ));
    }

    let allowed_roots = collect_allowed_artifact_roots(&state, &artifact.swarm_id);
    let path_owned = raw_path.to_string();
    let read_result = tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, &'static str), (StatusCode, &'static str, String)> {
        let canonical = std::fs::canonicalize(&path_owned).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => (
                StatusCode::NOT_FOUND,
                "FILE_NOT_FOUND",
                "Screenshot file does not exist".to_string(),
            ),
            std::io::ErrorKind::PermissionDenied => (
                StatusCode::FORBIDDEN,
                "FORBIDDEN",
                "Permission denied reading screenshot file".to_string(),
            ),
            _ => (
                StatusCode::BAD_REQUEST,
                "INVALID_ARGUMENT",
                format!("Invalid screenshot path: {e}"),
            ),
        })?;

        if !allowed_roots.iter().any(|root| canonical.starts_with(root)) {
            return Err((
                StatusCode::FORBIDDEN,
                "FORBIDDEN",
                "Screenshot path is outside allowed swarm workspace and T3 directories".to_string(),
            ));
        }

        let Some(mime) = allowed_screenshot_mime(&canonical) else {
            return Err((
                StatusCode::FORBIDDEN,
                "FORBIDDEN",
                "Canonical screenshot target has unsupported file extension".to_string(),
            ));
        };

        use std::io::Read;
        let file = std::fs::File::open(&canonical).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => (
                StatusCode::NOT_FOUND,
                "FILE_NOT_FOUND",
                "Screenshot file does not exist".to_string(),
            ),
            std::io::ErrorKind::PermissionDenied => (
                StatusCode::FORBIDDEN,
                "FORBIDDEN",
                "Permission denied reading screenshot file".to_string(),
            ),
            _ => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                format!("Failed to open screenshot file: {e}"),
            ),
        })?;

        let meta = file.metadata().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => (
                StatusCode::NOT_FOUND,
                "FILE_NOT_FOUND",
                "Screenshot file does not exist".to_string(),
            ),
            std::io::ErrorKind::PermissionDenied => (
                StatusCode::FORBIDDEN,
                "FORBIDDEN",
                "Permission denied reading screenshot metadata".to_string(),
            ),
            _ => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                format!("Failed to stat screenshot file: {e}"),
            ),
        })?;

        if !meta.is_file() {
            return Err((
                StatusCode::FORBIDDEN,
                "FORBIDDEN",
                "Screenshot path must reference a regular file".to_string(),
            ));
        }

        if meta.len() > MAX_SCREENSHOT_BYTES {
            return Err((
                StatusCode::PAYLOAD_TOO_LARGE,
                "PAYLOAD_TOO_LARGE",
                "Screenshot file exceeds 32 MiB size limit".to_string(),
            ));
        }

        let mut bytes = Vec::with_capacity(meta.len().min(MAX_SCREENSHOT_BYTES) as usize);
        file.take(MAX_SCREENSHOT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::PermissionDenied => (
                    StatusCode::FORBIDDEN,
                    "FORBIDDEN",
                    "Permission denied reading screenshot file".to_string(),
                ),
                _ => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "INTERNAL_ERROR",
                    format!("Failed to read screenshot file: {e}"),
                ),
            })?;
        if bytes.len() as u64 > MAX_SCREENSHOT_BYTES {
            return Err((
                StatusCode::PAYLOAD_TOO_LARGE,
                "PAYLOAD_TOO_LARGE",
                "Screenshot file exceeds 32 MiB size limit".to_string(),
            ));
        }

        Ok((bytes, mime))
    })
    .await;

    let (bytes, mime) = match read_result {
        Ok(Ok(pair)) => pair,
        Ok(Err((status, code, msg))) => return error_response_with_status(status, code, msg),
        Err(e) => {
            return error_response_with_status(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                format!("Failed to read screenshot file: {e}"),
            );
        }
    };

    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    resp_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    resp_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=60"),
    );
    if mime == "image/svg+xml" {
        resp_headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("sandbox"),
        );
    }

    (StatusCode::OK, resp_headers, bytes).into_response()
}

#[derive(Debug, Default, Deserialize)]
pub struct ApproveStageGateBody {
    pub status: Option<StageGateStatus>,
    #[serde(alias = "note")]
    pub notes: Option<String>,
    pub evidence_artifact_id: Option<String>,
    pub member: Option<String>,
}

pub async fn post_approve_stage_gate(
    State(state): State<AppState>,
    Path((swarm_id, gate_id)): Path<(String, String)>,
    headers: HeaderMap,
    body_bytes: Bytes,
) -> Response {
    if let Err(resp) = verify_control_csrf(&state, &headers) {
        return resp.into_response();
    }
    if let Err(resp) = verify_human_approval_header(&headers) {
        return resp.into_response();
    }
    if let Err(resp) = verify_human_approval_token(&state, &headers) {
        let mut response = resp.into_response();
        if response.status() == StatusCode::TOO_MANY_REQUESTS
            && let Some(secs) = state.passphrase_retry_after_secs()
            && let Ok(val) = HeaderValue::from_str(&secs.to_string())
        {
            response.headers_mut().insert(header::RETRY_AFTER, val);
        }
        return response;
    }
    let body: ApproveStageGateBody = if body_bytes.is_empty() {
        ApproveStageGateBody::default()
    } else {
        match serde_json::from_slice(&body_bytes) {
            Ok(parsed) => parsed,
            Err(e) => {
                return err_response(CoreError::InvalidArgument(format!(
                    "invalid approval JSON body: {e}"
                )));
            }
        }
    };

    state.touch_activity();
    if let Err(e) = repo::get_snapshot(&state.db, &swarm_id) {
        return err_response(e);
    }

    let next_status = body.status.unwrap_or(StageGateStatus::Passed);
    if !matches!(next_status, StageGateStatus::Passed | StageGateStatus::Waived) {
        return err_response(CoreError::InvalidArgument(format!(
            "approval endpoint only accepts status 'passed' or 'waived', got '{}'",
            next_status.as_str()
        )));
    }
    match v2_repo::update_stage_gate(
        &state.db,
        &swarm_id,
        &gate_id,
        next_status,
        body.evidence_artifact_id.as_deref(),
        body.member.as_deref(),
        body.notes.as_deref(),
        true,
    ) {
        Ok(gate) => (StatusCode::OK, Json(json!({ "ok": true, "gate": gate }))).into_response(),
        Err(e) => err_response(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct MemorySearchQuery {
    #[serde(default)]
    pub q: String,
    #[serde(alias = "repo_scope")]
    pub scope: Option<String>,
    pub swarm_id: Option<String>,
    pub tier: Option<String>,
    pub limit: Option<usize>,
}

pub async fn search_memory(
    State(state): State<AppState>,
    Query(q): Query<MemorySearchQuery>,
) -> Response {
    state.touch_activity();
    let tier = match q.tier.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => match MemoryTier::parse(&raw.to_ascii_lowercase()) {
            Some(t) => Some(t),
            None => {
                return err_response(CoreError::InvalidArgument(format!(
                    "invalid memory tier '{raw}'"
                )));
            }
        },
        None => None,
    };

    let limit = q.limit.unwrap_or(20).clamp(1, 50);
    let scope = q.scope.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let swarm_filter = q
        .swarm_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let fetch_limit = if swarm_filter.is_some() { 50 } else { limit };

    match v2_repo::memory_search(&state.db, &q.q, scope, tier, fetch_limit) {
        Ok(mut entries) => {
            if let Some(sid) = swarm_filter {
                entries.retain(|m| m.source_swarm_id.as_deref() == Some(sid));
                entries.truncate(limit);
            }
            (
                StatusCode::OK,
                Json(json!({
                    "query": q.q,
                    "count": entries.len(),
                    "memories": entries,
                })),
            )
                .into_response()
        }
        Err(e) => err_response(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct SkillsQuery {
    pub q: Option<String>,
    pub domain: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

pub async fn list_skills(
    State(state): State<AppState>,
    Query(q): Query<SkillsQuery>,
) -> Response {
    state.touch_activity();
    match v2_repo::skill_search_page(&state.db, q.q.as_deref(), q.domain.as_deref(), q.limit, q.offset) {
        Ok((skills, next_offset)) => {
            (
                StatusCode::OK,
                Json(json!({
                    "count": skills.len(),
                    "skills": skills,
                    "next_offset": next_offset,
                })),
            )
                .into_response()
        }
        Err(e) => err_response(e),
    }
}

pub async fn list_quotas(State(state): State<AppState>) -> Response {
    state.touch_activity();
    match v2_repo::quota_list(&state.db) {
        Ok(quotas) => (
            StatusCode::OK,
            Json(json!({
                "count": quotas.len(),
                "quotas": quotas,
            })),
        )
            .into_response(),
        Err(e) => err_response(e),
    }
}

pub async fn get_system_resources(State(state): State<AppState>) -> Response {
    state.touch_activity();
    match tokio::task::spawn_blocking(resource_governor::probe_host_resources_report).await {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(e) => error_response_with_status(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            format!("Failed to probe host resources: {e}"),
        ),
    }
}

#[derive(Debug, Deserialize)]
pub struct LeaderboardQuery {
    pub domain: Option<String>,
    pub limit: Option<usize>,
}

pub async fn get_scoring_leaderboard(
    State(state): State<AppState>,
    Query(q): Query<LeaderboardQuery>,
) -> Response {
    state.touch_activity();
    let lim = q.limit.unwrap_or(50);
    match scoring_repo::agent_leaderboard(&state.db, q.domain.as_deref(), lim) {
        Ok(entries) => (
            StatusCode::OK,
            Json(json!({
                "count": entries.len(),
                "ranking_rule": "conservative_mu_minus_2_sigma",
                "entries": entries,
            })),
        )
            .into_response(),
        Err(e) => err_response(e),
    }
}

pub async fn get_swarm_reliability(
    State(state): State<AppState>,
    Path(swarm_id): Path<String>,
) -> Response {
    state.touch_activity();
    let evals = match scoring_repo::list_reliability_evals(&state.db, &swarm_id, 50) {
        Ok(e) => e,
        Err(e) => return err_response(e),
    };
    let votes = match scoring_repo::list_blind_votes(&state.db, &swarm_id, None, None) {
        Ok(v) => v,
        Err(e) => return err_response(e),
    };
    (
        StatusCode::OK,
        Json(json!({
            "swarm_id": swarm_id,
            "evals": evals,
            "blind_votes": votes,
        })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn conflict_error_maps_to_409() {
        let resp = err_response(CoreError::Conflict("gate blocked".into()));
        assert_eq!(resp.status(), StatusCode::CONFLICT);
    }

    #[test]
    fn screenshot_extension_allowlist_is_strict() {
        assert_eq!(allowed_screenshot_mime(Path::new("a.png")), Some("image/png"));
        assert_eq!(allowed_screenshot_mime(Path::new("a.PNG")), Some("image/png"));
        assert_eq!(allowed_screenshot_mime(Path::new("a.jpg")), Some("image/jpeg"));
        assert_eq!(allowed_screenshot_mime(Path::new("a.jpeg")), Some("image/jpeg"));
        assert_eq!(allowed_screenshot_mime(Path::new("a.webp")), Some("image/webp"));
        assert_eq!(allowed_screenshot_mime(Path::new("a.svg")), Some("image/svg+xml"));
        assert_eq!(allowed_screenshot_mime(Path::new("a.gif")), Some("image/gif"));

        assert_eq!(allowed_screenshot_mime(Path::new("a.txt")), None);
        assert_eq!(allowed_screenshot_mime(Path::new("a.html")), None);
        assert_eq!(allowed_screenshot_mime(Path::new("a.exe")), None);
        assert_eq!(allowed_screenshot_mime(Path::new("noext")), None);
    }

    #[test]
    fn human_approval_header_requires_explicit_truthy_value() {
        let empty = HeaderMap::new();
        let err = verify_human_approval_header(&empty).unwrap_err();
        assert_eq!(err.0, StatusCode::FORBIDDEN);

        let mut bad = HeaderMap::new();
        bad.insert(HUMAN_APPROVAL_HEADER, HeaderValue::from_static("0"));
        assert_eq!(verify_human_approval_header(&bad).unwrap_err().0, StatusCode::FORBIDDEN);

        let mut one = HeaderMap::new();
        one.insert(HUMAN_APPROVAL_HEADER, HeaderValue::from_static("1"));
        assert!(verify_human_approval_header(&one).is_ok());

        let mut truthy = HeaderMap::new();
        truthy.insert(HUMAN_APPROVAL_HEADER, HeaderValue::from_static("TRUE"));
        assert!(verify_human_approval_header(&truthy).is_ok());
    }
}

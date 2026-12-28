use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use t3_swarm_core::{repo::{self, ControlRequest}, ControlAction, CoreError, SwarmStatus};

use crate::http::inline_html::render_inline_html;
use crate::security::verify_control_csrf;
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
            if is_user_post && !outcome.idempotent_replay {
                if let Ok(post_res) =
                    serde_json::from_value::<repo::PostBoardResult>(outcome.data.clone())
                {
                    state.wake_dispatcher.enqueue_from_post(
                        &state.db,
                        Some(&state.event_hub),
                        &post_res.post,
                        &post_res.wake_targets,
                    );
                }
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

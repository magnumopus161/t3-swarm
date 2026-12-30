pub mod api;
pub mod assets;
pub mod inline_html;
pub mod ws;

use axum::{
    middleware,
    routing::{get, post},
    Router,
};
use tower_http::limit::RequestBodyLimitLayer;

use crate::mcp::create_mcp_service;
use crate::security::{loopback_host_guard, require_bearer_token};
use crate::state::AppState;

const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

pub fn build_router(state: AppState) -> Router {
    let mcp_service = create_mcp_service(state.clone());

    let mcp_router = Router::new()
        .nest_service("/mcp", mcp_service)
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_bearer_token,
        ));

    let internal_router = Router::new()
        .route("/_internal/shutdown", post(api::internal_shutdown))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_bearer_token,
        ));

    Router::new()
        .route("/", get(assets::index_handler))
        .route("/favicon.ico", get(assets::favicon_handler))
        .route("/swarm/{swarm_id}", get(assets::swarm_page_handler))
        .route("/assets/{*rest}", get(assets::asset_handler))
        .route("/mcp-app.html", get(assets::asset_handler))
        .route("/healthz", get(api::healthz))
        .route("/api/v1/swarms", get(api::list_swarms))
        .route("/api/v1/swarms/{id}/snapshot", get(api::get_snapshot))
        .route("/api/v1/swarms/{id}/events", get(api::get_events))
        .route("/api/v1/swarms/{id}/control", post(api::post_control))
        .route("/api/v1/swarms/{id}/inline-html", get(api::get_inline_html))
        .route("/api/v1/swarms/{id}/ws", get(ws::ws_handler))
        .route("/api/v1/swarms/{id}/v2", get(api::get_v2_bundle))
        .route(
            "/api/v1/artifacts/{artifact_id}/file",
            get(api::get_artifact_file),
        )
        .route(
            "/api/v1/swarms/{id}/gates/{gate_id}/approve",
            post(api::post_approve_stage_gate),
        )
        .route("/api/v1/memory/search", get(api::search_memory))
        .route("/api/v1/skills", get(api::list_skills))
        .route("/api/v1/quotas", get(api::list_quotas))
        .route("/api/v1/system/resources", get(api::get_system_resources))
        .route("/api/v1/scoring/leaderboard", get(api::get_scoring_leaderboard))
        .route("/api/v1/swarms/{id}/reliability", get(api::get_swarm_reliability))
        .merge(mcp_router)
        .merge(internal_router)
        .layer(RequestBodyLimitLayer::new(MAX_BODY_BYTES))
        .layer(middleware::from_fn(loopback_host_guard))
        .with_state(state)
}

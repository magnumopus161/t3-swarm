pub mod event_hub;
pub mod http;
pub mod mcp;
pub mod security;
pub mod state;
pub mod wake_bridge;
pub mod watchdog;

use std::net::SocketAddr;

use t3_swarm_core::SwarmDb;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

pub use state::AppState;

/// Bind loopback HTTP/WS/MCP server on `requested_port` (falling back to ephemeral port 0 if busy),
/// invoke `on_ready(actual_port)`, start the `@monitor` watchdog, and serve until `shutdown_token` cancels.
pub async fn run_server<F>(
    db: SwarmDb,
    requested_port: u16,
    auth_token: String,
    idle_timeout_secs: u64,
    shutdown_token: CancellationToken,
    on_ready: F,
) -> std::io::Result<()>
where
    F: FnOnce(u16) + Send + 'static,
{
    let addr = SocketAddr::from(([127, 0, 0, 1], requested_port));
    let listener = match TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) if requested_port != 0 => {
            tracing::warn!(port = requested_port, error = %e, "port busy; falling back to ephemeral port 0");
            TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?
        }
        Err(e) => return Err(e),
    };

    match t3_swarm_core::v2_repo::seed_builtin_profiles(&db) {
        Ok(count) => tracing::info!(profiles = count, "seeded built-in specialist profiles"),
        Err(err) => tracing::warn!(error = %err, "failed to seed built-in specialist profiles"),
    }

    let actual_port = listener.local_addr()?.port();
    let state = AppState::new(db, auth_token, idle_timeout_secs, shutdown_token.clone());
    state.set_bound_port(actual_port);

    let router = http::build_router(state.clone());
    watchdog::spawn_watchdog(state);
    on_ready(actual_port);

    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            shutdown_token.cancelled().await;
        })
        .await
}

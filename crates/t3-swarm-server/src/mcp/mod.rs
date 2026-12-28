pub mod resources;
pub mod tools;

use std::sync::Arc;

use rmcp::transport::streamable_http_server::{
    session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
};

use crate::state::AppState;

pub use tools::SwarmMcpServer;

pub fn create_mcp_service(
    state: AppState,
) -> StreamableHttpService<SwarmMcpServer, LocalSessionManager> {
    StreamableHttpService::new(
        move || Ok(SwarmMcpServer::new(state.clone())),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default(),
    )
}

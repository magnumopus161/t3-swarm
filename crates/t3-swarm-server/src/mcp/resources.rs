use rmcp::{
    model::{
        ListResourceTemplatesResult, ListResourcesResult, MetaObject, ReadResourceResponse,
        ReadResourceResult, Resource, ResourceContents, ResourceTemplate,
    },
    ErrorData as McpError,
};
use serde_json::json;
use t3_swarm_core::repo;

use crate::http::assets::get_mcp_app_html;
use crate::state::AppState;

pub const UI_DASHBOARD_URI: &str = "ui://t3-swarm/dashboard";
pub const UI_MIME_TYPE: &str = "text/html;profile=mcp-app";
pub const SWARM_LIST_URI: &str = "swarm://list";
pub const SWARM_SNAPSHOT_TEMPLATE: &str = "swarm://{swarm_id}/snapshot";

pub fn list_resources_impl() -> ListResourcesResult {
    let ui_res = Resource::new(UI_DASHBOARD_URI, "t3-swarm Dashboard")
        .with_description("Interactive SEP-1865 MCP App dashboard for t3-swarm")
        .with_mime_type(UI_MIME_TYPE);

    let list_res = Resource::new(SWARM_LIST_URI, "Swarm List")
        .with_description("JSON list of swarms managed by this daemon")
        .with_mime_type("application/json");

    ListResourcesResult {
        resources: vec![ui_res, list_res],
        ..Default::default()
    }
}

pub fn list_resource_templates_impl() -> ListResourceTemplatesResult {
    let tpl = ResourceTemplate::new(SWARM_SNAPSHOT_TEMPLATE, "Swarm Snapshot")
        .with_description("Full JSON snapshot of a specific swarm")
        .with_mime_type("application/json");

    ListResourceTemplatesResult {
        resource_templates: vec![tpl],
        ..Default::default()
    }
}

pub fn read_resource_impl(state: &AppState, uri: &str) -> Result<ReadResourceResponse, McpError> {
    match uri {
        UI_DASHBOARD_URI => {
            let html = get_mcp_app_html().ok_or_else(|| {
                McpError::internal_error("Embedded ui/dist/mcp-app.html is missing", None)
            })?;
            let port = state.port();
            let mut meta_map = serde_json::Map::new();
            meta_map.insert(
                "ui".to_string(),
                json!({
                    "csp": {
                        "connectDomains": [
                            format!("http://127.0.0.1:{port}"),
                            format!("ws://127.0.0.1:{port}")
                        ],
                        "resourceDomains": [format!("http://127.0.0.1:{port}")],
                        "frameDomains": [],
                        "baseUriDomains": []
                    },
                    "prefersBorder": true
                }),
            );
            let content = ResourceContents::text(html, UI_DASHBOARD_URI)
                .with_mime_type(UI_MIME_TYPE)
                .with_meta(MetaObject(meta_map));
            Ok(ReadResourceResponse::Complete(ReadResourceResult::new(vec![
                content,
            ])))
        }
        SWARM_LIST_URI => {
            let list = repo::list_swarms(&state.db, None)
                .map_err(|e| McpError::internal_error(e.to_string(), None))?;
            let text = serde_json::to_string_pretty(&json!({ "swarms": list }))
                .map_err(|e| McpError::internal_error(e.to_string(), None))?;
            let content = ResourceContents::text(text, SWARM_LIST_URI)
                .with_mime_type("application/json");
            Ok(ReadResourceResponse::Complete(ReadResourceResult::new(vec![
                content,
            ])))
        }
        other if other.starts_with("swarm://") && other.ends_with("/snapshot") => {
            let swarm_id = other
                .trim_start_matches("swarm://")
                .trim_end_matches("/snapshot");
            let snap = repo::get_snapshot(&state.db, swarm_id)
                .map_err(|e| McpError::resource_not_found(e.to_string(), None))?;
            let text = serde_json::to_string(&snap)
                .map_err(|e| McpError::internal_error(e.to_string(), None))?;
            let content =
                ResourceContents::text(text, other).with_mime_type("application/json");
            Ok(ReadResourceResponse::Complete(ReadResourceResult::new(vec![
                content,
            ])))
        }
        other => Err(McpError::resource_not_found(
            format!("Unknown resource URI: {other}"),
            None,
        )),
    }
}

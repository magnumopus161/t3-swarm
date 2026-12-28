use axum::{
    extract::Path,
    http::{header, StatusCode, Uri},
    response::{Html, IntoResponse, Response},
};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../../ui/dist"]
pub struct UiAssets;

pub fn get_mcp_app_html() -> Option<String> {
    let asset = UiAssets::get("mcp-app.html")?;
    std::str::from_utf8(&asset.data).ok().map(str::to_string)
}

fn serve_spa_index() -> Response {
    match UiAssets::get("index.html") {
        Some(asset) => match std::str::from_utf8(&asset.data) {
            Ok(html) => (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                Html(html.to_string()),
            )
                .into_response(),
            Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "Invalid UTF-8 in index.html").into_response(),
        },
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Embedded UI not built yet (missing ui/dist/index.html).",
        )
            .into_response(),
    }
}

pub async fn index_handler() -> Response {
    serve_spa_index()
}

pub async fn swarm_page_handler(Path(_swarm_id): Path<String>) -> Response {
    serve_spa_index()
}

pub async fn asset_handler(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.is_empty() {
        return serve_spa_index();
    }
    match UiAssets::get(path) {
        Some(content) => {
            let mime = mime_guess::from_path(path).first_or_octet_stream();
            (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, mime.as_ref().to_string()),
                    (header::CACHE_CONTROL, "public, max-age=300".to_string()),
                ],
                content.data.into_owned(),
            )
                .into_response()
        }
        None => (StatusCode::NOT_FOUND, "Asset not found").into_response(),
    }
}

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

pub async fn favicon_handler() -> Response {
    const BEE_FAVICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" shape-rendering="crispEdges"><rect width="16" height="16" rx="4" fill="#1b160c"/><rect x="1" y="5" width="3" height="2" fill="#fef3c7"/><rect x="12" y="5" width="3" height="2" fill="#fef3c7"/><rect x="5" y="4" width="6" height="1" fill="#18181b"/><rect x="4" y="5" width="8" height="7" fill="#18181b"/><rect x="5" y="12" width="6" height="1" fill="#18181b"/><rect x="5" y="5" width="6" height="2" fill="#fcd34d"/><rect x="4" y="6" width="8" height="2" fill="#fbbf24"/><rect x="4" y="8" width="8" height="1" fill="#272017"/><rect x="4" y="9" width="8" height="1" fill="#f59e0b"/><rect x="4" y="10" width="8" height="1" fill="#272017"/><rect x="5" y="11" width="6" height="1" fill="#f59e0b"/><rect x="5" y="6" width="1" height="2" fill="#111114"/><rect x="10" y="6" width="1" height="2" fill="#111114"/><rect x="6" y="1" width="1" height="2" fill="#fde047"/><rect x="7" y="2" width="2" height="1" fill="#f5b82e"/><rect x="9" y="1" width="1" height="2" fill="#fde047"/></svg>"##;
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        BEE_FAVICON_SVG,
    )
        .into_response()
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

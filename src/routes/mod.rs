pub mod domains;
pub mod inbox;
pub mod keys;
pub mod logs;
pub mod mcp_connectors;
pub mod mcp_signatures;
pub mod misc;
pub mod notifications;
pub mod public;
pub mod send;
pub mod setup;
pub mod stats;
pub mod suppressions;
pub mod templates;

use std::collections::HashMap;

use axum::http::{header, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tower_http::cors::{Any, CorsLayer};
use tower_http::trace::TraceLayer;

use crate::state::SharedState;

/// The dashboard built by `ui/` (Vite) and compiled into the binary.
#[derive(rust_embed::RustEmbed)]
#[folder = "ui/dist/"]
struct EmbeddedUi;

const INDEX_HTML: &str = "index.html";

pub fn paginate(params: &HashMap<String, String>) -> (i64, i64, i64) {
    let page = params
        .get("page")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(1)
        .max(1);
    let limit = params
        .get("limit")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(50)
        .clamp(1, 200);
    (page, limit, (page - 1) * limit)
}

pub fn router(state: SharedState) -> Router {
    Router::new()
        .route(
            "/health",
            get(|| async { Json(json!({ "ok": true, "service": "emailflare-rs" })) }),
        )
        .nest("/api/setup", setup::routes())
        .nest("/api/auth", setup::auth_routes())
        .nest("/v1", public::routes().fallback(api_not_found))
        .nest("/api", protected_routes().fallback(api_not_found))
        .route("/docs", get(api_docs))
        .route("/mcp", post(inbox::mcp::handle))
        .fallback(serve_ui)
        .layer(
            TraceLayer::new_for_http()
                // Never put a raw path or query string in a span, even in debug mode.
                .make_span_with(|req: &axum::extract::Request| {
                    let route = req
                        .extensions()
                        .get::<axum::extract::MatchedPath>()
                        .map_or("unmatched", |path| path.as_str());
                    tracing::debug_span!("request", route)
                })
                // Report at the failure site. A 502 can mean every recipient
                // was rejected, which is not itself a platform failure.
                .on_failure(()),
        )
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any),
        )
        .with_state(state)
}

// Serve the bundled reference to signed-in accounts, including mailbox-only users.
async fn api_docs(_user: crate::auth::CurrentUser) -> Response {
    match EmbeddedUi::get("docs/index.html") {
        Some(file) => html_response(file.data.into_owned()),
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Build the dashboard to include the API reference",
        )
            .into_response(),
    }
}

fn content_type_for(path: &str) -> &'static str {
    mime_guess::from_path(path)
        .first_raw()
        .unwrap_or("application/octet-stream")
}

fn bytes_response(body: Vec<u8>, path: &str) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type_for(path)),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        body,
    )
        .into_response()
}

fn html_response(body: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

/// Rejects `..`, absolute and Windows drive-relative paths before touching the disk.
pub(crate) fn safe_relative(path: &str) -> Option<&str> {
    if path.is_empty() {
        return Some(INDEX_HTML);
    }
    if path.starts_with('/') || path.starts_with('\\') || path.contains(':') {
        return None;
    }
    let ok = path
        .split(['/', '\\'])
        .all(|part| !part.is_empty() && part != "." && part != "..");
    ok.then_some(path)
}

/// Serves the dashboard: `STATIC_DIR` when set, otherwise the embedded `ui/dist` bundle.
/// Unknown non-asset paths fall back to `index.html` so client-side routes work.
async fn serve_ui(uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    let Some(rel) = safe_relative(raw) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    // The generated HTML is also a portable static site. Keep this copy behind /docs.
    if rel
        .replace('\\', "/")
        .eq_ignore_ascii_case("docs/index.html")
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let is_asset = raw.contains('.');

    if let Ok(dir) = std::env::var("STATIC_DIR") {
        if !dir.is_empty() {
            let root = std::path::Path::new(&dir);
            if let Ok(bytes) = tokio::fs::read(root.join(rel)).await {
                return bytes_response(bytes, rel);
            }
            if !is_asset {
                if let Ok(bytes) = tokio::fs::read(root.join(INDEX_HTML)).await {
                    return html_response(bytes);
                }
            }
        }
    }

    if is_asset {
        if let Some(file) = EmbeddedUi::get(rel) {
            return bytes_response(file.data.into_owned(), rel);
        }
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }

    match EmbeddedUi::get(INDEX_HTML) {
        Some(file) => html_response(file.data.into_owned()),
        // Dev checkout that has not run `npm run build` in `ui/` yet.
        None => {
            crate::error::report_internal("dashboard", "missing_bundle");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "Dashboard not built. Run `npm install && npm run build` in ui/.",
            )
                .into_response()
        }
    }
}

async fn api_not_found() -> (axum::http::StatusCode, Json<Value>) {
    (
        axum::http::StatusCode::NOT_FOUND,
        Json(json!({ "error": "Not found" })),
    )
}

fn protected_routes() -> Router<SharedState> {
    Router::new()
        .nest("/domains", domains::routes())
        .nest("/keys", keys::routes())
        .nest("/mcp/connectors", mcp_connectors::routes())
        .nest("/logs", logs::routes())
        .nest("/stats", stats::routes())
        .nest("/templates", templates::routes())
        .nest("/suppressions", suppressions::suppression_routes())
        .nest("/lists", suppressions::list_routes())
        .merge(inbox::routes())
        .merge(notifications::routes())
        .merge(misc::routes())
        .merge(public::inbound_routes())
}

pub mod domains;
pub mod inbox;
pub mod keys;
pub mod logs;
pub mod misc;
pub mod public;
pub mod send;
pub mod setup;
pub mod stats;
pub mod suppressions;
pub mod templates;

use std::collections::HashMap;

use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::state::SharedState;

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
        .fallback_service(static_service())
        .layer(TraceLayer::new_for_http())
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any),
        )
        .with_state(state)
}

fn static_service() -> ServeDir<ServeFile> {
    let dir = std::env::var("STATIC_DIR").unwrap_or_else(|_| "static".into());
    ServeDir::new(&dir).fallback(ServeFile::new(format!("{}/index.html", dir)))
}

async fn api_not_found() -> (axum::http::StatusCode, Json<Value>) {
    (axum::http::StatusCode::NOT_FOUND, Json(json!({ "error": "Not found" })))
}

fn protected_routes() -> Router<SharedState> {
    Router::new()
        .nest("/domains", domains::routes())
        .nest("/keys", keys::routes())
        .nest("/logs", logs::routes())
        .nest("/stats", stats::routes())
        .nest("/templates", templates::routes())
        .nest("/suppressions", suppressions::suppression_routes())
        .nest("/lists", suppressions::list_routes())
        .merge(inbox::routes())
        .merge(misc::routes())
        .merge(public::inbound_routes())
}
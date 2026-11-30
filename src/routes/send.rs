use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};

use crate::auth::ApiKeyAuth;
use crate::error::{AppError, AppResult};
use crate::send::{execute_send, SendInput};
use crate::state::SharedState;

pub fn routes() -> Router<SharedState> {
    Router::new().route("/send", post(send))
}

async fn send(
    State(state): State<SharedState>,
    key: ApiKeyAuth,
    headers: header::HeaderMap,
    Json(body): Json<SendInput>,
) -> AppResult<Response> {
    if !state.allow(&format!("send:{}", key.key_id), 100, 60) {
        return Err(AppError::new(
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            "Rate limit exceeded (100 requests per minute per API key)",
        ));
    }

    let idempotency = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let origin = state.cfg.public_url.clone();
    let (status, body) = execute_send(&state, &key, &body, idempotency.as_deref(), &origin).await?;
    Ok((status, Json(body)).into_response())
}

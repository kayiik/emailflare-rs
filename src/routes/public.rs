use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::error::{AppError, AppResult};
use crate::inbound::{handle_raw, suppress, InboundMeta};
use crate::state::SharedState;
use crate::util::now_iso;

/// Routes mounted under `/v1` (public: unsubscribe + tracking).
pub fn routes() -> Router<SharedState> {
    Router::new()
        .merge(super::send::routes())
        .route("/unsubscribe", get(unsubscribe_page).post(unsubscribe))
        .route("/t/o/{token}", get(open_pixel))
        .route("/t/c/{token}", get(click_redirect))
}

/// Routes mounted under `/api` that do not require a session.
pub fn inbound_routes() -> Router<SharedState> {
    Router::new().route(
        "/inbound",
        // Inbound mail carries attachments; the 2 MiB default rejects real mail.
        post(inbound).layer(axum::extract::DefaultBodyLimit::max(25 * 1024 * 1024)),
    )
}

async fn unsubscribe_page(
    State(state): State<SharedState>,
    Query(params): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    let token = params
        .get("token")
        .cloned()
        .ok_or_else(|| AppError::bad_request("token is required"))?;
    apply_unsubscribe(&state, &token).await?;

    let html = r#"<!doctype html><html><head><meta charset="utf-8"><title>Unsubscribed</title></head>
<body style="font-family:system-ui,sans-serif;max-width:520px;margin:80px auto;color:#111827">
<h1 style="font-size:22px">You're unsubscribed</h1>
<p>This address will no longer receive messages from this list.</p>
</body></html>"#;
    Ok(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response())
}

async fn unsubscribe(
    State(state): State<SharedState>,
    Query(params): Query<HashMap<String, String>>,
) -> AppResult<Json<Value>> {
    let token = params
        .get("token")
        .cloned()
        .ok_or_else(|| AppError::bad_request("token is required"))?;
    apply_unsubscribe(&state, &token).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn apply_unsubscribe(state: &SharedState, token: &str) -> AppResult<()> {
    let row = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT email, list_id FROM unsubscribe_tokens WHERE token = ? LIMIT 1",
    )
    .bind(token)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("Invalid unsubscribe token"))?;
    suppress(state, &row.0, "unsubscribed", row.1.as_deref()).await
}

const PIXEL_GIF: &[u8] = &[
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3b,
];

async fn open_pixel(
    State(state): State<SharedState>,
    Path(token): Path<String>,
) -> AppResult<Response> {
    // Only tokens that were actually issued by a send are recorded, so the
    // endpoint cannot be used to flood the events table.
    let log_id: Option<Option<String>> = sqlx::query_scalar(
        "SELECT email_log_id FROM email_events WHERE token = ? AND kind = 'issued' LIMIT 1",
    )
    .bind(&token)
    .fetch_optional(&state.db)
    .await?;

    if let Some(log_id) = log_id {
        sqlx::query(
            "INSERT INTO email_events (id, email_log_id, token, kind, url, created_at) VALUES (?, ?, ?, 'open', NULL, ?)",
        )
        .bind(crate::util::new_id())
        .bind(log_id)
        .bind(&token)
        .bind(now_iso())
        .execute(&state.db)
        .await?;
    }
    Ok(([(header::CONTENT_TYPE, "image/gif")], PIXEL_GIF).into_response())
}

async fn click_redirect(
    State(state): State<SharedState>,
    Path(token): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    let target = params
        .get("url")
        .cloned()
        .ok_or_else(|| AppError::bad_request("url is required"))?;
    if !target.starts_with("http://") && !target.starts_with("https://") {
        return Err(AppError::bad_request("url must be http(s)"));
    }

    // The (token, url) pair must be one this service instrumented; without this
    // check the endpoint is an open redirect for anyone who can build a link.
    let log_id: Option<Option<String>> = sqlx::query_scalar(
        "SELECT email_log_id FROM email_events WHERE token = ? AND kind = 'issued_link' AND url = ? LIMIT 1",
    )
    .bind(&token)
    .bind(&target)
    .fetch_optional(&state.db)
    .await?;
    let Some(log_id) = log_id else {
        return Err(AppError::bad_request("Invalid tracking link"));
    };

    sqlx::query(
        "INSERT INTO email_events (id, email_log_id, token, kind, url, created_at) VALUES (?, ?, ?, 'click', ?, ?)",
    )
    .bind(crate::util::new_id())
    .bind(log_id)
    .bind(&token)
    .bind(&target)
    .bind(now_iso())
    .execute(&state.db)
    .await?;
    Ok((StatusCode::FOUND, [(header::LOCATION, target)]).into_response())
}

/// Inbound mail webhook. Point Cloudflare Email Routing (or any MTA) here with
/// the raw RFC-822 message as the request body.
async fn inbound(
    State(state): State<SharedState>,
    headers: header::HeaderMap,
    body: Bytes,
) -> AppResult<Json<Value>> {
    if let Some(secret) = &state.cfg.inbound_secret {
        let provided = headers
            .get("x-emailflare-secret")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if provided != secret {
            return Err(AppError::unauthorized("Invalid inbound secret"));
        }
    }
    // Optional metadata from the mail front-end. Both are absent for a plain
    // `POST` of an RFC-822 message, which keeps the endpoint MTA-agnostic.
    let envelope_to = headers
        .get("x-emailflare-rcpt")
        .and_then(|v| v.to_str().ok());
    let spam_score = headers
        .get("x-emailflare-spam-score")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0);
    let outcome = handle_raw(
        &state,
        &body,
        InboundMeta {
            envelope_to,
            spam_score,
        },
    )
    .await?;
    Ok(Json(json!({
        "ok": true,
        "kind": outcome.kind,
        "emailId": outcome.email_id,
        "threadId": outcome.thread_id,
    })))
}

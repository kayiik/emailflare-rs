use serde_json::Value;

use crate::error::AppResult;
use crate::state::SharedState;
use crate::util::{hmac_sha256_hex, json_string_array, now_iso};

/// Fire-and-forget outbound webhook dispatch.
pub fn dispatch(state: &SharedState, event: &str, payload: Value) {
    let state = state.clone();
    let event = event.to_string();
    tokio::spawn(async move {
        if let Err(err) = dispatch_inner(&state, &event, payload).await {
            tracing::warn!(error = %err, event, "webhook dispatch failed");
        }
    });
}

async fn dispatch_inner(state: &SharedState, event: &str, payload: Value) -> AppResult<()> {
    let rows = sqlx::query_as::<_, crate::models::Webhook>(
        "SELECT * FROM webhooks WHERE active = 1 ORDER BY created_at ASC",
    )
    .fetch_all(&state.db)
    .await?;

    for hook in rows {
        let subscribed = json_string_array(&hook.events);
        if !subscribed.iter().any(|e| e == event || e == "*") {
            continue;
        }

        let body = serde_json::to_string(&serde_json::json!({
            "event": event,
            "created_at": now_iso(),
            "data": payload,
        }))?;
        let signature = hmac_sha256_hex(&hook.secret, &body);
        let result = state
            .http
            .post(&hook.url)
            .header("content-type", "application/json")
            .header("user-agent", "emailflare-rs/0.1")
            .header("x-emailflare-event", event)
            .header("x-emailflare-signature", format!("sha256={}", signature))
            .header("x-emailflare-timestamp", now_iso())
            .body(body)
            .send()
            .await;

        if let Err(err) = result {
            tracing::warn!(url = %hook.url, error = %err, "webhook delivery failed");
        }
    }
    Ok(())
}

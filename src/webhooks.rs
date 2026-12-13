use serde_json::Value;

use crate::error::{http_error_class, report_internal};
use crate::state::SharedState;
use crate::util::{hmac_sha256_hex, json_string_array, now_iso};

/// Fire-and-forget outbound webhook dispatch.
pub fn dispatch(state: &SharedState, event: &str, payload: Value) {
    let state = state.clone();
    let event = event.to_string();
    tokio::spawn(async move {
        if let Err(err) = dispatch_inner(&state, &event, payload).await {
            let class = if err.is::<sqlx::Error>() {
                "database"
            } else {
                "serialization"
            };
            report_internal("webhook_dispatch", class);
        }
    });
}

async fn dispatch_inner(state: &SharedState, event: &str, payload: Value) -> anyhow::Result<()> {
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
            // The destination is caller-controlled. reqwest errors can include
            // its full URL, including any embedded credentials.
            tracing::warn!(class = %http_error_class(&err), "webhook delivery failed");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::config::MailDriver;
    use crate::diagnostics_tests::{test_state, Capture};

    #[tokio::test]
    async fn invalid_destination_keeps_webhook_and_payload_private() {
        let state = test_state(MailDriver::Log).await;
        // An invalid URL fails in the request builder, before network I/O.
        sqlx::query(
            r#"INSERT INTO webhooks (id, url, secret, events, created_at)
            VALUES ('w', 'https://[sentinel/?token=sentinel', 'sentinel', '["*"]', '0')"#,
        )
        .execute(&state.db)
        .await
        .unwrap();
        let (log, _guard) = Capture::start();
        super::dispatch_inner(
            &state,
            "email.sent",
            serde_json::json!({"body": "sentinel"}),
        )
        .await
        .unwrap();
        let text = log.read();
        assert_eq!(text.matches("webhook delivery failed").count(), 1);
        assert!(!text.contains("ERROR"));
    }
}

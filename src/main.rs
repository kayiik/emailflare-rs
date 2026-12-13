mod audit;
mod auth;
mod config;
mod db;
#[cfg(test)]
mod diagnostics_tests;
mod error;
mod inbound;
mod mailer;
mod models;
mod notifications;
mod render;
mod routes;
mod send;
mod state;
mod threading;
mod totp;
mod trust;
mod util;
mod webhooks;

use std::net::SocketAddr;
use std::time::Duration;

use serde_json::Value;
use state::SharedState;

use crate::error::report_internal;
use crate::send::deliver_scheduled;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    use tracing_subscriber::prelude::*;
    // The MCP SDK traces complete arguments and results, including mail and
    // webhook credentials. Even an operator's RUST_LOG=trace must exclude it.
    tracing_subscriber::registry()
        .with(tracing_subscriber::filter::filter_fn(|meta| {
            !meta.target().starts_with("rmcp")
        }))
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "emailflare=info,tower_http=info".into()),
        )
        .with(tracing_subscriber::fmt::layer().with_ansi(false))
        .init();

    let cfg = config::Config::from_env()?;
    tracing::info!(bind = %cfg.bind, driver = ?cfg.mail_driver, "starting emailflare-rs");

    let pool = db::init(&cfg).await?;
    let state: SharedState = std::sync::Arc::new(state::AppState::new(pool, cfg.clone()));

    tokio::spawn(notifications::run(state.clone()));
    let scheduler_state = state.clone();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(15));
        loop {
            ticker.tick().await;
            if run_due_sends(&scheduler_state).await.is_err() {
                report_internal("scheduled_send_tick", "database");
            }
            if run_due_sequence_steps(&scheduler_state).await.is_err() {
                report_internal("sequence_tick", "database");
            }
            if prune_compose_idempotency(&scheduler_state).await.is_err() {
                report_internal("idempotency_prune", "database");
            }
        }
    });

    let app = routes::router(state);
    let addr: SocketAddr = cfg.bind.parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "listening");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("shutting down");
}

/// Drops compose idempotency rows: stale in-flight reservations after 10
/// minutes (a crashed request must not block its key forever) and finished
/// replies after 7 days.
async fn prune_compose_idempotency(state: &SharedState) -> sqlx::Result<()> {
    let now = chrono::Utc::now();
    let inflight =
        (now - chrono::Duration::minutes(10)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let expired =
        (now - chrono::Duration::days(7)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    sqlx::query("DELETE FROM compose_idempotency WHERE status = 0 AND created_at < ?")
        .bind(&inflight)
        .execute(&state.db)
        .await?;
    sqlx::query("DELETE FROM compose_idempotency WHERE status != 0 AND created_at < ?")
        .bind(&expired)
        .execute(&state.db)
        .await?;
    Ok(())
}

async fn run_due_sends(state: &SharedState) -> sqlx::Result<()> {
    let due = sqlx::query_as::<_, (String,)>(
        "SELECT id FROM scheduled_sends WHERE status = 'pending' AND send_at <= ? ORDER BY send_at ASC LIMIT 20",
    )
    .bind(crate::util::now_iso())
    .fetch_all(&state.db)
    .await?;

    for (id,) in due {
        if deliver_scheduled(state, &id)
            .await
            .is_err_and(|err| err.status.is_client_error())
        {
            tracing::debug!("scheduled send declined");
        }
    }
    Ok(())
}

// Preserve the existing fallbacks and step advancement. A missing record is
// different from a record the service wrote but cannot decode.
#[track_caller]
fn decode_stored<T: serde::de::DeserializeOwned + Default>(
    raw: &str,
    operation: &'static str,
) -> T {
    match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(_) => {
            report_internal(operation, "invalid_stored_json");
            T::default()
        }
    }
}

async fn run_due_sequence_steps(state: &SharedState) -> sqlx::Result<()> {
    let enrollments = sqlx::query_as::<_, (String, String, String, String, String, i64)>(
        "SELECT id, sequence_id, person_id, from_address, variables, current_step
         FROM sequence_enrollments WHERE status = 'active' AND next_at IS NOT NULL AND next_at <= ?
         ORDER BY next_at ASC LIMIT 20",
    )
    .bind(crate::util::now_iso())
    .fetch_all(&state.db)
    .await?;

    for (enrollment_id, sequence_id, person_id, from_address, variables_json, current_step) in
        enrollments
    {
        let steps: Vec<Value> =
            sqlx::query_scalar::<_, String>("SELECT steps FROM sequences WHERE id = ? LIMIT 1")
                .bind(&sequence_id)
                .fetch_optional(&state.db)
                .await?
                .map(|raw| decode_stored(&raw, "sequence_steps"))
                .unwrap_or_default();

        if (current_step as usize) >= steps.len() {
            sqlx::query("UPDATE sequence_enrollments SET status = 'completed' WHERE id = ?")
                .bind(&enrollment_id)
                .execute(&state.db)
                .await?;
            continue;
        }

        let step = &steps[current_step as usize];
        let vars: serde_json::Map<String, Value> =
            decode_stored(&variables_json, "sequence_variables");

        // A step may name a template instead of carrying its own body.
        let mut template_subject: Option<String> = None;
        let mut template_html: Option<String> = None;
        if let Some(slug) = step.get("templateSlug").and_then(Value::as_str) {
            let row = sqlx::query_as::<_, (String, String)>(
                "SELECT subject, body_html FROM inbox_templates WHERE slug = ? LIMIT 1",
            )
            .bind(slug)
            .fetch_optional(&state.db)
            .await?;
            let row = match row {
                Some(row) => Some(row),
                None => {
                    sqlx::query_as::<_, (String, String)>(
                        "SELECT subject, html_body FROM templates WHERE slug = ? LIMIT 1",
                    )
                    .bind(slug)
                    .fetch_optional(&state.db)
                    .await?
                }
            };
            if let Some((subject, body)) = row {
                template_subject = Some(subject);
                template_html = Some(body);
            }
        }

        let subject = step
            .get("subject")
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .or(template_subject)
            .map(|s| crate::render::apply_variables(&s, &vars))
            .unwrap_or_else(|| "(no subject)".into());

        let html = step
            .get("html")
            .and_then(Value::as_str)
            .map(|h| h.to_string())
            .or(template_html)
            .map(|h| crate::render::apply_variables(&h, &vars));
        let text = step
            .get("text")
            .and_then(Value::as_str)
            .map(|t| crate::render::apply_variables(t, &vars));

        let to = sqlx::query_scalar::<_, String>("SELECT email FROM people WHERE id = ? LIMIT 1")
            .bind(&person_id)
            .fetch_optional(&state.db)
            .await?;

        let delay_minutes = step
            .get("delayMinutes")
            .and_then(Value::as_f64)
            .or_else(|| {
                step.get("delayDays")
                    .and_then(Value::as_f64)
                    .map(|d| d * 1440.0)
            })
            .or_else(|| step.get("delay").and_then(Value::as_f64))
            .unwrap_or(0.0) as i64;

        if let Some(to) = to {
            let message = crate::mailer::OutboundMessage {
                from_address: from_address.clone(),
                from_name: None,
                to,
                subject: subject.clone(),
                html,
                text,
                reply_to: None,
                headers: Vec::new(),
                attachments: Vec::new(),
            };
            match crate::mailer::deliver(state, &message).await {
                Ok(delivery) => {
                    sqlx::query(
                        "INSERT INTO email_logs (id, to_address, from_address, subject, status, cf_message_id, domain_id, template_id, api_key_id, idempotency_key, error, is_test, sent_at) VALUES (?, ?, ?, ?, 'sent', ?, NULL, NULL, NULL, NULL, NULL, 0, ?)",
                    )
                    .bind(crate::util::new_id())
                    .bind(&message.to)
                    .bind(&from_address)
                    .bind(&subject)
                    .bind(&delivery.id)
                    .bind(crate::util::now_iso())
                    .execute(&state.db)
                    .await?;
                }
                Err(err) if err.status.is_client_error() => {
                    tracing::debug!("sequence delivery declined");
                }
                Err(_) => {} // An internal error was reported once by the driver.
            }
        }

        let next_at =
            (chrono::Utc::now() + chrono::Duration::minutes(delay_minutes.max(0))).to_rfc3339();
        let next_step = current_step + 1;
        let status = if (next_step as usize) >= steps.len() {
            "completed"
        } else {
            "active"
        };
        sqlx::query("UPDATE sequence_enrollments SET current_step = ?, next_at = ?, status = ? WHERE id = ?")
            .bind(next_step)
            .bind(&next_at)
            .bind(status)
            .bind(&enrollment_id)
            .execute(&state.db)
            .await?;
    }
    Ok(())
}

//! Personal subscription for the authenticated account at one mailbox.
use axum::{
    extract::{Path, State},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::inbox::inbox_for_member;
use crate::{
    auth::{AuthSource, CurrentUser},
    error::{AppError, AppResult},
    notifications::{endpoint, signing_key},
    state::SharedState,
    util::{is_email, new_id, now_iso},
};

pub fn routes() -> Router<SharedState> {
    Router::new()
        .route(
            "/inbox/inboxes/{id}/notifications",
            get(read).patch(update).delete(clear),
        )
        .route("/inbox/inboxes/{id}/notifications/test", post(test))
        .route("/inbox/inboxes/{id}/notifications/deliveries", get(history))
        .route(
            "/inbox/inboxes/{id}/notifications/deliveries/{delivery}/retry",
            post(retry),
        )
}

async fn authorize(state: &SharedState, user: &CurrentUser, id: &str) -> AppResult<()> {
    user.require_access("inbox")?;
    if matches!(user.source, AuthSource::ApiKey(_)) {
        user.require_mailbox_key(state).await?;
    }
    inbox_for_member(state, user, id).await?;
    Ok(())
}

pub(super) async fn read(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    authorize(&state, &user, &id).await?;
    let (mode, url) = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT mode,url FROM inbox_notifications WHERE inbox_id=? AND user_id=?",
    )
    .bind(&id)
    .bind(&user.id)
    .fetch_optional(&state.db)
    .await?
    .unwrap_or(("off".into(), None));
    let senders = sqlx::query_scalar::<_, String>(
        "SELECT sender FROM notification_senders WHERE inbox_id=? AND user_id=? ORDER BY sender",
    )
    .bind(&id)
    .bind(&user.id)
    .fetch_all(&state.db)
    .await?;
    // Even the URL path may contain a capability. Never return the full URL or signing secret.
    let origin = url
        .as_deref()
        .and_then(|s| endpoint(s).ok())
        .map(|u| u.origin().ascii_serialization());
    Ok(Json(json!({"mode":mode,"senders":senders,"origin":origin,
        "authenticatedInbound":state.cfg.authenticated_inbound()})))
}

#[derive(Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Changes {
    /// off, all or selected. Selected requires a trusted inbound relay and DMARC pass.
    mode: Option<String>,
    /// Supply url and secret together to install or rotate the webhook.
    url: Option<String>,
    secret: Option<String>,
    /// Replace the list, or use addSender or removeSender for an atomic single change.
    senders: Option<Vec<String>>,
    add_sender: Option<String>,
    remove_sender: Option<String>,
}

fn sender(raw: &str) -> AppResult<String> {
    let s = raw.trim().to_ascii_lowercase();
    if s.len() > 254
        || !is_email(&s)
        || s.contains(['*', '<', '>', ',', ';'])
        || s.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(AppError::bad_request("Use an exact sender email address"));
    }
    Ok(s)
}

pub(super) async fn update(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Json(change): Json<Changes>,
) -> AppResult<Json<Value>> {
    authorize(&state, &user, &id).await?;
    if !matches!(
        change.mode.as_deref(),
        None | Some("off" | "all" | "selected")
    ) {
        return Err(AppError::bad_request("mode must be off, all or selected"));
    }
    if change.mode.as_deref() == Some("selected") && !state.cfg.authenticated_inbound() {
        return Err(AppError::bad_request(
            "Selected senders require a trusted relay that prepends its authentication results",
        ));
    }
    match (&change.url, &change.secret) {
        (Some(url), Some(secret)) => {
            endpoint(url)?;
            signing_key(secret)?;
        }
        (None, None) => {}
        _ => {
            return Err(AppError::bad_request(
                "Provide both webhook URL and signing secret",
            ))
        }
    }
    if [
        change.senders.is_some(),
        change.add_sender.is_some(),
        change.remove_sender.is_some(),
    ]
    .into_iter()
    .filter(|v| *v)
    .count()
        > 1
    {
        return Err(AppError::bad_request(
            "Choose one of senders, addSender or removeSender",
        ));
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("INSERT OR IGNORE INTO inbox_notifications (inbox_id,user_id) VALUES (?,?)")
        .bind(&id)
        .bind(&user.id)
        .execute(&mut *tx)
        .await?;
    if change.url.is_some() {
        // Old messages must never be replayed to a replacement destination.
        sqlx::query(
            "UPDATE notification_deliveries SET status='cancelled' WHERE inbox_id=? AND user_id=?
            AND status IN ('failed','pending') AND EXISTS (SELECT 1 FROM inbox_notifications
            WHERE inbox_id=? AND user_id=? AND url<>?)",
        )
        .bind(&id)
        .bind(&user.id)
        .bind(&id)
        .bind(&user.id)
        .bind(&change.url)
        .execute(&mut *tx)
        .await?;
    }
    let (mode, url) = sqlx::query_as::<_, (String, Option<String>)>(
        "UPDATE inbox_notifications
        SET mode=coalesce(?,mode), url=coalesce(?,url), secret=coalesce(?,secret)
        WHERE inbox_id=? AND user_id=? RETURNING mode,url",
    )
    .bind(change.mode)
    .bind(change.url)
    .bind(change.secret)
    .bind(&id)
    .bind(&user.id)
    .fetch_one(&mut *tx)
    .await?;
    if mode != "off" && url.is_none() {
        return Err(AppError::bad_request("Configure the webhook first"));
    }
    if change.senders.is_some() || change.remove_sender.is_some() {
        let address = change.remove_sender.as_deref().map(sender).transpose()?;
        sqlx::query(
            "DELETE FROM notification_senders
             WHERE inbox_id=? AND user_id=? AND (? IS NULL OR sender=?)",
        )
        .bind(&id)
        .bind(&user.id)
        .bind(&address)
        .bind(&address)
        .execute(&mut *tx)
        .await?;
    }
    let add = change
        .senders
        .unwrap_or_default()
        .into_iter()
        .chain(change.add_sender);
    for address in add {
        sqlx::query(
            "INSERT OR IGNORE INTO notification_senders(inbox_id,user_id,sender) VALUES (?,?,?)",
        )
        .bind(&id)
        .bind(&user.id)
        .bind(sender(&address)?)
        .execute(&mut *tx)
        .await?;
    }
    // Turning off or tightening a rule must take effect even during an outage.
    sqlx::query("UPDATE notification_deliveries SET status='cancelled'
        WHERE inbox_id=? AND user_id=? AND status='pending' AND email_id IS NOT NULL AND
        (?='off' OR (?='selected' AND NOT EXISTS (SELECT 1 FROM notification_senders
            WHERE inbox_id=? AND user_id=? AND sender=notification_deliveries.authenticated_sender)))")
    .bind(&id)
    .bind(&user.id)
    .bind(&mode)
    .bind(&mode)
    .bind(&id)
    .bind(&user.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    read(State(state), user, Path(id)).await
}

pub(super) async fn clear(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    authorize(&state, &user, &id).await?;
    sqlx::query("DELETE FROM inbox_notifications WHERE inbox_id=? AND user_id=?")
        .bind(&id)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({"deleted":true})))
}

pub(super) async fn test(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    authorize(&state, &user, &id).await?;
    if !state.allow(&format!("notification-test:{}", user.id), 5, 60) {
        return Err(AppError::too_many_requests("Try again in a minute", 60));
    }
    let delivery = new_id();
    let body = json!({"type":"email.test","timestamp":now_iso(),"data":{"inboxId":id}});
    let queued = sqlx::query("INSERT INTO notification_deliveries(id,inbox_id,user_id,body)
        SELECT ?,inbox_id,user_id,? FROM active_notification_accounts WHERE inbox_id=? AND user_id=?")
    .bind(&delivery)
    .bind(body.to_string())
    .bind(&id)
    .bind(&user.id)
    .execute(&state.db)
    .await?;
    if queued.rows_affected() == 0 {
        return Err(AppError::bad_request("Configure the webhook first"));
    }
    Ok(Json(json!({"id":delivery,"status":"pending"})))
}

pub(super) async fn history(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    authorize(&state, &user, &id).await?;
    #[derive(sqlx::FromRow, serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Receipt {
        id: String,
        email_id: Option<String>,
        status: String,
        attempts: i64,
        last_status: Option<i64>,
        created_at: i64,
    }
    let rows = sqlx::query_as::<_, Receipt>(
        "SELECT id,email_id,status,attempts,last_status,created_at FROM notification_deliveries
         WHERE inbox_id=? AND user_id=? ORDER BY created_at DESC,rowid DESC LIMIT 50",
    )
    .bind(id)
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({ "data": rows })))
}

pub(super) async fn retry(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path((id, delivery)): Path<(String, String)>,
) -> AppResult<Json<Value>> {
    authorize(&state, &user, &id).await?;
    let result = sqlx::query("UPDATE notification_deliveries SET status='pending',next_attempt=0,attempts=0,last_status=NULL
         WHERE id=? AND inbox_id=? AND user_id=? AND status='failed'")
    .bind(&delivery)
    .bind(id)
    .bind(user.id)
    .execute(&state.db)
    .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("No failed delivery to retry"));
    }
    Ok(Json(json!({"id":delivery,"status":"pending"})))
}

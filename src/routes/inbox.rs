pub(super) mod mcp;

use std::collections::HashMap;

use crate::auth::CurrentUser;
use crate::error::{AppError, AppResult};
use crate::mailer::{self, OutboundAttachment, OutboundMessage};
use crate::models::{Inbox, InboxEmail, Person, SentEmail};
use crate::routes::paginate;
use crate::state::SharedState;
use crate::threading::{
    build_reply_to_address, resolve_thread_id, thread_message_id, upsert_person,
};
use crate::trust::{self, TrustedSender};
use crate::util::{is_email, new_id, now_iso};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Map, Value};

pub fn routes() -> Router<SharedState> {
    Router::new()
        .merge(inboxes_routes())
        .merge(threads_routes())
        .merge(people_routes())
        .merge(compose_routes())
        .merge(inbox_templates_routes())
        .merge(sequences_routes())
        .route("/inbox/attachments/{id}", get(download_attachment))
}

// ── Inboxes ──────────────────────────────────────────────────────────────────

fn inboxes_routes() -> Router<SharedState> {
    Router::new()
        .route("/inbox/inboxes", get(list_inboxes).post(create_inbox))
        .route(
            "/inbox/inboxes/{id}",
            put(update_inbox).delete(delete_inbox),
        )
        .route("/inbox/inboxes/{id}/routing", post(configure_routing))
        .route(
            "/inbox/inboxes/{id}/members",
            get(list_members).post(add_member),
        )
        .route(
            "/inbox/inboxes/{id}/members/{user_id}",
            axum::routing::delete(remove_member),
        )
        .route(
            "/inbox/inboxes/{id}/trusted-senders",
            get(list_trusted_senders).post(add_trusted_sender),
        )
        .route(
            "/inbox/inboxes/{id}/trusted-senders/{sender_id}",
            axum::routing::delete(remove_trusted_sender),
        )
}

fn inbox_json(inbox: Inbox) -> Value {
    json!({
        "id": inbox.id,
        "email": inbox.email,
        "display_name": inbox.display_name,
        "mode": inbox.mode,
        "routing": {
            "configured": inbox.routing_configured == 1,
            "error": inbox.routing_error,
        },
        "created_at": inbox.created_at,
    })
}

async fn list_inboxes(
    State(state): State<SharedState>,
    user: CurrentUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_access("inbox")?;
    let rows = if user.is_admin() {
        sqlx::query_as::<_, Inbox>("SELECT * FROM inboxes ORDER BY created_at DESC")
            .fetch_all(&state.db)
            .await?
    } else {
        sqlx::query_as::<_, Inbox>(
            "SELECT i.* FROM inboxes i JOIN inbox_members im ON i.id = im.inbox_id WHERE im.user_id = ? AND (?2 IS NULL OR i.id=?2) ORDER BY i.created_at DESC",
        )
        .bind(&user.id)
        .bind(user.mcp_inbox())
        .fetch_all(&state.db)
        .await?
    };
    Ok(Json(rows.into_iter().map(inbox_json).collect()))
}

#[derive(Debug, Deserialize)]
struct InboxInput {
    #[serde(default)]
    email: String,
    #[serde(rename = "displayName", default)]
    display_name: Option<String>,
    #[serde(default)]
    mode: Option<String>,
}

async fn create_inbox(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<InboxInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    user.require_admin()?;
    let email = input.email.trim().to_ascii_lowercase();
    if !is_email(&email) {
        return Err(AppError::bad_request("email must be valid"));
    }
    let mode = input.mode.unwrap_or_else(|| "thread".into());
    if mode != "thread" && mode != "individual" {
        return Err(AppError::bad_request(
            "mode must be 'thread' or 'individual'",
        ));
    }

    let (id, created) = ensure_inbox_with_mode(
        &state,
        &mut *state.db.acquire().await?,
        &email,
        input.display_name,
        &mode,
    )
    .await?;
    if !created {
        return Err(AppError::conflict("Inbox already exists"));
    }

    let (display_name, configured, error) = inbox_summary(&state, &id).await?;
    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "inbox.create",
        Some("inbox"),
        Some(&id),
        Some(&email),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "id": id,
            "email": email,
            "display_name": display_name,
            "mode": mode,
            "routing": { "configured": configured, "error": error },
        })),
    ))
}

/// Creates the inbox row if the address does not have one yet. Returns the id
/// and whether this call created it, so callers can tell a fresh mailbox from
/// one that already existed. Used by inbox creation and account creation.
pub(crate) async fn ensure_inbox_with_mode(
    state: &SharedState,
    db: &mut sqlx::SqliteConnection,
    email: &str,
    display_name: Option<String>,
    mode: &str,
) -> AppResult<(String, bool)> {
    if let Some(id) =
        sqlx::query_scalar::<_, String>("SELECT id FROM inboxes WHERE email = ? LIMIT 1")
            .bind(email)
            .fetch_optional(&mut *db)
            .await?
    {
        return Ok((id, false));
    }

    let display_name =
        display_name.unwrap_or_else(|| email.split('@').next().unwrap_or(email).to_string());
    let (configured, error) = routing_status(state, email).await;
    let id = new_id();
    sqlx::query(
        "INSERT INTO inboxes (id, email, display_name, mode, routing_configured, routing_error, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(email)
    .bind(&display_name)
    .bind(mode)
    .bind(if configured { 1 } else { 0 })
    .bind(&error)
    .bind(now_iso())
    .execute(&mut *db)
    .await?;
    Ok((id, true))
}

/// The row fields this endpoint echoes back after creation.
async fn inbox_summary(state: &SharedState, id: &str) -> AppResult<(String, bool, Option<String>)> {
    let row = sqlx::query_as::<_, (String, i64, Option<String>)>(
        "SELECT display_name, routing_configured, routing_error FROM inboxes WHERE id = ? LIMIT 1",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await?;
    Ok((row.0, row.1 == 1, row.2))
}

/// Email Routing configuration is owned by Cloudflare. The standalone server
/// records whether the zone is connected; the catch-all rule still has to point
/// at the worker (or POST to /api/inbound).
async fn routing_status(state: &SharedState, _email: &str) -> (bool, Option<String>) {
    if state.cfg.cloudflare_ready() {
        (true, None)
    } else {
        (
            false,
            Some("Cloudflare credentials are not configured; deliver inbound mail to POST /api/inbound".into()),
        )
    }
}

async fn configure_routing(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let inbox = sqlx::query_as::<_, Inbox>("SELECT * FROM inboxes WHERE id = ? LIMIT 1")
        .bind(&id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Inbox not found"))?;
    let (configured, error) = routing_status(&state, &inbox.email).await;
    sqlx::query("UPDATE inboxes SET routing_configured = ?, routing_error = ? WHERE id = ?")
        .bind(if configured { 1 } else { 0 })
        .bind(&error)
        .bind(&id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "configured": configured, "error": error })))
}

async fn update_inbox(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Json(input): Json<InboxInput>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let existing: Option<String> =
        sqlx::query_scalar("SELECT id FROM inboxes WHERE id = ? LIMIT 1")
            .bind(&id)
            .fetch_optional(&state.db)
            .await?;
    if existing.is_none() {
        return Err(AppError::not_found("Inbox not found"));
    }
    if let Some(display_name) = input.display_name {
        sqlx::query("UPDATE inboxes SET display_name = ? WHERE id = ?")
            .bind(display_name)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    if let Some(mode) = input.mode {
        if mode != "thread" && mode != "individual" {
            return Err(AppError::bad_request(
                "mode must be 'thread' or 'individual'",
            ));
        }
        sqlx::query("UPDATE inboxes SET mode = ? WHERE id = ?")
            .bind(mode)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    Ok(Json(json!({ "ok": true })))
}

async fn delete_inbox(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    sqlx::query("DELETE FROM inbox_members WHERE inbox_id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    let result = sqlx::query("DELETE FROM inboxes WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("Inbox not found"));
    }
    Ok(Json(json!({ "deleted": true })))
}

async fn list_members(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Vec<Value>>> {
    user.require_access("inbox")?;
    let members = sqlx::query_as::<_, (String, String, String)>(
        "SELECT u.id, u.name, u.email FROM inbox_members im JOIN users u ON u.id = im.user_id WHERE im.inbox_id = ?",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        members
            .into_iter()
            .map(|(id, name, email)| json!({ "id": id, "name": name, "email": email }))
            .collect(),
    ))
}

#[derive(Debug, Deserialize)]
struct MemberInput {
    #[serde(rename = "userId")]
    user_id: String,
}

async fn add_member(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Json(input): Json<MemberInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    user.require_admin()?;
    // Validate both parents in the insert itself, including concurrent deletion.
    let result = sqlx::query(
        "INSERT INTO inbox_members (inbox_id,user_id)
         SELECT i.id,u.id FROM inboxes i CROSS JOIN users u WHERE i.id=? AND u.id=?
         ON CONFLICT(inbox_id,user_id) DO NOTHING",
    )
    .bind(&id)
    .bind(&input.user_id)
    .execute(&state.db)
    .await?;
    if result.rows_affected() == 0 {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM inbox_members WHERE inbox_id=? AND user_id=?)",
        )
        .bind(&id)
        .bind(&input.user_id)
        .fetch_one(&state.db)
        .await?;
        if !exists {
            return Err(AppError::not_found("Inbox or user not found"));
        }
    }
    Ok((StatusCode::CREATED, Json(json!({ "ok": true }))))
}

async fn remove_member(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path((id, user_id)): Path<(String, String)>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    sqlx::query("DELETE FROM inbox_members WHERE inbox_id = ? AND user_id = ?")
        .bind(&id)
        .bind(&user_id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

// ── Trusted senders ─────────────────────────────────────────────────────────
//
// A declaration is per inbox and grants no capability: it only changes the
// `trust` label returned with mail from that sender. Any member of the inbox
// may manage it — the owner's discipline, not an admin policy.

/// The inbox, if the caller is an admin or a member of it.
pub(super) async fn inbox_for_member(
    state: &SharedState,
    user: &CurrentUser,
    id: &str,
) -> AppResult<Inbox> {
    if user.mcp_inbox().is_some_and(|bound| bound != id) {
        return Err(AppError::forbidden("Mailbox mismatch"));
    }
    let inbox = sqlx::query_as::<_, Inbox>("SELECT * FROM inboxes WHERE id = ? LIMIT 1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Inbox not found"))?;
    if !user.is_admin() {
        let member: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM inbox_members WHERE inbox_id = ? AND user_id = ? LIMIT 1",
        )
        .bind(id)
        .bind(&user.id)
        .fetch_optional(&state.db)
        .await?;
        if member.is_none() {
            return Err(AppError::forbidden("You are not assigned to this inbox"));
        }
    }
    Ok(inbox)
}

fn trusted_sender_json(row: &trusted_sender_row::Row) -> Value {
    json!({
        "id": row.id,
        "sender": row.sender,
        "scope": row.scope,
        "include_subdomains": row.include_subdomains == 1,
        "reason": row.reason,
        "added_by": row.added_by,
        "added_at": row.added_at,
    })
}

mod trusted_sender_row {
    #[derive(sqlx::FromRow)]
    pub struct Row {
        pub id: String,
        pub sender: String,
        pub scope: String,
        pub include_subdomains: i64,
        pub reason: Option<String>,
        pub added_by: Option<String>,
        pub added_at: String,
    }
}

async fn list_trusted_senders(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    let inbox = inbox_for_member(&state, &user, &id).await?;
    let rows = sqlx::query_as::<_, trusted_sender_row::Row>(
        "SELECT id, sender, scope, include_subdomains, reason, added_by, added_at \
         FROM trusted_senders WHERE inbox_id = ? ORDER BY sender ASC",
    )
    .bind(&inbox.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({
        "data": rows.iter().map(trusted_sender_json).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct AddTrustedSender {
    sender: String,
    scope: Option<String>,
    #[serde(default)]
    include_subdomains: bool,
    reason: Option<String>,
}

async fn add_trusted_sender(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Json(input): Json<AddTrustedSender>,
) -> AppResult<Json<Value>> {
    let inbox = inbox_for_member(&state, &user, &id).await?;
    let scope = match input.scope.as_deref() {
        Some("domain") => "domain",
        Some("address") => "address",
        Some(_) => return Err(AppError::bad_request("scope must be address or domain")),
        None if input.sender.contains('@') => "address",
        None => "domain",
    };
    let sender = trust::normalize_sender(&input.sender, scope)
        .ok_or_else(|| AppError::bad_request("sender is not a valid address or domain"))?;
    let include_subdomains = scope == "domain" && input.include_subdomains;
    let reason = input
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty());
    let now = now_iso();
    let row_id = new_id();

    // Upsert keeps one row per (inbox, sender, scope); the latest declaration wins.
    sqlx::query(
        "INSERT INTO trusted_senders \
           (id, inbox_id, sender, scope, include_subdomains, reason, added_by, added_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT(inbox_id, sender, scope) DO UPDATE SET \
           include_subdomains = excluded.include_subdomains, \
           reason = excluded.reason, \
           added_by = excluded.added_by, \
           added_at = excluded.added_at",
    )
    .bind(&row_id)
    .bind(&inbox.id)
    .bind(&sender)
    .bind(scope)
    .bind(i64::from(include_subdomains))
    .bind(reason)
    .bind(&user.id)
    .bind(&now)
    .execute(&state.db)
    .await?;

    let row = sqlx::query_as::<_, trusted_sender_row::Row>(
        "SELECT id, sender, scope, include_subdomains, reason, added_by, added_at \
         FROM trusted_senders WHERE inbox_id = ? AND sender = ? AND scope = ? LIMIT 1",
    )
    .bind(&inbox.id)
    .bind(&sender)
    .bind(scope)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(trusted_sender_json(&row)))
}

async fn remove_trusted_sender(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path((id, sender_id)): Path<(String, String)>,
) -> AppResult<Json<Value>> {
    let inbox = inbox_for_member(&state, &user, &id).await?;
    let affected = sqlx::query("DELETE FROM trusted_senders WHERE id = ? AND inbox_id = ?")
        .bind(&sender_id)
        .bind(&inbox.id)
        .execute(&state.db)
        .await?
        .rows_affected();
    if affected == 0 {
        return Err(AppError::not_found("Trusted sender not found"));
    }
    Ok(Json(json!({ "deleted": true })))
}

// ── Threads ──────────────────────────────────────────────────────────────────

const ALL_MESSAGES_CTE: &str = "
    all_messages AS (
        SELECT ie.id, ie.thread_id, ie.inbox_address,
               COALESCE(p.email, ie.inbox_address) AS counterparty_email,
               p.name AS counterparty_name, p.id AS person_id,
               ie.subject, ie.body_text, ie.received_at AS timestamp,
               CASE WHEN ie.is_read = 0 THEN 1 ELSE 0 END AS is_unread
        FROM inbox_emails ie LEFT JOIN people p ON p.id = ie.person_id AND p.inbox_address=ie.inbox_address
        UNION ALL
        SELECT se.id, se.thread_id, se.from_address AS inbox_address,
               se.to_address AS counterparty_email, p.name AS counterparty_name, p.id AS person_id,
               se.subject, se.body_text, se.sent_at AS timestamp, 0 AS is_unread
        FROM sent_inbox_emails se LEFT JOIN people p ON p.id = se.person_id AND p.inbox_address=se.from_address
    )";

fn latest(column: &str) -> String {
    format!(
        "COALESCE((SELECT {} FROM all_messages m2 WHERE m2.thread_id = m.thread_id AND m2.inbox_address = m.inbox_address AND m2.{} IS NOT NULL ORDER BY timestamp DESC LIMIT 1), MIN(m.{}))",
        column, column, column
    )
}

fn thread_list_sql() -> String {
    format!(
        "WITH {cte}
         SELECT m.thread_id AS id,
                {inbox} AS inbox_address,
                {counterparty} AS counterparty_email,
                {name} AS counterparty_name,
                {person} AS person_id,
                COALESCE((SELECT subject FROM all_messages m2 WHERE m2.thread_id = m.thread_id AND m2.inbox_address = m.inbox_address AND m2.subject IS NOT NULL AND m2.subject != '' ORDER BY timestamp DESC LIMIT 1), '(No subject)') AS subject,
                (SELECT body_text FROM all_messages m2 WHERE m2.thread_id = m.thread_id AND m2.inbox_address = m.inbox_address AND m2.body_text IS NOT NULL ORDER BY timestamp DESC LIMIT 1) AS latest_snippet,
                MAX(m.timestamp) AS last_message_at,
                SUM(m.is_unread) AS unread_count,
                COUNT(m.id) AS total_count,
                COALESCE((SELECT is_starred FROM thread_state ts WHERE ts.thread_id = m.thread_id), 0) AS is_starred,
                COALESCE((SELECT is_archived FROM thread_state ts WHERE ts.thread_id = m.thread_id), 0) AS is_archived,
                COALESCE((SELECT group_concat(label) FROM labels l WHERE l.thread_id = m.thread_id), '') AS labels
         FROM all_messages m",
        cte = ALL_MESSAGES_CTE,
        inbox = latest("inbox_address"),
        counterparty = latest("counterparty_email"),
        name = latest("counterparty_name"),
        person = latest("person_id"),
    )
}

fn thread_count_sql() -> String {
    format!(
        "WITH {cte}, grouped_threads AS (
            SELECT m.thread_id, SUM(m.is_unread) AS unread_count FROM all_messages m {{where}} GROUP BY m.thread_id {{having}}
         ) SELECT COUNT(*) AS total FROM grouped_threads",
        cte = ALL_MESSAGES_CTE
    )
}

#[derive(Debug, sqlx::FromRow)]
struct ThreadListRow {
    id: String,
    inbox_address: Option<String>,
    counterparty_email: Option<String>,
    counterparty_name: Option<String>,
    person_id: Option<String>,
    subject: Option<String>,
    latest_snippet: Option<String>,
    last_message_at: String,
    unread_count: Option<i64>,
    total_count: Option<i64>,
    is_starred: i64,
    is_archived: i64,
    labels: Option<String>,
}

fn thread_json(row: ThreadListRow) -> Value {
    let subject = row.subject.clone().unwrap_or_else(|| "(No subject)".into());
    let labels: Vec<&str> = row
        .labels
        .as_deref()
        .unwrap_or_default()
        .split(',')
        .filter(|s| !s.is_empty())
        .collect();
    json!({
        "id": row.id,
        "thread_id": row.id,
        "subject": subject,
        "latest_subject": subject,
        "email": row.counterparty_email,
        "counterparty_email": row.counterparty_email,
        "name": row.counterparty_name,
        "counterparty_name": row.counterparty_name,
        "person_id": row.person_id,
        "inbox_address": row.inbox_address,
        "last_message_at": row.last_message_at,
        "last_email_at": row.last_message_at,
        "unread_count": row.unread_count.unwrap_or(0),
        "total_count": row.total_count.unwrap_or(0),
        "latest_snippet": row.latest_snippet,
        "is_starred": row.is_starred == 1,
        "is_archived": row.is_archived == 1,
        "labels": labels,
    })
}

async fn assigned_inbox_emails(state: &SharedState, user: &CurrentUser) -> AppResult<Vec<String>> {
    if user.is_admin() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_scalar::<_, String>(
        "SELECT i.email FROM inboxes i JOIN inbox_members im ON i.id = im.inbox_id WHERE im.user_id = ? AND (?2 IS NULL OR i.id=?2)",
    )
    .bind(&user.id)
    .bind(user.mcp_inbox())
    .fetch_all(&state.db)
    .await?)
}

fn threads_routes() -> Router<SharedState> {
    Router::new()
        .route("/inbox/threads", get(list_threads))
        .route("/inbox/threads/counts", get(thread_counts))
        .route("/inbox/threads/{id}", get(thread_detail))
        .route("/inbox/threads/{id}/mark-read", post(mark_thread_read))
        .route("/inbox/threads/{id}/mark-unread", post(mark_thread_unread))
        .route("/inbox/threads/{id}/state", patch(thread_state))
        .route(
            "/inbox/threads/{id}/labels",
            get(list_thread_labels).post(add_thread_label),
        )
        .route(
            "/inbox/threads/{id}/labels/{label}",
            delete(remove_thread_label),
        )
}

async fn list_threads(
    State(state): State<SharedState>,
    user: CurrentUser,
    Query(params): Query<HashMap<String, String>>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    let (page, limit, offset) = paginate(&params);
    // `since` is an exclusive lower bound on thread activity. Timestamps are
    // millisecond ISO-8601 strings, so they order lexicographically too.
    let since = match params
        .get("since")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            chrono::DateTime::parse_from_rfc3339(raw)
                .map_err(|_| AppError::bad_request("since must be an RFC 3339 timestamp"))?;
            Some(raw.to_string())
        }
        None => None,
    };
    let assigned = assigned_inbox_emails(&state, &user).await?;

    if !user.is_admin() && assigned.is_empty() {
        return Ok(Json(json!({
            "data": [], "total": 0, "page": page, "limit": limit, "pages": 0,
            "cursor": since, "hasMore": false,
        })));
    }

    let view = match params.get("view").map(String::as_str) {
        Some("archived") => "archived",
        Some("starred") => "starred",
        Some("unread") => "unread",
        Some("junk") => "junk",
        _ => {
            if params.get("unread").map(String::as_str) == Some("1") {
                "unread"
            } else {
                "inbox"
            }
        }
    };

    let mut conditions: Vec<String> = Vec::new();
    let mut values: Vec<String> = Vec::new();

    // Junk is a place, not a blocked state: it is hidden from the normal views
    // and reachable with `view=junk` or an explicit label.
    const NOT_JUNK: &str = "m.thread_id NOT IN (SELECT thread_id FROM labels WHERE label = 'junk')";
    conditions.push(match view {
        "junk" => "m.thread_id IN (SELECT thread_id FROM labels WHERE label = 'junk')".to_string(),
        "archived" => format!(
            "m.thread_id IN (SELECT thread_id FROM thread_state WHERE is_archived = 1) AND {NOT_JUNK}"
        ),
        "starred" => format!(
            "m.thread_id IN (SELECT thread_id FROM thread_state WHERE is_starred = 1) AND {NOT_JUNK}"
        ),
        _ => format!(
            "m.thread_id NOT IN (SELECT thread_id FROM thread_state WHERE is_archived = 1) AND {NOT_JUNK}"
        ),
    });

    if let Some(label) = params
        .get("label")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        conditions
            .push("m.thread_id IN (SELECT thread_id FROM labels WHERE label = ?)".to_string());
        values.push(label.to_string());
    }

    if let Some(inbox) = params.get("inbox") {
        if !user.is_admin() && !assigned.iter().any(|a| a == inbox) {
            // Same answer as an empty inbox: do not confirm that the address exists.
            return Ok(Json(json!({
                "data": [], "total": 0, "page": page, "limit": limit, "pages": 0,
                "cursor": since, "hasMore": false,
            })));
        }
        conditions.push("m.inbox_address = ?".to_string());
        values.push(inbox.clone());
    } else if !user.is_admin() {
        let placeholders = assigned.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        conditions.push(format!("m.inbox_address IN ({})", placeholders));
        values.extend(assigned.iter().cloned());
    }

    if let Some(search) = params.get("search") {
        conditions.push(
            "(m.subject LIKE ? OR m.counterparty_email LIKE ? OR m.counterparty_name LIKE ? OR m.body_text LIKE ?)"
                .to_string(),
        );
        let like = format!("%{}%", search);
        values.push(like.clone());
        values.push(like.clone());
        values.push(like.clone());
        values.push(like);
    }

    let where_clause = format!("WHERE {}", conditions.join(" AND "));
    let mut having: Vec<&str> = Vec::new();
    if view == "unread" {
        having.push("unread_count > 0");
    }
    if since.is_some() {
        // Aggregate, not the alias: the count query groups into its own CTE.
        having.push("MAX(m.timestamp) > ?");
    }
    let having_clause = if having.is_empty() {
        String::new()
    } else {
        format!("HAVING {}", having.join(" AND "))
    };
    if let Some(cursor_from) = &since {
        // Positional: HAVING binds come after every WHERE bind.
        values.push(cursor_from.clone());
    }

    // Newest-first for browsing. With `since`, oldest-first so the returned
    // cursor walks forward through a backlog instead of jumping to the newest
    // thread and skipping everything behind it.
    let direction = if since.is_some() { "ASC" } else { "DESC" };

    let sql = format!(
        "{} {} GROUP BY m.thread_id {} ORDER BY last_message_at {} LIMIT ? OFFSET ?",
        thread_list_sql(),
        where_clause,
        having_clause,
        direction
    );
    let mut query = sqlx::query_as::<_, ThreadListRow>(&sql);
    for value in &values {
        query = query.bind(value);
    }
    let rows = query.bind(limit).bind(offset).fetch_all(&state.db).await?;

    let count_sql = thread_count_sql()
        .replace("{where}", &where_clause)
        .replace("{having}", &having_clause);
    let mut count_query = sqlx::query_scalar::<_, i64>(&count_sql);
    for value in &values {
        count_query = count_query.bind(value);
    }
    let total = count_query.fetch_one(&state.db).await?;

    // The cursor is the newest activity in this page (rows are ordered forward
    // when `since` is set), or the caller's own `since` when nothing is new.
    let cursor = rows
        .iter()
        .map(|r| r.last_message_at.clone())
        .max()
        .or_else(|| since.clone());
    let has_more = offset + (rows.len() as i64) < total;

    Ok(Json(json!({
        "data": rows.into_iter().map(thread_json).collect::<Vec<_>>(),
        "total": total,
        "page": page,
        "limit": limit,
        "pages": (total + limit - 1) / limit,
        "cursor": cursor,
        "hasMore": has_more,
    })))
}

async fn thread_counts(
    State(state): State<SharedState>,
    user: CurrentUser,
    Query(params): Query<HashMap<String, String>>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    let since = match params
        .get("since")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            chrono::DateTime::parse_from_rfc3339(raw)
                .map_err(|_| AppError::bad_request("since must be an RFC 3339 timestamp"))?;
            Some(raw.to_string())
        }
        None => None,
    };
    let assigned = assigned_inbox_emails(&state, &user).await?;
    if !user.is_admin() && assigned.is_empty() {
        return Ok(Json(
            json!({ "unread": 0, "starred": 0, "junk": 0, "perInbox": {}, "newSince": 0, "since": since }),
        ));
    }

    let mut sql = String::from(
        "SELECT inbox_address, COUNT(DISTINCT thread_id) AS n FROM inbox_emails WHERE is_read = 0 \
         AND thread_id NOT IN (SELECT thread_id FROM labels WHERE label = 'junk') ",
    );
    if !user.is_admin() {
        let placeholders = assigned.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        sql.push_str(&format!("AND inbox_address IN ({})", placeholders));
    }
    sql.push_str(" GROUP BY inbox_address");
    let mut query = sqlx::query_as::<_, (String, i64)>(&sql);
    for email in &assigned {
        query = query.bind(email);
    }
    let per_inbox = query.fetch_all(&state.db).await?;

    let unread: i64 = per_inbox.iter().map(|(_, n)| n).sum();
    let starred: i64 = if user.is_admin() {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM thread_state WHERE is_starred = 1 \
             AND thread_id NOT IN (SELECT thread_id FROM labels WHERE label = 'junk')",
        )
        .fetch_one(&state.db)
        .await?
    } else {
        let placeholders = assigned.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT COUNT(*) FROM thread_state WHERE is_starred = 1 AND thread_id NOT IN (SELECT thread_id FROM labels WHERE label = 'junk') AND thread_id IN (SELECT thread_id FROM inbox_emails WHERE inbox_address IN ({}))",
            placeholders
        );
        let mut q = sqlx::query_scalar::<_, i64>(&sql);
        for email in &assigned {
            q = q.bind(email);
        }
        q.fetch_one(&state.db).await?
    };

    let mut junk_sql = String::from(
        "SELECT COUNT(DISTINCT thread_id) FROM inbox_emails \
         WHERE thread_id IN (SELECT thread_id FROM labels WHERE label = 'junk')",
    );
    if !user.is_admin() {
        let placeholders = assigned.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        junk_sql.push_str(&format!(" AND inbox_address IN ({})", placeholders));
    }
    let mut junk_query = sqlx::query_scalar::<_, i64>(&junk_sql);
    for email in &assigned {
        junk_query = junk_query.bind(email);
    }
    let junk = junk_query.fetch_one(&state.db).await?;

    let per_inbox: Map<String, Value> = per_inbox
        .into_iter()
        .map(|(address, n)| (address, json!(n)))
        .collect();

    // "Did anything arrive after X?" in one small request.
    let new_since: i64 = match &since {
        Some(cursor) => {
            let mut sql = String::from(
                "SELECT COUNT(DISTINCT thread_id) FROM inbox_emails WHERE received_at > ? \
                 AND thread_id NOT IN (SELECT thread_id FROM labels WHERE label = 'junk')",
            );
            if !user.is_admin() {
                let placeholders = assigned.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                sql.push_str(&format!(" AND inbox_address IN ({})", placeholders));
            }
            let mut q = sqlx::query_scalar::<_, i64>(&sql).bind(cursor);
            for email in &assigned {
                q = q.bind(email);
            }
            q.fetch_one(&state.db).await?
        }
        None => 0,
    };

    Ok(Json(json!({
        "unread": unread,
        "starred": starred,
        "junk": junk,
        "perInbox": per_inbox,
        "newSince": new_since,
        "since": since,
    })))
}

async fn can_access_thread(
    state: &SharedState,
    user: &CurrentUser,
    thread_id: &str,
) -> AppResult<bool> {
    if user.is_admin() {
        return Ok(true);
    }
    // Old installs could resolve a References header across mailboxes. Never
    // expose a whole legacy thread on the strength of one accessible message.
    let allowed: i64 = sqlx::query_scalar(
        "WITH addresses AS (
            SELECT inbox_address AS address FROM inbox_emails WHERE thread_id=?
            UNION SELECT from_address FROM sent_inbox_emails WHERE thread_id=?
         )
         SELECT count(*)>0 AND count(*)=count(i.email)
         FROM addresses a LEFT JOIN (
            SELECT i.email FROM inboxes i JOIN inbox_members im ON i.id=im.inbox_id WHERE im.user_id=? AND (?4 IS NULL OR i.id=?4)
         ) i ON a.address=i.email",
    ).bind(thread_id).bind(thread_id).bind(&user.id).bind(user.mcp_inbox()).fetch_one(&state.db).await?;
    Ok(allowed != 0)
}

async fn thread_detail(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    if !can_access_thread(&state, &user, &id).await? {
        return Err(AppError::forbidden("You do not have access to this thread"));
    }

    let inbound = sqlx::query_as::<_, InboxEmail>(
        "SELECT * FROM inbox_emails WHERE thread_id = ? ORDER BY received_at ASC",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;
    let outbound = sqlx::query_as::<_, SentEmail>(
        "SELECT * FROM sent_inbox_emails WHERE thread_id = ? ORDER BY sent_at ASC",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;

    // Attachments belong to inbound messages; group them by message id.
    let attachment_rows = sqlx::query_as::<_, (String, String, String, String, i64)>(
        "SELECT id, email_id, filename, content_type, size FROM attachments \
         WHERE email_id IN (SELECT id FROM inbox_emails WHERE thread_id = ?)",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;
    let mut attachments_by_email: HashMap<String, Vec<Value>> = HashMap::new();
    for (att_id, email_id, filename, content_type, size) in attachment_rows {
        attachments_by_email
            .entry(email_id)
            .or_default()
            .push(json!({
                "id": att_id,
                "filename": filename,
                "content_type": content_type,
                "size": size,
            }));
    }

    let person = match inbound.first() {
        Some(first) => {
            sqlx::query_as::<_, Person>("SELECT * FROM people WHERE id = ? LIMIT 1")
                .bind(&first.person_id)
                .fetch_optional(&state.db)
                .await?
        }
        None => None,
    };
    let person_email = person
        .as_ref()
        .map(|p| p.email.clone())
        .or_else(|| outbound.first().map(|e| e.to_address.clone()));
    let person_name = person.as_ref().and_then(|p| p.name.clone());
    let person_id = person
        .as_ref()
        .map(|p| p.id.clone())
        .or_else(|| outbound.first().and_then(|e| e.person_id.clone()));
    let inbox_address = inbound
        .first()
        .map(|e| e.inbox_address.clone())
        .or_else(|| outbound.first().map(|e| e.from_address.clone()));

    let (unread_count, total_count) = match &person_id {
        Some(pid) => {
            sqlx::query_as::<_, (i64, i64)>(
                "SELECT COALESCE(SUM(CASE WHEN is_read = 0 THEN 1 ELSE 0 END), 0), COUNT(*) \
             FROM inbox_emails WHERE person_id = ?",
            )
            .bind(pid)
            .fetch_one(&state.db)
            .await?
        }
        None => (0, 0),
    };

    // ── Trust labels ────────────────────────────────────────────────────────
    // A thread belongs to one inbox, so one declaration set covers it. These
    // are labels: nothing below changes delivery.
    let thread_inbox = inbound
        .first()
        .map(|e| e.inbox_address.clone())
        .or_else(|| outbound.first().map(|e| e.from_address.clone()));
    let local_domains: Vec<String> = sqlx::query_scalar("SELECT name FROM domains")
        .fetch_all(&state.db)
        .await?;
    let mut trusted: Vec<TrustedSender> = Vec::new();
    if let Some(address) = thread_inbox.as_deref() {
        let rows = sqlx::query_as::<_, (String, String, i64)>(
            "SELECT ts.sender, ts.scope, ts.include_subdomains \
             FROM trusted_senders ts JOIN inboxes i ON i.id = ts.inbox_id \
             WHERE i.email = ?",
        )
        .bind(address)
        .fetch_all(&state.db)
        .await?;
        trusted = rows
            .into_iter()
            .map(|(sender, scope, include_subdomains)| TrustedSender {
                sender,
                scope,
                include_subdomains: include_subdomains == 1,
            })
            .collect();
    }

    // References can join replies from different authors. A thread's first
    // contact is not necessarily the sender of the message being answered.
    let authors: HashMap<String, (String,bool)> = sqlx::query_as::<_,(String,String,bool)>(
        "SELECT DISTINCT p.id,p.email,EXISTS(
           SELECT 1 FROM sent_inbox_emails se
           WHERE se.from_address=p.inbox_address AND lower(se.to_address)=p.email)
         FROM inbox_emails ie JOIN people p ON ie.person_id=p.id AND ie.inbox_address=p.inbox_address
         WHERE ie.thread_id=?"
    ).bind(&id).fetch_all(&state.db).await?.into_iter()
        .map(|(id,email,known)| (id,(email,known))).collect();
    let mut messages: Vec<(String, Value)> = Vec::new();
    for email in &inbound {
        let (sender, corresponded) = authors
            .get(&email.person_id)
            .map(|(address, known)| (address.as_str(), *known))
            .unwrap_or(("", false));
        let label = trust::label(
            sender,
            &trusted,
            &local_domains,
            email.dmarc.as_deref(),
            email.spam_score,
            corresponded,
        );
        messages.push((
            email.received_at.clone(),
            json!({
                "id": email.id,
                "direction": "inbound",
                "person_id": email.person_id,
                "from": sender,
                "to": email.inbox_address,
                "inbox_address": email.inbox_address,
                "thread_id": email.thread_id,
                "subject": email.subject,
                "body_html": email.body_html,
                "body_text": email.body_text,
                "body_r2_key": email.body_r2_key,
                "message_id": email.message_id,
                "in_reply_to": email.in_reply_to,
                "references": email.references,
                "spf": email.spf,
                "dkim": email.dkim,
                "dmarc": email.dmarc,
                "spam_score": email.spam_score,
                "trust": label.as_str(),
                "trust_reason": label.reason(),
                "is_read": email.is_read,
                "timestamp": email.received_at,
                "attachments": attachments_by_email.get(&email.id).cloned().unwrap_or_default(),
            }),
        ));
    }
    for email in &outbound {
        messages.push((
            email.sent_at.clone(),
            json!({
                "id": email.id,
                "direction": "outbound",
                "person_id": email.person_id,
                "from": email.from_address,
                "to": email.to_address,
                "inbox_address": email.from_address,
                "thread_id": email.thread_id,
                "subject": email.subject,
                "body_html": email.body_html,
                "body_text": email.body_text,
                "body_r2_key": Value::Null,
                "message_id": email.message_id,
                "in_reply_to": email.in_reply_to,
                "references": email.references,
                "is_read": 1,
                "status": email.status,
                "timestamp": email.sent_at,
                "attachments": [],
            }),
        ));
    }
    messages.sort_by(|a, b| a.0.cmp(&b.0));
    let thread: Vec<Value> = messages.into_iter().map(|(_, v)| v).collect();
    let total = thread.len() as i64;

    let state_row = sqlx::query_as::<_, (i64, i64)>(
        "SELECT is_starred, is_archived FROM thread_state WHERE thread_id = ? LIMIT 1",
    )
    .bind(&id)
    .fetch_optional(&state.db)
    .await?;
    let (is_starred, is_archived) = state_row.unwrap_or((0, 0));

    let labels: Vec<String> =
        sqlx::query_scalar("SELECT label FROM labels WHERE thread_id = ? ORDER BY label")
            .bind(&id)
            .fetch_all(&state.db)
            .await?;

    Ok(Json(json!({
        "id": id,
        "thread_id": id,
        "labels": labels,
        "person": {
            "id": person_id,
            "email": person_email,
            "name": person_name,
            "inbox_address": inbox_address,
            "unread_count": unread_count,
            "total_count": total_count,
            "last_email_at": thread.last().and_then(|m| m.get("timestamp").cloned()),
        },
        "thread": thread,
        "messages": thread,
        "attachments": attachments_by_email.values().flatten().cloned().collect::<Vec<Value>>(),
        "is_starred": is_starred == 1,
        "is_archived": is_archived == 1,
        "total": total,
        "page": 1,
        "limit": total.max(1),
        "pages": 1,
    })))
}

async fn mark_thread_read(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    if !can_access_thread(&state, &user, &id).await? {
        return Err(AppError::forbidden("You do not have access to this thread"));
    }
    sqlx::query("UPDATE inbox_emails SET is_read = 1 WHERE thread_id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

async fn mark_thread_unread(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    if !can_access_thread(&state, &user, &id).await? {
        return Err(AppError::forbidden("You do not have access to this thread"));
    }
    sqlx::query(
        "UPDATE inbox_emails SET is_read = 0 WHERE id = (SELECT id FROM inbox_emails WHERE thread_id = ? ORDER BY received_at DESC LIMIT 1)",
    )
    .bind(&id)
    .execute(&state.db)
    .await?;
    Ok(Json(json!({ "ok": true })))
}

/// Labels are workflow state. They are stored lowercase slugs so a client can
/// filter on them without guessing at casing.
fn normalize_label(raw: &str) -> AppResult<String> {
    let label = raw.trim().to_ascii_lowercase();
    let valid = !label.is_empty()
        && label.len() <= 40
        && label
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !valid {
        return Err(AppError::bad_request(
            "label must be 1-40 characters of a-z, 0-9, '.', '_' or '-'",
        ));
    }
    Ok(label)
}

#[derive(Debug, Deserialize)]
struct LabelInput {
    label: String,
}

async fn list_thread_labels(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    if !can_access_thread(&state, &user, &id).await? {
        return Err(AppError::forbidden("You do not have access to this thread"));
    }
    let labels: Vec<String> =
        sqlx::query_scalar("SELECT label FROM labels WHERE thread_id = ? ORDER BY label")
            .bind(&id)
            .fetch_all(&state.db)
            .await?;
    Ok(Json(json!({ "data": labels })))
}

async fn add_thread_label(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Json(input): Json<LabelInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    user.require_access("inbox")?;
    if !can_access_thread(&state, &user, &id).await? {
        return Err(AppError::forbidden("You do not have access to this thread"));
    }
    let label = normalize_label(&input.label)?;
    sqlx::query(
        "INSERT OR IGNORE INTO labels (id, thread_id, label, created_at) VALUES (?, ?, ?, ?)",
    )
    .bind(new_id())
    .bind(&id)
    .bind(&label)
    .bind(now_iso())
    .execute(&state.db)
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "ok": true, "label": label })),
    ))
}

async fn remove_thread_label(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path((id, label)): Path<(String, String)>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    if !can_access_thread(&state, &user, &id).await? {
        return Err(AppError::forbidden("You do not have access to this thread"));
    }
    let label = normalize_label(&label)?;
    sqlx::query("DELETE FROM labels WHERE thread_id = ? AND label = ?")
        .bind(&id)
        .bind(&label)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "ok": true, "label": label })))
}

#[derive(Debug, Deserialize)]
struct ThreadStateInput {
    #[serde(rename = "isStarred", default)]
    is_starred: Option<bool>,
    #[serde(rename = "isArchived", default)]
    is_archived: Option<bool>,
}

async fn thread_state(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Json(input): Json<ThreadStateInput>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    if !can_access_thread(&state, &user, &id).await? {
        return Err(AppError::forbidden("You do not have access to this thread"));
    }
    let now = now_iso();
    sqlx::query(
        "INSERT INTO thread_state (thread_id, is_starred, is_archived, updated_at) VALUES (?, 0, 0, ?)
         ON CONFLICT(thread_id) DO NOTHING",
    )
    .bind(&id)
    .bind(&now)
    .execute(&state.db)
    .await?;
    if let Some(starred) = input.is_starred {
        sqlx::query("UPDATE thread_state SET is_starred = ?, updated_at = ? WHERE thread_id = ?")
            .bind(if starred { 1 } else { 0 })
            .bind(&now)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    if let Some(archived) = input.is_archived {
        sqlx::query("UPDATE thread_state SET is_archived = ?, updated_at = ? WHERE thread_id = ?")
            .bind(if archived { 1 } else { 0 })
            .bind(&now)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    Ok(Json(json!({ "ok": true })))
}

// ── People ───────────────────────────────────────────────────────────────────

fn people_routes() -> Router<SharedState> {
    Router::new()
        .route("/inbox/people", get(list_people))
        .route("/inbox/people/import", post(import_people))
        .route("/inbox/people/{id}", get(person_detail))
        .route("/inbox/people/{id}/thread", get(person_thread))
        .route("/inbox/people/{id}/mark-read", post(person_mark_read))
}

async fn list_people(
    State(state): State<SharedState>,
    user: CurrentUser,
    Query(params): Query<HashMap<String, String>>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    let (page, limit, offset) = paginate(&params);
    let assigned = assigned_inbox_emails(&state, &user).await?;
    if !user.is_admin() && assigned.is_empty() {
        return Ok(Json(
            json!({ "data": [], "total": 0, "page": page, "limit": limit, "pages": 0 }),
        ));
    }

    let mut conditions: Vec<String> = Vec::new();
    let mut values: Vec<String> = Vec::new();
    if !user.is_admin() {
        let placeholders = assigned.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        conditions.push(format!("p.inbox_address IN ({})", placeholders));
        values.extend(assigned.iter().cloned());
    }
    if let Some(search) = params.get("search") {
        conditions.push("(p.email LIKE ? OR p.name LIKE ?)".to_string());
        let like = format!("%{}%", search);
        values.push(like.clone());
        values.push(like);
    }
    let where_clause = if conditions.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conditions.join(" AND "))
    };

    let sql = format!(
        "SELECT p.id, p.email, p.name, p.inbox_address, p.created_at,
                COUNT(ie.id) AS email_count, MAX(ie.received_at) AS last_email_at
         FROM people p LEFT JOIN inbox_emails ie ON ie.person_id = p.id {} GROUP BY p.id ORDER BY last_email_at DESC LIMIT ? OFFSET ?",
        where_clause
    );
    let mut query = sqlx::query_as::<
        _,
        (
            String,
            String,
            Option<String>,
            Option<String>,
            String,
            i64,
            Option<String>,
        ),
    >(&sql);
    for value in &values {
        query = query.bind(value);
    }
    let rows = query.bind(limit).bind(offset).fetch_all(&state.db).await?;

    let count_sql = format!(
        "SELECT COUNT(*) FROM (SELECT p.id FROM people p {} GROUP BY p.id)",
        where_clause
    );
    let mut count_query = sqlx::query_scalar::<_, i64>(&count_sql);
    for value in &values {
        count_query = count_query.bind(value);
    }
    let total = count_query.fetch_one(&state.db).await?;

    let data: Vec<Value> = rows
        .into_iter()
        .map(|(id, email, name, inbox_address, created_at, email_count, last_email_at)| {
            json!({
                "id": id, "email": email, "name": name, "inbox_address": inbox_address,
                "created_at": created_at, "email_count": email_count, "last_email_at": last_email_at,
            })
        })
        .collect();

    Ok(Json(json!({
        "data": data, "total": total, "page": page, "limit": limit,
        "pages": (total + limit - 1) / limit,
    })))
}

/// A non-admin may only see people whose mail arrived on one of their inboxes.
async fn can_access_person(
    state: &SharedState,
    user: &CurrentUser,
    inbox_address: Option<&str>,
) -> AppResult<bool> {
    if user.is_admin() {
        return Ok(true);
    }
    let assigned = assigned_inbox_emails(state, user).await?;
    Ok(inbox_address
        .map(|addr| assigned.iter().any(|a| a == addr))
        .unwrap_or(false))
}

async fn person_detail(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    let person = sqlx::query_as::<_, Person>("SELECT * FROM people WHERE id = ? LIMIT 1")
        .bind(&id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Person not found"))?;
    if !can_access_person(&state, &user, person.inbox_address.as_deref()).await? {
        return Err(AppError::not_found("Person not found"));
    }

    let threads = sqlx::query_as::<_, (String, String, String)>(
        "SELECT thread_id, subject, received_at FROM inbox_emails WHERE person_id = ? ORDER BY received_at DESC",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;

    let threads: Vec<Value> = threads
        .into_iter()
        .map(|(thread_id, subject, received_at)| {
            json!({ "thread_id": thread_id, "subject": subject, "last_message_at": received_at })
        })
        .collect();

    Ok(Json(json!({
        "id": person.id,
        "email": person.email,
        "name": person.name,
        "inbox_address": person.inbox_address,
        "created_at": person.created_at,
        "threads": threads,
    })))
}

async fn person_thread(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    let person = sqlx::query_as::<_, Person>("SELECT * FROM people WHERE id = ? LIMIT 1")
        .bind(&id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Person not found"))?;
    if !can_access_person(&state, &user, person.inbox_address.as_deref()).await? {
        return Err(AppError::not_found("Person not found"));
    }

    let emails = sqlx::query_as::<_, InboxEmail>(
        "SELECT * FROM inbox_emails WHERE person_id = ? ORDER BY received_at ASC",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;

    let attachments = sqlx::query_as::<_, (String, String, String, String, i64)>(
        "SELECT id, email_id, filename, content_type, size FROM attachments \
         WHERE email_id IN (SELECT id FROM inbox_emails WHERE person_id = ?)",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;
    let mut by_email: HashMap<String, Vec<Value>> = HashMap::new();
    for (att_id, email_id, filename, content_type, size) in attachments {
        by_email.entry(email_id).or_default().push(json!({
            "id": att_id,
            "filename": filename,
            "content_type": content_type,
            "size": size,
        }));
    }

    let outbound = sqlx::query_as::<_, SentEmail>(
        "SELECT * FROM sent_inbox_emails WHERE person_id = ? ORDER BY sent_at ASC",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;

    let mut messages: Vec<(String, Value)> = Vec::new();
    for e in emails {
        messages.push((
            e.received_at.clone(),
            json!({
                "id": e.id,
                "direction": "inbound",
                "person_id": e.person_id,
                "from": person.email,
                "to": e.inbox_address,
                "inbox_address": e.inbox_address,
                "thread_id": e.thread_id,
                "subject": e.subject,
                "body_html": e.body_html,
                "body_text": e.body_text,
                "body_r2_key": e.body_r2_key,
                "message_id": e.message_id,
                "in_reply_to": e.in_reply_to,
                "references": e.references,
                "spf": e.spf,
                "dkim": e.dkim,
                "dmarc": e.dmarc,
                "spam_score": e.spam_score,
                "is_read": e.is_read,
                "timestamp": e.received_at,
                "attachments": by_email.get(&e.id).cloned().unwrap_or_default(),
            }),
        ));
    }
    for e in outbound {
        messages.push((
            e.sent_at.clone(),
            json!({
                "id": e.id,
                "direction": "outbound",
                "person_id": e.person_id,
                "from": e.from_address,
                "to": e.to_address,
                "inbox_address": e.from_address,
                "thread_id": e.thread_id,
                "subject": e.subject,
                "body_html": e.body_html,
                "body_text": e.body_text,
                "body_r2_key": Value::Null,
                "message_id": e.message_id,
                "in_reply_to": e.in_reply_to,
                "references": e.references,
                "is_read": 1,
                "status": e.status,
                "timestamp": e.sent_at,
                "attachments": [],
            }),
        ));
    }
    messages.sort_by(|a, b| a.0.cmp(&b.0));
    let thread: Vec<Value> = messages.into_iter().map(|(_, v)| v).collect();
    let total = thread.len() as i64;

    let (unread_count, total_count): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(CASE WHEN is_read = 0 THEN 1 ELSE 0 END), 0), COUNT(*) \
         FROM inbox_emails WHERE person_id = ?",
    )
    .bind(&id)
    .fetch_one(&state.db)
    .await?;

    Ok(Json(json!({
        "person": {
            "id": person.id,
            "email": person.email,
            "name": person.name,
            "inbox_address": person.inbox_address,
            "unread_count": unread_count,
            "total_count": total_count,
            "last_email_at": thread.last().and_then(|m| m.get("timestamp").cloned()),
        },
        "thread": thread,
        "messages": thread,
        "attachments": by_email.values().flatten().cloned().collect::<Vec<Value>>(),
        "total": total,
        "page": 1,
        "limit": total.max(1),
        "pages": 1,
    })))
}

async fn person_mark_read(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    let person = sqlx::query_as::<_, Person>("SELECT * FROM people WHERE id = ? LIMIT 1")
        .bind(&id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Person not found"))?;
    if !can_access_person(&state, &user, person.inbox_address.as_deref()).await? {
        return Err(AppError::not_found("Person not found"));
    }
    sqlx::query("UPDATE inbox_emails SET is_read = 1 WHERE person_id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

// ── Attachments ──────────────────────────────────────────────────────────────

async fn download_attachment(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Response> {
    user.require_access("inbox")?;
    let row = sqlx::query_as::<_, (String, String, String, String)>(
        "SELECT a.filename, a.content_type, a.r2_key, ie.inbox_address
         FROM attachments a JOIN inbox_emails ie ON ie.id = a.email_id
         WHERE a.id = ? LIMIT 1",
    )
    .bind(&id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("Attachment not found"))?;
    let (filename, content_type, r2_key, inbox_address) = row;

    if !user.is_admin() {
        let assigned = assigned_inbox_emails(&state, &user).await?;
        if !assigned.iter().any(|a| a == &inbox_address) {
            return Err(AppError::not_found("Attachment not found"));
        }
    }

    // `r2_key` is generated by this service, but it still gets validated so a
    // corrupted or hand-edited row cannot read outside the data directory.
    let Some(rel) = crate::routes::safe_relative(&r2_key) else {
        return Err(AppError::internal(
            "read_attachment",
            "invalid_storage_key",
            "Invalid attachment key",
        ));
    };
    let path = std::path::Path::new(&state.cfg.data_dir).join(rel);
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| AppError::not_found("Attachment file is missing"))?;

    Ok((
        [
            // The sender chose the type, so it is echoed only if it is a plain
            // `type/subtype`; parameters are stripped and anything malformed
            // falls back to octet-stream. A caller that wants to handle the
            // file (an agent's PDF or image tooling) needs the real type.
            (header::CONTENT_TYPE, attachment_media_type(&content_type)),
            // Always a download, in every case, including `text/html` and
            // `image/svg+xml`: nothing sender-controlled renders as a document
            // on this origin.
            (header::CONTENT_DISPOSITION, content_disposition(&filename)),
            (header::CACHE_CONTROL, "private, max-age=3600".to_string()),
            (
                HeaderName::from_static("x-content-type-options"),
                "nosniff".to_string(),
            ),
            (
                HeaderName::from_static("content-security-policy"),
                "default-src 'none'; sandbox".to_string(),
            ),
        ],
        bytes,
    )
        .into_response())
}

/// The sender-declared media type, reduced to `type/subtype`.
///
/// A message can declare anything, including a value that is not a media type
/// at all, so the essence is validated against the RFC 9110 token grammar and
/// anything else becomes `application/octet-stream`.
fn attachment_media_type(raw: &str) -> String {
    let essence = raw.split(';').next().unwrap_or("").trim();
    let Some((kind, subtype)) = essence.split_once('/') else {
        return "application/octet-stream".to_string();
    };
    let valid = !kind.is_empty()
        && !subtype.is_empty()
        && essence.len() <= 200
        && kind.bytes().all(is_mime_token_byte)
        && subtype.bytes().all(is_mime_token_byte);
    if valid {
        essence.to_ascii_lowercase()
    } else {
        "application/octet-stream".to_string()
    }
}

/// `attachment; filename="…"; filename*=UTF-8''…`
///
/// The quoted form keeps ordinary names (spaces, dots) readable; the RFC 5987
/// form carries the real bytes for everything else, so a Unicode filename
/// survives a round trip instead of turning into underscores.
fn content_disposition(filename: &str) -> String {
    let ascii: String = filename
        .chars()
        .map(|c| {
            if c.is_ascii() && !c.is_ascii_control() && c != '"' && c != '\\' && c != '/' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let ascii = ascii.trim();
    let ascii = if ascii.is_empty() {
        "attachment"
    } else {
        ascii
    };
    let mut encoded = String::with_capacity(filename.len());
    for byte in filename.bytes() {
        if is_mime_token_byte(byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

/// RFC 9110 `tchar`, used for both media types and RFC 5987 attr-char.
fn is_mime_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#'
                | b'$'
                | b'&'
                | b'\''
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

// ── People import ────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct ImportPeopleInput {
    #[serde(default)]
    people: Vec<ImportPerson>,
    /// Alternative shape: raw CSV text with `email,name` columns.
    #[serde(default)]
    csv: Option<String>,
    #[serde(default)]
    inbox_address: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ImportPerson {
    email: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    inbox_address: Option<String>,
}

async fn import_people(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<ImportPeopleInput>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;

    let mut entries: Vec<(String, Option<String>, Option<String>)> = input
        .people
        .into_iter()
        .map(|p| (p.email, p.name, p.inbox_address))
        .collect();

    if let Some(csv) = input.csv {
        for line in csv.lines() {
            let line = line.trim();
            if line.is_empty() || line.to_ascii_lowercase().starts_with("email,") {
                continue;
            }
            let mut parts = line.split(',');
            if let Some(email) = parts.next() {
                let email = email.trim();
                if email.is_empty() {
                    continue;
                }
                let name = parts
                    .next()
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty());
                entries.push((email.to_string(), name, None));
            }
        }
    }

    let assigned = assigned_inbox_emails(&state, &user).await?;
    let mut imported = 0i64;
    let mut skipped = 0i64;
    let mut errors: Vec<Value> = Vec::new();

    for (email, name, inbox) in entries {
        let email = email.trim().to_ascii_lowercase();
        if !is_email(&email) {
            errors.push(json!({ "email": email, "error": "invalid address" }));
            continue;
        }
        let inbox_address = inbox
            .or_else(|| input.inbox_address.clone())
            .or_else(|| assigned.first().cloned());
        if !user.is_admin() {
            match &inbox_address {
                Some(addr) if assigned.iter().any(|a| a == addr) => {}
                _ => {
                    errors.push(json!({ "email": email, "error": "no access to this inbox" }));
                    continue;
                }
            }
        }

        let existing: Option<String> =
            sqlx::query_scalar("SELECT id FROM people WHERE email = ? LIMIT 1")
                .bind(&email)
                .fetch_optional(&state.db)
                .await?;
        if existing.is_some() {
            skipped += 1;
            continue;
        }
        sqlx::query(
            "INSERT INTO people (id, email, name, inbox_address, created_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(&email)
        .bind(&name)
        .bind(&inbox_address)
        .bind(now_iso())
        .execute(&state.db)
        .await?;
        imported += 1;
    }

    Ok(Json(json!({
        "ok": true,
        "imported": imported,
        "skipped": skipped,
        "errors": errors,
    })))
}

// ── Compose ──────────────────────────────────────────────────────────────────

fn compose_routes() -> Router<SharedState> {
    Router::new().route("/inbox/compose", post(compose))
}

#[derive(Debug, Deserialize)]
struct ComposeInput {
    to: String,
    from: String,
    #[serde(rename = "fromName", default)]
    from_name: Option<String>,
    subject: String,
    #[serde(default)]
    html: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(rename = "inReplyTo", default)]
    in_reply_to: Option<String>,
    #[serde(default)]
    references: Option<String>,
    #[serde(rename = "personId", default)]
    person_id: Option<String>,
    #[serde(default)]
    attachments: Option<Vec<ComposeAttachment>>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
struct ComposeAttachment {
    filename: String,
    content: String,
    #[serde(rename = "type", default)]
    content_type: Option<String>,
}

async fn compose(
    State(state): State<SharedState>,
    user: CurrentUser,
    headers: header::HeaderMap,
    Json(input): Json<ComposeInput>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    let from = input.from.trim().to_ascii_lowercase();
    let to = input.to.trim().to_ascii_lowercase();
    if !is_email(&from) || !is_email(&to) {
        return Err(AppError::bad_request(
            "from and to must be valid email addresses",
        ));
    }
    if input.subject.trim().is_empty() {
        return Err(AppError::bad_request("subject is required"));
    }

    if !user.is_admin() {
        let assigned: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM inboxes i JOIN inbox_members im ON i.id = im.inbox_id WHERE im.user_id = ? AND i.email = ? AND (?3 IS NULL OR i.id=?3) LIMIT 1",
        )
        .bind(&user.id)
        .bind(&from)
        .bind(user.mcp_inbox())
        .fetch_optional(&state.db)
        .await?;
        if assigned.is_none() {
            return Err(AppError::forbidden(
                "You are not assigned to this sending mailbox",
            ));
        }
    }

    // Idempotency: a retried reply must not send twice. Reserve the key before
    // delivery so a concurrent duplicate is refused instead of racing us.
    let idempotency_key = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .filter(|k| !k.is_empty())
        // A member can have two agents retrying with the same key. A newline
        // keeps the internal namespace disjoint from valid HTTP header values.
        .map(|key| match user.mcp_inbox() {
            Some(id) => format!("mcp\n{id}\n{key}"),
            None => key.to_owned(),
        });
    if let Some(key) = idempotency_key.as_deref() {
        if let Some(cached) = cached_compose(&state, &user.id, key).await? {
            return Ok(Json(cached));
        }
        let reserved = sqlx::query(
            "INSERT OR IGNORE INTO compose_idempotency (user_id, key, status, body, created_at) VALUES (?, ?, 0, '', ?)",
        )
        .bind(&user.id)
        .bind(key)
        .bind(now_iso())
        .execute(&state.db)
        .await?;
        if reserved.rows_affected() == 0 {
            if let Some(cached) = cached_compose(&state, &user.id, key).await? {
                return Ok(Json(cached));
            }
            return Err(AppError::conflict(
                "A compose request with this Idempotency-Key is still in progress",
            ));
        }
    }

    let person_id = match input.person_id {
        Some(id) => id,
        None => upsert_person(&state.db, &to, &from, None).await?,
    };

    let thread_token = new_id();
    let synthetic_message_id = thread_message_id(&thread_token);
    let reply_to = build_reply_to_address(&from, &thread_token);

    let thread_id = resolve_thread_id(
        &state.db,
        input.in_reply_to.as_deref(),
        input.references.as_deref(),
        Some(&input.subject),
        &person_id,
        &from,
    )
    .await?;

    let display_name: Option<String> =
        sqlx::query_scalar("SELECT display_name FROM inboxes WHERE email = ? LIMIT 1")
            .bind(&from)
            .fetch_optional(&state.db)
            .await?;
    let from_name = input
        .from_name
        .filter(|n| !n.trim().is_empty())
        .or(display_name)
        .filter(|n| !n.trim().is_empty());

    let mut headers = Vec::new();
    if let Some(in_reply_to) = &input.in_reply_to {
        headers.push(("In-Reply-To".to_string(), in_reply_to.clone()));
    }
    if let Some(references) = &input.references {
        headers.push(("References".to_string(), references.clone()));
    }

    let attachments: Vec<OutboundAttachment> = input
        .attachments
        .unwrap_or_default()
        .into_iter()
        .map(|a| OutboundAttachment {
            filename: a.filename,
            content: a.content,
            content_type: a
                .content_type
                .unwrap_or_else(|| "application/octet-stream".into()),
            disposition: "attachment".into(),
        })
        .collect();

    let message = OutboundMessage {
        from_address: from.clone(),
        from_name,
        to: to.clone(),
        subject: input.subject.clone(),
        html: input.html.clone(),
        text: input.text.clone(),
        reply_to: Some(reply_to),
        headers,
        attachments,
    };

    let delivery = mailer::deliver(&state, &message).await;
    let id = new_id();
    let now = now_iso();
    let html_content = input.html.clone().or_else(|| {
        input
            .text
            .as_ref()
            .map(|t| format!("<p>{}</p>", t.replace('\n', "<br>")))
    });

    match delivery {
        Ok(delivery) => {
            sqlx::query(
                "INSERT INTO sent_inbox_emails (id, person_id, thread_id, in_reply_to, \"references\", message_id, thread_token, from_address, to_address, subject, body_text, body_html, status, cf_message_id, sent_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'sent', ?, ?)",
            )
            .bind(&id)
            .bind(&person_id)
            .bind(&thread_id)
            .bind(&input.in_reply_to)
            .bind(&input.references)
            .bind(&synthetic_message_id)
            .bind(&thread_token)
            .bind(&from)
            .bind(&to)
            .bind(&input.subject)
            .bind(&input.text)
            .bind(&html_content)
            .bind(&delivery.id)
            .bind(&now)
            .execute(&state.db)
            .await?;
            let response =
                json!({ "ok": true, "id": id, "threadId": thread_id, "personId": person_id });
            remember_compose(&state, &user.id, idempotency_key.as_deref(), 200, &response).await?;
            Ok(Json(response))
        }
        Err(err) => {
            sqlx::query(
                "INSERT INTO sent_inbox_emails (id, person_id, thread_id, in_reply_to, \"references\", message_id, thread_token, from_address, to_address, subject, body_text, body_html, status, cf_message_id, sent_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'failed', NULL, ?)",
            )
            .bind(&id)
            .bind(&person_id)
            .bind(&thread_id)
            .bind(&input.in_reply_to)
            .bind(&input.references)
            .bind(&synthetic_message_id)
            .bind(&thread_token)
            .bind(&from)
            .bind(&to)
            .bind(&input.subject)
            .bind(&input.text)
            .bind(&html_content)
            .bind(&now)
            .execute(&state.db)
            .await?;
            // A failed delivery releases the key so the agent may retry.
            forget_compose(&state, &user.id, idempotency_key.as_deref()).await?;
            Ok(Json(
                json!({ "ok": false, "id": id, "threadId": thread_id, "personId": person_id, "error": err.message }),
            ))
        }
    }
}

/// Replays a stored compose response for the same `(user, Idempotency-Key)`.
/// An in-flight reservation is a conflict, not a cache hit.
async fn cached_compose(state: &SharedState, user_id: &str, key: &str) -> AppResult<Option<Value>> {
    let row = sqlx::query_as::<_, (i64, String)>(
        "SELECT status, body FROM compose_idempotency WHERE user_id = ? AND key = ? LIMIT 1",
    )
    .bind(user_id)
    .bind(key)
    .fetch_optional(&state.db)
    .await?;
    let Some((status, body)) = row else {
        return Ok(None);
    };
    if status == 0 {
        return Err(AppError::conflict(
            "A compose request with this Idempotency-Key is still in progress",
        ));
    }
    let mut value: Value =
        serde_json::from_str(&body).unwrap_or_else(|_| json!({ "ok": true, "cached": true }));
    if let Some(object) = value.as_object_mut() {
        object.insert("cached".to_string(), json!(true));
    }
    Ok(Some(value))
}

async fn remember_compose(
    state: &SharedState,
    user_id: &str,
    key: Option<&str>,
    status: i64,
    body: &Value,
) -> AppResult<()> {
    if let Some(key) = key {
        sqlx::query(
            "UPDATE compose_idempotency SET status = ?, body = ? WHERE user_id = ? AND key = ?",
        )
        .bind(status)
        .bind(body.to_string())
        .bind(user_id)
        .bind(key)
        .execute(&state.db)
        .await?;
    }
    Ok(())
}

async fn forget_compose(state: &SharedState, user_id: &str, key: Option<&str>) -> AppResult<()> {
    if let Some(key) = key {
        sqlx::query("DELETE FROM compose_idempotency WHERE user_id = ? AND key = ?")
            .bind(user_id)
            .bind(key)
            .execute(&state.db)
            .await?;
    }
    Ok(())
}

// ── Inbox templates ──────────────────────────────────────────────────────────

fn inbox_templates_routes() -> Router<SharedState> {
    Router::new()
        .route(
            "/inbox/templates",
            get(list_inbox_templates).post(create_inbox_template),
        )
        .route(
            "/inbox/templates/{id}",
            put(update_inbox_template).delete(delete_inbox_template),
        )
}

async fn list_inbox_templates(
    State(state): State<SharedState>,
    user: CurrentUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_access("inbox")?;
    let rows = sqlx::query_as::<_, (String, String, String, String, String)>(
        "SELECT id, slug, subject, body_html, updated_at FROM inbox_templates ORDER BY slug ASC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, slug, subject, body_html, updated_at)| {
                json!({ "id": id, "slug": slug, "subject": subject, "body_html": body_html, "updated_at": updated_at })
            })
            .collect(),
    ))
}

#[derive(Debug, Deserialize)]
struct InboxTemplateInput {
    slug: String,
    subject: String,
    #[serde(rename = "bodyHtml", default)]
    body_html: Option<String>,
}

async fn create_inbox_template(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<InboxTemplateInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    user.require_access("inbox")?;
    let id = new_id();
    let now = now_iso();
    sqlx::query(
        "INSERT INTO inbox_templates (id, slug, subject, body_html, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&input.slug)
    .bind(&input.subject)
    .bind(input.body_html.unwrap_or_default())
    .bind(&now)
    .bind(&now)
    .execute(&state.db)
    .await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

async fn update_inbox_template(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Json(input): Json<InboxTemplateInput>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    let result = sqlx::query(
        "UPDATE inbox_templates SET slug = ?, subject = ?, body_html = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&input.slug)
    .bind(&input.subject)
    .bind(input.body_html.unwrap_or_default())
    .bind(now_iso())
    .bind(&id)
    .execute(&state.db)
    .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("Template not found"));
    }
    Ok(Json(json!({ "ok": true })))
}

async fn delete_inbox_template(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    sqlx::query("DELETE FROM inbox_templates WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

// ── Sequences ────────────────────────────────────────────────────────────────

fn sequences_routes() -> Router<SharedState> {
    Router::new()
        .route(
            "/inbox/sequences",
            get(list_sequences).post(create_sequence),
        )
        .route(
            "/inbox/sequences/{id}",
            put(update_sequence).delete(delete_sequence),
        )
        .route("/inbox/sequences/{id}/enroll", post(enroll_sequence))
        .route(
            "/inbox/sequences/enrollments/{enrollment_id}",
            axum::routing::delete(cancel_enrollment),
        )
}

async fn list_sequences(
    State(state): State<SharedState>,
    user: CurrentUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_access("inbox")?;
    let rows = sqlx::query_as::<_, crate::models::Sequence>(
        "SELECT * FROM sequences ORDER BY created_at DESC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|s| {
                let steps: Value = serde_json::from_str(&s.steps).unwrap_or_else(|_| json!([]));
                json!({ "id": s.id, "name": s.name, "steps": steps, "created_at": s.created_at, "updated_at": s.updated_at })
            })
            .collect(),
    ))
}

#[derive(Debug, Deserialize)]
struct SequenceInput {
    name: String,
    #[serde(default)]
    steps: Option<Value>,
}

fn validate_steps(steps: &Value) -> AppResult<()> {
    let Some(items) = steps.as_array() else {
        return Err(AppError::bad_request("steps must be an array"));
    };
    for step in items {
        if step.get("subject").and_then(Value::as_str).is_none()
            && step.get("templateSlug").and_then(Value::as_str).is_none()
        {
            return Err(AppError::bad_request(
                "each step needs a subject or templateSlug",
            ));
        }
    }
    Ok(())
}

async fn create_sequence(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<SequenceInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    user.require_access("inbox")?;
    if input.name.trim().is_empty() {
        return Err(AppError::bad_request("name is required"));
    }
    let steps = input.steps.unwrap_or_else(|| json!([]));
    validate_steps(&steps)?;
    let id = new_id();
    let now = now_iso();
    let steps_json = serde_json::to_string(&steps)?;
    sqlx::query(
        "INSERT INTO sequences (id, name, steps, created_at, updated_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(input.name.trim())
    .bind(&steps_json)
    .bind(&now)
    .bind(&now)
    .execute(&state.db)
    .await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

async fn update_sequence(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Json(input): Json<SequenceInput>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    let steps = input.steps.unwrap_or_else(|| json!([]));
    validate_steps(&steps)?;
    let result =
        sqlx::query("UPDATE sequences SET name = ?, steps = ?, updated_at = ? WHERE id = ?")
            .bind(input.name.trim())
            .bind(serde_json::to_string(&steps)?)
            .bind(now_iso())
            .bind(&id)
            .execute(&state.db)
            .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("Sequence not found"));
    }
    Ok(Json(json!({ "ok": true })))
}

async fn delete_sequence(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    sqlx::query("DELETE FROM sequence_enrollments WHERE sequence_id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    sqlx::query("DELETE FROM sequences WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

#[derive(Debug, Deserialize)]
struct EnrollInput {
    #[serde(rename = "personId")]
    person_id: String,
    from: String,
    #[serde(default)]
    variables: Option<Map<String, Value>>,
}

async fn enroll_sequence(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Json(input): Json<EnrollInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    user.require_access("inbox")?;
    let sequence: Option<String> =
        sqlx::query_scalar("SELECT id FROM sequences WHERE id = ? LIMIT 1")
            .bind(&id)
            .fetch_optional(&state.db)
            .await?;
    if sequence.is_none() {
        return Err(AppError::not_found("Sequence not found"));
    }

    let enrollment_id = new_id();
    sqlx::query(
        "INSERT INTO sequence_enrollments (id, sequence_id, person_id, from_address, variables, current_step, status, enrolled_at, next_at) VALUES (?, ?, ?, ?, ?, 0, 'active', ?, ?)
         ON CONFLICT(sequence_id, person_id) DO NOTHING",
    )
    .bind(&enrollment_id)
    .bind(&id)
    .bind(&input.person_id)
    .bind(&input.from)
    .bind(serde_json::to_string(&input.variables.unwrap_or_default())?)
    .bind(now_iso())
    .bind(now_iso())
    .execute(&state.db)
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({ "ok": true, "enrollmentId": enrollment_id })),
    ))
}

async fn cancel_enrollment(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(enrollment_id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_access("inbox")?;
    sqlx::query("UPDATE sequence_enrollments SET status = 'cancelled' WHERE id = ?")
        .bind(&enrollment_id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

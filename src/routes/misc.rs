use std::collections::HashMap;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{hash_password_async, session_cookie, ApiKeyAuth, CurrentUser};
use crate::error::{AppError, AppResult};
use crate::models::{EmailLog, Webhook};
use crate::routes::paginate;
use crate::send::execute_send;
use crate::state::SharedState;
use crate::util::{is_email, json_string_array, new_id, now_iso};

pub fn routes() -> Router<SharedState> {
    Router::new()
        .merge(admin_routes())
        .merge(webhook_routes())
        .merge(test_email_routes())
        .merge(playground_routes())
        .merge(notification_routes())
        .merge(invite_routes())
        .merge(push_routes())
        .route("/cloudflare/status", get(cloudflare_status))
}

// ── Invites ──────────────────────────────────────────────────────────────────

fn invite_routes() -> Router<SharedState> {
    Router::new()
        .route("/admin/invites", get(list_invites).post(create_invite))
        .route("/invites/{token}", get(invite_details).post(accept_invite))
        .route("/invites/{token}/accept", post(accept_invite))
}

async fn list_invites(
    State(state): State<SharedState>,
    user: CurrentUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_admin()?;
    let rows = sqlx::query_as::<_, (String, String, String, String, i64, String)>(
        "SELECT id, email, user_type, access_types, used, expires_at FROM invites ORDER BY created_at DESC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, email, user_type, access_types, used, expires_at)| {
                json!({
                    "id": id, "email": email, "user_type": user_type,
                    "access_types": json_string_array(&access_types),
                    "used": used == 1, "expires_at": expires_at,
                })
            })
            .collect(),
    ))
}

#[derive(Debug, Deserialize)]
struct InviteInput {
    email: String,
    #[serde(rename = "userType", default)]
    user_type: Option<String>,
    #[serde(rename = "accessTypes", default)]
    access_types: Option<Vec<String>>,
}

async fn create_invite(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<InviteInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    user.require_admin()?;
    let email = input.email.trim().to_ascii_lowercase();
    if !is_email(&email) {
        return Err(AppError::bad_request("email must be valid"));
    }
    let user_type = input.user_type.unwrap_or_else(|| "member".into());
    if user_type != "admin" && user_type != "member" {
        return Err(AppError::bad_request(
            "userType must be 'admin' or 'member'",
        ));
    }
    let access_types = input.access_types.unwrap_or_else(|| vec!["inbox".into()]);

    let token = crate::util::random_hex(24);
    let id = new_id();
    let expires = (chrono::Utc::now() + chrono::Duration::days(7)).to_rfc3339();
    sqlx::query(
        "INSERT INTO invites (id, email, token_hash, created_by, user_type, access_types, expires_at, used, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, 0, ?)",
    )
    .bind(&id)
    .bind(&email)
    .bind(crate::util::sha256_hex(&token))
    .bind(&user.id)
    .bind(&user_type)
    .bind(serde_json::to_string(&access_types)?)
    .bind(&expires)
    .bind(now_iso())
    .execute(&state.db)
    .await?;

    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "invite.create",
        Some("invite"),
        Some(&id),
        Some(&email),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "id": id, "token": token, "email": email, "expires_at": expires,
            "acceptUrl": format!("{}/invite?token={}", state.cfg.public_url, token),
        })),
    ))
}

async fn invite_details(
    State(state): State<SharedState>,
    Path(token): Path<String>,
) -> AppResult<Json<Value>> {
    let row = sqlx::query_as::<_, (String, String, String, i64, String)>(
        "SELECT email, user_type, access_types, used, expires_at FROM invites WHERE token_hash = ? LIMIT 1",
    )
    .bind(crate::util::sha256_hex(&token))
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("Invite not found or expired"))?;
    if row.3 == 1 || row.4 < now_iso() {
        return Err(AppError::not_found("Invite not found or expired"));
    }
    Ok(Json(json!({
        "email": row.0, "user_type": row.1, "access_types": json_string_array(&row.2),
    })))
}

#[derive(Debug, Deserialize)]
struct AcceptInviteInput {
    name: String,
    password: String,
}

async fn accept_invite(
    State(state): State<SharedState>,
    Path(token): Path<String>,
    Json(input): Json<AcceptInviteInput>,
) -> AppResult<Response> {
    let row = sqlx::query_as::<_, (String, String, String, i64, String)>(
        "SELECT email, user_type, access_types, used, expires_at FROM invites WHERE token_hash = ? LIMIT 1",
    )
    .bind(crate::util::sha256_hex(&token))
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("Invite not found or expired"))?;
    if row.3 == 1 || row.4 < now_iso() {
        return Err(AppError::not_found("Invite not found or expired"));
    }
    if input.name.trim().is_empty() || input.password.len() < 8 {
        return Err(AppError::bad_request(
            "name is required and password must be 8+ characters",
        ));
    }

    let id = new_id();
    let inserted = sqlx::query(
        "INSERT INTO users (id, name, email, password_hash, user_type, access_types, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(input.name.trim())
    .bind(&row.0)
    .bind(hash_password_async(input.password.clone()).await?)
    .bind(&row.1)
    .bind(&row.2)
    .bind(now_iso())
    .execute(&state.db)
    .await;
    if inserted.is_err() {
        return Err(AppError::conflict(
            "An account with that email already exists",
        ));
    }

    sqlx::query("UPDATE invites SET used = 1 WHERE token_hash = ?")
        .bind(crate::util::sha256_hex(&token))
        .execute(&state.db)
        .await?;
    crate::audit::write_audit(
        &state,
        Some(&id),
        "invite.accept",
        Some("invite"),
        Some(&id),
        None,
    )
    .await?;

    let cookie = session_cookie(&state.cfg.session_secret, &id, 0, false)?;
    Ok((
        StatusCode::CREATED,
        [(header::SET_COOKIE, cookie)],
        Json(json!({ "ok": true })),
    )
        .into_response())
}

// ── Push subscriptions (storage only; delivery requires a web-push sender) ───

fn push_routes() -> Router<SharedState> {
    Router::new().route(
        "/push/subscriptions",
        get(list_push).post(add_push).delete(delete_push),
    )
}

async fn list_push(
    State(state): State<SharedState>,
    user: CurrentUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query_as::<_, (String, String, String)>(
        "SELECT endpoint, p256dh, auth FROM push_subscriptions WHERE user_id = ?",
    )
    .bind(&user.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(endpoint, p256dh, auth)| json!({ "endpoint": endpoint, "p256dh": p256dh, "auth": auth }))
            .collect(),
    ))
}

#[derive(Debug, Deserialize)]
struct PushInput {
    endpoint: String,
    p256dh: String,
    auth: String,
}

async fn add_push(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<PushInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let id = new_id();
    sqlx::query(
        "INSERT INTO push_subscriptions (id, user_id, endpoint, p256dh, auth, created_at) VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(endpoint) DO UPDATE SET p256dh = excluded.p256dh, auth = excluded.auth",
    )
    .bind(&id)
    .bind(&user.id)
    .bind(&input.endpoint)
    .bind(&input.p256dh)
    .bind(&input.auth)
    .bind(now_iso())
    .execute(&state.db)
    .await?;
    Ok((StatusCode::CREATED, Json(json!({ "ok": true }))))
}

async fn delete_push(
    State(state): State<SharedState>,
    user: CurrentUser,
    Query(params): Query<HashMap<String, String>>,
) -> AppResult<Json<Value>> {
    let endpoint = params
        .get("endpoint")
        .cloned()
        .ok_or_else(|| AppError::bad_request("endpoint is required"))?;
    sqlx::query("DELETE FROM push_subscriptions WHERE user_id = ? AND endpoint = ?")
        .bind(&user.id)
        .bind(&endpoint)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

// ── Admin users ──────────────────────────────────────────────────────────────

fn admin_routes() -> Router<SharedState> {
    Router::new()
        .route("/admin/users", get(list_users).post(create_user))
        .route("/admin/agents", post(create_agent))
        .route(
            "/admin/users/{id}",
            axum::routing::patch(update_user).delete(delete_user),
        )
        .route(
            "/admin/users/{id}/permissions",
            axum::routing::patch(update_permissions),
        )
}

#[derive(Debug, Deserialize)]
struct PermissionsInput {
    #[serde(rename = "userType", default)]
    user_type: Option<String>,
    #[serde(rename = "accessTypes", default)]
    access_types: Option<Vec<String>>,
    #[serde(default)]
    name: Option<String>,
}

/// The dashboard's permissions dialog only sends access types (and sometimes a
/// role), so it gets its own endpoint rather than reusing the full user patch.
async fn update_permissions(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Json(input): Json<PermissionsInput>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let exists: Option<String> = sqlx::query_scalar("SELECT id FROM users WHERE id = ? LIMIT 1")
        .bind(&id)
        .fetch_optional(&state.db)
        .await?;
    if exists.is_none() {
        return Err(AppError::not_found("User not found"));
    }

    if let Some(name) = input.name {
        sqlx::query("UPDATE users SET name = ? WHERE id = ?")
            .bind(name)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    if let Some(user_type) = input.user_type {
        if user_type != "admin" && user_type != "member" {
            return Err(AppError::bad_request(
                "userType must be 'admin' or 'member'",
            ));
        }
        if id == user.id && user_type == "member" {
            return Err(AppError::bad_request(
                "You cannot demote your own admin account",
            ));
        }
        sqlx::query("UPDATE users SET user_type = ? WHERE id = ?")
            .bind(&user_type)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    if let Some(access_types) = input.access_types {
        let allowed = ["inbox", "api", "tester"];
        if let Some(bad) = access_types.iter().find(|a| !allowed.contains(&a.as_str())) {
            return Err(AppError::bad_request(format!(
                "Unknown access type: {}",
                bad
            )));
        }
        sqlx::query("UPDATE users SET access_types = ? WHERE id = ?")
            .bind(serde_json::to_string(&access_types)?)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }

    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "user.permissions",
        Some("user"),
        Some(&id),
        None,
    )
    .await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
struct CreateUserInput {
    name: String,
    email: String,
    #[serde(rename = "userType", default)]
    user_type: Option<String>,
    #[serde(rename = "accessTypes", default)]
    access_types: Option<Vec<String>>,
    /// Provisioned accounts (agents) cannot sign in through the browser.
    #[serde(rename = "loginDisabled", default)]
    login_disabled: Option<bool>,
}

/// The columns that describe a provisioned account.
const PROVISIONED_COLUMNS: &str =
    "id, name, email, user_type, access_types, login_disabled, created_at";

type ProvisionedRow = (String, String, String, String, String, i64, String);

struct ProvisionedUser {
    id: String,
    name: String,
    email: String,
    user_type: String,
    access_types: Vec<String>,
    login_disabled: bool,
    created_at: String,
}

impl ProvisionedUser {
    fn from_row(row: ProvisionedRow) -> Self {
        Self {
            id: row.0,
            name: row.1,
            email: row.2,
            user_type: row.3,
            access_types: json_string_array(&row.4),
            login_disabled: row.5 == 1,
            created_at: row.6,
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "email": self.email,
            "user_type": self.user_type,
            "access_types": self.access_types,
            "login_disabled": self.login_disabled,
            "created_at": self.created_at,
        })
    }
}

/// Validates and inserts an account. Shared by direct creation and agent
/// provisioning so both enforce the same rules.
async fn provision_user(
    state: &SharedState,
    actor: &str,
    input: CreateUserInput,
    action: &str,
) -> AppResult<ProvisionedUser> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::bad_request("name is required"));
    }
    let email = input.email.trim().to_ascii_lowercase();
    if !is_email(&email) {
        return Err(AppError::bad_request("email must be a valid address"));
    }
    let user_type = input.user_type.unwrap_or_else(|| "member".into());
    if user_type != "admin" && user_type != "member" {
        return Err(AppError::bad_request(
            "userType must be 'admin' or 'member'",
        ));
    }
    let access_types = input.access_types.unwrap_or_else(|| vec!["inbox".into()]);
    if let Some(bad) = access_types
        .iter()
        .find(|a| !matches!(a.as_str(), "inbox" | "api" | "tester"))
    {
        return Err(AppError::bad_request(format!(
            "unknown access type: {}",
            bad
        )));
    }

    let exists: Option<String> = sqlx::query_scalar("SELECT id FROM users WHERE email = ? LIMIT 1")
        .bind(&email)
        .fetch_optional(&state.db)
        .await?;
    if exists.is_some() {
        return Err(AppError::conflict(
            "An account with that email already exists",
        ));
    }

    let id = new_id();
    let now = now_iso();
    let login_disabled = i64::from(input.login_disabled.unwrap_or(true));
    // A random password nobody ever sees: the account exists for its token.
    let password_hash = hash_password_async(crate::util::random_hex(32)).await?;
    let access_json = json!(access_types).to_string();

    let inserted = sqlx::query(
        "INSERT INTO users (id, name, email, password_hash, user_type, access_types, login_disabled, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&name)
    .bind(&email)
    .bind(&password_hash)
    .bind(&user_type)
    .bind(&access_json)
    .bind(login_disabled)
    .bind(&now)
    .execute(&state.db)
    .await;
    if inserted.is_err() {
        return Err(AppError::conflict(
            "An account with that email already exists",
        ));
    }

    crate::audit::write_audit(
        state,
        Some(actor),
        action,
        Some("user"),
        Some(&id),
        Some(&email),
    )
    .await?;

    Ok(ProvisionedUser {
        id,
        name,
        email,
        user_type,
        access_types,
        login_disabled: login_disabled == 1,
        created_at: now,
    })
}

/// Creates an account directly, without an invite round trip.
async fn create_user(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<CreateUserInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    user.require_admin()?;
    let provisioned = provision_user(&state, &user.id, input, "user.create").await?;
    Ok((StatusCode::CREATED, Json(provisioned.to_json())))
}

// ── Agent provisioning ───────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct CreateAgentInput {
    name: String,
    email: String,
    #[serde(rename = "displayName", default)]
    display_name: Option<String>,
    #[serde(rename = "accessTypes", default)]
    access_types: Option<Vec<String>>,
    /// Create the mailbox and add the agent to it. On by default.
    #[serde(rename = "createInbox", default)]
    create_inbox: Option<bool>,
}

/// Everything an agent needs to exist, in one call: the account (no login), its
/// inbox, and the membership row that ties them together.
///
/// Safe to retry: an existing login-disabled account with that address is
/// reused rather than reported as a conflict, so a half-finished setup can be
/// finished by pressing the button again. A human account is refused, because
/// silently attaching an agent to someone's login would be surprising.
async fn create_agent(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<CreateAgentInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    user.require_admin()?;
    let email = input.email.trim().to_ascii_lowercase();
    if !is_email(&email) {
        return Err(AppError::bad_request("email must be a valid address"));
    }

    let existing = sqlx::query_as::<_, (String, i64)>(
        "SELECT id, login_disabled FROM users WHERE email = ? LIMIT 1",
    )
    .bind(&email)
    .fetch_optional(&state.db)
    .await?;

    let (provisioned, reused) = match existing {
        Some((_, 0)) => {
            return Err(AppError::conflict(
                "An account with that address can sign in; pick a different address for the agent",
            ))
        }
        Some((id, _)) => {
            let row = sqlx::query_as::<_, ProvisionedRow>(&format!(
                "SELECT {PROVISIONED_COLUMNS} FROM users WHERE id = ? LIMIT 1"
            ))
            .bind(&id)
            .fetch_one(&state.db)
            .await?;
            (ProvisionedUser::from_row(row), true)
        }
        None => (
            provision_user(
                &state,
                &user.id,
                CreateUserInput {
                    name: input.name,
                    email: email.clone(),
                    user_type: Some("member".into()),
                    access_types: input.access_types,
                    login_disabled: Some(true),
                },
                "agent.create",
            )
            .await?,
            false,
        ),
    };

    let mut inbox_id = None;
    let mut inbox_created = false;
    if input.create_inbox.unwrap_or(true) {
        let (id, created) =
            crate::routes::inbox::ensure_inbox(&state, &provisioned.email, input.display_name)
                .await?;
        sqlx::query("INSERT OR IGNORE INTO inbox_members (inbox_id, user_id) VALUES (?, ?)")
            .bind(&id)
            .bind(&provisioned.id)
            .execute(&state.db)
            .await?;
        inbox_id = Some(id);
        inbox_created = created;
    }

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "user": provisioned.to_json(),
            "inboxId": inbox_id,
            "inboxCreated": inbox_created,
            "reused": reused,
        })),
    ))
}


async fn list_users(
    State(state): State<SharedState>,
    user: CurrentUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_admin()?;
    let rows = sqlx::query_as::<_, (String, String, String, String, String, i64, String)>(
        "SELECT id, name, email, user_type, access_types, login_disabled, created_at FROM users ORDER BY created_at ASC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(
                |(id, name, email, user_type, access_types, login_disabled, created_at)| {
                    json!({
                        "id": id, "name": name, "email": email, "user_type": user_type,
                        "access_types": json_string_array(&access_types), "created_at": created_at,
                        "login_disabled": login_disabled == 1,
                    })
                },
            )
            .collect(),
    ))
}

#[derive(Debug, Deserialize)]
struct UpdateUserInput {
    #[serde(rename = "userType", default)]
    user_type: Option<String>,
    #[serde(rename = "accessTypes", default)]
    access_types: Option<Vec<String>>,
    #[serde(default)]
    name: Option<String>,
}

async fn update_user(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Json(input): Json<UpdateUserInput>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let existing = sqlx::query_as::<_, (String, String)>(
        "SELECT user_type, access_types FROM users WHERE id = ? LIMIT 1",
    )
    .bind(&id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("User not found"))?;

    let user_type = match input.user_type {
        Some(t) if t == "admin" || t == "member" => Some(t),
        Some(_) => {
            return Err(AppError::bad_request(
                "userType must be 'admin' or 'member'",
            ))
        }
        None => None,
    };
    let access_types = match input.access_types {
        Some(values) => serde_json::to_string(&values)?,
        None => existing.1,
    };

    if id == user.id && user_type.as_deref() == Some("member") {
        return Err(AppError::bad_request(
            "You cannot demote your own admin account",
        ));
    }

    if let Some(name) = input.name {
        sqlx::query("UPDATE users SET name = ? WHERE id = ?")
            .bind(name)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    if let Some(user_type) = user_type {
        sqlx::query("UPDATE users SET user_type = ? WHERE id = ?")
            .bind(user_type)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    sqlx::query("UPDATE users SET access_types = ? WHERE id = ?")
        .bind(access_types)
        .bind(&id)
        .execute(&state.db)
        .await?;

    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "user.update",
        Some("user"),
        Some(&id),
        None,
    )
    .await?;
    Ok(Json(json!({ "ok": true })))
}

async fn delete_user(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    if id == user.id {
        return Err(AppError::bad_request("Cannot delete own account"));
    }
    let result = sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("User not found"));
    }
    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "user.delete",
        Some("user"),
        Some(&id),
        None,
    )
    .await?;
    Ok(Json(json!({ "deleted": true })))
}

// ── Audit ────────────────────────────────────────────────────────────────────

async fn list_audit(
    State(state): State<SharedState>,
    user: CurrentUser,
    Query(params): Query<HashMap<String, String>>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let (page, limit, offset) = paginate(&params);
    let rows = sqlx::query_as::<_, (String, Option<String>, Option<String>, String, Option<String>, Option<String>, Option<String>, String)>(
        "SELECT a.id, a.actor_id, u.email AS actor_email, a.action, a.target_type, a.target_id, a.detail, a.created_at
         FROM audit_log a LEFT JOIN users u ON u.id = a.actor_id
         ORDER BY a.created_at DESC LIMIT ? OFFSET ?",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(&state.db)
    .await?;
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_log")
        .fetch_one(&state.db)
        .await?;
    let data: Vec<Value> = rows
        .into_iter()
        .map(
            |(id, actor_id, actor_email, action, target_type, target_id, detail, created_at)| {
                json!({
                    "id": id,
                    "actor_id": actor_id,
                    "actor_email": actor_email,
                    "action": action,
                    "target_type": target_type,
                    "target_id": target_id,
                    "detail": detail,
                    "created_at": created_at,
                })
            },
        )
        .collect();
    Ok(Json(json!({
        "data": data, "total": total, "page": page, "limit": limit,
        "pages": (total + limit - 1) / limit,
    })))
}

// ── Webhooks ─────────────────────────────────────────────────────────────────

fn webhook_routes() -> Router<SharedState> {
    Router::new()
        .route("/webhooks", get(list_webhooks).post(create_webhook))
        .route("/webhooks/{id}", delete(delete_webhook))
        .route("/audit", get(list_audit))
}

async fn list_webhooks(
    State(state): State<SharedState>,
    user: CurrentUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_admin()?;
    let rows = sqlx::query_as::<_, Webhook>("SELECT * FROM webhooks ORDER BY created_at DESC")
        .fetch_all(&state.db)
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|w| {
                json!({
                    "id": w.id, "url": w.url, "events": json_string_array(&w.events),
                    "active": w.active == 1, "created_at": w.created_at,
                })
            })
            .collect(),
    ))
}

#[derive(Debug, Deserialize)]
struct WebhookInput {
    url: String,
    #[serde(default)]
    secret: Option<String>,
    #[serde(default)]
    events: Option<Vec<String>>,
}

async fn create_webhook(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<WebhookInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    user.require_admin()?;
    if !input.url.starts_with("http://") && !input.url.starts_with("https://") {
        return Err(AppError::bad_request("url must be http(s)"));
    }
    let id = new_id();
    let secret = input.secret.unwrap_or_else(|| crate::util::random_hex(16));
    let events = input.events.unwrap_or_else(|| vec!["*".into()]);
    sqlx::query(
        "INSERT INTO webhooks (id, url, secret, events, active, created_at) VALUES (?, ?, ?, ?, 1, ?)",
    )
    .bind(&id)
    .bind(&input.url)
    .bind(&secret)
    .bind(serde_json::to_string(&events)?)
    .bind(now_iso())
    .execute(&state.db)
    .await?;
    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "webhook.create",
        Some("webhook"),
        Some(&id),
        Some(&input.url),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": id, "secret": secret })),
    ))
}

async fn delete_webhook(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    sqlx::query("DELETE FROM webhooks WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "webhook.delete",
        Some("webhook"),
        Some(&id),
        None,
    )
    .await?;
    Ok(Json(json!({ "deleted": true })))
}

// ── Test mailbox ─────────────────────────────────────────────────────────────

fn test_email_routes() -> Router<SharedState> {
    Router::new()
        .route(
            "/test-emails",
            get(list_test_emails).delete(clear_test_emails),
        )
        .route(
            "/test-emails/{id}",
            get(test_email_detail).delete(delete_test_email),
        )
}

async fn list_test_emails(
    State(state): State<SharedState>,
    user: CurrentUser,
    Query(params): Query<HashMap<String, String>>,
) -> AppResult<Json<Value>> {
    user.require_access("tester")?;
    let (page, limit, offset) = paginate(&params);

    let mut conditions: Vec<String> = vec!["is_test = 1".to_string()];
    let mut values: Vec<String> = Vec::new();
    if let Some(search) = params
        .get("search")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        conditions.push("(to_address LIKE ? OR subject LIKE ?)".to_string());
        let like = format!("%{}%", search);
        values.push(like.clone());
        values.push(like);
    }
    let where_clause = conditions.join(" AND ");

    let sql = format!(
        "SELECT * FROM email_logs WHERE {} ORDER BY sent_at DESC LIMIT ? OFFSET ?",
        where_clause
    );
    let mut query = sqlx::query_as::<_, EmailLog>(&sql);
    for value in &values {
        query = query.bind(value);
    }
    let rows = query.bind(limit).bind(offset).fetch_all(&state.db).await?;

    let count_sql = format!("SELECT COUNT(*) FROM email_logs WHERE {}", where_clause);
    let mut count_query = sqlx::query_scalar::<_, i64>(&count_sql);
    for value in &values {
        count_query = count_query.bind(value);
    }
    let total = count_query.fetch_one(&state.db).await?;

    Ok(Json(json!({
        "data": rows,
        "total": total,
        "page": page,
        "limit": limit,
        "pages": (total + limit - 1) / limit,
    })))
}

async fn test_email_detail(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<EmailLog>> {
    user.require_access("tester")?;
    Ok(Json(
        sqlx::query_as::<_, EmailLog>(
            "SELECT * FROM email_logs WHERE id = ? AND is_test = 1 LIMIT 1",
        )
        .bind(&id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Test email not found"))?,
    ))
}

async fn delete_test_email(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_access("tester")?;
    sqlx::query("DELETE FROM email_logs WHERE id = ? AND is_test = 1")
        .bind(&id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn clear_test_emails(
    State(state): State<SharedState>,
    user: CurrentUser,
) -> AppResult<Json<Value>> {
    user.require_access("tester")?;
    sqlx::query("DELETE FROM email_logs WHERE is_test = 1")
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

// ── Playground ───────────────────────────────────────────────────────────────

fn playground_routes() -> Router<SharedState> {
    Router::new().route("/playground/send", post(playground_send))
}

#[derive(Debug, Deserialize)]
struct PlaygroundInput {
    from: String,
    to: String,
    subject: String,
    #[serde(default)]
    html: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(rename = "templateSlug", default)]
    template_slug: Option<String>,
    #[serde(default)]
    variables: Option<serde_json::Map<String, Value>>,
}

async fn playground_send(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<PlaygroundInput>,
) -> AppResult<Json<Value>> {
    user.require_access("api")?;
    let key = ApiKeyAuth {
        key_id: "playground".into(),
        scope: "global".into(),
        allowed_domain_ids: Vec::new(),
        // Playground sends land in the test mailbox, not in real send stats.
        is_test: true,
        // Not bound to a user: the caller is a session already authorized for
        // `api` access, and this mirrors the pre-agent behaviour.
        user_id: None,
    };
    let body = crate::send::SendInput {
        from: input.from,
        from_name: None,
        to: crate::send::ToField::One(input.to),
        reply_to: None,
        subject: Some(input.subject),
        html: input.html,
        text: input.text,
        template_id: None,
        template_slug: input.template_slug,
        variables: input.variables,
        theme_id: None,
        list_id: None,
        list_unsubscribe: None,
        list_unsubscribe_post: None,
        track: None,
        send_at: None,
    };
    let (status, result) = execute_send(&state, &key, &body, None, &state.cfg.public_url).await?;
    Ok(Json(json!({ "status": status.as_u16(), "result": result })))
}

// ── Cloudflare status ────────────────────────────────────────────────────────

async fn cloudflare_status(
    State(state): State<SharedState>,
    user: CurrentUser,
) -> AppResult<Json<Value>> {
    user.require_access("api")?;
    Ok(Json(json!({
        "configured": state.cfg.cloudflare_ready(),
        "active": state.cfg.cloudflare_ready(),
        "mailDriver": match state.cfg.mail_driver {
            crate::config::MailDriver::Log => "log",
            crate::config::MailDriver::Cloudflare => "cloudflare",
        },
        "message": if state.cfg.cloudflare_ready() {
            "Cloudflare Email Sending is connected."
        } else {
            "Set CF_API_TOKEN and CF_ACCOUNT_ID to deliver through Cloudflare Email Sending."
        },
    })))
}

// ── Notifications WebSocket ──────────────────────────────────────────────────

fn notification_routes() -> Router<SharedState> {
    Router::new().route("/notifications/ws", get(notifications_ws))
}

async fn notifications_ws(
    State(state): State<SharedState>,
    user: CurrentUser,
    ws: WebSocketUpgrade,
) -> Response {
    let user_id = user.id;
    ws.on_upgrade(move |socket| forward_notifications(socket, state, user_id))
}

async fn forward_notifications(socket: WebSocket, state: SharedState, user_id: String) {
    let mut receiver = state.notify.subscribe();
    let (mut sink, mut stream) = socket.split();

    tokio::spawn(async move { while let Some(Ok(_)) = stream.next().await {} });

    let _ = sink
        .send(Message::Text(
            json!({ "type": "connected", "userId": user_id })
                .to_string()
                .into(),
        ))
        .await;

    loop {
        match receiver.recv().await {
            Ok(data) => {
                // Only forward events addressed to this user; the broadcast
                // channel is shared by every connected session.
                let addressed_to_user = serde_json::from_str::<Value>(&data)
                    .ok()
                    .and_then(|event| {
                        event
                            .get("userId")
                            .and_then(Value::as_str)
                            .map(|id| id == user_id)
                    })
                    .unwrap_or(false);
                if !addressed_to_user {
                    continue;
                }
                if sink.send(Message::Text(data.into())).await.is_err() {
                    break;
                }
            }
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(_) => break,
        }
    }
}

//! Admin lifecycle and per-call authorization for shared remote MCP clients.
//! Neither credential is accepted by the general API key extractor.
use axum::{
    extract::{Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    audit,
    auth::{AuthSource, CurrentUser},
    error::{AppError, AppResult},
    models::SessionUser,
    state::SharedState,
    util::{new_id, now_iso, random_hex, sha256_hex},
};

pub const CONNECTOR_PREFIX: &str = "efmc_";
const TOKEN_PREFIX: &str = "efmb_";

pub fn routes() -> Router<SharedState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/{id}", delete(revoke))
        .route("/{id}/tokens", post(issue))
        .route("/{id}/tokens/{token_id}", delete(revoke_token))
        .route("/{id}/signing-keys", post(super::mcp_signatures::register))
        .route(
            "/{id}/signing-keys/{key_id}",
            delete(super::mcp_signatures::revoke),
        )
}

#[derive(sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct Connector {
    id: String,
    name: String,
    domain_id: String,
    auth_mode: String,
    created_at: String,
}

#[derive(sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct Member {
    domain_id: String,
    inbox_id: String,
    inbox: String,
    user_id: String,
    member: String,
}

#[derive(sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct Token {
    id: String,
    connector_id: String,
    inbox_id: String,
    user_id: String,
    inbox: String,
    member: String,
    created_at: String,
}

async fn list(State(state): State<SharedState>, user: CurrentUser) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let connectors = sqlx::query_as::<_, Connector>(
        "SELECT id,name,domain_id,auth_mode,created_at FROM mcp_connectors ORDER BY created_at DESC",
    )
    .fetch_all(&state.db)
    .await?;
    let members =
        sqlx::query_as::<_, Member>("SELECT * FROM mcp_eligible_members ORDER BY inbox,member")
            .fetch_all(&state.db)
            .await?;
    let tokens = sqlx::query_as::<_, Token>(
        "SELECT t.id,t.connector_id,t.inbox_id,t.user_id,i.email AS inbox,u.email AS member,t.created_at
         FROM mcp_mailbox_tokens t JOIN inboxes i ON i.id=t.inbox_id JOIN users u ON u.id=t.user_id
         ORDER BY i.email,u.email",
    ).fetch_all(&state.db).await?;
    let signing_keys = super::mcp_signatures::list(&state).await?;
    Ok(Json(
        json!({"connectors":connectors, "members":members, "tokens":tokens, "signingKeys":signing_keys}),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewConnector {
    name: String,
    domain_id: String,
    #[serde(default)]
    auth_mode: AuthMode,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum AuthMode {
    #[default]
    Token,
    Signed,
}

fn created(id: String, secret: String) -> Response {
    (
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"id":id, "secret":secret})),
    )
        .into_response()
}

async fn create(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<NewConnector>,
) -> AppResult<Response> {
    user.require_admin()?;
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(AppError::bad_request(
            "Use a connector name of 1 to 100 characters",
        ));
    }
    let id = new_id();
    let key = format!("{CONNECTOR_PREFIX}{}", random_hex(32));
    let mut tx = state.db.begin().await?;
    let inserted = sqlx::query(
        "INSERT INTO mcp_connectors (id,name,domain_id,key_hash,created_at,auth_mode)
         SELECT ?,?,id,?,?,? FROM domains WHERE id=?",
    )
    .bind(&id)
    .bind(name)
    .bind(sha256_hex(&key))
    .bind(now_iso())
    .bind(match input.auth_mode {
        AuthMode::Token => "token",
        AuthMode::Signed => "signed",
    })
    .bind(input.domain_id)
    .execute(&mut *tx)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(AppError::bad_request("Unknown domain"));
    }
    audit::insert(
        &mut *tx,
        Some(&user.id),
        "mcp_connector.create",
        Some("mcp_connector"),
        Some(&id),
        Some(name),
    )
    .await?;
    tx.commit().await?;
    Ok(created(id, key))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewToken {
    inbox_id: String,
    user_id: String,
}

async fn issue(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(connector): Path<String>,
    Json(input): Json<NewToken>,
) -> AppResult<Response> {
    user.require_admin()?;
    let id = new_id();
    let secret = format!("{TOKEN_PREFIX}{}", random_hex(32));
    let mut tx = state.db.begin().await?;
    let issued = sqlx::query(
        "INSERT INTO mcp_mailbox_tokens (id,connector_id,inbox_id,user_id,token_hash,created_at)
         SELECT ?,c.id,m.inbox_id,m.user_id,?,? FROM mcp_connectors c
         JOIN mcp_eligible_members m ON m.domain_id=c.domain_id
         WHERE c.id=? AND c.auth_mode='token' AND m.inbox_id=? AND m.user_id=?
         ON CONFLICT(connector_id,inbox_id,user_id) DO NOTHING",
    )
    .bind(&id)
    .bind(sha256_hex(&secret))
    .bind(now_iso())
    .bind(&connector)
    .bind(input.inbox_id)
    .bind(input.user_id)
    .execute(&mut *tx)
    .await?;
    if issued.rows_affected() == 0 {
        return Err(AppError::conflict(
            "Choose an eligible inbox member without a token on this connector",
        ));
    }
    audit::insert(
        &mut *tx,
        Some(&user.id),
        "mcp_token.issue",
        Some("mcp_token"),
        Some(&id),
        Some(&connector),
    )
    .await?;
    tx.commit().await?;
    Ok(created(id, secret))
}

async fn revoke(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let mut tx = state.db.begin().await?;
    let deleted = sqlx::query("DELETE FROM mcp_connectors WHERE id=?")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(AppError::not_found("Connector not found"));
    }
    audit::insert(
        &mut *tx,
        Some(&user.id),
        "mcp_connector.revoke",
        Some("mcp_connector"),
        Some(&id),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"revoked":true})))
}

async fn revoke_token(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path((connector, id)): Path<(String, String)>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let mut tx = state.db.begin().await?;
    let deleted = sqlx::query("DELETE FROM mcp_mailbox_tokens WHERE connector_id=? AND id=?")
        .bind(&connector)
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(AppError::not_found("Mailbox token not found"));
    }
    audit::insert(
        &mut *tx,
        Some(&user.id),
        "mcp_token.revoke",
        Some("mcp_token"),
        Some(&id),
        Some(&connector),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"revoked":true})))
}

pub async fn authenticate(state: &SharedState, raw: &str) -> AppResult<(String, bool)> {
    let (id, mode): (String, String) =
        sqlx::query_as("SELECT id,auth_mode FROM mcp_connectors WHERE key_hash=?")
            .bind(sha256_hex(raw))
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::unauthorized("Invalid or revoked connector"))?;
    if !state.allow(&format!("mcp:{id}"), state.cfg.api_key_rpm, 60) {
        return Err(AppError::too_many_requests(
            "MCP connector request limit exceeded",
            60,
        ));
    }
    Ok((id, mode == "signed"))
}

#[derive(sqlx::FromRow)]
struct Grant {
    inbox_id: String,
    #[sqlx(flatten)]
    user: SessionUser,
}

/// Resolve both secrets and the explicit address to a fresh, restricted caller.
/// The address never selects an identity by itself.
pub async fn authorize(
    state: &SharedState,
    connector: &str,
    inbox: &str,
    token: &str,
) -> AppResult<CurrentUser> {
    let denied = || AppError::forbidden("Invalid mailbox credentials");
    if !token.starts_with(TOKEN_PREFIX) {
        return Err(denied());
    }
    let grant = sqlx::query_as::<_, Grant>(
        "SELECT m.inbox_id,u.id,u.name,u.email,u.user_type,u.access_types,u.token_version,u.login_disabled,u.created_at
         FROM mcp_mailbox_tokens t
         JOIN mcp_connectors c ON c.id=t.connector_id
         JOIN mcp_eligible_members m ON m.inbox_id=t.inbox_id AND m.user_id=t.user_id AND m.domain_id=c.domain_id
         JOIN users u ON u.id=m.user_id
         WHERE c.id=? AND t.token_hash=? AND m.inbox=?",
    ).bind(connector).bind(sha256_hex(token)).bind(inbox.trim().to_ascii_lowercase())
        .fetch_optional(&state.db).await?.ok_or_else(denied)?;
    Ok(CurrentUser::from_user(
        grant.user,
        AuthSource::McpMailbox {
            inbox_id: grant.inbox_id,
        },
    ))
}

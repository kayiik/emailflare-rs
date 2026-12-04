use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::CurrentUser;
use crate::error::{AppError, AppResult};
use crate::state::SharedState;
use crate::util::{new_id, now_iso, random_hex, sha256_hex};

pub fn routes() -> Router<SharedState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/{id}", delete(revoke))
}

#[derive(Debug, sqlx::FromRow)]
struct KeyRow {
    id: String,
    name: String,
    key_prefix: String,
    scope: String,
    key_type: String,
    active: i64,
    last_used_at: Option<String>,
    send_count: i64,
    created_at: String,
    user_id: Option<String>,
    user_email: Option<String>,
}

async fn list(State(state): State<SharedState>, user: CurrentUser) -> AppResult<Json<Vec<Value>>> {
    user.require_admin()?;
    let rows = sqlx::query_as::<_, KeyRow>(
        "SELECT k.id, k.name, k.key_prefix, k.scope, k.key_type, k.active, \
                k.last_used_at, k.send_count, k.created_at, k.user_id, \
                u.email AS user_email \
         FROM api_keys k LEFT JOIN users u ON u.id = k.user_id \
         ORDER BY k.created_at DESC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| {
                json!({
                    "id": r.id,
                    "name": r.name,
                    "key_prefix": r.key_prefix,
                    "scope": r.scope,
                    "key_type": r.key_type,
                    "active": r.active,
                    "last_used_at": r.last_used_at,
                    "send_count": r.send_count,
                    "created_at": r.created_at,
                    "user_id": r.user_id,
                    "user_email": r.user_email,
                })
            })
            .collect(),
    ))
}

#[derive(Debug, Deserialize)]
struct CreateKeyInput {
    name: String,
    #[serde(rename = "type")]
    key_type: String,
    scope: String,
    #[serde(rename = "domainIds", default)]
    domain_ids: Option<Vec<String>>,
    /// Bind the key to a user so it can act as that mailbox owner.
    #[serde(rename = "userId", default)]
    user_id: Option<String>,
}

async fn create(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<CreateKeyInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    user.require_admin()?;
    if input.name.trim().is_empty() {
        return Err(AppError::bad_request("name is required"));
    }
    if !matches!(input.key_type.as_str(), "test" | "live") {
        return Err(AppError::bad_request("type must be 'test' or 'live'"));
    }
    if !matches!(input.scope.as_str(), "global" | "domain" | "multi") {
        return Err(AppError::bad_request(
            "scope must be 'global', 'domain', or 'multi'",
        ));
    }

    let prefix = if input.key_type == "test" {
        "eftest_"
    } else {
        "eflive_"
    };
    let raw_key = format!("{}{}", prefix, random_hex(20));
    let id = new_id();
    let now = now_iso();

    if let Some(bound) = input.user_id.as_deref() {
        let exists: Option<String> =
            sqlx::query_scalar("SELECT id FROM users WHERE id = ? LIMIT 1")
                .bind(bound)
                .fetch_optional(&state.db)
                .await?;
        if exists.is_none() {
            return Err(AppError::bad_request("userId does not match a user"));
        }
    }

    sqlx::query(
        "INSERT INTO api_keys (id, name, key_hash, key_prefix, scope, key_type, active, last_used_at, send_count, created_at, user_id) VALUES (?, ?, ?, ?, ?, ?, 1, NULL, 0, ?, ?)",
    )
    .bind(&id)
    .bind(input.name.trim())
    .bind(sha256_hex(&raw_key))
    .bind(&raw_key[..14])
    .bind(&input.scope)
    .bind(&input.key_type)
    .bind(&now)
    .bind(input.user_id.as_deref())
    .execute(&state.db)
    .await?;

    if matches!(input.scope.as_str(), "domain" | "multi") {
        for domain_id in input.domain_ids.unwrap_or_default() {
            sqlx::query(
                "INSERT OR IGNORE INTO api_key_domains (api_key_id, domain_id) VALUES (?, ?)",
            )
            .bind(&id)
            .bind(&domain_id)
            .execute(&state.db)
            .await?;
        }
    }

    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "api_key.create",
        Some("api_key"),
        Some(&id),
        Some(&input.name),
    )
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "id": id,
            "name": input.name.trim(),
            "key_prefix": &raw_key[..14],
            "scope": input.scope,
            "key_type": input.key_type,
            "active": 1,
            "last_used_at": null,
            "send_count": 0,
            "created_at": now,
            "user_id": input.user_id,
            "key": raw_key,
        })),
    ))
}

async fn revoke(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let result = sqlx::query("UPDATE api_keys SET active = 0 WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("API key not found"));
    }
    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "api_key.revoke",
        Some("api_key"),
        Some(&id),
        None,
    )
    .await?;
    Ok(Json(json!({ "revoked": true })))
}

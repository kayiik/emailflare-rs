//! Optional Ed25519 proof verification for shared remote MCP connectors.
//! Public keys grant one current membership. No private key is accepted or stored.
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::{
    audit,
    auth::{AuthSource, CurrentUser},
    error::{AppError, AppResult},
    models::SessionUser,
    state::SharedState,
    util::{new_id, now_iso},
};

const PROOF_TYPE: &str = "emailflare-mcp+jwt";
const MAX_LIFETIME: i64 = 60;
const FUTURE_SKEW: i64 = 5;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProofHeader {
    alg: String,
    typ: String,
    kid: String,
}

#[derive(sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SigningKey {
    id: String,
    connector_id: String,
    inbox_id: String,
    user_id: String,
    name: String,
    public_key: String,
    created_at: String,
}

fn public_key(encoded: &str) -> Option<VerifyingKey> {
    let bytes: [u8; 32] = URL_SAFE_NO_PAD.decode(encoded).ok()?.try_into().ok()?;
    let key = VerifyingKey::from_bytes(&bytes).ok()?;
    (!key.is_weak()
        && key.to_edwards().is_torsion_free()
        && key.to_edwards().compress().to_bytes() == bytes
        && URL_SAFE_NO_PAD.encode(bytes) == encoded)
        .then_some(key)
}

fn decode_object<T: serde::de::DeserializeOwned>(encoded: &str) -> Option<T> {
    let bytes = URL_SAFE_NO_PAD.decode(encoded).ok()?;
    if bytes.iter().copied().find(|b| !b.is_ascii_whitespace()) != Some(b'{') {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

pub(super) async fn list(state: &SharedState) -> AppResult<Vec<SigningKey>> {
    Ok(sqlx::query_as::<_, SigningKey>(
        "SELECT id,connector_id,inbox_id,user_id,name,public_key,created_at
         FROM mcp_signing_keys ORDER BY created_at DESC",
    )
    .fetch_all(&state.db)
    .await?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Registration {
    name: String,
    inbox_id: String,
    user_id: String,
    public_key: String,
}

pub(super) async fn register(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(connector): Path<String>,
    Json(input): Json<Registration>,
) -> AppResult<(StatusCode, Json<Value>)> {
    user.require_admin()?;
    let name = input.name.trim();
    if public_key(&input.public_key).is_none() {
        return Err(AppError::bad_request(
            "Use a valid, non-weak 32-byte base64url Ed25519 public key",
        ));
    }
    if name.is_empty() || name.chars().count() > 100 {
        return Err(AppError::bad_request(
            "Use a key name of 1 to 100 characters",
        ));
    }
    let id = new_id();
    let mut tx = state.db.begin().await?;
    let inserted = sqlx::query(
        "INSERT INTO mcp_signing_keys (id,connector_id,inbox_id,user_id,name,public_key,created_at)
         SELECT ?,c.id,m.inbox_id,m.user_id,?,?,? FROM mcp_connectors c
         JOIN mcp_eligible_members m ON m.domain_id=c.domain_id
         WHERE c.id=? AND c.auth_mode='signed' AND m.inbox_id=? AND m.user_id=?
         ON CONFLICT(connector_id,public_key) DO NOTHING",
    )
    .bind(&id)
    .bind(name)
    .bind(&input.public_key)
    .bind(now_iso())
    .bind(&connector)
    .bind(input.inbox_id)
    .bind(input.user_id)
    .execute(&mut *tx)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(AppError::conflict(
            "Choose a signed connector, an eligible inbox member and an unused public key",
        ));
    }
    audit::insert(
        &mut *tx,
        Some(&user.id),
        "mcp_signing_key.register",
        Some("mcp_signing_key"),
        Some(&id),
        Some(&connector),
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({"id":id}))))
}

pub(super) async fn revoke(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path((connector, id)): Path<(String, String)>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let mut tx = state.db.begin().await?;
    let deleted = sqlx::query("DELETE FROM mcp_signing_keys WHERE connector_id=? AND id=?")
        .bind(&connector)
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(AppError::not_found("Signing key not found"));
    }
    audit::insert(
        &mut *tx,
        Some(&user.id),
        "mcp_signing_key.revoke",
        Some("mcp_signing_key"),
        Some(&id),
        Some(&connector),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"revoked":true})))
}

// The exact payload bytes are authenticated by JWS. Comparing its decoded
// arguments with the call avoids inventing a JSON canonicalization algorithm.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Claims {
    aud: String,
    connector_id: String,
    inbox: String,
    tool: String,
    arguments: Map<String, Value>,
    iat: i64,
    exp: i64,
    jti: String,
}

#[derive(sqlx::FromRow)]
struct Grant {
    inbox_id: String,
    public_key: String,
    #[sqlx(flatten)]
    user: SessionUser,
}

/// Verify one proof, reserve its nonce atomically, and return the existing
/// restricted caller. The connector header alone never grants mailbox access.
pub(super) async fn authorize(
    state: &SharedState,
    connector: &str,
    inbox: &str,
    proof: &str,
    tool: &str,
    arguments: &Map<String, Value>,
) -> AppResult<CurrentUser> {
    let denied = || AppError::forbidden("Invalid or consumed mailbox proof");
    let encoded = proof
        .split('.')
        .next()
        .filter(|part| part.len() <= 1024)
        .ok_or_else(denied)?;
    let header: ProofHeader = decode_object(encoded).ok_or_else(denied)?;
    if header.alg != "EdDSA" || header.typ != PROOF_TYPE {
        return Err(denied());
    }
    let key_id = header.kid;
    if key_id.is_empty() || key_id.len() > 100 {
        return Err(denied());
    }
    let inbox = inbox.trim().to_ascii_lowercase();
    let grant = sqlx::query_as::<_, Grant>(
        "SELECT m.inbox_id,k.public_key,u.id,u.name,u.email,u.user_type,u.access_types,u.token_version,u.login_disabled,u.created_at
         FROM mcp_signing_keys k JOIN mcp_connectors c ON c.id=k.connector_id
         JOIN mcp_eligible_members m ON m.inbox_id=k.inbox_id AND m.user_id=k.user_id AND m.domain_id=c.domain_id
         JOIN users u ON u.id=m.user_id
         WHERE k.id=? AND c.id=? AND c.auth_mode='signed' AND m.inbox=?",
    ).bind(&key_id).bind(connector).bind(&inbox)
        .fetch_optional(&state.db).await?.ok_or_else(denied)?;
    let audience = format!("{}/mcp", state.cfg.public_url.trim_end_matches('/'));
    let (message, encoded_signature) = proof.rsplit_once('.').ok_or_else(denied)?;
    let key = public_key(&grant.public_key).ok_or_else(denied)?;
    let signature = Signature::from_slice(
        &URL_SAFE_NO_PAD
            .decode(encoded_signature)
            .map_err(|_| denied())?,
    )
    .map_err(|_| denied())?;
    key.verify_strict(message.as_bytes(), &signature)
        .map_err(|_| denied())?;
    let (_, payload) = message.split_once('.').ok_or_else(denied)?;
    let claims: Claims = decode_object(payload).ok_or_else(denied)?;
    let now = chrono::Utc::now().timestamp();
    if claims.aud != audience
        || claims.connector_id != connector
        || claims.inbox != inbox
        || claims.tool != tool
        || &claims.arguments != arguments
        || claims.iat < now - MAX_LIFETIME
        || claims.iat > now + FUTURE_SKEW
        || claims.exp <= now
        || claims.exp <= claims.iat
        || claims
            .exp
            .checked_sub(claims.iat)
            .is_none_or(|age| age > MAX_LIFETIME)
        || !(16..=128).contains(&claims.jti.len())
        || !claims
            .jti
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return Err(denied());
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("DELETE FROM mcp_signature_nonces WHERE expires_at<=unixepoch()")
        .execute(&mut *tx)
        .await?;
    // Recheck membership and key revocation at the point of reserving the proof.
    let used = sqlx::query(
        "INSERT INTO mcp_signature_nonces (key_id,nonce,expires_at)
         SELECT k.id,?,? FROM mcp_signing_keys k JOIN mcp_connectors c ON c.id=k.connector_id
         JOIN mcp_eligible_members m ON m.inbox_id=k.inbox_id AND m.user_id=k.user_id AND m.domain_id=c.domain_id
         WHERE k.id=? AND c.id=? AND c.auth_mode='signed' AND k.public_key=? AND m.inbox=? AND ?>unixepoch()
         ON CONFLICT(key_id,nonce) DO NOTHING",
    ).bind(&claims.jti).bind(claims.exp).bind(&key_id).bind(connector)
        .bind(&grant.public_key).bind(&inbox).bind(claims.exp).execute(&mut *tx).await?;
    if used.rows_affected() == 0 {
        return Err(denied());
    }
    tx.commit().await?;
    Ok(CurrentUser::from_user(
        grant.user,
        AuthSource::McpMailbox {
            inbox_id: grant.inbox_id,
        },
    ))
}

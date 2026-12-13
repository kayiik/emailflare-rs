use axum::extract::FromRequestParts;
use axum::http::header;
use axum::http::request::Parts;
use base64::Engine;
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use pbkdf2::pbkdf2_hmac;
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use crate::error::{AppError, AppResult};
use crate::models::SessionUser;
use crate::state::{AppState, SharedState};

const SESSION_COOKIE: &str = "ef_session";
const SESSION_TTL_SECS: i64 = 60 * 60 * 24 * 7;
const PBKDF2_ITERATIONS: u32 = 100_000;

// ── Passwords (format compatible with upstream: $pbkdf2-sha256$v=1$salt$hash) ──

fn b64(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

fn unb64(data: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(data).ok()
}

pub fn hash_password(password: &str) -> String {
    let mut salt = [0u8; 16];
    rand::Rng::fill(&mut rand::thread_rng(), &mut salt);
    let mut out = [0u8; 32];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, PBKDF2_ITERATIONS, &mut out);
    format!("$pbkdf2-sha256$v=1${}${}", b64(&salt), b64(&out))
}

/// Same work factor as `hash_password`, used so an unknown account costs the same
/// time as a known one without allocating a fresh hash per request.
pub const DUMMY_PASSWORD_HASH: &str =
    "$pbkdf2-sha256$v=1$AAAAAAAAAAAAAAAAAAAAAA==$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

/// PBKDF2 is CPU-bound (100k iterations); running it on a Tokio worker thread
/// stalls every other request, so it is pushed onto the blocking pool.
pub async fn hash_password_async(password: String) -> AppResult<String> {
    tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(|e| {
            AppError::internal(
                "password_hash",
                "task_failure",
                format!("password hashing failed: {e}"),
            )
        })
}

pub async fn verify_password_async(password: String, stored: String) -> AppResult<bool> {
    tokio::task::spawn_blocking(move || verify_password(&password, &stored))
        .await
        .map_err(|e| {
            AppError::internal(
                "password_verify",
                "task_failure",
                format!("password verification failed: {e}"),
            )
        })
}

pub fn verify_password(password: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 5 || parts[1] != "pbkdf2-sha256" {
        return false;
    }
    let (Some(salt), Some(expected)) = (unb64(parts[3]), unb64(parts[4])) else {
        return false;
    };
    let mut actual = vec![0u8; expected.len().max(32)];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, PBKDF2_ITERATIONS, &mut actual);
    actual.truncate(expected.len());
    actual == expected
}

// ── Session JWT ───────────────────────────────────────────────────────────────

#[derive(Debug, Serialize, Deserialize)]
struct Claims {
    sub: String,
    iat: i64,
    exp: i64,
    /// Bumped by `POST /api/auth/logout-all`; older tokens stop verifying.
    #[serde(default)]
    ver: i64,
}

pub fn sign_session(secret: &str, user_id: &str, token_version: i64) -> AppResult<String> {
    let now = chrono::Utc::now().timestamp();
    let claims = Claims {
        sub: user_id.to_string(),
        iat: now,
        exp: now + SESSION_TTL_SECS,
        ver: token_version,
    };
    Ok(encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )?)
}

/// Returns the subject and the token version the token was minted with.
pub fn verify_session(secret: &str, token: &str) -> Option<(String, i64)> {
    let mut validation = Validation::new(Algorithm::HS256);
    validation.validate_exp = true;
    validation.leeway = 60;
    decode::<Claims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &validation,
    )
    .ok()
    .map(|data| (data.claims.sub, data.claims.ver))
}

fn cookie_value(headers: &header::HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    raw.split(';').find_map(|part| {
        let mut kv = part.trim().splitn(2, '=');
        match (kv.next(), kv.next()) {
            (Some(k), Some(v)) if k == name => Some(v.to_string()),
            _ => None,
        }
    })
}

pub fn session_cookie(
    secret: &str,
    user_id: &str,
    token_version: i64,
    secure: bool,
) -> AppResult<String> {
    let token = sign_session(secret, user_id, token_version)?;
    Ok(format!(
        "{}={}; HttpOnly; Path=/; SameSite=Lax; Max-Age={}{}",
        SESSION_COOKIE,
        token,
        SESSION_TTL_SECS,
        if secure { "; Secure" } else { "" }
    ))
}

pub fn clear_session_cookie() -> String {
    format!(
        "{}=; HttpOnly; Path=/; SameSite=Lax; Max-Age=0",
        SESSION_COOKIE
    )
}

// ── Current user extractor ────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthSource {
    /// Signed in through the browser (`ef_session` cookie).
    Session,
    /// An API key bound to a user (`api_keys.user_id`). Carries the key id so
    /// callers can attribute the request and rate-limit per token.
    ApiKey(String),
    /// Set only after authenticating both MCP credentials for this call.
    McpMailbox { inbox_id: String },
}

#[derive(Debug, Clone)]
pub struct CurrentUser {
    pub id: String,
    pub name: String,
    pub email: String,
    pub user_type: String,
    pub access_types: Vec<String>,
    pub created_at: String,
    pub source: AuthSource,
}

impl CurrentUser {
    /// Restrict even a member of multiple inboxes to the one in the grant.
    pub fn mcp_inbox(&self) -> Option<&str> {
        match &self.source {
            AuthSource::McpMailbox { inbox_id } => Some(inbox_id),
            _ => None,
        }
    }

    /// Personal notifications and remote MCP require live, account-scoped credentials.
    pub async fn require_mailbox_key(&self, state: &SharedState) -> AppResult<()> {
        let AuthSource::ApiKey(ref key) = self.source else {
            return Err(AppError::unauthorized("Use a mailbox-bound Bearer token"));
        };
        self.require_access("inbox")?;
        // Fail closed if the key covers only part of a multi-mailbox account.
        let permitted: i64 = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM api_keys k WHERE k.id=? AND k.active=1 AND k.key_type='live'
             AND (k.scope='global' OR NOT EXISTS (
              SELECT 1 FROM inbox_members m JOIN inboxes i ON i.id=m.inbox_id
              WHERE m.user_id=k.user_id AND NOT EXISTS (
               SELECT 1 FROM api_key_domains kd JOIN domains d ON d.id=kd.domain_id
               WHERE kd.api_key_id=k.id AND d.name=substr(i.email,instr(i.email,'@')+1)))))",
        )
        .bind(key)
        .fetch_one(&state.db)
        .await?;
        if self.is_admin() || permitted == 0 {
            return Err(AppError::forbidden(
                "Use a live member key covering the account's mailboxes",
            ));
        }

        Ok(())
    }

    pub fn is_admin(&self) -> bool {
        self.user_type == "admin"
    }

    pub fn has_access(&self, kind: &str) -> bool {
        self.is_admin() || self.access_types.iter().any(|a| a == kind)
    }

    /// Credential management is cookie-only. An agent token must not be able to
    /// change the password, reset TOTP, or invalidate the human's sessions.
    pub fn require_session(&self) -> AppResult<()> {
        match self.source {
            AuthSource::Session => Ok(()),
            AuthSource::ApiKey(_) | AuthSource::McpMailbox { .. } => Err(AppError::forbidden(
                "This endpoint requires a browser session; API tokens cannot manage credentials",
            )),
        }
    }

    pub fn require_admin(&self) -> AppResult<()> {
        if self.is_admin() {
            Ok(())
        } else {
            Err(AppError::forbidden("Admin access required"))
        }
    }

    pub fn require_access(&self, kind: &str) -> AppResult<()> {
        if self.has_access(kind) {
            Ok(())
        } else {
            Err(AppError::forbidden(format!("'{}' access required", kind)))
        }
    }

    pub(crate) fn from_user(user: crate::models::SessionUser, source: AuthSource) -> Self {
        let access_types = if user.user_type == "admin" {
            vec!["inbox".into(), "api".into(), "tester".into()]
        } else {
            crate::util::json_string_array(&user.access_types)
        };
        Self {
            id: user.id,
            name: user.name,
            email: user.email,
            user_type: user.user_type,
            access_types,
            created_at: user.created_at,
            source,
        }
    }
}

const SESSION_USER_COLUMNS: &str =
    "id, name, email, user_type, access_types, token_version, login_disabled, created_at";

pub(crate) fn bearer_token(headers: &header::HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

impl FromRequestParts<SharedState> for CurrentUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &SharedState,
    ) -> Result<Self, Self::Rejection> {
        if let Some(token) = cookie_value(&parts.headers, SESSION_COOKIE) {
            let (user_id, token_version) = verify_session(&state.cfg.session_secret, &token)
                .ok_or_else(|| AppError::unauthorized("Unauthorized"))?;
            let user = sqlx::query_as::<_, SessionUser>(&format!(
                "SELECT {SESSION_USER_COLUMNS} FROM users WHERE id = ? LIMIT 1"
            ))
            .bind(&user_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::unauthorized("Unauthorized"))?;

            if user.token_version != token_version {
                return Err(AppError::unauthorized("Session expired; sign in again"));
            }
            return Ok(Self::from_user(user, AuthSource::Session));
        }

        let raw =
            bearer_token(&parts.headers).ok_or_else(|| AppError::unauthorized("Unauthorized"))?;

        // A send-only key (user_id IS NULL) stays invalid here: 401, unchanged.
        let key = sqlx::query_as::<_, crate::models::ApiKey>(
            "SELECT * FROM api_keys WHERE key_hash = ? AND active = 1 LIMIT 1",
        )
        .bind(crate::util::sha256_hex(raw))
        .fetch_optional(&state.db)
        .await?
        .filter(|k| k.user_id.is_some())
        .ok_or_else(|| AppError::unauthorized("Invalid or revoked API key"))?;

        // A per-key request budget. Only keys that act as a user are counted,
        // so a runaway agent loop cannot spend the instance's whole attention;
        // `/v1/send` keys keep their own quota in that route. `API_KEY_RPM=0`
        // turns this off.
        let rpm = state.cfg.api_key_rpm;
        if !state.allow(&format!("api:{}", key.id), rpm, 60) {
            return Err(AppError::too_many_requests(
                "API key request limit exceeded; retry in a minute",
                60,
            ));
        }

        let user = sqlx::query_as::<_, SessionUser>(&format!(
            "SELECT {SESSION_USER_COLUMNS} FROM users WHERE id = ? LIMIT 1"
        ))
        .bind(key.user_id.as_deref().unwrap_or_default())
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::unauthorized("Invalid or revoked API key"))?;

        sqlx::query("UPDATE api_keys SET last_used_at = ? WHERE id = ?")
            .bind(crate::util::now_iso())
            .bind(&key.id)
            .execute(&state.db)
            .await?;

        Ok(Self::from_user(user, AuthSource::ApiKey(key.id)))
    }
}

// ── API key extractor ─────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct ApiKeyAuth {
    pub key_id: String,
    pub scope: String,
    pub allowed_domain_ids: Vec<String>,
    pub is_test: bool,
    /// Set when the key is bound to a user; `/v1/send` then restricts `from`
    /// to that user's mailboxes.
    pub user_id: Option<String>,
}

impl ApiKeyAuth {
    pub fn authorize_domain(&self, domain_id: &str) -> bool {
        self.scope == "global" || self.allowed_domain_ids.iter().any(|id| id == domain_id)
    }
}

impl FromRequestParts<SharedState> for ApiKeyAuth {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &SharedState,
    ) -> Result<Self, Self::Rejection> {
        let header_value = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| AppError::unauthorized("Missing API key"))?;
        let raw = header_value
            .strip_prefix("Bearer ")
            .ok_or_else(|| AppError::unauthorized("Missing API key"))?;

        let key = sqlx::query_as::<_, crate::models::ApiKey>(
            "SELECT * FROM api_keys WHERE key_hash = ? AND active = 1 LIMIT 1",
        )
        .bind(crate::util::sha256_hex(raw))
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::unauthorized("Invalid or revoked API key"))?;

        let mut allowed_domain_ids = Vec::new();
        if key.scope != "global" {
            allowed_domain_ids = sqlx::query_scalar::<_, String>(
                "SELECT domain_id FROM api_key_domains WHERE api_key_id = ?",
            )
            .bind(&key.id)
            .fetch_all(&state.db)
            .await?;
        }

        Ok(Self {
            key_id: key.id,
            scope: key.scope,
            allowed_domain_ids,
            is_test: key.key_type == "test",
            user_id: key.user_id,
        })
    }
}

// ── Login rate limiting ───────────────────────────────────────────────────────

pub fn client_ip(
    headers: &header::HeaderMap,
    peer: Option<std::net::SocketAddr>,
    trust_proxy: bool,
) -> String {
    if trust_proxy {
        if let Some(ip) = headers
            .get("cf-connecting-ip")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
        {
            return ip;
        }
        if let Some(ip) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
        {
            return ip;
        }
    }
    peer.map(|a| a.ip().to_string())
        .unwrap_or_else(|| "unknown".into())
}

pub async fn login_rate_limited(state: &AppState, ip: &str) -> AppResult<bool> {
    let window = chrono::Utc::now().format("%Y-%m-%dT%H:%M").to_string();
    sqlx::query(
        "INSERT INTO login_attempts (ip, window_start, count) VALUES (?, ?, 1)
         ON CONFLICT(ip, window_start) DO UPDATE SET count = count + 1",
    )
    .bind(ip)
    .bind(&window)
    .execute(&state.db)
    .await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count FROM login_attempts WHERE ip = ? AND window_start = ?")
            .bind(ip)
            .bind(&window)
            .fetch_one(&state.db)
            .await?;
    Ok(count <= 20)
}

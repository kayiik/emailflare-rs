use axum::extract::{ConnectInfo, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{
    clear_session_cookie, client_ip, hash_password_async, login_rate_limited, session_cookie,
    verify_password_async, CurrentUser, DUMMY_PASSWORD_HASH,
};
use crate::error::{AppError, AppResult};
use crate::state::SharedState;
use crate::util::{is_email, new_id, now_iso, random_hex, sha256_hex};

pub fn routes() -> Router<SharedState> {
    Router::new()
        .route("/status", get(status))
        .route("/readiness", get(readiness))
        .route("/", post(setup))
}

pub fn auth_routes() -> Router<SharedState> {
    Router::new()
        .route("/login", post(login))
        .route("/logout", post(logout))
        .route("/logout-all", post(logout_all))
        .route("/me", get(me))
        .route("/change-password", post(change_password))
        .route("/forgot-password", post(forgot_password))
        .route("/reset-password", post(reset_password))
        .route("/totp/status", get(totp_status))
        .route("/totp/setup", post(totp_setup))
        .route("/totp/enable", post(totp_enable))
        .route("/totp/disable", post(totp_disable))
}

async fn totp_status(
    State(state): State<SharedState>,
    user: CurrentUser,
) -> AppResult<Json<Value>> {
    user.require_session()?;
    let enabled: i64 = sqlx::query_scalar("SELECT totp_enabled FROM users WHERE id = ? LIMIT 1")
        .bind(&user.id)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(json!({ "enabled": enabled == 1 })))
}

async fn totp_setup(State(state): State<SharedState>, user: CurrentUser) -> AppResult<Json<Value>> {
    user.require_session()?;
    let enabled: i64 = sqlx::query_scalar("SELECT totp_enabled FROM users WHERE id = ? LIMIT 1")
        .bind(&user.id)
        .fetch_one(&state.db)
        .await?;
    if enabled == 1 {
        return Err(AppError::bad_request(
            "Two-factor authentication is already enabled; disable it first",
        ));
    }

    let secret = crate::totp::new_secret();
    // Stored separately so an abandoned setup never overwrites a working secret.
    sqlx::query("UPDATE users SET totp_pending_secret = ?, totp_enabled = 0 WHERE id = ?")
        .bind(&secret)
        .bind(&user.id)
        .execute(&state.db)
        .await?;
    let uri = crate::totp::otpauth_url(&secret, &user.email, "EmailFlare");
    Ok(Json(json!({
        "secret": secret,
        "otpauthUrl": uri,
        "uri": uri,
    })))
}

#[derive(Debug, Deserialize)]
struct TotpCodeInput {
    code: String,
}

async fn totp_enable(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<TotpCodeInput>,
) -> AppResult<Json<Value>> {
    user.require_session()?;
    let secret: Option<String> = sqlx::query_scalar(
        "SELECT COALESCE(totp_pending_secret, totp_secret) FROM users WHERE id = ? LIMIT 1",
    )
    .bind(&user.id)
    .fetch_optional(&state.db)
    .await?
    .flatten();
    let Some(secret) = secret else {
        return Err(AppError::bad_request("Call /api/auth/totp/setup first"));
    };
    if !crate::totp::verify(&secret, &input.code) {
        return Err(AppError::bad_request("Invalid code"));
    }

    sqlx::query(
        "UPDATE users SET totp_secret = ?, totp_pending_secret = NULL, totp_enabled = 1 WHERE id = ?",
    )
    .bind(&secret)
    .bind(&user.id)
    .execute(&state.db)
    .await?;
    sqlx::query("DELETE FROM user_backup_codes WHERE user_id = ?")
        .bind(&user.id)
        .execute(&state.db)
        .await?;

    let codes = crate::totp::new_backup_codes(8);
    for code in &codes {
        sqlx::query(
            "INSERT INTO user_backup_codes (id, user_id, code_hash, used_at, created_at) VALUES (?, ?, ?, NULL, ?)",
        )
        .bind(new_id())
        .bind(&user.id)
        .bind(crate::totp::hash_backup_code(code))
        .bind(now_iso())
        .execute(&state.db)
        .await?;
    }

    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "user.totp_enable",
        Some("user"),
        Some(&user.id),
        None,
    )
    .await?;
    Ok(Json(json!({ "ok": true, "backupCodes": codes })))
}

async fn totp_disable(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<TotpCodeInput>,
) -> AppResult<Json<Value>> {
    user.require_session()?;
    let secret: Option<String> =
        sqlx::query_scalar("SELECT totp_secret FROM users WHERE id = ? LIMIT 1")
            .bind(&user.id)
            .fetch_optional(&state.db)
            .await?
            .flatten();
    let mut verified = secret
        .as_deref()
        .map(|s| crate::totp::verify(s, &input.code))
        .unwrap_or(false);

    if !verified {
        // A backup code is equally strong proof of possession.
        let backup_hash = crate::totp::hash_backup_code(input.code.trim());
        let unused = sqlx::query_as::<_, (String,)>(
            "SELECT id FROM user_backup_codes WHERE user_id = ? AND code_hash = ? AND used_at IS NULL LIMIT 1",
        )
        .bind(&user.id)
        .bind(&backup_hash)
        .fetch_optional(&state.db)
        .await?;
        if let Some((id,)) = unused {
            sqlx::query("UPDATE user_backup_codes SET used_at = ? WHERE id = ?")
                .bind(now_iso())
                .bind(&id)
                .execute(&state.db)
                .await?;
            verified = true;
        }
    }
    if !verified {
        return Err(AppError::bad_request("Invalid code"));
    }
    sqlx::query(
        "UPDATE users SET totp_enabled = 0, totp_secret = NULL, totp_pending_secret = NULL WHERE id = ?",
    )
    .bind(&user.id)
    .execute(&state.db)
    .await?;
    sqlx::query("DELETE FROM user_backup_codes WHERE user_id = ?")
        .bind(&user.id)
        .execute(&state.db)
        .await?;
    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "user.totp_disable",
        Some("user"),
        Some(&user.id),
        None,
    )
    .await?;
    Ok(Json(json!({ "ok": true })))
}

async fn status(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&state.db)
        .await?;
    Ok(Json(json!({
        "initialized": count > 0,
        "requiresToken": state.cfg.setup_token.is_some(),
    })))
}

/// What the admin still has to do before the instance can send mail.
async fn readiness(State(state): State<SharedState>, user: CurrentUser) -> AppResult<Json<Value>> {
    user.require_admin()?;

    let domains: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM domains")
        .fetch_one(&state.db)
        .await?;
    let ready: Option<String> = sqlx::query_scalar(
        "SELECT name FROM domains WHERE verified = 1 ORDER BY created_at ASC LIMIT 1",
    )
    .fetch_optional(&state.db)
    .await?;

    let (active, message) = if state.cfg.cloudflare_ready() {
        (true, "Cloudflare API token is configured.".to_string())
    } else {
        (
            false,
            "CF_API_TOKEN and CF_ACCOUNT_ID are not configured. Required scopes: Zone Read, DNS Write, Email Sending, Email Routing.".to_string(),
        )
    };

    Ok(Json(json!({
        "token": {
            "active": active,
            "message": message,
            "accountName": Value::Null,
            "accountId": state.cfg.cf_account_id,
        },
        "domains": domains,
        "readyDomain": ready,
        "adminEmail": user.email,
    })))
}

#[derive(Debug, Deserialize)]
struct SetupInput {
    name: String,
    email: String,
    password: String,
    #[serde(rename = "setupToken", default)]
    setup_token: Option<String>,
}

async fn setup(
    State(state): State<SharedState>,
    Json(input): Json<SetupInput>,
) -> AppResult<Response> {
    let existing: Option<String> = sqlx::query_scalar("SELECT id FROM users LIMIT 1")
        .fetch_optional(&state.db)
        .await?;
    if existing.is_some() {
        return Err(AppError::conflict("already_initialized"));
    }

    if let Some(expected) = &state.cfg.setup_token {
        let supplied = input.setup_token.as_deref().unwrap_or("");
        if supplied != expected {
            return Err(AppError::forbidden("Invalid setup token"));
        }
    }

    let email = input.email.trim().to_ascii_lowercase();
    if input.name.trim().is_empty() || input.name.len() > 100 {
        return Err(AppError::bad_request("name must be 1-100 characters"));
    }
    if !is_email(&email) {
        return Err(AppError::bad_request("email must be valid"));
    }
    if input.password.len() < 8 {
        return Err(AppError::bad_request(
            "password must be at least 8 characters",
        ));
    }

    let id = new_id();
    sqlx::query(
        "INSERT INTO users (id, name, email, password_hash, user_type, access_types, created_at) VALUES (?, ?, ?, ?, 'admin', ?, ?)",
    )
    .bind(&id)
    .bind(input.name.trim())
    .bind(&email)
    .bind(hash_password_async(input.password.clone()).await?)
    .bind(r#"["inbox","api","tester"]"#)
    .bind(now_iso())
    .execute(&state.db)
    .await?;

    let cookie = session_cookie(&state.cfg.session_secret, &id, 0, false)?;
    Ok((
        StatusCode::CREATED,
        [(header::SET_COOKIE, cookie)],
        Json(json!({ "ok": true })),
    )
        .into_response())
}

#[derive(Debug, Deserialize)]
struct LoginInput {
    email: String,
    password: String,
}

async fn login(
    State(state): State<SharedState>,
    headers: header::HeaderMap,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    Json(input): Json<LoginInput>,
) -> AppResult<Response> {
    let ip = client_ip(&headers, Some(peer), state.cfg.trust_proxy);
    if !login_rate_limited(&state, &ip).await? {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many login attempts. Try again in a minute.",
        ));
    }

    let email = input.email.trim().to_ascii_lowercase();
    let user =
        sqlx::query_as::<_, crate::models::User>("SELECT * FROM users WHERE email = ? LIMIT 1")
            .bind(&email)
            .fetch_optional(&state.db)
            .await?;

    let Some(user) = user else {
        // Spend the same PBKDF2 work as a real account so timing does not reveal
        // whether an address exists.
        let _ =
            verify_password_async(input.password.clone(), DUMMY_PASSWORD_HASH.to_string()).await?;
        return Err(AppError::unauthorized("Invalid email or password"));
    };

    if !verify_password_async(input.password.clone(), user.password_hash.clone()).await? {
        return Err(AppError::unauthorized("Invalid email or password"));
    }

    if user.login_disabled == 1 {
        return Err(AppError::forbidden(
            "This account cannot sign in; use its API token",
        ));
    }

    if user.totp_enabled == 1 {
        let code = headers
            .get("x-emailflare-otp")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .trim();
        let secret = user.totp_secret.as_deref().unwrap_or("");
        let totp_ok = crate::totp::verify(secret, code);
        if !totp_ok {
            let backup_hash = crate::totp::hash_backup_code(code);
            let unused = sqlx::query_as::<_, (String,)>(
                "SELECT id FROM user_backup_codes WHERE user_id = ? AND code_hash = ? AND used_at IS NULL LIMIT 1",
            )
            .bind(&user.id)
            .bind(&backup_hash)
            .fetch_optional(&state.db)
            .await?;
            match unused {
                Some((id,)) => {
                    sqlx::query("UPDATE user_backup_codes SET used_at = ? WHERE id = ?")
                        .bind(now_iso())
                        .bind(&id)
                        .execute(&state.db)
                        .await?;
                }
                None => return Err(AppError::unauthorized("totp_required")),
            }
        }
    }

    let cookie = session_cookie(
        &state.cfg.session_secret,
        &user.id,
        user.token_version,
        false,
    )?;
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({ "ok": true }))).into_response())
}

async fn logout() -> Response {
    (
        [(header::SET_COOKIE, clear_session_cookie())],
        Json(json!({ "ok": true })),
    )
        .into_response()
}

/// Invalidates every session ever issued for this account, including this one.
async fn logout_all(State(state): State<SharedState>, user: CurrentUser) -> AppResult<Response> {
    user.require_session()?;
    sqlx::query("UPDATE users SET token_version = token_version + 1 WHERE id = ?")
        .bind(&user.id)
        .execute(&state.db)
        .await?;
    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "user.logout_all",
        Some("user"),
        Some(&user.id),
        None,
    )
    .await?;
    Ok((
        [(header::SET_COOKIE, clear_session_cookie())],
        Json(json!({ "ok": true })),
    )
        .into_response())
}

async fn me(user: CurrentUser) -> AppResult<Json<Value>> {
    Ok(Json(json!({
        "id": user.id,
        "name": user.name,
        "email": user.email,
        "user_type": user.user_type,
        "access_types": user.access_types,
        "created_at": user.created_at,
    })))
}

#[derive(Debug, Deserialize)]
struct ChangePasswordInput {
    #[serde(rename = "currentPassword")]
    current_password: String,
    #[serde(rename = "newPassword")]
    new_password: String,
}

async fn change_password(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<ChangePasswordInput>,
) -> AppResult<Json<Value>> {
    user.require_session()?;
    if input.current_password == input.new_password {
        return Err(AppError::bad_request(
            "New password cannot be the same as your current password.",
        ));
    }
    if input.new_password.len() < 8 || input.new_password.len() > 200 {
        return Err(AppError::bad_request(
            "New password must be at least 8 characters",
        ));
    }

    let stored: Option<String> =
        sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ? LIMIT 1")
            .bind(&user.id)
            .fetch_optional(&state.db)
            .await?;
    let Some(stored) = stored else {
        return Err(AppError::not_found("User not found"));
    };
    if !verify_password_async(input.current_password.clone(), stored.clone()).await? {
        return Err(AppError::bad_request("Current password does not match."));
    }

    sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
        .bind(hash_password_async(input.new_password.clone()).await?)
        .bind(&user.id)
        .execute(&state.db)
        .await?;
    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "user.change_password",
        Some("user"),
        Some(&user.id),
        None,
    )
    .await?;

    Ok(Json(
        json!({ "ok": true, "message": "Password updated successfully." }),
    ))
}

#[derive(Debug, Deserialize)]
struct ForgotInput {
    email: String,
}

async fn forgot_password(
    State(state): State<SharedState>,
    headers: header::HeaderMap,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    Json(input): Json<ForgotInput>,
) -> AppResult<Json<Value>> {
    let ip = client_ip(&headers, Some(peer), state.cfg.trust_proxy);
    if !login_rate_limited(&state, &format!("reset:{}", ip)).await? {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many reset attempts. Try again in a minute.",
        ));
    }

    let email = input.email.trim().to_ascii_lowercase();
    let user = sqlx::query_as::<_, (String, String)>(
        "SELECT id, email FROM users WHERE email = ? LIMIT 1",
    )
    .bind(&email)
    .fetch_optional(&state.db)
    .await?;

    if let Some((user_id, user_email)) = user {
        let token = format!("{}{}", random_hex(24), random_hex(24));
        let expires = (chrono::Utc::now() + chrono::Duration::minutes(15)).to_rfc3339();
        sqlx::query(
            "INSERT INTO password_resets (token_hash, user_id, expires_at, used, created_at) VALUES (?, ?, ?, 0, ?)",
        )
        .bind(sha256_hex(&token))
        .bind(&user_id)
        .bind(&expires)
        .bind(now_iso())
        .execute(&state.db)
        .await?;

        let domain: Option<String> = sqlx::query_scalar(
            "SELECT name FROM domains WHERE verified = 1 ORDER BY created_at ASC LIMIT 1",
        )
        .fetch_optional(&state.db)
        .await?;

        if let Some(domain) = domain {
            let link = format!("{}/reset-password?token={}", state.cfg.public_url, token);
            let msg = crate::mailer::OutboundMessage {
                from_address: format!("noreply@{}", domain),
                from_name: Some("EmailFlare".into()),
                to: user_email,
                subject: "Reset your EmailFlare password".into(),
                html: Some(format!(
                    "<p>Reset your EmailFlare password.</p><p><a href=\"{}\">Choose a new password</a></p><p>This link expires in 15 minutes.</p>",
                    link
                )),
                text: Some(format!("Reset your password: {}\n\nExpires in 15 minutes.", link)),
                reply_to: None,
                headers: Vec::new(),
                attachments: Vec::new(),
            };
            // Keep the public response identical for unknown users and delivery
            // failures. The driver reports internal failures without mail data.
            if crate::mailer::deliver(&state, &msg)
                .await
                .is_err_and(|err| err.status.is_client_error())
            {
                tracing::info!("password reset delivery declined");
            }
        } else {
            tracing::info!("password reset skipped without a verified sender");
        }
    }

    Ok(Json(json!({
        "ok": true,
        "message": "If that account can receive mail, a reset link is on its way. The link expires in 15 minutes.",
    })))
}

#[derive(Debug, Deserialize)]
struct ResetInput {
    token: String,
    password: String,
}

async fn reset_password(
    State(state): State<SharedState>,
    Json(input): Json<ResetInput>,
) -> AppResult<Json<Value>> {
    if input.token.len() < 20 {
        return Err(AppError::bad_request(
            "This reset link is invalid or expired.",
        ));
    }
    if input.password.len() < 8 || input.password.len() > 200 {
        return Err(AppError::bad_request(
            "Password must be at least 8 characters",
        ));
    }

    let hash = sha256_hex(&input.token);
    let row = sqlx::query_as::<_, (String, String)>(
        "SELECT user_id, expires_at FROM password_resets WHERE token_hash = ? AND used = 0 LIMIT 1",
    )
    .bind(&hash)
    .fetch_optional(&state.db)
    .await?;

    let Some((user_id, expires_at)) = row else {
        return Err(AppError::bad_request(
            "This reset link is invalid or expired.",
        ));
    };
    if expires_at < now_iso() {
        return Err(AppError::bad_request(
            "This reset link is invalid or expired.",
        ));
    }

    sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
        .bind(hash_password_async(input.password.clone()).await?)
        .bind(&user_id)
        .execute(&state.db)
        .await?;
    sqlx::query("UPDATE password_resets SET used = 1 WHERE token_hash = ?")
        .bind(&hash)
        .execute(&state.db)
        .await?;

    Ok(Json(json!({ "ok": true })))
}

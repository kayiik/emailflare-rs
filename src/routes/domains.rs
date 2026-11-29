use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::CurrentUser;
use crate::error::{AppError, AppResult};
use crate::models::Domain;
use crate::state::SharedState;
use crate::util::{new_id, now_iso};

pub fn routes() -> Router<SharedState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/catalog", get(catalog))
        .route("/{id}", get(detail).delete(remove))
        .route("/{id}/dns", get(dns))
        .route("/{id}/verify", post(verify))
}

async fn catalog(State(state): State<SharedState>, user: CurrentUser) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let names = sqlx::query_as::<_, (String,)>("SELECT name FROM domains ORDER BY name ASC")
        .fetch_all(&state.db)
        .await?;
    Ok(Json(json!(names.into_iter().map(|(n,)| n).collect::<Vec<_>>())))
}

async fn list(State(state): State<SharedState>, user: CurrentUser) -> AppResult<Json<Vec<Domain>>> {
    user.require_admin()?;
    let rows = sqlx::query_as::<_, Domain>("SELECT * FROM domains ORDER BY created_at DESC")
        .fetch_all(&state.db)
        .await?;
    Ok(Json(rows))
}

async fn detail(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Domain>> {
    user.require_admin()?;
    Ok(Json(
        sqlx::query_as::<_, Domain>("SELECT * FROM domains WHERE id = ? LIMIT 1")
            .bind(&id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::not_found("Domain not found"))?,
    ))
}

#[derive(Debug, Deserialize)]
struct CreateDomainInput {
    name: String,
    #[serde(rename = "zoneName", default)]
    zone_name: Option<String>,
}

async fn create(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<CreateDomainInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    user.require_admin()?;
    let name = input.name.trim().to_ascii_lowercase();
    if name.len() < 3 || !name.contains('.') {
        return Err(AppError::bad_request("name must be a domain such as mail.example.com"));
    }

    let zone_name = input.zone_name.unwrap_or_else(|| name.clone());
    let zone_id = lookup_zone(&state, &zone_name).await?;
    let id = new_id();
    let now = now_iso();

    sqlx::query(
        "INSERT INTO domains (id, name, cf_zone_id, cf_subdomain_id, dkim_selector, return_path_domain, verified, dns_status, routing_status, created_at) VALUES (?, ?, ?, NULL, NULL, NULL, ?, ?, 'unknown', ?)",
    )
    .bind(&id)
    .bind(&name)
    .bind(zone_id.clone().unwrap_or_else(|| "local".into()))
    .bind(if state.cfg.auto_verify_domains { 1 } else { 0 })
    .bind(if zone_id.is_some() { "manual" } else { "unknown" })
    .bind(&now)
    .execute(&state.db)
    .await?;

    crate::audit::write_audit(&state, Some(&user.id), "domain.create", Some("domain"), Some(&id), Some(&name)).await?;

    Ok((StatusCode::CREATED, Json(json!({
        "id": id,
        "name": name,
        "verified": state.cfg.auto_verify_domains,
        "dns_status": if zone_id.is_some() { "manual" } else { "unknown" },
        "created_at": now,
    }))))
}

async fn dns(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let domain = sqlx::query_as::<_, Domain>("SELECT * FROM domains WHERE id = ? LIMIT 1")
        .bind(&id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Domain not found"))?;

    let records = json!([
        { "type": "TXT", "name": format!("send.{}", domain.name), "content": format!("v=spf1 include:_spf.mx.cloudflare.net ~all"), "ttl": 1 },
        { "type": "TXT", "name": format!("ef._domainkey.{}", domain.name), "content": "v=DKIM1; k=rsa; p=<public key from Cloudflare>", "ttl": 1 },
        { "type": "TXT", "name": format!("_dmarc.{}", domain.name), "content": format!("v=DMARC1; p=none; rua=mailto:dmarc@{}", domain.name), "ttl": 1 },
    ]);

    Ok(Json(json!({
        "domain": domain.name,
        "records": records,
        "note": "Records are placeholders unless Cloudflare is connected. With CF_API_TOKEN + CF_ACCOUNT_ID the real values are provisioned on the zone.",
    })))
}

async fn verify(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let domain = sqlx::query_as::<_, Domain>("SELECT * FROM domains WHERE id = ? LIMIT 1")
        .bind(&id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Domain not found"))?;

    let verified = if state.cfg.auto_verify_domains {
        true
    } else if state.cfg.cloudflare_ready() {
        lookup_zone(&state, &domain.name).await?.is_some()
    } else {
        false
    };

    if !verified {
        return Err(AppError::bad_request(
            "Could not verify domain. Set AUTO_VERIFY_DOMAINS=1 for local development or connect Cloudflare.",
        ));
    }

    sqlx::query("UPDATE domains SET verified = 1, dns_status = 'written' WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    crate::audit::write_audit(&state, Some(&user.id), "domain.verify", Some("domain"), Some(&id), None).await?;
    Ok(Json(json!({ "verified": true })))
}

async fn remove(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let result = sqlx::query("DELETE FROM domains WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("Domain not found"));
    }
    crate::audit::write_audit(&state, Some(&user.id), "domain.delete", Some("domain"), Some(&id), None).await?;
    Ok(Json(json!({ "deleted": true })))
}

/// Resolve a Cloudflare zone id for a hostname, when credentials are configured.
async fn lookup_zone(state: &SharedState, hostname: &str) -> AppResult<Option<String>> {
    let (Some(token), _) = (state.cfg.cf_api_token.as_deref(), state.cfg.cf_account_id.as_deref()) else {
        return Ok(None);
    };
    let response = state
        .http
        .get("https://api.cloudflare.com/client/v4/zones")
        .bearer_auth(token)
        .query(&[("name", hostname)])
        .send()
        .await?;
    if !response.status().is_success() {
        return Ok(None);
    }
    let payload: Value = response.json().await.unwrap_or_else(|_| json!({}));
    Ok(payload
        .pointer("/result/0/id")
        .and_then(Value::as_str)
        .map(str::to_string))
}
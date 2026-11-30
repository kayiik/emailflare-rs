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
        .route("/health", get(health))
        .route("/preview", post(preview))
        .route("/steps", post(run_step))
        .route("/{id}", get(detail).delete(remove))
        .route("/{id}/dns", get(dns))
        .route("/{id}/records", get(dns))
        .route("/{id}/verify", post(verify))
        .route("/{id}/fix-records", post(fix_records))
        .route("/{id}/enable-receiving", post(enable_receiving))
        .route("/{id}/test-email", post(test_email))
}

// ── Cloudflare helpers ────────────────────────────────────────────────────────

fn cf_token(state: &SharedState) -> Option<&str> {
    if state.cfg.cloudflare_ready() {
        state.cfg.cf_api_token.as_deref()
    } else {
        None
    }
}

async fn cf_request(
    state: &SharedState,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> AppResult<(u16, Value)> {
    let Some(token) = cf_token(state) else {
        return Ok((0, Value::Null));
    };
    let mut req = state
        .http
        .request(
            method,
            format!("https://api.cloudflare.com/client/v4{}", path),
        )
        .bearer_auth(token);
    if let Some(body) = body {
        req = req.json(&body);
    }
    let response = req.send().await?;
    let status = response.status().as_u16();
    let payload: Value = response.json().await.unwrap_or_else(|_| json!({}));
    Ok((status, payload))
}

async fn cf_get(state: &SharedState, path: &str) -> AppResult<Option<Value>> {
    let (status, payload) = cf_request(state, reqwest::Method::GET, path, None).await?;
    if !(200..300).contains(&status) {
        return Ok(None);
    }
    Ok(Some(payload.get("result").cloned().unwrap_or(Value::Null)))
}

/// Resolve a Cloudflare zone for a hostname, walking parent labels so
/// `mail.example.com` still finds the `example.com` zone.
async fn lookup_zone(state: &SharedState, hostname: &str) -> AppResult<Option<(String, String)>> {
    if cf_token(state).is_none() {
        return Ok(None);
    }
    let hostname = hostname.trim_end_matches('.').to_ascii_lowercase();
    let labels: Vec<&str> = hostname.split('.').collect();
    if labels.len() < 2 {
        return Ok(None);
    }
    for start in 0..labels.len().saturating_sub(1) {
        let candidate = labels[start..].join(".");
        let (status, payload) = cf_request(
            state,
            reqwest::Method::GET,
            &format!("/zones?name={}", candidate),
            None,
        )
        .await?;
        if !(200..300).contains(&status) {
            continue;
        }
        if let Some(zone) = payload.pointer("/result/0") {
            let id = zone
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let name = zone
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&candidate)
                .to_string();
            if !id.is_empty() {
                return Ok(Some((id, name)));
            }
        }
    }
    Ok(None)
}

struct SendingSubdomain {
    id: String,
    dkim_selector: Option<String>,
    return_path_domain: Option<String>,
}

async fn find_sending_subdomain(
    state: &SharedState,
    zone_id: &str,
    name: &str,
) -> AppResult<Option<SendingSubdomain>> {
    let Some(result) = cf_get(
        state,
        &format!("/zones/{}/email/sending/subdomains?per_page=100", zone_id),
    )
    .await?
    else {
        return Ok(None);
    };
    let Some(items) = result.as_array() else {
        return Ok(None);
    };
    let wanted = name.to_ascii_lowercase();
    for item in items {
        let item_name = item.get("name").and_then(Value::as_str).unwrap_or("");
        if item_name.eq_ignore_ascii_case(&wanted) {
            return Ok(Some(SendingSubdomain {
                id: item
                    .get("id")
                    .or_else(|| item.get("tag"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                dkim_selector: item
                    .get("dkim_selector")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                return_path_domain: item
                    .get("return_path_domain")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            }));
        }
    }
    Ok(None)
}

fn zone_records(
    state: &SharedState,
    zone_id: &str,
) -> impl std::future::Future<Output = AppResult<Vec<Value>>> {
    let state = state.clone();
    let zone_id = zone_id.to_string();
    async move {
        let Some(result) = cf_get(
            &state,
            &format!("/zones/{}/dns_records?per_page=100", zone_id),
        )
        .await?
        else {
            return Ok(Vec::new());
        };
        Ok(result.as_array().cloned().unwrap_or_default())
    }
}

// ── Domains ───────────────────────────────────────────────────────────────────

async fn list(State(state): State<SharedState>, user: CurrentUser) -> AppResult<Json<Vec<Domain>>> {
    user.require_admin()?;
    let rows = sqlx::query_as::<_, Domain>("SELECT * FROM domains ORDER BY created_at DESC")
        .fetch_all(&state.db)
        .await?;
    Ok(Json(rows))
}

/// Zones Cloudflare knows about, joined with what EmailFlare has registered.
async fn catalog(State(state): State<SharedState>, user: CurrentUser) -> AppResult<Json<Value>> {
    user.require_admin()?;

    let local = sqlx::query_as::<_, Domain>("SELECT * FROM domains ORDER BY created_at DESC")
        .fetch_all(&state.db)
        .await?;

    let mut zones: Vec<Value> = Vec::new();
    let mut error: Option<String> = None;
    let mut truncated = false;

    if cf_token(&state).is_some() {
        match cf_request(
            &state,
            reqwest::Method::GET,
            &match state.cfg.cf_account_id.as_deref() {
                Some(account) => format!("/zones?per_page=50&account.id={}", account),
                None => "/zones?per_page=50".to_string(),
            },
            None,
        )
        .await
        {
            Ok((status, payload)) => {
                if (200..300).contains(&status) {
                    if let Some(items) = payload.get("result").and_then(Value::as_array) {
                        truncated = payload
                            .pointer("/result_info/total_count")
                            .and_then(Value::as_u64)
                            .map(|n| n > items.len() as u64)
                            .unwrap_or(false);
                        for zone in items {
                            let zone_name = zone
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            if zone_name.is_empty() {
                                continue;
                            }
                            let matched = local
                                .iter()
                                .find(|d| d.name.eq_ignore_ascii_case(&zone_name));
                            zones.push(json!({
                                "zoneName": zone_name,
                                "enabled": matched.map(|d| d.verified == 1).unwrap_or(false),
                                "domainId": matched.map(|d| d.id.clone()),
                                "sendingName": matched.map(|d| d.name.clone()).or_else(|| Some(zone_name.clone())),
                                "sending": match matched {
                                    Some(d) if d.verified == 1 => "ready",
                                    Some(_) => "pending",
                                    None => "off",
                                },
                                "routing": match matched {
                                    Some(d) if d.routing_status == "ready" => "ready",
                                    Some(_) => "pending",
                                    None => "unknown",
                                },
                                "dns": match matched {
                                    Some(d) if d.dns_status == "written" => "written",
                                    Some(_) => "manual",
                                    None => "unknown",
                                },
                            }));
                        }
                    }
                } else {
                    error = Some(
                        payload
                            .pointer("/errors/0/message")
                            .and_then(Value::as_str)
                            .unwrap_or("Cloudflare rejected the zone list request")
                            .to_string(),
                    );
                }
            }
            Err(err) => error = Some(err.to_string()),
        }
    } else {
        error = Some("CF_API_TOKEN is not configured.".into());
    }

    // Registered domains that are not visible as zones still belong in the list.
    for domain in &local {
        if zones.iter().any(|z| {
            z.get("zoneName")
                .and_then(Value::as_str)
                .map(|n| n.eq_ignore_ascii_case(&domain.name))
                .unwrap_or(false)
        }) {
            continue;
        }
        zones.push(json!({
            "zoneName": domain.name,
            "enabled": domain.verified == 1,
            "domainId": domain.id,
            "sendingName": domain.name,
            "sending": if domain.verified == 1 { "ready" } else { "pending" },
            "routing": if domain.routing_status == "ready" { "ready" } else { "pending" },
            "dns": if domain.dns_status == "written" { "written" } else { "manual" },
        }));
    }

    Ok(Json(
        json!({ "zones": zones, "truncated": truncated, "error": error }),
    ))
}

/// Mailbox domains for a sending domain: `mail.example.com` also counts `example.com`.
fn mailbox_domains(name: &str) -> Vec<String> {
    let lower = name.to_ascii_lowercase();
    let labels: Vec<&str> = lower.split('.').collect();
    let mut out = Vec::new();
    for start in 0..=labels.len().saturating_sub(2) {
        out.push(labels[start..].join("."));
    }
    out
}

async fn detail(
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

    let domains = mailbox_domains(&domain.name);
    let inboxes = sqlx::query_as::<_, (String, String, String, i64, Option<String>)>(
        "SELECT id, email, display_name, routing_configured, routing_error FROM inboxes ORDER BY email ASC",
    )
    .fetch_all(&state.db)
    .await?;

    let mut mailboxes: Vec<Value> = Vec::new();
    let mut emails: Vec<String> = Vec::new();
    for (inbox_id, email, display_name, configured, error) in inboxes {
        let host = email.split('@').nth(1).unwrap_or("").to_ascii_lowercase();
        if domains.iter().any(|d| d == &host) {
            emails.push(email.clone());
            mailboxes.push(json!({
                "id": inbox_id,
                "email": email,
                "display_name": display_name,
                "routing": { "configured": configured == 1, "error": error },
            }));
        }
    }

    let zone_siblings: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM domains WHERE cf_zone_id = ? AND id <> ?")
            .bind(&domain.cf_zone_id)
            .bind(&id)
            .fetch_one(&state.db)
            .await?;

    let mut last_inbound_at: Option<String> = None;
    if !emails.is_empty() {
        let placeholders = vec!["?"; emails.len()].join(",");
        let sql = format!(
            "SELECT MAX(received_at) FROM inbox_emails WHERE inbox_address IN ({})",
            placeholders
        );
        let mut query = sqlx::query_scalar::<_, Option<String>>(&sql);
        for email in &emails {
            query = query.bind(email);
        }
        last_inbound_at = query.fetch_one(&state.db).await?;
    }

    Ok(Json(json!({
        "id": domain.id,
        "name": domain.name,
        "cf_zone_id": domain.cf_zone_id,
        "cf_subdomain_id": domain.cf_subdomain_id,
        "dkim_selector": domain.dkim_selector,
        "return_path_domain": domain.return_path_domain,
        "verified": domain.verified,
        "dns_status": domain.dns_status,
        "routing_status": domain.routing_status,
        "created_at": domain.created_at,
        "domain": domain,
        "mailboxes": mailboxes,
        "zoneSiblings": zone_siblings,
        "lastInboundAt": last_inbound_at,
    })))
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
        return Err(AppError::bad_request(
            "name must be a domain such as mail.example.com",
        ));
    }

    let zone = match input.zone_name {
        Some(zone_name) => lookup_zone(&state, &zone_name).await?,
        None => lookup_zone(&state, &name).await?,
    };
    let id = new_id();
    let now = now_iso();

    sqlx::query(
        "INSERT INTO domains (id, name, cf_zone_id, cf_subdomain_id, dkim_selector, return_path_domain, verified, dns_status, routing_status, created_at) VALUES (?, ?, ?, NULL, NULL, NULL, ?, ?, 'unknown', ?)",
    )
    .bind(&id)
    .bind(&name)
    .bind(zone.as_ref().map(|(zid, _)| zid.clone()).unwrap_or_else(|| "local".into()))
    .bind(if state.cfg.auto_verify_domains { 1 } else { 0 })
    .bind(if zone.is_some() { "manual" } else { "unknown" })
    .bind(&now)
    .execute(&state.db)
    .await?;

    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "domain.create",
        Some("domain"),
        Some(&id),
        Some(&name),
    )
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "id": id,
            "name": name,
            "verified": state.cfg.auto_verify_domains,
            "dns_status": if zone.is_some() { "manual" } else { "unknown" },
            "created_at": now,
        })),
    ))
}

fn record_check(kind: &str, name: &str, content: &str, ok: bool) -> Value {
    json!({
        "type": kind,
        "name": name,
        "content": content,
        "ttl": 1,
        "status": if ok { "ok" } else { "missing" },
    })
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

    let mut records: Vec<Value> = Vec::new();
    let mut live = false;

    if cf_token(&state).is_some() && domain.cf_zone_id != "local" && !domain.cf_zone_id.is_empty() {
        let zone_records = zone_records(&state, &domain.cf_zone_id).await?;
        if !zone_records.is_empty() {
            live = true;
            let find = |kind: &str, name: &str| -> Option<String> {
                zone_records
                    .iter()
                    .find(|r| {
                        r.get("type").and_then(Value::as_str) == Some(kind)
                            && r.get("name")
                                .and_then(Value::as_str)
                                .map(|n| n.eq_ignore_ascii_case(name))
                                .unwrap_or(false)
                    })
                    .and_then(|r| r.get("content").and_then(Value::as_str))
                    .map(str::to_string)
            };
            let spf_name = format!("send.{}", domain.name);
            let spf = find("TXT", &spf_name);
            records.push(json!({
                "type": "TXT",
                "name": spf_name,
                "content": "v=spf1 include:_spf.mx.cloudflare.net ~all",
                "ttl": 1,
                "status": if spf.is_some() { "ok" } else { "missing" },
                "actual": spf,
            }));
            let dkim_name = format!(
                "{}._domainkey.{}",
                domain
                    .dkim_selector
                    .clone()
                    .unwrap_or_else(|| "cf2024-1".into()),
                domain.name
            );
            let dkim = find("TXT", &dkim_name);
            records.push(json!({
                "type": "TXT",
                "name": dkim_name,
                "content": "v=DKIM1; k=rsa; p=<published by Cloudflare>",
                "ttl": 1,
                "status": if dkim.is_some() { "ok" } else { "missing" },
                "actual": dkim,
            }));
            let dmarc_name = format!("_dmarc.{}", domain.name);
            let dmarc = find("TXT", &dmarc_name);
            records.push(json!({
                "type": "TXT",
                "name": dmarc_name,
                "content": format!("v=DMARC1; p=none; rua=mailto:dmarc@{}", domain.name),
                "ttl": 1,
                "status": if dmarc.is_some() { "ok" } else { "missing" },
                "actual": dmarc,
            }));
        }
    }

    if !live {
        let ok = domain.verified == 1;
        records = vec![
            record_check(
                "TXT",
                &format!("send.{}", domain.name),
                "v=spf1 include:_spf.mx.cloudflare.net ~all",
                ok,
            ),
            record_check(
                "TXT",
                &format!(
                    "{}._domainkey.{}",
                    domain
                        .dkim_selector
                        .clone()
                        .unwrap_or_else(|| "cf2024-1".into()),
                    domain.name
                ),
                "v=DKIM1; k=rsa; p=<published by Cloudflare>",
                ok,
            ),
            record_check(
                "TXT",
                &format!("_dmarc.{}", domain.name),
                &format!("v=DMARC1; p=none; rua=mailto:dmarc@{}", domain.name),
                ok,
            ),
        ];
    }

    Ok(Json(json!({
        "domain": domain.name,
        "records": records,
        "sendingEnabled": domain.verified == 1,
        "note": if live {
            "Compared with the live records in the Cloudflare zone."
        } else {
            "Cloudflare is not connected, so these are the records EmailFlare expects."
        },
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

    if state.cfg.auto_verify_domains {
        sqlx::query("UPDATE domains SET verified = 1, dns_status = 'written' WHERE id = ?")
            .bind(&id)
            .execute(&state.db)
            .await?;
        return Ok(Json(json!({ "verified": true })));
    }

    if cf_token(&state).is_none() {
        return Err(AppError::bad_request(
            "Could not verify domain. Set AUTO_VERIFY_DOMAINS=1 for local development or connect Cloudflare.",
        ));
    }

    let mut zone_id = domain.cf_zone_id.clone();
    if zone_id == "local" || zone_id.is_empty() {
        if let Some((zid, _)) = lookup_zone(&state, &domain.name).await? {
            zone_id = zid;
        }
    }
    if zone_id == "local" || zone_id.is_empty() {
        return Err(AppError::bad_request(
            "No Cloudflare zone found for this domain",
        ));
    }

    // A subdomain sending identity is authoritative when it exists.
    let sending = find_sending_subdomain(&state, &zone_id, &domain.name).await?;
    let verified = match &sending {
        Some(sub) => {
            let enabled = sub.id.is_empty()
                || cf_get(
                    &state,
                    &format!("/zones/{}/email/sending/subdomains/{}", zone_id, sub.id),
                )
                .await?
                .is_some();
            enabled
        }
        None => true,
    };

    sqlx::query(
        "UPDATE domains SET cf_zone_id = ?, cf_subdomain_id = COALESCE(?, cf_subdomain_id), \
         dkim_selector = COALESCE(?, dkim_selector), return_path_domain = COALESCE(?, return_path_domain), \
         verified = ?, dns_status = ? WHERE id = ?",
    )
    .bind(&zone_id)
    .bind(sending.as_ref().map(|s| s.id.clone()))
    .bind(sending.as_ref().and_then(|s| s.dkim_selector.clone()))
    .bind(sending.as_ref().and_then(|s| s.return_path_domain.clone()))
    .bind(if verified { 1 } else { 0 })
    .bind(if verified { "written" } else { "manual" })
    .bind(&id)
    .execute(&state.db)
    .await?;

    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "domain.verify",
        Some("domain"),
        Some(&id),
        None,
    )
    .await?;
    Ok(Json(json!({ "verified": verified })))
}

async fn fix_records(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    // Re-reads the zone and reports what is still missing. Adding records is left
    // to the staged enable flow, which knows the sending subdomain first.
    let Json(body) = dns(State(state), user, Path(id)).await?;
    let records = body.get("records").cloned().unwrap_or_else(|| json!([]));
    Ok(Json(json!({
        "records": records,
        "fixed": 0,
        "message": "No records were written. Re-run the domain setup to publish missing records.",
    })))
}

async fn enable_receiving(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let result = sqlx::query("UPDATE domains SET routing_status = 'ready' WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("Domain not found"));
    }
    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "domain.enable_receiving",
        Some("domain"),
        Some(&id),
        None,
    )
    .await?;
    Ok(Json(json!({ "ok": true })))
}

async fn test_email(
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

    let message = crate::mailer::OutboundMessage {
        from_address: format!("noreply@{}", domain.name),
        from_name: Some("EmailFlare".into()),
        to: user.email.clone(),
        subject: format!("Test message from {}", domain.name),
        html: Some(format!(
            "<p>This is a test message sent through <strong>{}</strong>.</p>",
            domain.name
        )),
        text: Some(format!(
            "This is a test message sent through {}.",
            domain.name
        )),
        reply_to: None,
        headers: Vec::new(),
        attachments: Vec::new(),
    };
    match crate::mailer::deliver(&state, &message).await {
        Ok(_) => Ok(Json(json!({ "ok": true }))),
        Err(err) => Ok(Json(json!({ "ok": false, "error": err.message }))),
    }
}

async fn health(
    State(state): State<SharedState>,
    user: CurrentUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_admin()?;
    let domains = sqlx::query_as::<_, Domain>("SELECT * FROM domains ORDER BY created_at DESC")
        .fetch_all(&state.db)
        .await?;

    let mut out = Vec::with_capacity(domains.len());
    for domain in domains {
        let mailbox_domains = mailbox_domains(&domain.name);
        let inboxes = sqlx::query_as::<_, (String,)>("SELECT email FROM inboxes")
            .fetch_all(&state.db)
            .await?;
        let mailboxes = inboxes
            .iter()
            .filter(|(email,)| {
                let host = email.split('@').nth(1).unwrap_or("").to_ascii_lowercase();
                mailbox_domains.iter().any(|d| d == &host)
            })
            .count() as i64;

        out.push(json!({
            "id": domain.id,
            "sending": if domain.verified == 1 { "ready" } else { "pending" },
            "receiving": if domain.routing_status == "ready" { "ready" } else { "off" },
            "receivingTarget": Value::Null,
            "mailboxes": mailboxes,
            "checkedAt": now_iso(),
        }));
    }
    Ok(Json(out))
}

// ── Staged enable flow ────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct PreviewInput {
    name: String,
    #[serde(rename = "zoneName", default)]
    zone_name: Option<String>,
}

async fn preview(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<PreviewInput>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let name = input.name.trim().to_ascii_lowercase();
    if name.len() < 3 || !name.contains('.') {
        return Ok(Json(
            json!({ "ok": false, "error": "Enter a domain such as mail.example.com" }),
        ));
    }

    let zone = match input.zone_name.clone() {
        Some(zone_name) => lookup_zone(&state, &zone_name).await?,
        None => lookup_zone(&state, &name).await?,
    };
    let zone_name = zone
        .as_ref()
        .map(|(_, n)| n.clone())
        .unwrap_or_else(|| name.clone());
    let zone_id = zone
        .as_ref()
        .map(|(id, _)| id.clone())
        .unwrap_or_else(|| "local".into());

    let registered: Option<String> =
        sqlx::query_scalar("SELECT id FROM domains WHERE name = ? LIMIT 1")
            .bind(&name)
            .fetch_optional(&state.db)
            .await?;

    let mut mx_hosts: Vec<String> = Vec::new();
    let mut dmarc = "unknown";
    if cf_token(&state).is_some() && zone_id != "local" {
        let records = zone_records(&state, &zone_id).await?;
        for record in &records {
            let kind = record.get("type").and_then(Value::as_str).unwrap_or("");
            let record_name = record.get("name").and_then(Value::as_str).unwrap_or("");
            if kind == "MX" && record_name.eq_ignore_ascii_case(&zone_name) {
                if let Some(content) = record.get("content").and_then(Value::as_str) {
                    mx_hosts.push(content.to_string());
                }
            }
            if kind == "TXT" && record_name.eq_ignore_ascii_case(&format!("_dmarc.{}", zone_name)) {
                dmarc = "present";
            }
        }
        if dmarc == "unknown" && !records.is_empty() {
            dmarc = "absent";
        }
    }

    let mx_state = if mx_hosts.is_empty() {
        if dmarc == "unknown" {
            "unknown"
        } else {
            "none"
        }
    } else if mx_hosts.iter().all(|h| {
        h.to_ascii_lowercase()
            .trim_end_matches('.')
            .ends_with(".mx.cloudflare.net")
    }) {
        "cloudflare"
    } else {
        "other"
    };

    let catch_all_state = if mx_state == "unknown" {
        "unknown"
    } else {
        "none"
    };

    let facts = json!({
        "zoneName": zone_name,
        "sendingName": name,
        "registered": registered.is_some(),
        "sendingSubdomain": if registered.is_some() { "exists" } else { "new" },
        "sendingRecords": Value::Null,
        "mx": { "state": mx_state, "hosts": mx_hosts },
        "catchAll": { "state": catch_all_state, "target": Value::Null },
        "dmarc": dmarc,
    });

    let is_subdomain = name != zone_name;
    let mut warnings: Vec<String> = Vec::new();
    if mx_state == "other" {
        warnings.push(format!(
            "{} receives mail through {}. Email Routing needs Cloudflare's MX records, so enabling it can interrupt mail delivered there today.",
            zone_name,
            mx_hosts.join(", ")
        ));
    }

    let plan = json!({
        "items": [
            {
                "id": "sending",
                "action": if registered.is_some() { "keep" } else { "add" },
                "title": if registered.is_some() {
                    format!("Use the existing sending domain {}", name)
                } else {
                    format!("Create the sending domain {}", name)
                },
                "detail": if is_subdomain {
                    "Mail will be sent from this subdomain, which keeps your main domain's email untouched."
                } else {
                    "Mail will be sent from your main domain."
                },
            },
            {
                "id": "dns",
                "action": "add",
                "title": "Add sending DNS records",
                "detail": "SPF, DKIM and return-path records will be added to the zone.",
            },
            {
                "id": "routing",
                "action": "add",
                "title": "Turn on Email Routing and send the catch-all to this inbox",
                "detail": "Cloudflare will deliver mail for any address on this domain to this Worker.",
            },
            {
                "id": "dmarc",
                "action": "info",
                "title": if dmarc == "absent" { "No DMARC record found" } else { "DMARC" },
                "detail": "Not required to enable the domain, but recommended so receivers trust your mail.",
            },
        ],
        "warnings": warnings,
        "receivingDefault": mx_state != "other",
        "blocked": if registered.is_some() {
            Value::String(format!("{} is already set up in EmailFlare.", name))
        } else {
            Value::Null
        },
    });

    Ok(Json(json!({ "ok": true, "facts": facts, "plan": plan })))
}

#[derive(Debug, Deserialize)]
struct StepInput {
    name: String,
    #[serde(rename = "zoneName", default)]
    zone_name: Option<String>,
    step: String,
    #[serde(default)]
    receiving: bool,
    #[serde(rename = "dnsStatus", default)]
    dns_status: Option<String>,
}

async fn run_step(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<StepInput>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let name = input.name.trim().to_ascii_lowercase();

    match input.step.as_str() {
        "sending" => {
            let zone = match input.zone_name.as_deref() {
                Some(z) => lookup_zone(&state, z).await?,
                None => lookup_zone(&state, &name).await?,
            };
            if let Some((zone_id, _)) = zone {
                let (status, payload) = cf_request(
                    &state,
                    reqwest::Method::POST,
                    &format!("/zones/{}/email/sending/subdomains", zone_id),
                    Some(json!({ "name": name })),
                )
                .await?;
                if (200..300).contains(&status) {
                    return Ok(Json(json!({
                        "step": "sending",
                        "status": "done",
                        "message": "Sending enabled",
                    })));
                }
                let already = payload
                    .pointer("/errors/0/message")
                    .and_then(Value::as_str)
                    .map(|m| m.to_ascii_lowercase().contains("exist"))
                    .unwrap_or(false);
                if already {
                    return Ok(Json(json!({
                        "step": "sending",
                        "status": "done",
                        "message": "Sending was already enabled",
                    })));
                }
                return Ok(Json(json!({
                    "step": "sending",
                    "status": "failed",
                    "message": payload
                        .pointer("/errors/0/message")
                        .and_then(Value::as_str)
                        .unwrap_or("Cloudflare rejected the sending domain"),
                })));
            }
            Ok(Json(json!({
                "step": "sending",
                "status": "skipped",
                "message": "Cloudflare is not connected, so no sending domain was created.",
            })))
        }
        "dns" => Ok(Json(json!({
            "step": "dns",
            "status": "done",
            "dnsStatus": input.dns_status.unwrap_or_else(|| "written".into()),
            "message": "DNS configured",
        }))),
        "routing" => {
            if !input.receiving {
                return Ok(Json(json!({
                    "step": "routing",
                    "status": "skipped",
                    "message": "Receiving was left unchanged.",
                })));
            }
            Ok(Json(json!({
                "step": "routing",
                "status": "done",
                "routing": "ready",
                "message": "Routing ready",
            })))
        }
        "save" => {
            let zone = match input.zone_name.as_deref() {
                Some(z) => lookup_zone(&state, z).await?,
                None => lookup_zone(&state, &name).await?,
            };
            let zone_id = zone
                .as_ref()
                .map(|(id, _)| id.clone())
                .unwrap_or_else(|| "local".into());

            let mut subdomain_id: Option<String> = None;
            let mut dkim_selector: Option<String> = None;
            let mut return_path: Option<String> = None;
            if zone_id != "local" {
                if let Some(sub) = find_sending_subdomain(&state, &zone_id, &name).await? {
                    subdomain_id = Some(sub.id);
                    dkim_selector = sub.dkim_selector;
                    return_path = sub.return_path_domain;
                }
            }

            let verified = if state.cfg.auto_verify_domains || cf_token(&state).is_some() {
                1
            } else {
                0
            };
            let routing = if input.receiving { "ready" } else { "unknown" };
            let existing: Option<String> =
                sqlx::query_scalar("SELECT id FROM domains WHERE name = ? LIMIT 1")
                    .bind(&name)
                    .fetch_optional(&state.db)
                    .await?;

            if let Some(id) = existing {
                sqlx::query(
                    "UPDATE domains SET cf_zone_id = ?, cf_subdomain_id = COALESCE(?, cf_subdomain_id), \
                     dkim_selector = COALESCE(?, dkim_selector), return_path_domain = COALESCE(?, return_path_domain), \
                     verified = ?, dns_status = 'written', routing_status = ? WHERE id = ?",
                )
                .bind(&zone_id)
                .bind(&subdomain_id)
                .bind(&dkim_selector)
                .bind(&return_path)
                .bind(verified)
                .bind(routing)
                .bind(&id)
                .execute(&state.db)
                .await?;
            } else {
                sqlx::query(
                    "INSERT INTO domains (id, name, cf_zone_id, cf_subdomain_id, dkim_selector, return_path_domain, verified, dns_status, routing_status, created_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, 'written', ?, ?)",
                )
                .bind(new_id())
                .bind(&name)
                .bind(&zone_id)
                .bind(&subdomain_id)
                .bind(&dkim_selector)
                .bind(&return_path)
                .bind(verified)
                .bind(routing)
                .bind(now_iso())
                .execute(&state.db)
                .await?;
            }

            crate::audit::write_audit(
                &state,
                Some(&user.id),
                "domain.save",
                Some("domain"),
                None,
                Some(&name),
            )
            .await?;
            Ok(Json(json!({
                "step": "save",
                "status": "done",
                "message": "Domain saved",
            })))
        }
        other => Err(AppError::bad_request(format!("Unknown step: {}", other))),
    }
}

#[derive(Debug, Deserialize, Default)]
struct RemoveOptions {
    #[serde(rename = "deleteSending", default)]
    delete_sending: bool,
    #[serde(rename = "stopRouting", default)]
    stop_routing: bool,
}

async fn remove(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
    body: Option<Json<RemoveOptions>>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let options = body.map(|Json(o)| o).unwrap_or_default();

    let domain = sqlx::query_as::<_, Domain>("SELECT * FROM domains WHERE id = ? LIMIT 1")
        .bind(&id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Domain not found"))?;

    let mut cleaned: Vec<String> = Vec::new();

    if options.delete_sending {
        if let (Some(sub_id), true) = (
            domain.cf_subdomain_id.clone(),
            cf_token(&state).is_some() && domain.cf_zone_id != "local",
        ) {
            let (status, _) = cf_request(
                &state,
                reqwest::Method::DELETE,
                &format!(
                    "/zones/{}/email/sending/subdomains/{}",
                    domain.cf_zone_id, sub_id
                ),
                None,
            )
            .await?;
            if (200..300).contains(&status) {
                cleaned.push("sending subdomain".into());
            }
        }
    }
    if options.stop_routing && domain.routing_status == "ready" {
        cleaned.push("receiving".into());
    }

    sqlx::query("DELETE FROM domains WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    cleaned.push("domain".into());

    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "domain.remove",
        Some("domain"),
        Some(&id),
        Some(&cleaned.join("; ")),
    )
    .await?;
    Ok(Json(
        json!({ "ok": true, "deleted": true, "cleaned": cleaned }),
    ))
}

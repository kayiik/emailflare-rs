use std::collections::BTreeMap;

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::SqlitePool;

use crate::auth::ApiKeyAuth;
use crate::error::{AppError, AppResult};
use crate::mailer::{self, OutboundMessage};
use crate::models::Template;
use crate::render::{apply_variables, instrument_tracking, render_layout};
use crate::state::SharedState;
use crate::util::{is_email, new_id, now_iso};

#[derive(Debug, Deserialize, Serialize)]
pub struct SendInput {
    pub from: String,
    #[serde(rename = "fromName", default)]
    pub from_name: Option<String>,
    pub to: ToField,
    #[serde(rename = "replyTo", default)]
    pub reply_to: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub html: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(rename = "templateId", default)]
    pub template_id: Option<String>,
    #[serde(rename = "templateSlug", default)]
    pub template_slug: Option<String>,
    #[serde(default)]
    pub variables: Option<Map<String, Value>>,
    #[serde(rename = "themeId", default)]
    pub theme_id: Option<String>,
    #[serde(rename = "listId", default)]
    pub list_id: Option<String>,
    #[serde(rename = "listUnsubscribe", default)]
    pub list_unsubscribe: Option<String>,
    #[serde(rename = "listUnsubscribePost", default)]
    pub list_unsubscribe_post: Option<bool>,
    #[serde(default)]
    pub track: Option<bool>,
    #[serde(rename = "sendAt", default)]
    pub send_at: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ToField {
    One(String),
    Many(Vec<String>),
}

impl ToField {
    pub fn list(&self) -> Vec<String> {
        match self {
            ToField::One(s) => vec![s.clone()],
            ToField::Many(v) => v.clone(),
        }
    }
}

pub async fn execute_send(
    state: &SharedState,
    key: &ApiKeyAuth,
    body: &SendInput,
    idempotency_key: Option<&str>,
    origin: &str,
) -> AppResult<(StatusCode, Value)> {
    let from = body.from.trim().to_ascii_lowercase();
    if !is_email(&from) {
        return Err(AppError::bad_request("from must be a valid email address"));
    }

    // A key bound to a user is that mailbox owner, not a global sender: it may
    // only send from a mailbox it is a member of, whatever its scope is.
    if let Some(bound_user) = key.user_id.as_deref() {
        let allowed: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM inboxes i JOIN inbox_members im ON i.id = im.inbox_id \
             WHERE im.user_id = ? AND i.email = ? LIMIT 1",
        )
        .bind(bound_user)
        .bind(&from)
        .fetch_optional(&state.db)
        .await?;
        if allowed.is_none() {
            return Err(AppError::forbidden(
                "This token can only send from its own mailboxes",
            ));
        }
    }

    let mut recipients: Vec<String> = body
        .to
        .list()
        .into_iter()
        .map(|r| r.trim().to_ascii_lowercase())
        .filter(|r| !r.is_empty())
        .collect();
    recipients.sort();
    recipients.dedup();
    if recipients.is_empty() {
        return Err(AppError::bad_request("to is required"));
    }
    if recipients.len() > 50 {
        return Err(AppError::bad_request("to accepts at most 50 recipients"));
    }
    if let Some(bad) = recipients.iter().find(|r| !is_email(r)) {
        return Err(AppError::bad_request(format!("invalid recipient: {}", bad)));
    }

    if body.template_id.is_none()
        && body.template_slug.is_none()
        && body.html.is_none()
        && body.text.is_none()
    {
        return Err(AppError::bad_request(
            "Provide templateId, templateSlug, or at least one of html/text",
        ));
    }

    // Idempotency: replay the stored result for the same key + idempotency key.
    if let Some(idem) = idempotency_key {
        if let Some(log) = sqlx::query_as::<_, crate::models::EmailLog>(
            "SELECT * FROM email_logs WHERE idempotency_key = ? AND api_key_id = ? LIMIT 1",
        )
        .bind(idem)
        .bind(&key.key_id)
        .fetch_optional(&state.db)
        .await?
        {
            let results = vec![json!({
                "to": log.to_address,
                "cfId": log.cf_message_id,
            })];
            return Ok((
                StatusCode::OK,
                json!({ "cached": true, "results": results }),
            ));
        }
    }

    // Scheduling: defer delivery through the background scheduler.
    let send_at = body.send_at.as_deref().and_then(|s| {
        chrono::DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|dt| dt.with_timezone(&chrono::Utc))
    });
    if !key.is_test {
        if let Some(at) = send_at {
            if at.timestamp_millis() > chrono::Utc::now().timestamp_millis() + 5_000 {
                let id = new_id();
                sqlx::query(
                    "INSERT INTO scheduled_sends (id, api_key_id, payload, idempotency_key, send_at, status, created_at) VALUES (?, ?, ?, ?, ?, 'pending', ?)",
                )
                .bind(&id)
                .bind(&key.key_id)
                .bind(serde_json::to_string(body)?)
                .bind(idempotency_key)
                .bind(at.to_rfc3339())
                .bind(now_iso())
                .execute(&state.db)
                .await?;
                return Ok((
                    StatusCode::ACCEPTED,
                    json!({ "scheduled": true, "id": id, "sendAt": at.to_rfc3339() }),
                ));
            }
        }
    }

    // ── Template resolution ──────────────────────────────────────────────────
    let vars = body.variables.clone().unwrap_or_default();
    let mut html = body.html.clone();
    let mut text = body.text.clone();
    let mut subject = body.subject.clone().unwrap_or_default();
    let mut template_id: Option<String> = None;
    let mut domain_id: Option<String> = None;

    if body.template_slug.is_some() || body.template_id.is_some() {
        let template = sqlx::query_as::<_, Template>(
            "SELECT * FROM templates WHERE slug = ? OR id = ? LIMIT 1",
        )
        .bind(body.template_slug.as_deref().unwrap_or(""))
        .bind(body.template_id.as_deref().unwrap_or(""))
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Template not found"))?;

        subject = apply_variables(body.subject.as_deref().unwrap_or(&template.subject), &vars);
        if let Some(layout) = template.layout.as_deref() {
            html = Some(render_layout(layout, &vars, "EmailFlare"));
        } else {
            html = Some(apply_variables(&template.html_body, &vars));
        }
        text = template
            .text_body
            .as_ref()
            .map(|t| apply_variables(t, &vars));
        template_id = Some(template.id);
        domain_id = template.domain_id;
    }

    if domain_id.is_none() {
        domain_id = resolve_domain_id(&state.db, &from).await?;
    }

    if key.scope != "global" {
        let allowed = domain_id
            .as_deref()
            .map(|d| key.authorize_domain(d))
            .unwrap_or(false);
        if !allowed {
            return Err(AppError::forbidden(
                "API key not authorized for this domain",
            ));
        }
    }

    let origin = origin.trim_end_matches('/');
    let mut results = Vec::with_capacity(recipients.len());
    let mut success_count = 0i64;

    for recipient in recipients {
        if let Some(reason) = check_suppressed(&state.db, &recipient).await? {
            results.push(json!({ "to": recipient, "error": format!("Suppressed: {}", reason) }));
            continue;
        }

        let mut headers: BTreeMap<String, String> = BTreeMap::new();
        if body.list_id.is_some() || body.list_unsubscribe.is_some() {
            let token = new_id();
            sqlx::query(
                "INSERT INTO unsubscribe_tokens (token, email, list_id, created_at) VALUES (?, ?, ?, ?)",
            )
            .bind(&token)
            .bind(&recipient)
            .bind(&body.list_id)
            .bind(now_iso())
            .execute(&state.db)
            .await?;
            let url = body
                .list_unsubscribe
                .clone()
                .unwrap_or_else(|| format!("{}/v1/unsubscribe?token={}", origin, token));
            headers.insert("List-Unsubscribe".into(), format!("<{}>", url));
            if body.list_unsubscribe_post.unwrap_or(false) {
                headers.insert(
                    "List-Unsubscribe-Post".into(),
                    "List-Unsubscribe=One-Click".into(),
                );
            }
        }

        // The log row is created up front so tracking events can point at it.
        let log_id = new_id();
        let mut out_html = html.clone();
        if body.track.unwrap_or(false) {
            if let Some(h) = out_html.clone() {
                let token = new_id();
                sqlx::query(
                    "INSERT INTO email_events (id, email_log_id, token, kind, url, created_at) VALUES (?, ?, ?, 'issued', NULL, ?)",
                )
                .bind(new_id())
                .bind(&log_id)
                .bind(&token)
                .bind(now_iso())
                .execute(&state.db)
                .await?;

                let (instrumented, targets) = instrument_tracking(&h, origin, &token);
                for url in targets {
                    sqlx::query(
                        "INSERT INTO email_events (id, email_log_id, token, kind, url, created_at) VALUES (?, ?, ?, 'issued_link', ?, ?)",
                    )
                    .bind(new_id())
                    .bind(&log_id)
                    .bind(&token)
                    .bind(&url)
                    .bind(now_iso())
                    .execute(&state.db)
                    .await?;
                }
                out_html = Some(instrumented);
            }
        }

        let msg = OutboundMessage {
            from_address: from.clone(),
            from_name: body.from_name.clone(),
            to: recipient.clone(),
            subject: subject.clone(),
            html: out_html.clone(),
            text: text.clone(),
            reply_to: body.reply_to.clone(),
            headers: headers.into_iter().collect(),
            attachments: Vec::new(),
        };

        let delivery = if key.is_test {
            Ok(mailer::Delivery {
                id: format!("test-{}", new_id()),
            })
        } else {
            mailer::deliver(state, &msg).await
        };

        match delivery {
            Ok(delivery) => {
                sqlx::query(
                    "INSERT INTO email_logs (id, to_address, from_address, subject, status, cf_message_id, domain_id, template_id, api_key_id, idempotency_key, error, is_test, html_body, text_body, sent_at) VALUES (?, ?, ?, ?, 'sent', ?, ?, ?, ?, ?, NULL, ?, ?, ?, ?)",
                )
                .bind(&log_id)
                .bind(&recipient)
                .bind(&from)
                .bind(&subject)
                .bind(&delivery.id)
                .bind(&domain_id)
                .bind(&template_id)
                .bind(&key.key_id)
                .bind(idempotency_key)
                .bind(if key.is_test { 1 } else { 0 })
                .bind(if key.is_test { out_html } else { None })
                .bind(if key.is_test { text.clone() } else { None })
                .bind(now_iso())
                .execute(&state.db)
                .await?;

                crate::webhooks::dispatch(
                    state,
                    "email.sent",
                    json!({ "id": log_id, "to": recipient, "from": from, "subject": subject }),
                );
                results.push(json!({ "to": recipient, "cfId": delivery.id }));
                success_count += 1;
            }
            Err(err) => {
                let message = err.message.clone();
                let log_id = new_id();
                sqlx::query(
                    "INSERT INTO email_logs (id, to_address, from_address, subject, status, cf_message_id, domain_id, template_id, api_key_id, idempotency_key, error, is_test, sent_at) VALUES (?, ?, ?, ?, 'failed', NULL, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(&log_id)
                .bind(&recipient)
                .bind(&from)
                .bind(&subject)
                .bind(&domain_id)
                .bind(&template_id)
                .bind(&key.key_id)
                .bind(idempotency_key)
                .bind(&message)
                .bind(if key.is_test { 1 } else { 0 })
                .bind(now_iso())
                .execute(&state.db)
                .await?;
                crate::webhooks::dispatch(
                    state,
                    "email.failed",
                    json!({ "id": log_id, "to": recipient, "from": from, "subject": subject, "error": message }),
                );
                results.push(json!({ "to": recipient, "error": message }));
            }
        }
    }

    if success_count > 0 {
        sqlx::query(
            "UPDATE api_keys SET last_used_at = ?, send_count = send_count + ? WHERE id = ?",
        )
        .bind(now_iso())
        .bind(success_count)
        .bind(&key.key_id)
        .execute(&state.db)
        .await?;
    }

    let all_failed = results
        .iter()
        .all(|r| r.get("error").and_then(Value::as_str).is_some());
    let status = if all_failed {
        StatusCode::BAD_GATEWAY
    } else {
        StatusCode::OK
    };
    Ok((status, json!({ "results": results })))
}

/// Resolve the domain row for a sender address. The longest matching registered
/// domain wins, so `hello@mail.example.com` prefers `mail.example.com` over
/// `example.com`, and a subdomain of a registered domain still resolves.
pub async fn resolve_domain_id(db: &SqlitePool, from_address: &str) -> AppResult<Option<String>> {
    let domain = from_address
        .split('@')
        .nth(1)
        .unwrap_or("")
        .to_ascii_lowercase();
    if domain.is_empty() {
        return Ok(None);
    }
    let candidates: Vec<(String, String)> = sqlx::query_as("SELECT id, name FROM domains")
        .fetch_all(db)
        .await?;
    let mut best: Option<(usize, String)> = None;
    for (id, name) in candidates {
        let name = name.to_ascii_lowercase();
        let matches = domain == name || domain.ends_with(&format!(".{}", name));
        if matches
            && best
                .as_ref()
                .map(|(len, _)| name.len() > *len)
                .unwrap_or(true)
        {
            best = Some((name.len(), id));
        }
    }
    Ok(best.map(|(_, id)| id))
}

/// Return the suppression reason for an address, if any.
pub async fn check_suppressed(db: &SqlitePool, email: &str) -> AppResult<Option<String>> {
    Ok(
        sqlx::query_scalar::<_, String>("SELECT reason FROM suppressions WHERE email = ? LIMIT 1")
            .bind(email.to_ascii_lowercase())
            .fetch_optional(db)
            .await?,
    )
}

/// Rebuild an ApiKeyAuth from a stored row (used by the scheduled-send worker).
pub async fn api_key_from_id(state: &SharedState, key_id: &str) -> AppResult<Option<ApiKeyAuth>> {
    let Some(key) = sqlx::query_as::<_, crate::models::ApiKey>(
        "SELECT * FROM api_keys WHERE id = ? AND active = 1 LIMIT 1",
    )
    .bind(key_id)
    .fetch_optional(&state.db)
    .await?
    else {
        return Ok(None);
    };
    let mut allowed = Vec::new();
    if key.scope != "global" {
        allowed = sqlx::query_scalar::<_, String>(
            "SELECT domain_id FROM api_key_domains WHERE api_key_id = ?",
        )
        .bind(&key.id)
        .fetch_all(&state.db)
        .await?;
    }
    Ok(Some(ApiKeyAuth {
        key_id: key.id,
        scope: key.scope,
        allowed_domain_ids: allowed,
        is_test: key.key_type == "test",
        user_id: key.user_id,
    }))
}

pub async fn deliver_scheduled(state: &SharedState, id: &str) -> AppResult<()> {
    let row = sqlx::query_as::<_, (String, String, Option<String>, String)>(
        "SELECT api_key_id, payload, idempotency_key, send_at FROM scheduled_sends WHERE id = ? AND status = 'pending' LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;

    let Some((api_key_id, payload, idempotency_key, _)) = row else {
        return Ok(());
    };

    if let Some(key) = api_key_from_id(state, &api_key_id).await? {
        let body: SendInput = serde_json::from_str(&payload).map_err(|e| {
            crate::error::report_internal("scheduled_payload", "invalid_stored_json");
            AppError::bad_request(format!("invalid scheduled payload: {}", e))
        })?;
        let origin = state.cfg.public_url.clone();
        let (status, _) =
            execute_send(state, &key, &body, idempotency_key.as_deref(), &origin).await?;
        let new_status = if status == StatusCode::ACCEPTED {
            "pending"
        } else {
            "sent"
        };
        sqlx::query("UPDATE scheduled_sends SET status = ? WHERE id = ?")
            .bind(new_status)
            .bind(id)
            .execute(&state.db)
            .await?;
    } else {
        sqlx::query("UPDATE scheduled_sends SET status = 'failed' WHERE id = ?")
            .bind(id)
            .execute(&state.db)
            .await?;
    }
    Ok(())
}

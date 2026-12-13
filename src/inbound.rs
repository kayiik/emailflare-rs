use mail_parser::{Address, HeaderName, HeaderValue, Message, MessageParser, PartType};

use crate::error::{AppError, AppResult};
use crate::state::SharedState;
use crate::threading::{
    parse_thread_token, resolve_thread_id, strip_thread_token, thread_message_id, upsert_person,
    LARGE_BODY_THRESHOLD,
};
use crate::util::{is_email, new_id, now_iso, sanitize_filename};

pub struct InboundOutcome {
    pub kind: &'static str,
    pub email_id: Option<String>,
    pub thread_id: Option<String>,
}

fn header_value_text(value: &HeaderValue) -> Option<String> {
    match value {
        HeaderValue::Text(text) => Some(text.to_string()),
        HeaderValue::TextList(list) => list.first().map(|s| s.to_string()),
        HeaderValue::Address(address) => address
            .first()
            .and_then(|a| a.address.as_ref())
            .map(|s| s.to_string()),
        _ => None,
    }
}

fn header_text(message: &Message, name: &str) -> Option<String> {
    message.header(name).and_then(header_value_text)
}

/// Verdict for one mechanism (`spf`, `dkim`, `dmarc`) from the topmost
/// `Authentication-Results` header.
///
/// Each hop prepends its own header, so the first occurrence is the one added
/// closest to us. Anything further down was written before the message reached
/// us and is under the sender's control.
fn auth_verdict(message: &Message, mechanism: &str) -> Option<String> {
    let raw = message
        .headers()
        .iter()
        .find(|h| {
            h.name
                .to_string()
                .eq_ignore_ascii_case("authentication-results")
        })
        .and_then(|h| header_value_text(&h.value))?;
    auth_clause(&raw, mechanism)
}

/// Pull `mechanism=verdict` out of an `Authentication-Results` value.
fn auth_clause(raw: &str, mechanism: &str) -> Option<String> {
    raw.split(';').find_map(|clause| {
        let rest = clause.trim().strip_prefix(mechanism)?.strip_prefix('=')?;
        let token = rest
            .split(|c: char| c.is_whitespace() || c == '(' || c == ',')
            .next()?
            .trim_matches('"');
        (!token.is_empty()).then(|| token.to_ascii_lowercase())
    })
}

fn first_mailbox(address: Option<&Address>) -> Option<(Option<String>, Option<String>)> {
    let mailbox = address?.first()?;
    Some((
        mailbox.name.as_ref().map(|s| s.to_string()),
        mailbox.address.as_ref().map(|s| s.to_string()),
    ))
}

fn looks_like_bounce(message: &Message, text: &str) -> bool {
    let content_type = header_text(message, "content-type")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let subject = message.subject().unwrap_or_default().to_ascii_lowercase();
    content_type.contains("multipart/report")
        || subject.contains("delivery status notification")
        || subject.contains("undelivered mail")
        || subject.contains("mail delivery failed")
        || subject.contains("returned mail")
        || text.contains("delivery status notification")
        || text.contains("reporting-mta")
}

fn looks_like_complaint(message: &Message, text: &str) -> bool {
    let subject = message.subject().unwrap_or_default().to_ascii_lowercase();
    let from = first_mailbox(message.from())
        .and_then(|(_, email)| email)
        .unwrap_or_default()
        .to_ascii_lowercase();
    text.contains("this is a complaint")
        || subject.contains("complaint")
        || from.starts_with("complaint")
        || from.starts_with("abuse")
}

/// Best-effort extraction of the original recipient from a bounce report.
fn extract_recipient(text: &str) -> Option<String> {
    for marker in ["original-recipient:", "final-recipient:", "to=<", "to: "] {
        if let Some(pos) = text.to_ascii_lowercase().find(marker) {
            let rest = &text[pos + marker.len()..];
            let candidate: String = rest
                .chars()
                .skip_while(|c| c.is_whitespace() || *c == '<' || *c == '=' || *c == ':')
                .take_while(|c| !c.is_whitespace() && *c != '>' && *c != ',' && *c != ';')
                .collect();
            if is_email(&candidate) {
                return Some(candidate.to_ascii_lowercase());
            }
        }
    }
    text.split_whitespace()
        .find(|token| is_email(token))
        .map(|t| t.to_ascii_lowercase())
}

fn classify_bounce(text: &str) -> (&'static str, &'static str) {
    let lower = text.to_ascii_lowercase();
    let permanent = lower.contains("5.1.1")
        || lower.contains("status: 5")
        || lower.contains("permanent")
        || lower.contains("does not exist")
        || lower.contains("user unknown");
    if permanent {
        ("hard_bounce", "hard")
    } else {
        ("soft_bounce", "soft")
    }
}

/// Metadata a mail front-end (Cloudflare Worker or SMTP relay) can add on top of
/// the raw RFC-822 body.
#[derive(Debug, Default, Clone, Copy)]
pub struct InboundMeta<'a> {
    /// SMTP envelope recipient. Preferred over the `To:` header so BCC and
    /// catch-all delivery still reach the intended inbox.
    pub envelope_to: Option<&'a str>,
    /// Spam score computed upstream. Cloudflare's `X-Cf-Spamh-Score` is 0-5.
    pub spam_score: Option<f64>,
}

fn envelope_address(value: &str) -> Option<String> {
    let trimmed = value
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim()
        .to_ascii_lowercase();
    is_email(&trimmed).then_some(trimmed)
}

/// Handle one raw RFC-822 message (the replacement for the Cloudflare Email
/// Worker `email()` handler).
pub async fn handle_raw(
    state: &SharedState,
    raw: &[u8],
    meta: InboundMeta<'_>,
) -> AppResult<InboundOutcome> {
    let message = MessageParser::default()
        .parse(raw)
        .ok_or_else(|| AppError::bad_request("could not parse message"))?;

    let body_text = message
        .body_text(0)
        .map(|b| b.to_string())
        .unwrap_or_default();
    let combined = format!("{}\n{}", message.subject().unwrap_or_default(), body_text);

    if looks_like_complaint(&message, &combined) {
        return handle_complaint(state, &combined).await;
    }
    if looks_like_bounce(&message, &combined) {
        return handle_bounce(state, &combined).await;
    }

    let (from_name, from_email) = first_mailbox(message.from())
        .map(|(n, e)| (n, e.unwrap_or_default()))
        .unwrap_or((None, String::new()));

    if !is_email(&from_email) {
        return Err(AppError::bad_request("message has no valid sender"));
    }
    let from_email = from_email.to_ascii_lowercase();
    // The envelope recipient wins when the front-end supplies it: BCC and
    // catch-all delivery have a `To:` header that names someone else.
    let to_email_raw = meta
        .envelope_to
        .and_then(envelope_address)
        .or_else(|| {
            first_mailbox(message.to())
                .and_then(|(_, e)| e)
                .map(|e| e.to_ascii_lowercase())
        })
        .unwrap_or_default();

    // Prefer the front-end's explicit score. Fall back to a header the message
    // already carries (Cloudflare's X-Cf-Spamh-Score, or Rspamd/SpamAssassin
    // through a self-hosted relay), so the SMTP path needs no parsing.
    let spam_score = meta.spam_score.or_else(|| {
        ["x-cf-spamh-score", "x-spam-score", "x-spamd-score"]
            .iter()
            .find_map(|name| header_text(&message, name))
            .and_then(|raw| raw.split_whitespace().next()?.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
    });

    let thread_token = parse_thread_token(&to_email_raw);
    let base_address = strip_thread_token(&to_email_raw);

    let inbox_row = sqlx::query_as::<_, (String, String)>(
        "SELECT id, email FROM inboxes WHERE email = ? LIMIT 1",
    )
    .bind(&base_address)
    .fetch_optional(&state.db)
    .await?;
    // Reject unknown recipients instead of storing mail nobody can see. This is
    // also what lets a relay bounce at SMTP time (4xx -> permanent failure).
    let Some((inbox_id, inbox_address)) = inbox_row else {
        return Err(AppError::not_found("recipient has no matching inbox"));
    };

    let person_id =
        upsert_person(&state.db, &from_email, &inbox_address, from_name.as_deref()).await?;

    let body_html = message.body_html(0).map(|b| b.to_string());
    let text = if body_text.is_empty() {
        None
    } else {
        Some(body_text)
    };

    let (body_r2_key, stored_html) = if let Some(html) = body_html {
        if html.len() > LARGE_BODY_THRESHOLD {
            let dir = format!("{}/emails", state.cfg.data_dir);
            std::fs::create_dir_all(&dir)?;
            let key = format!("emails/{}.html", new_id());
            std::fs::write(format!("{}/{}", state.cfg.data_dir, key), html.as_bytes())?;
            (Some(key), None)
        } else {
            (None, Some(html))
        }
    } else {
        (None, None)
    };

    let token_parent = thread_token.as_deref().map(thread_message_id);
    let in_reply_to = header_value_text(message.in_reply_to()).or_else(|| token_parent.clone());
    let references = header_value_text(message.references()).or_else(|| token_parent.clone());

    let thread_id = resolve_thread_id(
        &state.db,
        in_reply_to.as_deref(),
        references.as_deref(),
        message.subject(),
        &person_id,
        &inbox_address,
    )
    .await?;

    let email_id = new_id();
    let message_id = message.message_id().map(str::to_string);
    let now = now_iso();
    let spf = auth_verdict(&message, "spf");
    let dkim = auth_verdict(&message, "dkim");
    let dmarc = auth_verdict(&message, "dmarc");

    let mut tx = state.db.begin().await?;
    let inserted = sqlx::query(
        r#"INSERT INTO inbox_emails
       (id, person_id, thread_id, inbox_address, subject, body_html, body_text, body_r2_key,
        message_id, in_reply_to, "references", spf, dkim, dmarc, spam_score, is_read, received_at)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?)
     ON CONFLICT (inbox_address, message_id) DO NOTHING"#,
    )
    .bind(&email_id)
    .bind(&person_id)
    .bind(&thread_id)
    .bind(&inbox_address)
    .bind(message.subject().unwrap_or("(no subject)"))
    .bind(&stored_html)
    .bind(&text)
    .bind(&body_r2_key)
    .bind(&message_id)
    .bind(&in_reply_to)
    .bind(&references)
    .bind(&spf)
    .bind(&dkim)
    .bind(&dmarc)
    .bind(spam_score)
    .bind(&now)
    .execute(&mut *tx)
    .await?;

    if inserted.rows_affected() == 0 {
        // A relay retry must not create attachments, unread events or another wake.
        let (id, thread) = sqlx::query_as::<_, (String, String)>(
            "SELECT id, thread_id FROM inbox_emails WHERE inbox_address=? AND message_id=?",
        )
        .bind(&inbox_address)
        .bind(&message_id)
        .fetch_one(&mut *tx)
        .await?;
        tx.rollback().await?;
        if let Some(key) = body_r2_key {
            let _ = std::fs::remove_file(format!("{}/{}", state.cfg.data_dir, key));
        }
        return Ok(InboundOutcome {
            kind: "received",
            email_id: Some(id),
            thread_id: Some(thread),
        });
    }

    // Classification only. Authentication failure is a label, never a block:
    // forwarding and mailing lists fail SPF/DKIM legitimately.
    if matches!(dmarc.as_deref(), Some("fail") | Some("softfail")) {
        sqlx::query(
            "INSERT OR IGNORE INTO labels (id, thread_id, label, created_at) \
             VALUES (?, ?, 'unauthenticated', ?)",
        )
        .bind(new_id())
        .bind(&thread_id)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }

    sqlx::query(
        "INSERT INTO thread_state (thread_id, is_starred, is_archived, updated_at) VALUES (?, 0, 0, ?)
         ON CONFLICT(thread_id) DO NOTHING",
    )
    .bind(&thread_id)
    .bind(&now)
    .execute(&mut *tx)
    .await?;

    sqlx::query("UPDATE thread_state SET is_archived = 0, updated_at = ? WHERE thread_id = ? AND is_archived = 1")
        .bind(&now)
        .bind(&thread_id)
        .execute(&mut *tx)
        .await?;

    for part in message.attachments() {
        let contents: Vec<u8> = match &part.body {
            PartType::Binary(bytes) | PartType::InlineBinary(bytes) => bytes.to_vec(),
            PartType::Text(text) | PartType::Html(text) => text.as_bytes().to_vec(),
            _ => continue,
        };

        let mut filename = "attachment".to_string();
        let mut content_type = "application/octet-stream".to_string();
        for header in &part.headers {
            if let HeaderValue::ContentType(ct) = &header.value {
                if matches!(header.name, HeaderName::ContentType) {
                    // `c_type` alone drops the subtype ("text" instead of "text/plain").
                    content_type = match ct.c_subtype.as_deref() {
                        Some(sub) if !sub.is_empty() => format!("{}/{}", ct.c_type, sub),
                        _ => ct.c_type.to_string(),
                    };
                }
                if let Some(attributes) = &ct.attributes {
                    if let Some((_, value)) = attributes
                        .iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case("filename"))
                    {
                        filename = value.to_string();
                    }
                }
            }
        }

        let dir = format!("{}/attachments/{}", state.cfg.data_dir, email_id);
        std::fs::create_dir_all(&dir)?;
        // The stored key is built from a sanitised name so a crafted
        // `filename="../../x"` cannot escape the data directory.
        let key = format!(
            "attachments/{}/{}_{}",
            email_id,
            new_id(),
            sanitize_filename(&filename)
        );
        std::fs::write(format!("{}/{}", state.cfg.data_dir, key), &contents)?;

        sqlx::query(
            "INSERT INTO attachments (id, email_id, filename, content_type, r2_key, size, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(&email_id)
        .bind(&filename)
        .bind(&content_type)
        .bind(&key)
        .bind(contents.len() as i64)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }

    // Only the authenticated relay may assert a DMARC result. Multiple From
    // fields or addresses cannot identify one allowed author.
    let verified = state.cfg.authenticated_inbound()
        && dmarc.as_deref() == Some("pass")
        && message
            .headers()
            .iter()
            .filter(|h| h.name == HeaderName::From)
            .count()
            == 1
        && matches!(message.from(), Some(Address::List(list)) if list.len()==1);
    crate::notifications::enqueue(
        &mut tx,
        &inbox_id,
        &email_id,
        &thread_id,
        verified.then_some(from_email.as_str()),
        &now,
    )
    .await?;
    tx.commit().await?;

    let members = sqlx::query_as::<_, (String,)>(
        "SELECT user_id FROM inbox_members WHERE inbox_id = (SELECT id FROM inboxes WHERE email = ? LIMIT 1)",
    )
    .bind(&inbox_address)
    .fetch_all(&state.db)
    .await?;
    for (user_id,) in members {
        state.notify(serde_json::json!({
            "type": "new_email",
            "userId": user_id,
            "emailId": email_id,
            "from": from_email,
            "subject": message.subject().unwrap_or("(no subject)"),
        }));
    }

    Ok(InboundOutcome {
        kind: "received",
        email_id: Some(email_id),
        thread_id: Some(thread_id),
    })
}

async fn handle_bounce(state: &SharedState, text: &str) -> AppResult<InboundOutcome> {
    let Some(recipient) = extract_recipient(text) else {
        tracing::warn!("bounce without recipient; ignoring");
        return Ok(InboundOutcome {
            kind: "bounce_ignored",
            email_id: None,
            thread_id: None,
        });
    };
    let (reason, _) = classify_bounce(text);
    suppress(state, &recipient, reason, None).await?;
    Ok(InboundOutcome {
        kind: "bounce",
        email_id: None,
        thread_id: None,
    })
}

async fn handle_complaint(state: &SharedState, text: &str) -> AppResult<InboundOutcome> {
    let Some(recipient) = extract_recipient(text) else {
        return Ok(InboundOutcome {
            kind: "complaint_ignored",
            email_id: None,
            thread_id: None,
        });
    };
    suppress(state, &recipient, "complaint", None).await?;
    Ok(InboundOutcome {
        kind: "complaint",
        email_id: None,
        thread_id: None,
    })
}

pub async fn suppress(
    state: &SharedState,
    email: &str,
    reason: &str,
    list_id: Option<&str>,
) -> AppResult<()> {
    let email = email.to_ascii_lowercase();
    sqlx::query(
        "INSERT INTO suppressions (id, email, reason, domain_id, email_log_id, list_id, created_at) VALUES (?, ?, ?, NULL, NULL, ?, ?)
         ON CONFLICT(email, reason, IFNULL(list_id, '')) DO NOTHING",
    )
    .bind(new_id())
    .bind(&email)
    .bind(reason)
    .bind(list_id)
    .bind(now_iso())
    .execute(&state.db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{auth_clause, auth_verdict};
    use mail_parser::MessageParser;

    const HEADER: &str = "mx.example.net; spf=pass smtp.mailfrom=a@example.com; \
dkim=fail header.d=example.com; dmarc=pass (p=REJECT) header.from=example.com";

    #[test]
    fn reads_each_mechanism() {
        assert_eq!(auth_clause(HEADER, "spf").as_deref(), Some("pass"));
        assert_eq!(auth_clause(HEADER, "dkim").as_deref(), Some("fail"));
        assert_eq!(auth_clause(HEADER, "dmarc").as_deref(), Some("pass"));
    }

    #[test]
    fn missing_mechanism_is_none() {
        let raw = "mx.example.net; spf=softfail smtp.mailfrom=a@example.com";
        assert_eq!(auth_clause(raw, "dmarc"), None);
    }

    #[test]
    fn does_not_match_lookalike_clauses() {
        let raw = "mx.example.net; x-spf=pass; spf=none";
        assert_eq!(auth_clause(raw, "spf").as_deref(), Some("none"));
    }

    #[test]
    fn takes_the_topmost_header() {
        let raw = concat!(
            "Authentication-Results: mx.ours; spf=pass smtp.mailfrom=a@example.com\r\n",
            "Authentication-Results: mx.earlier; spf=fail smtp.mailfrom=a@example.com\r\n",
            "From: a@example.com\r\n",
            "To: b@example.com\r\n",
            "Subject: x\r\n\r\nbody\r\n",
        );
        let message = MessageParser::default().parse(raw.as_bytes()).unwrap();
        assert_eq!(auth_verdict(&message, "spf").as_deref(), Some("pass"));
        assert_eq!(auth_verdict(&message, "dmarc"), None);
    }
}

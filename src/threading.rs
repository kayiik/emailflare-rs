use sqlx::SqlitePool;

use crate::error::AppResult;
use crate::util::{clean_message_id, normalize_subject, parse_reference_ids};

pub const LARGE_BODY_THRESHOLD: usize = 512 * 1024;

/// `+ef_<token>` plus-address helper used by replies.
pub fn thread_message_id(token: &str) -> String {
    format!("<ef-{}.emailflare.local>", token)
}

pub fn build_reply_to_address(from: &str, token: &str) -> String {
    match from.split_once('@') {
        Some((local, domain)) => format!("{}+ef_{}@{}", local, token, domain),
        None => from.to_string(),
    }
}

/// Extract a reply token from `local+ef_<token>@domain`.
pub fn parse_thread_token(address: &str) -> Option<String> {
    let local = address.split('@').next()?;
    let (_, token) = local.split_once("+ef_")?;
    Some(token.trim().to_string())
}

pub fn strip_thread_token(address: &str) -> String {
    match address.split_once('@') {
        Some((local, domain)) => {
            let base = local.split('+').next().unwrap_or(local);
            format!("{}@{}", base, domain)
        }
        None => address.to_string(),
    }
}

/// Upsert the counterparty row and return its id.
pub async fn upsert_person(
    db: &SqlitePool,
    email: &str,
    inbox_address: &str,
    name: Option<&str>,
) -> AppResult<String> {
    let email = email.to_ascii_lowercase();
    sqlx::query(
        "INSERT INTO people (id, email, name, inbox_address, created_at) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(email, inbox_address) DO UPDATE SET name = COALESCE(excluded.name, people.name)",
    )
    .bind(crate::util::new_id())
    .bind(&email)
    .bind(name)
    .bind(inbox_address)
    .bind(crate::util::now_iso())
    .execute(db)
    .await?;

    Ok(sqlx::query_scalar::<_, String>(
        "SELECT id FROM people WHERE email = ? AND inbox_address = ? LIMIT 1",
    )
    .bind(&email)
    .bind(inbox_address)
    .fetch_one(db)
    .await?)
}

/// Resolve the conversation a message belongs to.
///
/// Order matches upstream: In-Reply-To lookup, References walk (newest first),
/// then a normalized-subject match for the same person.
pub async fn resolve_thread_id(
    db: &SqlitePool,
    in_reply_to: Option<&str>,
    references: Option<&str>,
    subject: Option<&str>,
    person_id: &str,
    inbox_address: &str,
) -> AppResult<String> {
    let mut candidates: Vec<String> = Vec::new();

    if let Some(raw) = in_reply_to {
        candidates.push(raw.trim().to_string());
    }
    if let Some(refs) = references {
        candidates.extend(parse_reference_ids(refs).into_iter().rev());
    }

    for candidate in candidates {
        let clean = clean_message_id(&candidate);
        let bracketed = format!("<{}>", clean);
        let found: Option<String> = sqlx::query_scalar(
            "SELECT thread_id FROM inbox_emails WHERE inbox_address = ? AND message_id IN (?, ?, ?) LIMIT 1",
        )
        .bind(inbox_address)
        .bind(&clean)
        .bind(&candidate)
        .bind(&bracketed)
        .fetch_optional(db)
        .await?;
        if let Some(thread) = found {
            return Ok(thread);
        }
        let found: Option<String> = sqlx::query_scalar(
            "SELECT thread_id FROM sent_inbox_emails WHERE from_address = ? AND message_id IN (?, ?, ?) LIMIT 1",
        )
        .bind(inbox_address)
        .bind(&clean)
        .bind(&candidate)
        .bind(&bracketed)
        .fetch_optional(db)
        .await?;
        if let Some(thread) = found {
            return Ok(thread);
        }
    }

    if let Some(subject) = subject {
        let normalized = normalize_subject(subject);
        if !normalized.is_empty() {
            let recent = sqlx::query_as::<_, (String, Option<String>)>(
                "SELECT thread_id, subject FROM inbox_emails WHERE person_id = ? AND inbox_address = ? ORDER BY received_at DESC LIMIT 10",
            )
            .bind(person_id)
            .bind(inbox_address)
            .fetch_all(db)
            .await?;
            for (thread_id, row_subject) in recent {
                if let Some(row_subject) = row_subject {
                    if normalize_subject(&row_subject) == normalized {
                        return Ok(thread_id);
                    }
                }
            }
            let recent_sent = sqlx::query_as::<_, (String, Option<String>)>(
                "SELECT thread_id, subject FROM sent_inbox_emails WHERE person_id = ? AND from_address = ? ORDER BY sent_at DESC LIMIT 10",
            )
            .bind(person_id)
            .bind(inbox_address)
            .fetch_all(db)
            .await?;
            for (thread_id, row_subject) in recent_sent {
                if let Some(row_subject) = row_subject {
                    if normalize_subject(&row_subject) == normalized {
                        return Ok(thread_id);
                    }
                }
            }
        }
    }

    Ok(crate::util::new_id())
}

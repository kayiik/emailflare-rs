use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::auth::CurrentUser;
use crate::error::{AppError, AppResult};
use crate::models::EmailLog;
use crate::routes::paginate;
use crate::state::SharedState;

pub fn routes() -> Router<SharedState> {
    Router::new().route("/", get(list)).route("/{id}", get(detail))
}

const LOG_COLUMNS: &str = "id, to_address, from_address, subject, status, cf_message_id, domain_id, template_id, api_key_id, idempotency_key, error, is_test, bounced_at, html_body, text_body, sent_at";

async fn list(
    State(state): State<SharedState>,
    user: CurrentUser,
    Query(params): Query<HashMap<String, String>>,
) -> AppResult<Json<Value>> {
    user.require_access("api")?;
    let (page, limit, offset) = paginate(&params);

    let mut conditions: Vec<String> = Vec::new();
    let mut values: Vec<String> = Vec::new();

    match params.get("isTest").map(String::as_str) {
        Some("1") | Some("true") => conditions.push("is_test = 1".into()),
        Some("0") | Some("false") => conditions.push("is_test = 0".into()),
        _ => {}
    }
    for (key, column) in [
        ("domainId", "domain_id"),
        ("status", "status"),
        ("templateId", "template_id"),
        ("apiKeyId", "api_key_id"),
    ] {
        if let Some(value) = params.get(key) {
            conditions.push(format!("{} = ?", column));
            values.push(value.clone());
        }
    }
    if let Some(from) = params.get("from") {
        conditions.push("sent_at >= ?".into());
        values.push(from.clone());
    }
    if let Some(to) = params.get("to") {
        conditions.push("sent_at <= ?".into());
        values.push(to.clone());
    }
    if let Some(search) = params.get("search") {
        conditions.push("(to_address LIKE ? OR from_address LIKE ? OR subject LIKE ?)".into());
        let like = format!("%{}%", search);
        values.push(like.clone());
        values.push(like.clone());
        values.push(like);
    }

    let where_clause = if conditions.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conditions.join(" AND "))
    };

    let sql = format!(
        "SELECT {} FROM email_logs {} ORDER BY sent_at DESC LIMIT ? OFFSET ?",
        LOG_COLUMNS, where_clause
    );
    let mut query = sqlx::query_as::<_, EmailLog>(&sql);
    for value in &values {
        query = query.bind(value);
    }
    let data = query
        .bind(limit)
        .bind(offset)
        .fetch_all(&state.db)
        .await?;

    let count_sql = format!("SELECT COUNT(*) FROM email_logs {}", where_clause);
    let mut count_query = sqlx::query_scalar::<_, i64>(&count_sql);
    for value in &values {
        count_query = count_query.bind(value);
    }
    let total = count_query.fetch_one(&state.db).await?;

    Ok(Json(json!({
        "data": data,
        "total": total,
        "page": page,
        "limit": limit,
        "pages": (total + limit - 1) / limit,
    })))
}

async fn detail(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<EmailLog>> {
    user.require_access("api")?;
    let row = sqlx::query_as::<_, EmailLog>(&format!("SELECT {} FROM email_logs WHERE id = ? LIMIT 1", LOG_COLUMNS))
        .bind(&id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Log not found"))?;
    Ok(Json(row))
}

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::CurrentUser;
use crate::error::{AppError, AppResult};
use crate::inbound::suppress;
use crate::models::{EmailList, Suppression};
use crate::routes::paginate;
use crate::state::SharedState;
use crate::util::{is_email, new_id, now_iso};

pub fn suppression_routes() -> Router<SharedState> {
    Router::new()
        .route("/", get(list_suppressions).post(add_suppression))
        .route("/export.csv", get(export_csv))
        .route("/import", post(import_suppressions))
        .route("/{id}", delete(remove_suppression))
}

pub fn list_routes() -> Router<SharedState> {
    Router::new()
        .route("/", get(list_lists).post(create_list))
        .route("/{id}", delete(remove_list))
}

async fn list_suppressions(
    State(state): State<SharedState>,
    user: CurrentUser,
    Query(params): Query<HashMap<String, String>>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let (page, limit, offset) = paginate(&params);
    let mut conditions = Vec::new();
    let mut values: Vec<String> = Vec::new();
    if let Some(search) = params.get("search") {
        conditions.push("email LIKE ?".to_string());
        values.push(format!("%{}%", search));
    }
    if let Some(list_id) = params.get("listId") {
        conditions.push("list_id = ?".to_string());
        values.push(list_id.clone());
    }
    let where_clause = if conditions.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conditions.join(" AND "))
    };

    let sql = format!(
        "SELECT * FROM suppressions {} ORDER BY created_at DESC LIMIT ? OFFSET ?",
        where_clause
    );
    let mut query = sqlx::query_as::<_, Suppression>(&sql);
    for value in &values {
        query = query.bind(value);
    }
    let data = query.bind(limit).bind(offset).fetch_all(&state.db).await?;

    let count_sql = format!("SELECT COUNT(*) FROM suppressions {}", where_clause);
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

async fn export_csv(State(state): State<SharedState>, user: CurrentUser) -> AppResult<Response> {
    user.require_admin()?;
    let rows =
        sqlx::query_as::<_, Suppression>("SELECT * FROM suppressions ORDER BY created_at DESC")
            .fetch_all(&state.db)
            .await?;
    let mut csv = String::from("email,reason,list_id,created_at\n");
    for row in rows {
        csv.push_str(&format!(
            "{},{},{},{}\n",
            csv_cell(&row.email),
            csv_cell(&row.reason),
            csv_cell(row.list_id.as_deref().unwrap_or("")),
            csv_cell(&row.created_at)
        ));
    }
    Ok(([(header::CONTENT_TYPE, "text/csv; charset=utf-8")], csv).into_response())
}

fn csv_cell(value: &str) -> String {
    if value.contains([',', '"', '\n']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

#[derive(Debug, Deserialize)]
struct AddSuppressionInput {
    email: String,
    #[serde(default)]
    reason: Option<String>,
    #[serde(rename = "listId", default)]
    list_id: Option<String>,
}

async fn add_suppression(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<AddSuppressionInput>,
) -> AppResult<(axum::http::StatusCode, Json<Value>)> {
    user.require_admin()?;
    let email = input.email.trim().to_ascii_lowercase();
    if !is_email(&email) {
        return Err(AppError::bad_request("email must be valid"));
    }
    let reason = input.reason.unwrap_or_else(|| "manual".into());
    suppress(&state, &email, &reason, input.list_id.as_deref()).await?;
    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "suppression.add",
        Some("suppression"),
        None,
        Some(&email),
    )
    .await?;
    Ok((
        axum::http::StatusCode::CREATED,
        Json(json!({ "ok": true, "email": email })),
    ))
}

#[derive(Debug, Deserialize)]
struct ImportInput {
    emails: Vec<String>,
    #[serde(default)]
    reason: Option<String>,
}

async fn import_suppressions(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<ImportInput>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let reason = input.reason.unwrap_or_else(|| "manual".into());
    let mut imported = 0;
    for email in input.emails {
        let email = email.trim().to_ascii_lowercase();
        if is_email(&email) {
            suppress(&state, &email, &reason, None).await?;
            imported += 1;
        }
    }
    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "suppression.import",
        Some("suppression"),
        None,
        None,
    )
    .await?;
    Ok(Json(json!({ "imported": imported })))
}

async fn remove_suppression(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_admin()?;
    let result = sqlx::query("DELETE FROM suppressions WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("Suppression not found"));
    }
    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "suppression.delete",
        Some("suppression"),
        Some(&id),
        None,
    )
    .await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn list_lists(
    State(state): State<SharedState>,
    user: CurrentUser,
) -> AppResult<Json<Vec<EmailList>>> {
    user.require_access("api")?;
    Ok(Json(
        sqlx::query_as::<_, EmailList>("SELECT * FROM lists ORDER BY created_at DESC")
            .fetch_all(&state.db)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
struct ListInput {
    name: String,
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(rename = "domainId", default)]
    domain_id: Option<String>,
}

async fn create_list(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<ListInput>,
) -> AppResult<(axum::http::StatusCode, Json<Value>)> {
    user.require_access("api")?;
    if input.name.trim().is_empty() {
        return Err(AppError::bad_request("name is required"));
    }
    let id = new_id();
    let now = now_iso();
    sqlx::query(
        "INSERT INTO lists (id, name, slug, description, domain_id, created_at) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(input.name.trim())
    .bind(&input.slug)
    .bind(&input.description)
    .bind(&input.domain_id)
    .bind(&now)
    .execute(&state.db)
    .await?;
    Ok((axum::http::StatusCode::CREATED, Json(json!({ "id": id }))))
}

async fn remove_list(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_access("api")?;
    sqlx::query("DELETE FROM suppressions WHERE list_id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    let result = sqlx::query("DELETE FROM lists WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("List not found"));
    }
    Ok(Json(json!({ "deleted": true })))
}

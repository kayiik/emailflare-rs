use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::auth::CurrentUser;
use crate::error::{AppError, AppResult};
use crate::models::Template;
use crate::render::{apply_variables, render_layout};
use crate::state::SharedState;
use crate::util::{new_id, now_iso};

pub fn routes() -> Router<SharedState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/themes", get(themes))
        .route("/{id_or_slug}", get(detail))
        .route("/{id_or_slug}", put(update).delete(remove))
        .route("/{id_or_slug}/preview", post(preview))
}

async fn list(State(state): State<SharedState>, user: CurrentUser) -> AppResult<Json<Vec<Value>>> {
    user.require_access("api")?;
    let rows =
        sqlx::query_as::<_, Template>("SELECT * FROM templates ORDER BY is_system DESC, name ASC")
            .fetch_all(&state.db)
            .await?;
    // The dashboard reads `variables` from the list, not only from the detail
    // endpoint, so both return the same shape.
    Ok(Json(
        rows.into_iter()
            .map(|template| {
                let variables = template_variables(&template);
                json!({
                    "id": template.id,
                    "name": template.name,
                    "slug": template.slug,
                    "subject": template.subject,
                    "html_body": template.html_body,
                    "text_body": template.text_body,
                    "layout": template.layout,
                    "is_system": template.is_system,
                    "domain_id": template.domain_id,
                    "created_at": template.created_at,
                    "updated_at": template.updated_at,
                    "variables": variables,
                })
            })
            .collect(),
    ))
}

async fn themes() -> Json<Value> {
    Json(json!([
        { "id": "default", "name": "Default" },
        { "id": "dark", "name": "Dark" },
    ]))
}

async fn detail(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id_or_slug): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_access("api")?;
    let template =
        sqlx::query_as::<_, Template>("SELECT * FROM templates WHERE id = ? OR slug = ? LIMIT 1")
            .bind(&id_or_slug)
            .bind(&id_or_slug)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::not_found("Template not found"))?;

    let variables = template_variables(&template);
    Ok(Json(json!({
        "id": template.id,
        "name": template.name,
        "slug": template.slug,
        "subject": template.subject,
        "htmlBody": template.html_body,
        "textBody": template.text_body,
        "layout": template.layout,
        "isSystem": template.is_system == 1,
        "domainId": template.domain_id,
        "createdAt": template.created_at,
        "updatedAt": template.updated_at,
        "variables": variables,
    })))
}

fn template_variables(template: &Template) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for source in [&template.subject, &template.html_body] {
        let mut rest = source.as_str();
        while let Some(pos) = rest.find("{{") {
            let after = &rest[pos + 2..];
            if let Some(end) = after.find("}}") {
                let name = after[..end].trim().to_string();
                if !name.is_empty() && !names.contains(&name) {
                    names.push(name);
                }
                rest = &after[end + 2..];
            } else {
                break;
            }
        }
    }
    names
}

#[derive(Debug, Deserialize)]
struct TemplateInput {
    name: String,
    slug: Option<String>,
    subject: String,
    #[serde(rename = "htmlBody")]
    html_body: String,
    #[serde(rename = "textBody", default)]
    text_body: Option<String>,
    #[serde(rename = "domainId", default)]
    domain_id: Option<String>,
}

fn validate_slug(slug: &str) -> AppResult<()> {
    if slug.is_empty()
        || !slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(AppError::bad_request(
            "Slug must be lowercase letters, numbers, hyphens",
        ));
    }
    Ok(())
}

fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for c in name.chars().flat_map(|c| c.to_lowercase()) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "template".to_string()
    } else {
        trimmed.chars().take(60).collect()
    }
}

async fn unique_slug(
    state: &SharedState,
    base: &str,
    ignore_id: Option<&str>,
) -> AppResult<String> {
    let mut candidate = base.to_string();
    let mut n = 2;
    loop {
        let taken: Option<String> = match ignore_id {
            Some(id) => {
                sqlx::query_scalar("SELECT id FROM templates WHERE slug = ? AND id <> ? LIMIT 1")
                    .bind(&candidate)
                    .bind(id)
                    .fetch_optional(&state.db)
                    .await?
            }
            None => {
                sqlx::query_scalar("SELECT id FROM templates WHERE slug = ? LIMIT 1")
                    .bind(&candidate)
                    .fetch_optional(&state.db)
                    .await?
            }
        };
        if taken.is_none() {
            return Ok(candidate);
        }
        candidate = format!("{}-{}", base, n);
        n += 1;
    }
}

async fn create(
    State(state): State<SharedState>,
    user: CurrentUser,
    Json(input): Json<TemplateInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    user.require_access("api")?;
    if input.name.trim().is_empty() || input.subject.trim().is_empty() {
        return Err(AppError::bad_request("name and subject are required"));
    }
    // An omitted slug is derived from the name, matching the dashboard.
    let slug = match input
        .slug
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(slug) => {
            validate_slug(&slug)?;
            unique_slug(&state, &slug, None).await?
        }
        None => unique_slug(&state, &slugify(input.name.trim()), None).await?,
    };

    let id = new_id();
    let now = now_iso();
    sqlx::query(
        "INSERT INTO templates (id, name, slug, subject, html_body, text_body, layout, is_system, domain_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, NULL, 0, ?, ?, ?)",
    )
    .bind(&id)
    .bind(input.name.trim())
    .bind(&slug)
    .bind(input.subject.trim())
    .bind(&input.html_body)
    .bind(&input.text_body)
    .bind(&input.domain_id)
    .bind(&now)
    .bind(&now)
    .execute(&state.db)
    .await?;

    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "template.create",
        Some("template"),
        Some(&id),
        Some(&slug),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id, "slug": slug }))))
}

async fn update(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Json(input): Json<TemplateInput>,
) -> AppResult<Json<Value>> {
    user.require_access("api")?;
    let existing_slug: Option<String> =
        sqlx::query_scalar("SELECT slug FROM templates WHERE id = ? OR slug = ? LIMIT 1")
            .bind(&id)
            .bind(&id)
            .fetch_optional(&state.db)
            .await?;
    let Some(existing_slug) = existing_slug else {
        return Err(AppError::not_found(
            "Template not found or is a system template",
        ));
    };
    let slug = match input
        .slug
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(slug) => {
            validate_slug(&slug)?;
            slug
        }
        None => existing_slug,
    };

    let result = sqlx::query(
        "UPDATE templates SET name = ?, slug = ?, subject = ?, html_body = ?, text_body = ?, domain_id = ?, updated_at = ? WHERE (id = ? OR slug = ?) AND is_system = 0",
    )
    .bind(input.name.trim())
    .bind(&slug)
    .bind(input.subject.trim())
    .bind(&input.html_body)
    .bind(&input.text_body)
    .bind(&input.domain_id)
    .bind(now_iso())
    .bind(&id)
    .bind(&id)
    .execute(&state.db)
    .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found(
            "Template not found or is a system template",
        ));
    }
    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "template.update",
        Some("template"),
        Some(&id),
        None,
    )
    .await?;
    Ok(Json(json!({ "ok": true })))
}

async fn remove(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_access("api")?;
    let result = sqlx::query("DELETE FROM templates WHERE (id = ? OR slug = ?) AND is_system = 0")
        .bind(&id)
        .bind(&id)
        .execute(&state.db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found(
            "Template not found or is a system template",
        ));
    }
    crate::audit::write_audit(
        &state,
        Some(&user.id),
        "template.delete",
        Some("template"),
        Some(&id),
        None,
    )
    .await?;
    Ok(Json(json!({ "deleted": true })))
}

#[derive(Debug, Deserialize)]
struct PreviewInput {
    #[serde(default)]
    variables: Option<Map<String, Value>>,
    #[serde(rename = "themeId", default)]
    #[allow(dead_code)]
    theme_id: Option<String>,
}

async fn preview(
    State(state): State<SharedState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Json(input): Json<PreviewInput>,
) -> AppResult<Json<Value>> {
    user.require_access("api")?;
    let template =
        sqlx::query_as::<_, Template>("SELECT * FROM templates WHERE id = ? OR slug = ? LIMIT 1")
            .bind(&id)
            .bind(&id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::not_found("Template not found"))?;

    let vars = input.variables.unwrap_or_default();
    let subject = apply_variables(&template.subject, &vars);
    let html = match template.layout.as_deref() {
        Some(layout) => render_layout(layout, &vars, "EmailFlare"),
        None => apply_variables(&template.html_body, &vars),
    };
    let text = template
        .text_body
        .as_ref()
        .map(|t| apply_variables(t, &vars));

    Ok(Json(
        json!({ "subject": subject, "html": html, "text": text }),
    ))
}

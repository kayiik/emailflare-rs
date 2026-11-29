use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::auth::CurrentUser;
use crate::error::AppResult;
use crate::state::SharedState;

pub fn routes() -> Router<SharedState> {
    Router::new().route("/", get(stats))
}

#[derive(Debug, serde::Deserialize)]
struct StatsQuery {
    #[serde(default)]
    range: Option<String>,
}

fn range_start(range: &str) -> String {
    let now = chrono::Utc::now();
    match range {
        "7d" => (now - chrono::Duration::days(6)).to_rfc3339(),
        "30d" => (now - chrono::Duration::days(29)).to_rfc3339(),
        _ => now.to_rfc3339(),
    }
}

async fn stats(
    State(state): State<SharedState>,
    user: CurrentUser,
    Query(query): Query<StatsQuery>,
    Query(extra): Query<HashMap<String, String>>,
) -> AppResult<Json<Value>> {
    user.require_access("api")?;
    let range = query.range.unwrap_or_else(|| "1d".into());
    let from_iso = range_start(&range);
    let today_iso = chrono::Utc::now().to_rfc3339();
    let _ = extra;

    let (total_domains, verified_domains): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(CASE WHEN verified = 1 THEN 1 ELSE 0 END), 0) FROM domains",
    )
    .fetch_one(&state.db)
    .await?;

    let (total_emails, sent_today, failed_today): (i64, i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(CASE WHEN status = 'sent' AND sent_at >= ? THEN 1 ELSE 0 END), 0), COALESCE(SUM(CASE WHEN status = 'failed' AND sent_at >= ? THEN 1 ELSE 0 END), 0) FROM email_logs",
    )
    .bind(&today_iso)
    .bind(&today_iso)
    .fetch_one(&state.db)
    .await?;

    let total_templates: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM templates")
        .fetch_one(&state.db)
        .await?;
    let total_keys: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM api_keys WHERE active = 1")
        .fetch_one(&state.db)
        .await?;

    let domain_breakdown = sqlx::query_as::<_, (String, i64, i64, i64)>(
        "SELECT d.name, d.verified,
                COALESCE(SUM(CASE WHEN el.status = 'sent' AND el.sent_at >= ? THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN el.status = 'failed' AND el.sent_at >= ? THEN 1 ELSE 0 END), 0)
         FROM domains d LEFT JOIN email_logs el ON el.domain_id = d.id
         GROUP BY d.id, d.name, d.verified ORDER BY 3 DESC, d.name ASC",
    )
    .bind(&from_iso)
    .bind(&from_iso)
    .fetch_all(&state.db)
    .await?;

    let daily = sqlx::query_as::<_, (String, i64, i64)>(
        "SELECT strftime('%Y-%m-%d', sent_at) AS date,
                SUM(CASE WHEN status = 'sent' THEN 1 ELSE 0 END),
                SUM(CASE WHEN status = 'failed' THEN 1 ELSE 0 END)
         FROM email_logs WHERE sent_at >= ?
         GROUP BY strftime('%Y-%m-%d', sent_at) ORDER BY date ASC",
    )
    .bind(&from_iso)
    .fetch_all(&state.db)
    .await?;

    let domain_breakdown: Vec<Value> = domain_breakdown
        .into_iter()
        .map(|(name, verified, sent, failed)| json!({
            "name": name,
            "verified": verified == 1,
            "sent": sent,
            "failed": failed,
        }))
        .collect();

    let daily: Vec<Value> = daily
        .into_iter()
        .map(|(date, sent, failed)| json!({ "date": date, "sent": sent, "failed": failed }))
        .collect();

    Ok(Json(json!({
        "range": range,
        "totalDomains": total_domains,
        "verifiedDomains": verified_domains,
        "totalTemplates": total_templates,
        "totalKeys": total_keys,
        "totalEmails": total_emails,
        "sentToday": sent_today,
        "failedToday": failed_today,
        "cfDailyLimit": state.cfg.cf_daily_limit,
        "domainBreakdown": domain_breakdown,
        "daily": daily,
    })))
}
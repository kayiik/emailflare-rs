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

fn start_of_day_utc(days_ago: i64) -> String {
    let day = (chrono::Utc::now() - chrono::Duration::days(days_ago)).date_naive();
    day.and_hms_opt(0, 0, 0).unwrap().and_utc().to_rfc3339()
}

fn range_start(range: &str) -> String {
    match range {
        "7d" => start_of_day_utc(6),
        "30d" => start_of_day_utc(29),
        _ => start_of_day_utc(0),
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
    let today_iso = start_of_day_utc(0);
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

    let (opens, clicks): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(CASE WHEN kind = 'open' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN kind = 'click' THEN 1 ELSE 0 END), 0)
         FROM email_events WHERE created_at >= ?",
    )
    .bind(&from_iso)
    .fetch_one(&state.db)
    .await?;

    let domain_breakdown = sqlx::query_as::<_, (String, i64, i64, i64, String)>(
        "SELECT d.name, d.verified,
                COALESCE(SUM(CASE WHEN el.status = 'sent' AND el.sent_at >= ? THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN el.status = 'failed' AND el.sent_at >= ? THEN 1 ELSE 0 END), 0),
                d.id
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

    let mut domain_breakdown_out: Vec<Value> = Vec::with_capacity(domain_breakdown.len());
    for (name, verified, sent, failed, domain_id) in domain_breakdown {
        let (bounces, complaints): (i64, i64) = sqlx::query_as(
            "SELECT COALESCE(SUM(CASE WHEN s.reason IN ('hard_bounce','soft_bounce') THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN s.reason = 'complaint' THEN 1 ELSE 0 END), 0)
             FROM suppressions s WHERE s.domain_id = ?",
        )
        .bind(&domain_id)
        .fetch_one(&state.db)
        .await?;
        domain_breakdown_out.push(json!({
            "name": name,
            "verified": verified == 1,
            "sent": sent,
            "failed": failed,
            "bounces": bounces,
            "complaints": complaints,
        }));
    }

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
        "opens": opens,
        "clicks": clicks,
        "domainBreakdown": domain_breakdown_out,
        "daily": daily,
    })))
}

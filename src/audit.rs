use crate::error::AppResult;
use crate::state::SharedState;
use crate::util::{new_id, now_iso};

#[allow(clippy::too_many_arguments)]
pub async fn write_audit(
    state: &SharedState,
    actor_id: Option<&str>,
    action: &str,
    target_type: Option<&str>,
    target_id: Option<&str>,
    detail: Option<&str>,
) -> AppResult<()> {
    insert(&state.db, actor_id, action, target_type, target_id, detail).await
}

/// Allow the caller to commit an audit entry with the change it records.
pub async fn insert<'a>(
    db: impl sqlx::Executor<'a, Database = sqlx::Sqlite>,
    actor_id: Option<&str>,
    action: &str,
    target_type: Option<&str>,
    target_id: Option<&str>,
    detail: Option<&str>,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO audit_log (id, actor_id, action, target_type, target_id, detail, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(new_id())
    .bind(actor_id)
    .bind(action)
    .bind(target_type)
    .bind(target_id)
    .bind(detail)
    .bind(now_iso())
    .execute(db)
    .await?;
    Ok(())
}

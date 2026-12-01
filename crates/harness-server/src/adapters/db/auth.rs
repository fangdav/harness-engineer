use chrono::{DateTime, Utc};
use uuid::Uuid;

pub struct KeyRow {
    pub id: Uuid,
    pub revoked_at: Option<DateTime<Utc>>,
    pub user_id: Uuid,
    pub handle: String,
}

pub async fn find_key(
    db: impl sqlx::PgExecutor<'_>,
    key_hash: &[u8],
) -> sqlx::Result<Option<KeyRow>> {
    sqlx::query_as!(
        KeyRow,
        r#"select k.id, k.revoked_at, u.id as user_id, u.handle
           from harness.api_keys k join harness.users u on u.id = k.user_id where k.key_hash = $1"#,
        key_hash
    )
    .fetch_optional(db)
    .await
}

/// At most once a minute per key, so busy agents don't write on every request.
pub async fn touch_key(db: impl sqlx::PgExecutor<'_>, id: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "update harness.api_keys set last_used_at = now() where id = $1 and (last_used_at is null or last_used_at < now() - interval '1 minute')",
        id
    )
    .execute(db)
    .await?;
    Ok(())
}

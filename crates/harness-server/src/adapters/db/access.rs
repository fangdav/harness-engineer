use harness_core::types::Source;
use uuid::Uuid;

#[derive(Debug, Clone, Copy)]
pub enum AccessKind {
    Wakeup,
    Search,
    Get,
    Write,
    Update,
    Archive,
}

impl AccessKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Wakeup => "wakeup",
            Self::Search => "search",
            Self::Get => "get",
            Self::Write => "write",
            Self::Update => "update",
            Self::Archive => "archive",
        }
    }
}

pub async fn log_access(
    db: impl sqlx::PgExecutor<'_>,
    user_id: Uuid,
    project_id: Option<Uuid>,
    kind: AccessKind,
    query: Option<&str>,
    memory_ids: &[Uuid],
    source: Source,
) -> sqlx::Result<()> {
    sqlx::query!(
        "insert into harness.access_log (user_id, project_id, kind, query, memory_ids, source) values ($1, $2, $3, $4, $5, $6)",
        user_id,
        project_id,
        kind.as_str(),
        query,
        memory_ids,
        source.as_str()
    )
    .execute(db)
    .await?;
    Ok(())
}

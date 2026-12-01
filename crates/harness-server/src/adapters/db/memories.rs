use crate::domain::Scope;
use chrono::{DateTime, Utc};
use harness_core::types::{MemoryType, Source, Visibility};
use sqlx::PgConnection;
use uuid::Uuid;

#[derive(Debug)]
pub struct MemoryRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub project_slug: String,
    pub visibility: String,
    pub author: String,
    pub name: String,
    pub description: String,
    pub memory_type: String,
    pub body: String,
    pub pinned: bool,
    pub source: String,
    pub revision: i32,
    pub superseded_by: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug)]
pub struct LinkRow {
    pub name: String,
    pub description: Option<String>,
}

pub struct NewMemory<'a> {
    pub project_id: Uuid,
    pub visibility: Visibility,
    pub author_id: Uuid,
    pub name: &'a str,
    pub description: &'a str,
    pub memory_type: MemoryType,
    pub body: &'a str,
    pub source: Source,
    pub created_at: Option<DateTime<Utc>>,
}

/// Is `name` already used by a memory the caller can see (write project or `_team`)?
pub async fn visible_name_exists(
    db: impl sqlx::PgExecutor<'_>,
    scope: &Scope,
    name: &str,
) -> sqlx::Result<bool> {
    sqlx::query_scalar!(
        r#"select exists(select 1 from harness.memories m where m.name = $1
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)) as "exists!""#,
        name,
        scope.user_id,
        &scope.read_ids()[..]
    )
    .fetch_one(db)
    .await
}

pub struct SupersedeTarget {
    pub id: Uuid,
    pub visibility: String,
    pub pinned: bool,
    pub source: String,
    /// An edit leaves a revision row carrying the editor's source; `source` keeps the first writer's.
    pub edited_by_others: bool,
}

/// The live (not superseded) memory named `name` in the write project, project-visible first, row-locked.
pub async fn lock_supersede_target(
    conn: &mut PgConnection,
    scope: &Scope,
    name: &str,
) -> sqlx::Result<Option<SupersedeTarget>> {
    sqlx::query_as!(
        SupersedeTarget,
        r#"select m.id, m.visibility, m.pinned, m.source,
                  exists(select 1 from harness.memory_revisions r where r.memory_id = m.id and r.source <> 'engine') as "edited_by_others!"
           from harness.memories m where m.name = $1 and m.superseded_by is null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)
           order by (m.visibility = 'project') desc limit 1 for update"#,
        name,
        scope.user_id,
        &[scope.project_id][..]
    )
    .fetch_optional(conn)
    .await
}

pub async fn insert(conn: &mut PgConnection, m: &NewMemory<'_>) -> sqlx::Result<Uuid> {
    sqlx::query_scalar!(
        r#"insert into harness.memories (project_id, visibility, author_id, name, description, type, body, source, created_at, updated_at)
           values ($1, $2, $3, $4, $5, $6, $7, $8, coalesce($9, now()), coalesce($9, now())) returning id"#,
        m.project_id,
        m.visibility.as_str(),
        m.author_id,
        m.name,
        m.description,
        m.memory_type.as_str(),
        m.body,
        m.source.as_str(),
        m.created_at
    )
    .fetch_one(conn)
    .await
}

pub async fn mark_superseded(
    conn: &mut PgConnection,
    old_id: Uuid,
    new_id: Uuid,
) -> sqlx::Result<bool> {
    let done = sqlx::query!(
        "update harness.memories set superseded_by = $2, superseded_at = now(), updated_at = now() where id = $1 and superseded_by is null",
        old_id,
        new_id
    )
    .execute(conn)
    .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn replace_links(
    conn: &mut PgConnection,
    id: Uuid,
    links: &[String],
) -> sqlx::Result<()> {
    sqlx::query!(
        "delete from harness.memory_links where from_memory_id = $1",
        id
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "insert into harness.memory_links (from_memory_id, to_name) select $1, unnest($2::text[])",
        id,
        links
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub struct BackfillRow {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub body: String,
    pub revision: i32,
    pub updated_at: DateTime<Utc>,
}

/// Live memories with no vector from `model`, newest first, continuing after the `(updated_at, id)`
/// cursor so one tick can walk the whole backlog and attempt each row once.
pub async fn backfill_batch(
    db: impl sqlx::PgExecutor<'_>,
    model: &str,
    after: Option<(DateTime<Utc>, Uuid)>,
    limit: i64,
) -> sqlx::Result<Vec<BackfillRow>> {
    let (after_at, after_id) = after.unzip();
    sqlx::query_as!(
        BackfillRow,
        r#"select id, name, description, body, revision, updated_at from harness.memories
           where archived_at is null and superseded_by is null
             and (embedding is null or embedding_model is distinct from $1)
             and ($2::timestamptz is null or (updated_at, id) < ($2, $3::uuid))
           order by updated_at desc, id desc limit $4"#,
        model,
        after_at,
        after_id,
        limit
    )
    .fetch_all(db)
    .await
}

/// Stores the vector only if the memory is still at `revision`, so a slow embed of an old revision
/// can't overwrite the cleared embedding (or the vector) of a newer edit.
pub async fn store_embedding_at_revision(
    db: impl sqlx::PgExecutor<'_>,
    id: Uuid,
    revision: i32,
    vector: Vec<f32>,
    model: &str,
) -> sqlx::Result<bool> {
    // Runtime query: sqlx macros can't type-check pgvector's `vector` parameter.
    let done = sqlx::query(
        "update harness.memories set embedding = $1, embedding_model = $2 where id = $3 and revision = $4",
    )
    .bind(pgvector::Vector::from(vector))
    .bind(model)
    .bind(id)
    .bind(revision)
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Up to two visible, non-archived memories with this name (superseded included), best match first.
pub async fn find_by_name(
    db: impl sqlx::PgExecutor<'_>,
    scope: &Scope,
    name: &str,
) -> sqlx::Result<Vec<MemoryRow>> {
    sqlx::query_as!(
        MemoryRow,
        r#"select m.id, m.project_id, p.slug as project_slug, m.visibility, u.handle as author, m.name, m.description,
                  m.type as memory_type, m.body, m.pinned, m.source, m.revision, s.name as "superseded_by?",
                  m.created_at, m.updated_at
           from harness.memories m
           join harness.projects p on p.id = m.project_id
           join harness.users u on u.id = m.author_id
           left join harness.memories s on s.id = m.superseded_by
             and harness.is_visible(s.project_id, s.visibility, s.author_id, s.archived_at, $2, $3)
           where m.name = $1 and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)
           order by (m.project_id = $4) desc, (m.visibility = 'project') desc
           limit 2"#,
        name,
        scope.user_id,
        &scope.read_ids()[..],
        scope.project_id
    )
    .fetch_all(db)
    .await
}

/// Same visibility rule, ignoring archival, then require archived: "it exists but is archived".
pub async fn archived_exists(
    db: impl sqlx::PgExecutor<'_>,
    scope: &Scope,
    name: &str,
) -> sqlx::Result<bool> {
    sqlx::query_scalar!(
        r#"select exists(select 1 from harness.memories m where m.name = $1 and m.archived_at is not null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, null, $2, $3)) as "exists!""#,
        name,
        scope.user_id,
        &scope.read_ids()[..]
    )
    .fetch_one(db)
    .await
}

pub async fn links_of(
    db: impl sqlx::PgExecutor<'_>,
    scope: &Scope,
    id: Uuid,
) -> sqlx::Result<Vec<LinkRow>> {
    sqlx::query_as!(
        LinkRow,
        r#"select l.to_name as name,
                  (select m2.description from harness.memories m2
                   where m2.name = l.to_name and m2.superseded_by is null
                     and harness.is_visible(m2.project_id, m2.visibility, m2.author_id, m2.archived_at, $2, $3)
                   order by (m2.project_id = $4) desc limit 1) as "description?"
           from harness.memory_links l where l.from_memory_id = $1 order by l.to_name"#,
        id,
        scope.user_id,
        &scope.read_ids()[..],
        scope.project_id
    )
    .fetch_all(db)
    .await
}

pub async fn backlinks_of(
    db: impl sqlx::PgExecutor<'_>,
    scope: &Scope,
    name: &str,
) -> sqlx::Result<Vec<LinkRow>> {
    sqlx::query_as!(
        LinkRow,
        r#"select distinct m.name, m.description as "description?"
           from harness.memory_links l join harness.memories m on m.id = l.from_memory_id
           where l.to_name = $1 and m.superseded_by is null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)
           order by m.name"#,
        name,
        scope.user_id,
        &scope.read_ids()[..]
    )
    .fetch_all(db)
    .await
}

/// Locks the row for this transaction and returns its current revision; `None` if it was archived meanwhile.
pub async fn lock_revision(conn: &mut PgConnection, id: Uuid) -> sqlx::Result<Option<i32>> {
    sqlx::query_scalar!(
        "select revision from harness.memories where id = $1 and archived_at is null for update",
        id
    )
    .fetch_optional(conn)
    .await
}

/// Snapshots the CURRENT state into memory_revisions before an update.
pub async fn insert_revision(
    conn: &mut PgConnection,
    id: Uuid,
    edited_by: Uuid,
    source: Source,
) -> sqlx::Result<()> {
    sqlx::query!(
        r#"insert into harness.memory_revisions (memory_id, revision, description, body, type, edited_by, source)
           select id, revision, description, body, type, $2, $3 from harness.memories where id = $1"#,
        id,
        edited_by,
        source.as_str()
    )
    .execute(conn)
    .await?;
    Ok(())
}

pub async fn update_fields(
    conn: &mut PgConnection,
    id: Uuid,
    description: Option<&str>,
    body: Option<&str>,
    memory_type: Option<MemoryType>,
    pinned: Option<bool>,
) -> sqlx::Result<(i32, String, String, String)> {
    let row = sqlx::query!(
        r#"update harness.memories set
             description = coalesce($2, description), body = coalesce($3, body),
             type = coalesce($4, type), pinned = coalesce($5, pinned),
             embedding = case when $2::text is null and $3::text is null then embedding end,
             embedding_model = case when $2::text is null and $3::text is null then embedding_model end,
             revision = revision + 1, updated_at = now()
           where id = $1 returning revision, name, description, body"#,
        id,
        description,
        body,
        memory_type.map(|t| t.as_str()),
        pinned
    )
    .fetch_one(conn)
    .await?;
    Ok((row.revision, row.name, row.description, row.body))
}

/// `false` if the memory was already archived (a concurrent archive won).
pub async fn archive(conn: &mut PgConnection, id: Uuid, reason: &str) -> sqlx::Result<bool> {
    let done = sqlx::query!(
        "update harness.memories set archived_at = now(), archive_reason = $2, updated_at = now() where id = $1 and archived_at is null",
        id,
        reason
    )
    .execute(conn)
    .await?;
    Ok(done.rows_affected() == 1)
}

pub struct WakeRow {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub memory_type: String,
}

pub async fn wakeup_pinned(
    db: impl sqlx::PgExecutor<'_>,
    scope: &Scope,
) -> sqlx::Result<Vec<WakeRow>> {
    sqlx::query_as!(
        WakeRow,
        r#"select m.id, m.name, m.description, m.type as memory_type from harness.memories m
           where m.pinned and m.superseded_by is null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $1, $2)
           order by m.updated_at desc limit 50"#,
        scope.user_id,
        &scope.read_ids()[..]
    )
    .fetch_all(db)
    .await
}

pub async fn wakeup_ranked(
    db: impl sqlx::PgExecutor<'_>,
    scope: &Scope,
) -> sqlx::Result<Vec<WakeRow>> {
    sqlx::query_as!(
        WakeRow,
        r#"select m.id, m.name, m.description, m.type as memory_type from harness.memories m
           where not m.pinned and m.superseded_by is null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $1, $2)
           order by (m.updated_at > now() - interval '14 days') desc,
                    (select count(*) from harness.memory_links l join harness.memories src on src.id = l.from_memory_id
                      where l.to_name = m.name and src.archived_at is null and src.superseded_by is null
                        and harness.is_visible(src.project_id, src.visibility, src.author_id, src.archived_at, $1, $2)) desc,
                    m.updated_at desc
           limit 200"#,
        scope.user_id,
        &scope.read_ids()[..]
    )
    .fetch_all(db)
    .await
}

/// The memory named `name` in the write project, project-visible first; superseded memories may still be edited.
pub async fn find_editable_id(
    db: impl sqlx::PgExecutor<'_>,
    scope: &Scope,
    name: &str,
) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar!(
        r#"select m.id from harness.memories m where m.name = $1
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)
           order by (m.visibility = 'project') desc limit 1"#,
        name,
        scope.user_id,
        &[scope.project_id][..]
    )
    .fetch_optional(db)
    .await
}

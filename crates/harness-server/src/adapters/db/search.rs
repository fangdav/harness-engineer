use super::memories::LinkRow;
use crate::domain::Scope;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

pub struct HitRow {
    pub id: Uuid,
    pub name: String,
    pub project: String,
    pub description: String,
    pub memory_type: String,
    pub visibility: String,
    pub updated_at: DateTime<Utc>,
    pub snippet: String,
}

pub async fn keyword_ids(
    db: &PgPool,
    scope: &Scope,
    query: &str,
    memory_type: Option<&str>,
) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar!(
        r#"select m.id from harness.memories m, websearch_to_tsquery('english', $1) q
           where m.fts @@ q and m.superseded_by is null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)
             and ($4::text is null or m.type = $4)
           order by ts_rank_cd(m.fts, q) desc, m.updated_at desc
           limit 50"#,
        query,
        scope.user_id,
        &scope.read_ids()[..],
        memory_type
    )
    .fetch_all(db)
    .await
}

pub async fn vector_ids(
    db: &PgPool,
    scope: &Scope,
    vector: Vec<f32>,
    model: &str,
    memory_type: Option<&str>,
) -> sqlx::Result<Vec<Uuid>> {
    // Runtime query: sqlx macros can't type-check pgvector's `vector` parameter.
    sqlx::query_scalar(
        r#"select m.id from harness.memories m
           where m.embedding is not null and m.embedding_model = $5 and m.superseded_by is null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)
             and ($4::text is null or m.type = $4)
           order by m.embedding <=> $1
           limit 50"#,
    )
    .bind(pgvector::Vector::from(vector))
    .bind(scope.user_id)
    .bind(scope.read_ids())
    .bind(memory_type)
    .bind(model)
    .fetch_all(db)
    .await
}

pub async fn hits(db: &PgPool, ids: &[Uuid], query: &str) -> sqlx::Result<Vec<HitRow>> {
    sqlx::query_as!(
        HitRow,
        r#"select m.id, m.name, p.slug as project, m.description, m.type as memory_type, m.visibility, m.updated_at,
                  ts_headline('english', m.body, websearch_to_tsquery('english', $2),
                              'MaxFragments=1, MaxWords=25, MinWords=8') as "snippet!"
           from harness.memories m join harness.projects p on p.id = m.project_id
           where m.id = any($1)"#,
        ids,
        query
    )
    .fetch_all(db)
    .await
}

/// Outgoing links and backlinks of `top`, visible and live, excluding `top` itself.
pub async fn neighbours(db: &PgPool, scope: &Scope, top: &[Uuid]) -> sqlx::Result<Vec<LinkRow>> {
    sqlx::query_as!(
        LinkRow,
        r#"with top as (select id, name from harness.memories where id = any($1)),
           cand as (
             select m.id from harness.memory_links l join top on top.id = l.from_memory_id
               join harness.memories m on m.name = l.to_name
             union
             select m.id from harness.memory_links l join top on top.name = l.to_name
               join harness.memories m on m.id = l.from_memory_id
           )
           select m.name, m.description as "description?"
           from cand join harness.memories m on m.id = cand.id
           where not (m.id = any($1)) and m.superseded_by is null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)
           order by m.name limit 10"#,
        top,
        scope.user_id,
        &scope.read_ids()[..]
    )
    .fetch_all(db)
    .await
}

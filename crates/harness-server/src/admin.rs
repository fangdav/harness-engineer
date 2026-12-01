use anyhow::{Context, bail};
use harness_core::types::TEAM_PROJECT;
use sqlx::PgPool;
use uuid::Uuid;

/// Creates a user and adds them to `_team`, so team-wide memory is visible to everyone.
pub async fn add_user(db: &PgPool, handle: &str) -> anyhow::Result<Uuid> {
    let mut tx = db.begin().await?;
    let id = sqlx::query_scalar!(
        "insert into harness.users (handle) values ($1) returning id",
        handle
    )
    .fetch_one(&mut *tx)
    .await
    .with_context(|| format!("creating user {handle}"))?;
    sqlx::query!(
        "insert into harness.project_members (project_id, user_id) select id, $1 from harness.projects where slug = $2",
        id,
        TEAM_PROJECT
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn add_project(db: &PgPool, slug: &str, name: &str) -> anyhow::Result<Uuid> {
    Ok(sqlx::query_scalar!(
        "insert into harness.projects (slug, name) values ($1, $2) returning id",
        slug,
        name
    )
    .fetch_one(db)
    .await
    .with_context(|| format!("creating project {slug}"))?)
}

pub async fn add_member(db: &PgPool, slug: &str, handle: &str, admin: bool) -> anyhow::Result<()> {
    let role = if admin { "admin" } else { "member" };
    let n = sqlx::query!(
        r#"insert into harness.project_members (project_id, user_id, role)
           select p.id, u.id, $3 from harness.projects p, harness.users u where p.slug = $1 and u.handle = $2
           on conflict (project_id, user_id) do update set role = excluded.role"#,
        slug,
        handle,
        role
    )
    .execute(db)
    .await?
    .rows_affected();
    if n == 0 {
        bail!("no such project {slug} or user {handle}");
    }
    Ok(())
}

pub async fn remove_member(db: &PgPool, slug: &str, handle: &str) -> anyhow::Result<()> {
    sqlx::query!(
        r#"delete from harness.project_members m using harness.projects p, harness.users u
           where m.project_id = p.id and m.user_id = u.id and p.slug = $1 and u.handle = $2"#,
        slug,
        handle
    )
    .execute(db)
    .await?;
    Ok(())
}

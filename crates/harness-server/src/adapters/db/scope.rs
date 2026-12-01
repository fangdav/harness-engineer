use harness_core::types::TEAM_PROJECT;
use uuid::Uuid;

pub struct Membership {
    pub project_id: Uuid,
    pub team_id: Uuid,
    pub member: bool,
    pub in_team: bool,
}

/// `None` when the project does not exist.
pub async fn membership(
    db: impl sqlx::PgExecutor<'_>,
    user_id: Uuid,
    slug: &str,
) -> sqlx::Result<Option<Membership>> {
    sqlx::query_as!(
        Membership,
        r#"select p.id as project_id, t.id as team_id,
                  exists(select 1 from harness.project_members m where m.project_id = p.id and m.user_id = $2) as "member!",
                  exists(select 1 from harness.project_members m where m.project_id = t.id and m.user_id = $2) as "in_team!"
           from harness.projects p cross join harness.projects t
           where p.slug = $1 and t.slug = $3"#,
        slug,
        user_id,
        TEAM_PROJECT
    )
    .fetch_optional(db)
    .await
}

pub async fn project_slugs(
    db: impl sqlx::PgExecutor<'_>,
    user_id: Uuid,
) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar!(
        "select p.slug from harness.projects p join harness.project_members m on m.project_id = p.id where m.user_id = $1 order by p.slug collate \"C\"",
        user_id
    )
    .fetch_all(db)
    .await
}

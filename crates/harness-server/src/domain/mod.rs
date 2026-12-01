pub mod memories;
pub mod search;
pub mod wakeup;

use harness_core::types::{Source, TEAM_PROJECT};
use sqlx::PgPool;
use uuid::Uuid;

/// Who is calling: resolved from the API key by the auth middleware.
#[derive(Debug, Clone)]
pub struct Actor {
    pub user_id: Uuid,
    pub handle: String,
    pub source: Source,
}

/// The project a call targets plus `_team`. Reads use `read_ids()`; writes go to `project_id`.
#[derive(Debug, Clone)]
pub struct Scope {
    pub user_id: Uuid,
    pub project_id: Uuid,
    pub project_slug: String,
    pub team_id: Uuid,
    /// `_team` is readable only while the user is still a member of it.
    pub in_team: bool,
}

impl Scope {
    pub fn read_ids(&self) -> Vec<Uuid> {
        if self.project_id == self.team_id || !self.in_team {
            vec![self.project_id]
        } else {
            vec![self.project_id, self.team_id]
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DomainError {
    #[error("pass `project` from the session-start note (e.g. `fight-stack`)")]
    MissingProject,
    #[error("unknown project {0}")]
    UnknownProject(String),
    #[error("not a member of {0}")]
    NotMember(String),
    #[error("no memory named {0} in {1}")]
    NotFound(String, String),
    #[error("archived: restore via admin")]
    Archived,
    #[error("name exists: use memory_update")]
    NameExists,
    #[error("stale: current revision is {0}; call memory_get, merge, retry")]
    Stale(i32),
    #[error("supersedes target {0} not found")]
    SupersedeTargetMissing(String),
    #[error("query must not be empty")]
    EmptyQuery,
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

pub async fn scope_for(db: &PgPool, user_id: Uuid, slug: &str) -> Result<Scope, DomainError> {
    let slug = slug.trim();
    if slug.is_empty() {
        return Err(DomainError::MissingProject);
    }
    let row = sqlx::query!(
        r#"select p.id, t.id as team_id,
                  exists(select 1 from harness.project_members m where m.project_id = p.id and m.user_id = $2) as "member!",
                  exists(select 1 from harness.project_members m where m.project_id = t.id and m.user_id = $2) as "in_team!"
           from harness.projects p cross join harness.projects t
           where p.slug = $1 and t.slug = $3"#,
        slug,
        user_id,
        TEAM_PROJECT
    )
    .fetch_optional(db)
    .await?
    .ok_or_else(|| DomainError::UnknownProject(slug.to_string()))?;
    if !row.member {
        return Err(DomainError::NotMember(slug.to_string()));
    }
    Ok(Scope {
        user_id,
        project_id: row.id,
        project_slug: slug.to_string(),
        team_id: row.team_id,
        in_team: row.in_team,
    })
}

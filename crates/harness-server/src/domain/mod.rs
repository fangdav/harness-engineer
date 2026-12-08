pub mod memories;
pub mod search;
pub mod wakeup;

use crate::adapters::db::access::{self, AccessKind};
use crate::state::AppState;
use harness_core::types::Source;
use sqlx::PgPool;
use uuid::Uuid;

/// Who is calling: resolved from the API key by the auth middleware.
#[derive(Debug, Clone)]
pub struct Actor {
    pub user_id: Uuid,
    pub handle: String,
    pub source: Source,
    /// The one project an engine run may use (`X-Harness-Project`); always `None` for other sources.
    pub engine_project: Option<String>,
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
    #[error("pass `project` from the session-start note (e.g. `acme-shop`)")]
    MissingProject,
    /// One answer for "no such project" and "not a member", so a key can't list project slugs.
    #[error(
        "no project named {0} that you are a member of: check the slug, or ask an admin to add you"
    )]
    NoProject(String),
    #[error("no memory named {0} in {1} (a team-wide memory is edited with project \"_team\")")]
    NotFound(String, String),
    #[error("archived: restore via admin")]
    Archived,
    #[error("name exists: use memory_update")]
    NameExists,
    #[error("name is held by an archived memory: pick another name, or ask an admin to restore it")]
    NameArchived,
    #[error("stale: current revision is {0}; call memory_get, merge, retry")]
    Stale(i32),
    #[error("supersedes target {0} not found")]
    SupersedeTargetMissing(String),
    #[error("query must not be empty")]
    EmptyQuery,
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    EngineRefused(String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// The engine reads untrusted transcripts, so its calls are held to the project its daemon named.
pub async fn scope_for(db: &PgPool, actor: &Actor, slug: &str) -> Result<Scope, DomainError> {
    let slug = slug.trim();
    if slug.is_empty() {
        return Err(DomainError::MissingProject);
    }
    if let Some(bound) = &actor.engine_project
        && bound != slug
    {
        return Err(DomainError::EngineRefused(format!(
            "the engine is bound to project {bound}: pass `project` as {bound}"
        )));
    }
    let user_id = actor.user_id;
    let row = crate::adapters::db::scope::membership(db, user_id, slug)
        .await?
        .filter(|row| row.member)
        .ok_or_else(|| DomainError::NoProject(slug.to_string()))?;
    Ok(Scope {
        user_id,
        project_id: row.project_id,
        project_slug: slug.to_string(),
        team_id: row.team_id,
        in_team: row.in_team,
    })
}

/// The work is already done (a write committed, a memory read, a search answered), so a failed
/// log line must not turn success into an error.
pub(crate) async fn log_access(
    state: &AppState,
    scope: &Scope,
    actor: &Actor,
    kind: AccessKind,
    query: Option<&str>,
    memory_ids: &[Uuid],
) {
    if let Err(e) = access::log_access(
        &state.db,
        actor.user_id,
        Some(scope.project_id),
        kind,
        query,
        memory_ids,
        actor.source,
    )
    .await
    {
        tracing::warn!(
            kind = memories::db_error_kind(&e),
            "access log write failed"
        );
    }
}

use super::ApiError;
use crate::{
    domain::{
        Actor, DomainError,
        memories::{self, ImportItem, ImportOutcome, MemoryView},
        scope_for,
        search::{self, SearchOutput, SearchParams},
        wakeup,
    },
    state::AppState,
};
use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    routing::{get, post},
};
use harness_core::types::MemoryType;
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/me", get(me))
        .route("/wakeup", get(wakeup_handler))
        .route("/search", get(search_handler))
        .route("/memories/{project}/{name}", get(get_memory))
        .route(
            "/import",
            post(import).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
}

#[derive(Serialize)]
struct Me {
    handle: String,
    projects: Vec<String>,
}

async fn me(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
) -> Result<Json<Me>, ApiError> {
    let projects = sqlx::query_scalar!(
        "select p.slug from harness.projects p join harness.project_members m on m.project_id = p.id where m.user_id = $1 order by p.slug collate \"C\"",
        actor.user_id
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Me {
        handle: actor.handle,
        projects,
    }))
}

#[derive(Deserialize)]
struct ProjectQuery {
    project: String,
}

#[derive(Serialize)]
struct WakeupOut {
    text: String,
}

async fn wakeup_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    Query(q): Query<ProjectQuery>,
) -> Result<Json<WakeupOut>, ApiError> {
    let scope = scope_for(&state.db, actor.user_id, &q.project).await?;
    Ok(Json(WakeupOut {
        text: wakeup::wakeup_text(&state, &scope, &actor).await?,
    }))
}

#[derive(Deserialize)]
struct SearchQuery {
    project: String,
    q: String,
    #[serde(rename = "type")]
    memory_type: Option<MemoryType>,
    limit: Option<u8>,
}

async fn search_handler(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    Query(q): Query<SearchQuery>,
) -> Result<Json<SearchOutput>, ApiError> {
    let scope = scope_for(&state.db, actor.user_id, &q.project).await?;
    let params = SearchParams {
        query: q.q,
        memory_type: q.memory_type,
        limit: q.limit,
    };
    Ok(Json(search::search(&state, &scope, &actor, params).await?))
}

async fn get_memory(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    Path((project, name)): Path<(String, String)>,
) -> Result<Json<MemoryView>, ApiError> {
    let scope = scope_for(&state.db, actor.user_id, &project).await?;
    Ok(Json(memories::get(&state, &scope, &actor, &name).await?))
}

#[derive(Deserialize)]
struct ImportBody {
    project: String,
    memories: Vec<ImportItem>,
}

#[derive(Serialize, Default)]
struct Rejected {
    name: String,
    reason: String,
}

#[derive(Serialize, Default)]
struct ImportReport {
    imported: Vec<String>,
    skipped: Vec<String>,
    rejected: Vec<Rejected>,
}

async fn import(
    State(state): State<AppState>,
    Extension(actor): Extension<Actor>,
    Json(body): Json<ImportBody>,
) -> Result<Json<ImportReport>, ApiError> {
    if body.memories.len() > 100 {
        return Err(DomainError::Invalid("at most 100 memories per import batch".into()).into());
    }
    let scope = scope_for(&state.db, actor.user_id, &body.project).await?;
    let mut report = ImportReport::default();
    for item in &body.memories {
        match memories::import_one(&state, &scope, &actor, item).await? {
            ImportOutcome::Imported => report.imported.push(item.name.clone()),
            ImportOutcome::Skipped => report.skipped.push(item.name.clone()),
            ImportOutcome::Rejected(reason) => report.rejected.push(Rejected {
                name: item.name.clone(),
                reason,
            }),
        }
    }
    Ok(Json(report))
}

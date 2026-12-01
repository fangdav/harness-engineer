use super::{Actor, DomainError, Scope};
use crate::adapters::db::{
    access::{self, AccessKind},
    memories as db,
};
use crate::state::AppState;
use harness_core::{
    types::MemoryType,
    wakeup::{WAKEUP_BUDGET, WakeupEntry, pack_wakeup},
};

pub fn header(slug: &str) -> String {
    format!(
        "Team memory (harness) — project `{slug}`.\n\
         Pass `project: \"{slug}\"` to memory tools. Search team memory before assuming how this repo works. \
         Write durable, non-obvious team facts (search first; one fact per memory). Supersede facts that are no longer true."
    )
}

fn entries(rows: &[db::WakeRow]) -> Vec<WakeupEntry> {
    rows.iter()
        .map(|r| WakeupEntry {
            name: r.name.clone(),
            description: r.description.clone(),
            memory_type: r.memory_type.parse().unwrap_or(MemoryType::Project),
        })
        .collect()
}

pub async fn wakeup_text(
    state: &AppState,
    scope: &Scope,
    actor: &Actor,
) -> Result<String, DomainError> {
    let pinned = db::wakeup_pinned(&state.db, scope).await?;
    let ranked = db::wakeup_ranked(&state.db, scope).await?;
    let text = pack_wakeup(
        &header(&scope.project_slug),
        &entries(&pinned),
        &entries(&ranked),
        WAKEUP_BUDGET,
    );
    let ids: Vec<_> = pinned.iter().chain(&ranked).map(|r| r.id).collect();
    access::log_access(
        &state.db,
        actor.user_id,
        Some(scope.project_id),
        AccessKind::Wakeup,
        None,
        &ids,
        actor.source,
    )
    .await?;
    Ok(text)
}

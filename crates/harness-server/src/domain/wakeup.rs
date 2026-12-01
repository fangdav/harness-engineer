use super::{Actor, DomainError, Scope};
use crate::adapters::db::{
    access::{self, AccessKind},
    memories as db,
};
use crate::state::AppState;
use harness_core::wakeup::{WAKEUP_BUDGET, WakeupEntry, pack_wakeup};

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
            memory_type: r
                .memory_type
                .parse()
                .expect("memories.type check constraint admits only MemoryType values"),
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
    let packed = pack_wakeup(
        &header(&scope.project_slug),
        &entries(&pinned),
        &entries(&ranked),
        WAKEUP_BUDGET,
    );
    let ids: Vec<_> = packed
        .pinned_kept
        .iter()
        .map(|&i| pinned[i].id)
        .chain(packed.ranked_kept.iter().map(|&i| ranked[i].id))
        .collect();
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
    Ok(packed.text)
}

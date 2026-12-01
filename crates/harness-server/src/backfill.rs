use crate::{
    adapters::{
        db::memories::store_embedding_at_revision,
        embed::{Embedder, Kind},
    },
    domain::memories::embedding_text,
    state::AppState,
};
use std::time::Duration;

const BATCH: i64 = 64;

/// Embeds up to one batch of memories whose vector is missing or from another model; returns how many were stored.
pub async fn backfill_once(state: &AppState) -> anyhow::Result<usize> {
    if matches!(state.embedder, Embedder::Disabled) {
        return Ok(0);
    }
    let rows = sqlx::query!(
        r#"select id, name, description, body, revision from harness.memories
           where archived_at is null and (embedding is null or embedding_model is distinct from $1)
           order by updated_at desc limit $2"#,
        state.embedder.model(),
        BATCH
    )
    .fetch_all(&state.db)
    .await?;
    if rows.is_empty() {
        return Ok(0);
    }
    let texts: Vec<String> = rows
        .iter()
        .map(|r| embedding_text(&r.name, &r.description, &r.body))
        .collect();
    let vectors = state.embedder.embed(&texts, Kind::Document).await?;
    let mut stored = 0;
    for (row, v) in rows.iter().zip(vectors) {
        let model = state.embedder.model();
        if store_embedding_at_revision(&state.db, row.id, row.revision, v, model).await? {
            stored += 1;
        }
    }
    Ok(stored)
}

pub async fn run_backfill(state: AppState) {
    let mut tick = tokio::time::interval(Duration::from_secs(300));
    loop {
        tick.tick().await;
        match backfill_once(&state).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(count = n, "backfilled embeddings"),
            Err(e) => tracing::warn!(error = %e, "embedding backfill failed"),
        }
    }
}

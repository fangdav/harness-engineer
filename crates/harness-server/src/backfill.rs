use crate::{
    adapters::{
        db::memories::{BackfillRow, backfill_batch, store_embedding_at_revision},
        embed::{Embedder, Kind},
    },
    domain::memories::{db_error_kind, embedding_text},
    state::AppState,
};
use std::time::Duration;

const BATCH: i64 = 64;

/// Walks the whole backlog newest first, one batch at a time, and tries each row at most once per
/// call: a row the embedder keeps rejecting stays NULL without blocking the rows behind it.
/// Returns how many vectors were stored.
pub async fn backfill_once(state: &AppState) -> sqlx::Result<usize> {
    if matches!(state.embedder, Embedder::Disabled) {
        return Ok(0);
    }
    let mut stored = 0;
    let mut after = None;
    loop {
        let rows = backfill_batch(&state.db, state.embedder.model(), after, BATCH).await?;
        let Some(last) = rows.last() else {
            return Ok(stored);
        };
        after = Some((last.updated_at, last.id));
        stored += embed_rows(state, &rows).await?;
    }
}

/// One request for the batch; if it fails, one request per row so a single bad text can't sink the rest.
async fn embed_rows(state: &AppState, rows: &[BackfillRow]) -> sqlx::Result<usize> {
    let texts: Vec<String> = rows.iter().map(row_text).collect();
    let mut stored = 0;
    match state.embedder.embed(&texts, Kind::Document).await {
        Ok(vectors) => {
            for (row, v) in rows.iter().zip(vectors) {
                stored += store(state, row, v).await?;
            }
        }
        Err(e) => {
            tracing::warn!(kind = %e, "batch embedding failed; retrying rows one at a time");
            for row in rows {
                match state.embedder.embed(&[row_text(row)], Kind::Document).await {
                    Ok(mut v) if v.len() == 1 => stored += store(state, row, v.remove(0)).await?,
                    Ok(_) => tracing::warn!(kind = "unexpected vector count", "skipping row"),
                    Err(e) => tracing::warn!(kind = %e, "skipping row the embedder rejects"),
                }
            }
        }
    }
    Ok(stored)
}

fn row_text(row: &BackfillRow) -> String {
    embedding_text(&row.name, &row.description, &row.body)
}

async fn store(state: &AppState, row: &BackfillRow, vector: Vec<f32>) -> sqlx::Result<usize> {
    let model = state.embedder.model();
    store_embedding_at_revision(&state.db, row.id, row.revision, vector, model)
        .await
        .map(usize::from)
}

pub async fn run_backfill(state: AppState) {
    let mut tick = tokio::time::interval(Duration::from_secs(300));
    loop {
        tick.tick().await;
        match backfill_once(&state).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(count = n, "backfilled embeddings"),
            Err(e) => tracing::warn!(kind = db_error_kind(&e), "embedding backfill failed"),
        }
    }
}

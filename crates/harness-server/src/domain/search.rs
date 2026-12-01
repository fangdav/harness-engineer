use super::{Actor, DomainError, Scope, memories::LinkRef};
use crate::adapters::db::{access::AccessKind, search as db};
use crate::adapters::embed::Kind;
use crate::state::AppState;
use chrono::{DateTime, Utc};
use harness_core::{rrf::rrf_merge, secrets, types::MemoryType};
use serde::Serialize;
use std::{collections::HashMap, time::Duration};

const MAX_QUERY_CHARS: usize = 1_000;

pub struct SearchParams {
    pub query: String,
    pub memory_type: Option<MemoryType>,
    pub limit: Option<u8>,
}

#[derive(Debug, Serialize)]
pub struct SearchHit {
    pub name: String,
    pub project: String,
    pub description: String,
    #[serde(rename = "type")]
    pub memory_type: String,
    pub visibility: String,
    pub updated_at: DateTime<Utc>,
    pub snippet: String,
    pub score: f64,
}

#[derive(Debug, Serialize)]
pub struct SearchOutput {
    pub results: Vec<SearchHit>,
    pub related: Vec<LinkRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

pub async fn search(
    state: &AppState,
    scope: &Scope,
    actor: &Actor,
    params: SearchParams,
) -> Result<SearchOutput, DomainError> {
    let query = params.query.trim();
    if query.is_empty() {
        return Err(DomainError::EmptyQuery);
    }
    if query.contains('\0') {
        return Err(DomainError::Invalid("query contains a NUL byte".into()));
    }
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(DomainError::Invalid(
            "query is too long: shorten it to 1,000 characters or fewer".into(),
        ));
    }
    // The query is logged and sent to the embedder, so a pasted credential stops here.
    let found = secrets::scan(query);
    if !found.is_empty() {
        return Err(DomainError::Invalid(secrets::describe(&found, "query")));
    }
    let limit = params.limit.unwrap_or(10).clamp(1, 25) as usize;
    let type_filter = params.memory_type.map(|t| t.as_str());

    let keyword = db::keyword_ids(&state.db, scope, query, type_filter).await?;
    let embedded = tokio::time::timeout(
        Duration::from_secs(2),
        state.embedder.embed(&[query.to_string()], Kind::Query),
    )
    .await;
    let (vector, note) = match embedded {
        Ok(Ok(mut v)) if !v.is_empty() => (
            db::vector_ids(
                &state.db,
                scope,
                v.remove(0),
                state.embedder.model(),
                type_filter,
            )
            .await?,
            None,
        ),
        failed => {
            let reason = match failed {
                Ok(Ok(_)) => "empty response".to_string(),
                Ok(Err(e)) => e.to_string(),
                Err(_) => "timeout".to_string(),
            };
            tracing::warn!(reason, "search fell back to keyword-only");
            (
                Vec::new(),
                Some("keyword-only: embeddings unavailable".to_string()),
            )
        }
    };

    let merged = rrf_merge(&[keyword, vector], limit);
    let ids: Vec<_> = merged.iter().map(|(id, _)| *id).collect();
    let mut rows: HashMap<_, _> = db::hits(&state.db, &ids, query)
        .await?
        .into_iter()
        .map(|r| (r.id, r))
        .collect();
    let results: Vec<SearchHit> = merged
        .iter()
        .filter_map(|(id, score)| {
            rows.remove(id).map(|r| SearchHit {
                name: r.name,
                project: r.project,
                description: r.description,
                memory_type: r.memory_type,
                visibility: r.visibility,
                updated_at: r.updated_at,
                snippet: r.snippet,
                score: *score,
            })
        })
        .collect();

    let top = &ids[..ids.len().min(3)];
    let related = db::neighbours(&state.db, scope, top)
        .await?
        .into_iter()
        .filter(|n| !results.iter().any(|h| h.name == n.name))
        .take(3)
        .map(|n| LinkRef {
            name: n.name,
            description: n.description,
        })
        .collect();

    super::log_access(state, scope, actor, AccessKind::Search, Some(query), &ids).await;
    Ok(SearchOutput {
        results,
        related,
        note,
    })
}

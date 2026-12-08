use super::{Actor, DomainError, Scope};
use crate::adapters::db::{access::AccessKind, memories as db};
use crate::adapters::embed::{EmbedError, Kind};
use crate::state::AppState;
use chrono::{DateTime, Utc};
use harness_core::{links::extract_links, secrets, text::first_hidden, types::*};
use serde::Serialize;
use std::time::Duration;
use uuid::Uuid;

pub struct WriteInput {
    pub name: String,
    pub description: String,
    pub memory_type: MemoryType,
    pub body: String,
    pub visibility: Visibility,
    pub supersedes: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct WriteOutput {
    pub name: String,
    pub revision: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkRef {
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct MemoryView {
    pub name: String,
    pub project: String,
    pub description: String,
    #[serde(rename = "type")]
    pub memory_type: String,
    pub visibility: String,
    pub body: String,
    pub pinned: bool,
    pub revision: i32,
    pub source: String,
    pub author: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    pub links: Vec<LinkRef>,
    pub backlinks: Vec<LinkRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

const MAX_REASON_CHARS: usize = 500;

/// Injected transcript text must not edit or remove what is already filed.
fn refuse_engine_edit(actor: &Actor) -> Result<(), DomainError> {
    if actor.source == Source::Engine {
        Err(DomainError::EngineRefused(
            "the engine can't update or archive memories: file a new memory with memory_write instead"
                .into(),
        ))
    } else {
        Ok(())
    }
}

pub fn embedding_text(name: &str, description: &str, body: &str) -> String {
    format!("{name}\n{description}\n{body}")
}

fn reject_secrets(field: &str, text: &str) -> Result<(), DomainError> {
    let found = secrets::scan(text);
    if found.is_empty() {
        Ok(())
    } else {
        Err(DomainError::Invalid(secrets::describe(&found, field)))
    }
}

/// Stored text is shown in terminals and injected into agent sessions, so nothing a reader
/// cannot see goes in. This also keeps out NUL, which Postgres text cannot hold.
fn reject_hidden(field: &str, text: &str) -> Result<(), DomainError> {
    match first_hidden(text) {
        Some(c) => Err(DomainError::Invalid(format!(
            "{field} contains a control or invisible character (U+{:04X}): remove it",
            c as u32
        ))),
        None => Ok(()),
    }
}

pub(crate) fn check_name(name: &str) -> Result<(), DomainError> {
    validate_name(name).map_err(DomainError::Invalid)?;
    reject_secrets("name", name)
}

pub(crate) fn check_description(description: &str) -> Result<(), DomainError> {
    validate_description(description).map_err(DomainError::Invalid)?;
    reject_hidden("description", description)?;
    reject_secrets("description", description)
}

pub(crate) fn check_body(body: &str) -> Result<(), DomainError> {
    validate_body(body).map_err(DomainError::Invalid)?;
    reject_hidden("body", body)?;
    reject_secrets("body", body)
}

pub(crate) fn map_unique(e: sqlx::Error) -> DomainError {
    match e.as_database_error().and_then(|d| d.code()) {
        Some(code) if code == "23505" => DomainError::NameExists,
        _ => DomainError::Db(e),
    }
}

/// A coarse label for logs: database errors can echo row values, so only the kind is logged.
pub(crate) fn db_error_kind(e: &sqlx::Error) -> &'static str {
    match e {
        sqlx::Error::Database(_) => "database",
        sqlx::Error::Io(_) | sqlx::Error::Tls(_) => "connection",
        sqlx::Error::PoolTimedOut => "pool_timeout",
        _ => "other",
    }
}

/// Best effort: a slow or failing embedder never fails the write; the backfill task retries.
/// The vector is stored only if the memory is still at `revision`, the one just committed.
/// Failures are logged by kind only, never with the text.
pub async fn embed_and_store(state: &AppState, id: Uuid, revision: i32, text: String) {
    let texts = [text];
    let call = state.embedder.embed(&texts, Kind::Document);
    match tokio::time::timeout(Duration::from_secs(3), call).await {
        Err(_) => tracing::warn!(kind = "timeout", "embedding failed; backfill will retry"),
        Ok(Err(EmbedError::Disabled)) => {}
        Ok(Err(e)) => tracing::warn!(kind = %e, "embedding failed; backfill will retry"),
        Ok(Ok(mut vectors)) => {
            if let Some(v) = vectors.pop()
                && let Err(e) = db::store_embedding_at_revision(
                    &state.db,
                    id,
                    revision,
                    v,
                    state.embedder.model(),
                )
                .await
            {
                tracing::warn!(kind = db_error_kind(&e), "storing embedding failed");
            }
        }
    }
}

/// Why no live memory answers to `name`: it is archived, or it was never there.
/// An edit looks only in the project it names, unlike a read, so its error says where the
/// team-wide memories are.
async fn missing(state: &AppState, scope: &Scope, name: &str, editing: bool) -> DomainError {
    let mut place = scope.project_slug.clone();
    if editing && scope.project_id != scope.team_id {
        place.push_str(" (a team-wide memory is edited with project \"_team\")");
        // A live one the caller can read comes before an archived one of the same name.
        match db::find_by_name(&state.db, scope, name).await {
            Ok(rows) if rows.is_empty() => {}
            Ok(_) => return DomainError::NotFound(name.to_string(), place),
            Err(e) => return DomainError::Db(e),
        }
    }
    match db::archived_exists(&state.db, scope, name).await {
        Ok(true) => DomainError::Archived,
        Ok(false) => DomainError::NotFound(name.to_string(), place),
        Err(e) => DomainError::Db(e),
    }
}

fn refs(rows: Vec<db::LinkRow>) -> Vec<LinkRef> {
    rows.into_iter()
        .map(|r| LinkRef {
            name: r.name,
            description: r.description,
        })
        .collect()
}

pub async fn write(
    state: &AppState,
    scope: &Scope,
    actor: &Actor,
    input: WriteInput,
) -> Result<WriteOutput, DomainError> {
    if actor.source == Source::Engine && actor.engine_project.is_none() {
        return Err(DomainError::EngineRefused(
            "the engine can't write without an X-Harness-Project header: update the harness daemon"
                .into(),
        ));
    }
    check_name(&input.name)?;
    check_description(&input.description)?;
    check_body(&input.body)?;
    if input.supersedes.as_deref() == Some(input.name.as_str()) {
        return Err(DomainError::Invalid(
            "a memory can't supersede itself: give the replacement a new name".into(),
        ));
    }
    if db::visible_name_exists(&state.db, scope, &input.name).await? {
        return Err(DomainError::NameExists);
    }
    if db::archived_exists(&state.db, scope, &input.name).await? {
        return Err(DomainError::NameArchived);
    }
    let mut tx = state.db.begin().await?;
    let target = match &input.supersedes {
        Some(old) => {
            let t = db::lock_supersede_target(&mut tx, scope, old)
                .await?
                .ok_or_else(|| DomainError::SupersedeTargetMissing(old.clone()))?;
            let engines_own =
                !t.pinned && t.source == Source::Engine.as_str() && !t.edited_by_others;
            if actor.source == Source::Engine && !engines_own {
                return Err(DomainError::EngineRefused(format!(
                    "the engine can't supersede {old}: it is pinned, or it was written or edited by someone other than the engine. File a new memory instead; a person can supersede this one"
                )));
            }
            if input.visibility == Visibility::Private && t.visibility == "project" {
                return Err(DomainError::Invalid(
                    "a private memory can't supersede a project memory: write it with visibility project"
                        .into(),
                ));
            }
            Some((old, t.id))
        }
        None => None,
    };
    let id = db::insert(
        &mut tx,
        &db::NewMemory {
            project_id: scope.project_id,
            visibility: input.visibility,
            author_id: actor.user_id,
            name: &input.name,
            description: &input.description,
            memory_type: input.memory_type,
            body: &input.body,
            source: actor.source,
            created_at: None,
        },
    )
    .await
    .map_err(map_unique)?;
    if let Some((old, old_id)) = target
        && !db::mark_superseded(&mut tx, old_id, id).await?
    {
        return Err(DomainError::SupersedeTargetMissing(old.clone()));
    }
    db::replace_links(&mut tx, id, &extract_links(&input.body)).await?;
    tx.commit().await?;
    embed_and_store(
        state,
        id,
        1,
        embedding_text(&input.name, &input.description, &input.body),
    )
    .await;
    super::log_access(state, scope, actor, AccessKind::Write, None, &[id]).await;
    Ok(WriteOutput {
        name: input.name,
        revision: 1,
    })
}

pub async fn get(
    state: &AppState,
    scope: &Scope,
    actor: &Actor,
    name: &str,
) -> Result<MemoryView, DomainError> {
    let mut rows = db::find_by_name(&state.db, scope, name).await?;
    if rows.is_empty() {
        return Err(missing(state, scope, name, false).await);
    }
    let mut notes = Vec::new();
    if let Some(by) = &rows[0].superseded_by {
        notes.push(format!("superseded by {by}"));
    }
    if rows.len() == 2 && rows[1].visibility == "private" {
        notes.push(format!("you also have a private memory named {name}"));
    }
    let note = (!notes.is_empty()).then(|| notes.join("; "));
    let m = rows.remove(0);
    let links = refs(db::links_of(&state.db, scope, m.id).await?);
    let backlinks = refs(db::backlinks_of(&state.db, scope, &m.name).await?);
    super::log_access(state, scope, actor, AccessKind::Get, None, &[m.id]).await;
    Ok(MemoryView {
        name: m.name,
        project: m.project_slug,
        description: m.description,
        memory_type: m.memory_type,
        visibility: m.visibility,
        body: m.body,
        pinned: m.pinned,
        revision: m.revision,
        source: m.source,
        author: m.author,
        created_at: m.created_at,
        updated_at: m.updated_at,
        superseded_by: m.superseded_by,
        links,
        backlinks,
        note,
    })
}

pub struct UpdateInput {
    pub name: String,
    pub base_revision: i32,
    pub description: Option<String>,
    pub body: Option<String>,
    pub memory_type: Option<MemoryType>,
    pub pinned: Option<bool>,
}

pub async fn update(
    state: &AppState,
    scope: &Scope,
    actor: &Actor,
    input: UpdateInput,
) -> Result<i32, DomainError> {
    refuse_engine_edit(actor)?;
    if let Some(d) = &input.description {
        check_description(d)?;
    }
    if let Some(b) = &input.body {
        check_body(b)?;
    }
    let Some(id) = db::find_editable_id(&state.db, scope, &input.name).await? else {
        return Err(missing(state, scope, &input.name, true).await);
    };
    let mut tx = state.db.begin().await?;
    // The row lock makes concurrent updates serialize: the loser sees the bumped revision.
    let current = db::lock_revision(&mut tx, id)
        .await?
        .ok_or(DomainError::Archived)?;
    if current != input.base_revision {
        return Err(DomainError::Stale(current));
    }
    db::insert_revision(&mut tx, id, actor.user_id, actor.source).await?;
    let (revision, name, description, body) = db::update_fields(
        &mut tx,
        id,
        input.description.as_deref(),
        input.body.as_deref(),
        input.memory_type,
        input.pinned,
    )
    .await?;
    if input.body.is_some() {
        db::replace_links(&mut tx, id, &extract_links(&body)).await?;
    }
    tx.commit().await?;
    if input.body.is_some() || input.description.is_some() {
        embed_and_store(
            state,
            id,
            revision,
            embedding_text(&name, &description, &body),
        )
        .await;
    }
    super::log_access(state, scope, actor, AccessKind::Update, None, &[id]).await;
    Ok(revision)
}

pub async fn archive(
    state: &AppState,
    scope: &Scope,
    actor: &Actor,
    name: &str,
    reason: &str,
) -> Result<(), DomainError> {
    refuse_engine_edit(actor)?;
    if reason.chars().count() > MAX_REASON_CHARS {
        return Err(DomainError::Invalid(format!(
            "reason is too long: keep it under {MAX_REASON_CHARS} characters"
        )));
    }
    reject_hidden("reason", reason)?;
    reject_secrets("reason", reason)?;
    let Some(id) = db::find_editable_id(&state.db, scope, name).await? else {
        return Err(missing(state, scope, name, true).await);
    };
    let mut tx = state.db.begin().await?;
    if !db::archive(&mut tx, id, reason).await? {
        return Err(DomainError::Archived);
    }
    tx.commit().await?;
    super::log_access(state, scope, actor, AccessKind::Archive, None, &[id]).await;
    Ok(())
}

/// `type` and `created_at` stay strings so one bad item is rejected on its own, not with the whole batch.
#[derive(Debug, serde::Deserialize)]
pub struct ImportItem {
    pub name: String,
    pub description: String,
    #[serde(rename = "type")]
    pub memory_type: String,
    pub body: String,
    pub created_at: Option<String>,
}

pub enum ImportOutcome {
    Imported,
    Skipped,
    Rejected(String),
}

fn parse_created_at(raw: &str, now: DateTime<Utc>) -> Result<DateTime<Utc>, DomainError> {
    let at = DateTime::parse_from_rfc3339(raw).map_err(|_| {
        DomainError::Invalid(
            "invalid created_at: use an RFC 3339 timestamp such as 2026-07-01T00:00:00Z".into(),
        )
    })?;
    Ok(at.with_timezone(&Utc).min(now))
}

/// Judges one item on its own: validation and database failures become a `Rejected` outcome
/// (database errors as "internal error", logged by kind) instead of failing the batch.
/// Imports skip synchronous embedding; the backfill task embeds them within one interval.
pub async fn import_one(
    state: &AppState,
    scope: &Scope,
    actor: &Actor,
    item: &ImportItem,
) -> ImportOutcome {
    match try_import(state, scope, actor, item).await {
        Ok(outcome) => outcome,
        Err(DomainError::Db(e)) => {
            tracing::warn!(kind = db_error_kind(&e), "import of one memory failed");
            ImportOutcome::Rejected("internal error".into())
        }
        Err(e) => ImportOutcome::Rejected(e.to_string()),
    }
}

async fn try_import(
    state: &AppState,
    scope: &Scope,
    actor: &Actor,
    item: &ImportItem,
) -> Result<ImportOutcome, DomainError> {
    check_name(&item.name)?;
    check_description(&item.description)?;
    check_body(&item.body)?;
    let memory_type: MemoryType = item.memory_type.parse().map_err(|_| {
        DomainError::Invalid("invalid type: use user, feedback, project or reference".into())
    })?;
    let created_at = item
        .created_at
        .as_deref()
        .map(|raw| parse_created_at(raw, Utc::now()))
        .transpose()?;
    if db::visible_name_exists(&state.db, scope, &item.name).await? {
        return Ok(ImportOutcome::Skipped);
    }
    if db::archived_exists(&state.db, scope, &item.name).await? {
        return Err(DomainError::NameArchived);
    }
    let mut tx = state.db.begin().await?;
    let id = match db::insert(
        &mut tx,
        &db::NewMemory {
            project_id: scope.project_id,
            visibility: Visibility::Project,
            author_id: actor.user_id,
            name: &item.name,
            description: &item.description,
            memory_type,
            body: &item.body,
            source: Source::Import,
            created_at,
        },
    )
    .await
    {
        Ok(id) => id,
        Err(e) => {
            return match map_unique(e) {
                DomainError::NameExists => Ok(ImportOutcome::Skipped),
                other => Err(other),
            };
        }
    };
    db::replace_links(&mut tx, id, &extract_links(&item.body)).await?;
    tx.commit().await?;
    Ok(ImportOutcome::Imported)
}

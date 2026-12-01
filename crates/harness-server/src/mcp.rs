use crate::{
    domain::{
        Actor, DomainError,
        memories::{self, UpdateInput, WriteInput},
        scope_for,
        search::{self, SearchParams},
    },
    state::AppState,
};
use harness_core::types::{MemoryType, Visibility};
use rmcp::{
    ErrorData as McpError, ServerHandler,
    handler::server::{tool::Extension, wrapper::Parameters},
    model::*,
    schemars, tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SearchArgs {
    /// Project slug from the session-start note, e.g. "fight-stack". Required.
    #[serde(default)]
    pub project: Option<String>,
    /// What you want to know: plain words or exact identifiers.
    pub query: String,
    /// Optional filter: user, feedback, project or reference.
    #[serde(rename = "type", default)]
    pub memory_type: Option<MemoryType>,
    /// Maximum results (default 10, max 25).
    #[serde(default)]
    pub limit: Option<u8>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetArgs {
    /// Project slug from the session-start note. Required.
    #[serde(default)]
    pub project: Option<String>,
    /// Memory name, e.g. "alpha-mma-attribution-join-keys".
    pub name: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WriteArgs {
    /// Project slug from the session-start note (or "_team" for team-wide facts). Required.
    #[serde(default)]
    pub project: Option<String>,
    /// kebab-case name, unique in the project.
    pub name: String,
    /// One-line hook shown in search results and the wake-up block. Aim for under 200 characters.
    pub description: String,
    /// user, feedback, project or reference.
    #[serde(rename = "type")]
    pub memory_type: MemoryType,
    /// The fact, in markdown. Link related memories with [[name]].
    pub body: String,
    /// "project" (default; visible to the project) or "private" (only you).
    #[serde(default)]
    pub visibility: Option<Visibility>,
    /// Name of a memory this one replaces; it is hidden from search and the wake-up block.
    #[serde(default)]
    pub supersedes: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdateArgs {
    /// Project slug from the session-start note. Required.
    #[serde(default)]
    pub project: Option<String>,
    /// Name of the memory to edit.
    pub name: String,
    /// The `revision` you last read via memory_get; rejected if someone edited since.
    pub base_revision: i32,
    /// Replacement one-line description; omit to keep it.
    #[serde(default)]
    pub description: Option<String>,
    /// Replacement body in markdown; omit to keep it.
    #[serde(default)]
    pub body: Option<String>,
    /// New type (user, feedback, project or reference); omit to keep it.
    #[serde(rename = "type", default)]
    pub memory_type: Option<MemoryType>,
    /// true pins the memory to the wake-up block; false unpins it; omit to keep it.
    #[serde(default)]
    pub pinned: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ArchiveArgs {
    /// Project slug from the session-start note. Required.
    #[serde(default)]
    pub project: Option<String>,
    /// Name of the memory to archive.
    pub name: String,
    /// Why it is being archived.
    pub reason: String,
}

#[derive(Serialize)]
struct Revision {
    revision: i32,
}

#[derive(Serialize)]
struct Archived {
    archived: bool,
}

#[derive(Clone)]
pub struct HarnessMcp {
    state: AppState,
}

fn actor(parts: &http::request::Parts) -> Result<Actor, McpError> {
    parts
        .extensions
        .get::<Actor>()
        .cloned()
        .ok_or_else(|| McpError::internal_error("missing auth context", None))
}

/// Domain errors become tool errors the agent can read and act on; DB errors stay opaque.
fn respond<T: Serialize>(result: Result<T, DomainError>) -> Result<CallToolResult, McpError> {
    Ok(match result {
        Ok(v) => CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&v).expect(
                "tool outputs derive Serialize over plain structs, so serialization cannot fail",
            ),
        )]),
        Err(DomainError::Db(e)) => {
            tracing::error!(
                kind = crate::domain::memories::db_error_kind(&e),
                "database error in MCP tool"
            );
            CallToolResult::error(vec![ContentBlock::text("internal error")])
        }
        Err(e) => CallToolResult::error(vec![ContentBlock::text(e.to_string())]),
    })
}

#[tool_router]
impl HarnessMcp {
    pub fn new(state: AppState) -> Self {
        Self { state }
    }

    #[tool(
        description = "Search team memory before assuming how this repo works. Returns short hooks and snippets; call memory_get for the full text.",
        annotations(read_only_hint = true)
    )]
    async fn memory_search(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<SearchArgs>,
    ) -> Result<CallToolResult, McpError> {
        let actor = actor(&parts)?;
        respond(
            async {
                let scope = scope_for(
                    &self.state.db,
                    actor.user_id,
                    a.project.as_deref().unwrap_or(""),
                )
                .await?;
                search::search(
                    &self.state,
                    &scope,
                    &actor,
                    SearchParams {
                        query: a.query,
                        memory_type: a.memory_type,
                        limit: a.limit,
                    },
                )
                .await
            }
            .await,
        )
    }

    #[tool(
        description = "Read one memory in full, with its revision, links and backlinks.",
        annotations(read_only_hint = true)
    )]
    async fn memory_get(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<GetArgs>,
    ) -> Result<CallToolResult, McpError> {
        let actor = actor(&parts)?;
        respond(
            async {
                let scope = scope_for(
                    &self.state.db,
                    actor.user_id,
                    a.project.as_deref().unwrap_or(""),
                )
                .await?;
                memories::get(&self.state, &scope, &actor, &a.name).await
            }
            .await,
        )
    }

    #[tool(
        description = "Search first; write durable, non-obvious facts future sessions need; one fact per memory. Use supersedes to replace a fact that is no longer true.",
        annotations(destructive_hint = false, open_world_hint = false)
    )]
    async fn memory_write(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<WriteArgs>,
    ) -> Result<CallToolResult, McpError> {
        let actor = actor(&parts)?;
        respond(
            async {
                let scope = scope_for(
                    &self.state.db,
                    actor.user_id,
                    a.project.as_deref().unwrap_or(""),
                )
                .await?;
                memories::write(
                    &self.state,
                    &scope,
                    &actor,
                    WriteInput {
                        name: a.name,
                        description: a.description,
                        memory_type: a.memory_type,
                        body: a.body,
                        visibility: a.visibility.unwrap_or(Visibility::Project),
                        supersedes: a.supersedes,
                    },
                )
                .await
            }
            .await,
        )
    }

    #[tool(
        description = "Edit a memory. Pass the base_revision from memory_get; if someone edited it since, re-read and merge.",
        annotations(destructive_hint = false, open_world_hint = false)
    )]
    async fn memory_update(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<UpdateArgs>,
    ) -> Result<CallToolResult, McpError> {
        let actor = actor(&parts)?;
        respond(
            async {
                let scope = scope_for(
                    &self.state.db,
                    actor.user_id,
                    a.project.as_deref().unwrap_or(""),
                )
                .await?;
                memories::update(
                    &self.state,
                    &scope,
                    &actor,
                    UpdateInput {
                        name: a.name,
                        base_revision: a.base_revision,
                        description: a.description,
                        body: a.body,
                        memory_type: a.memory_type,
                        pinned: a.pinned,
                    },
                )
                .await
                .map(|revision| Revision { revision })
            }
            .await,
        )
    }

    #[tool(
        description = "Archive a memory that is wrong or obsolete. It disappears from search and can be restored by an admin.",
        annotations(destructive_hint = true, open_world_hint = false)
    )]
    async fn memory_archive(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<ArchiveArgs>,
    ) -> Result<CallToolResult, McpError> {
        let actor = actor(&parts)?;
        respond(
            async {
                let scope = scope_for(
                    &self.state.db,
                    actor.user_id,
                    a.project.as_deref().unwrap_or(""),
                )
                .await?;
                memories::archive(&self.state, &scope, &actor, &a.name, &a.reason)
                    .await
                    .map(|_| Archived { archived: true })
            }
            .await,
        )
    }
}

#[tool_handler]
impl ServerHandler for HarnessMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::from_build_env())
    }
}

pub fn service(
    state: AppState,
    allowed_hosts: Vec<String>,
) -> StreamableHttpService<HarnessMcp, LocalSessionManager> {
    StreamableHttpService::new(
        move || Ok(HarnessMcp::new(state.clone())),
        LocalSessionManager::default().into(),
        // rmcp only accepts loopback Host headers by default; production MUST list its public hostname.
        // Stateless: the tools keep no per-session state, and server-side sessions would be lost on
        // idle timeout and on every deploy ("Session not found").
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_allowed_hosts(allowed_hosts)
            .with_max_request_body_bytes(256 * 1024),
    )
}

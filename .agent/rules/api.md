# External APIs

How this repo talks to external services and protocols. AGENTS.md is the executive summary; this file holds the detail for external APIs.

## Core Principle

Service-specific code lives in exactly one adapter module per service (rule 11); everything else uses internal types from `harness-core`. Swapping a provider (for example Voyage for another embedder) should touch one adapter file plus configuration.

## Services

| Service | Used for | Client | Adapter |
|---|---|---|---|
| **Supabase Postgres** (+ pgvector) | All persistent state: memories, revisions, links, access log, users, keys | `sqlx` (+ `pgvector` crate) over a normal Postgres connection string | `harness-server` `adapters/db` |
| **Voyage AI** | Embeddings for memories and search queries | `reqwest` + `serde` behind the `Embedder` trait | `adapters/embed` |
| **Anthropic Messages API** | Fast-lane extraction and supersede detection | `reqwest` + `serde`; there is no official Rust SDK, so tool use is hand-written | `adapters/llm` |
| **GitHub** | Slow-lane PRs and repo metadata (shape depends on the deployment research) | `gh`/REST via `reqwest` | `adapters/github` |
| **MCP** (protocol) | The agent-facing surface for Claude Code and Codex | `rmcp` (official Rust SDK), streamable HTTP | `harness-server` `mcp/` |

Supabase notes:

- Tables live in a **private `harness` schema, not `public`**. Supabase exposes `public` through its Data API, where the anon key can read any table without RLS.
- Enable **RLS with no policies** on every table as a second line of defense. The server's own database role is unaffected.
- Supabase Auth and the Data API are not used.

## Auth & Secrets

- Credentials come only from environment variables: `DATABASE_URL`, `VOYAGE_API_KEY`, `ANTHROPIC_API_KEY`, and on teammate machines `HARNESS_API_KEY`. Never put them in code, logs, fixtures or LLM prompts (rules 1 and 2).
- Teammate API keys look like `hk_<32 random bytes>`, are shown once, and are stored as SHA-256 hashes. A fast hash is appropriate because the keys are high-entropy, unlike passwords.
- Codex rejects a literal `bearer_token` for HTTP MCP servers (`codex-rs/config/src/mcp_types.rs:519` in openai/codex, verified 2026-09-29), so both agents read the key from `HARNESS_API_KEY` (Codex via `bearer_token_env_var`).

## Error Handling

- **Timeouts on every outbound call.** Hooks get 3 s end to end and degrade to a one-line "unreachable" note, exiting 0.
- **Embedding failure is non-fatal.** The memory is written with a NULL embedding, and a background task backfills NULLs periodically; search falls back to keyword-only.
- **Retries** use exponential backoff with jitter, only on idempotent calls (embeddings, reads). Writes are made idempotent by name uniqueness and `base_revision` checks, not by retry.
- **Errors surfaced to agents** (MCP tool errors) say what to do next, e.g. "name exists: use memory_update".

# External APIs

How this repo talks to external services and protocols. AGENTS.md is the executive summary; this file holds the detail for external APIs.

## Core Principle

Service-specific code lives in exactly one adapter module per service (rule 11); everything else uses internal types from `harness-core`. Swapping a provider (for example Voyage for another embedder) should touch one adapter file plus configuration.

## Services

| Service | Used for | Client | Adapter |
|---|---|---|---|
| **Supabase Postgres** (+ pgvector) | All persistent state: memories, revisions, links, access log, users, keys | `sqlx` (+ `pgvector` crate) over a normal Postgres connection string | `harness-server` `adapters/db` |
| **Voyage AI** | Embeddings for memories and search queries | `reqwest` + `serde` behind the `Embedder` enum (Voyage or a test fake) | `adapters/embed` |
| ~~Anthropic Messages API~~ | *Superseded 2026-09-30: the server makes no LLM calls (see `architecture.md`, "Documented decisions"). Model calls moved to the laptop engine below.* | — | — |
| **Claude Code CLI** (the engine) | Fast-lane extraction and supersede detection; slow-lane proposals (sub-project 03) | `claude -p` spawned with `std::process::Command` using the isolation recipe; auth is the user's subscription (OAuth) in v1 | `harness-cli` `adapters/engine` |
| **Harness server** (from the laptop) | Wake-up fetches, the engine's MCP calls, CLI commands | `reqwest` (REST) and MCP over streamable HTTP | `harness-cli` `client.rs` |
| **GitHub** | Slow-lane PRs and reading closed PRs for rejected proposals (sub-project 03) | `gh` CLI on the laptop | `harness-cli` `adapters/github` |
| **MCP** (protocol) | The agent-facing surface for Claude Code, Codex and the engine | `rmcp` (official Rust SDK), streamable HTTP | `harness-server` `mcp.rs` |

Supabase notes:

- Tables live in a **private `harness` schema, not `public`**. Supabase exposes `public` through its Data API, where the anon key can read any table without RLS.
- Enable **RLS with no policies** on every table as a second line of defense. The server's own database role is unaffected.
- Supabase Auth and the Data API are not used.
- **The server requires TLS to any database that is not reached at a loopback address** (`connect_options` in `crates/harness-server/src/main.rs`): `localhost`, `127.0.0.1` and `::1` are the only local hosts, and not even those when a `hostaddr` is given. An `sslmode` below `require` is raised to `require`. The certificate is checked only when the URL says `verify-ca` or `verify-full`.
- **Connect with a direct connection, or the shared pooler in session mode, never transaction mode.** ✅ Supabase recommends these for a persistent backend, and ✅ its transaction mode "does not support prepared statements", which `sqlx` uses (supabase.com/docs/guides/database/connecting-to-postgres). A direct connection needs IPv6 or the IPv4 add-on; whether the EC2 machine's outbound IPv6 reaches Supabase is ❓, so fall back to session mode.

Voyage notes: ✅ the current models are `voyage-4-large`, `voyage-4`, `voyage-4-lite` and `voyage-4-nano`, with 32k-token context and **1024 dimensions by default** (also 256, 512 and 2048). Pass `input_type` as `document` when embedding memories and `query` when embedding searches (docs.voyageai.com/docs/embeddings). The default is `voyage-4` at 1024 dimensions; the `embedding_model` column records which model produced each vector.

## Auth & Secrets

- Credentials come only from environment variables or the credentials file: the server holds only `DATABASE_URL` and `VOYAGE_API_KEY` (no Anthropic key, since the server makes no LLM calls); teammate machines hold `HARNESS_API_KEY`. Never put them in code, logs, fixtures or LLM prompts (rules 1 and 2).
- **On laptops the key lives in `~/.config/harness/credentials` (mode 0600).** The LaunchAgent daemon reads that file, because launchd does not load shell profiles. The user's shell profile exports `HARNESS_API_KEY` from the same file so that Codex's `bearer_token_env_var` can see it.
- The engine authenticates to Claude with the user's own subscription login in v1. API-key mode (`--bare` + `ANTHROPIC_API_KEY`) is a later addition for teammates without a subscription.
- Teammate API keys look like `hk_<64 hex characters>` (two random UUIDs), are shown once, and are stored as SHA-256 hashes. A fast hash is appropriate because the keys are high-entropy, unlike passwords.
- Codex rejects a literal `bearer_token` for HTTP MCP servers (`codex-rs/config/src/mcp_types.rs:519` in openai/codex, verified 2026-09-29), so both agents read the key from `HARNESS_API_KEY` (Codex via `bearer_token_env_var`).

## Error Handling

- **Timeouts on every outbound call.** Hooks get 3 s end to end and degrade to a one-line "unreachable" note, exiting 0.
- **Embedding failure is non-fatal.** The memory is written with a NULL embedding, and a background task backfills NULLs periodically; search falls back to keyword-only.
- **No call is retried in place in v1.** A failed embedding is left NULL and picked up by the backfill task on its fixed interval; a failed read is reported. Writes are made idempotent by name uniqueness and `base_revision` checks, not by retry.
- **Errors surfaced to agents** (MCP tool errors) say what to do next, e.g. "name exists: use memory_update".

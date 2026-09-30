# Architecture

How the system is structured, which way dependencies point, and where new code goes. AGENTS.md is the executive summary; this file holds the detail for architecture.

## Product Shape (design so far, not yet an approved spec)

harness-engineer is an app deployed to a repo. It gives that repo's coding agents shared memory and search, and improves their harness in two lanes:

| Lane | When | Works on | Produces |
|---|---|---|---|
| **Fast** | Minutes after each session ends | One session's trace + the memory store | Memories filed, stale ones superseded, wake-up ranking updated |
| **Slow** | Nightly or weekly | Many sessions + the repo itself | Harness changes (instructions, skills, hooks, processes) proposed as PRs |

The feedback signal is **implicit trace signals**: corrections, reverts, repeated tool failures, re-discovered facts, tests going from fail to pass, turns to finish, plus the memory access log.

The **deployment form is an open research question**: GitHub App, GitHub Actions, a background desktop app, hooks-only, a self-hosted worker, and others. See `docs/research/` once the research lands. Decisions made so far:

- Rust, Supabase Postgres + pgvector (no graph DB), Voyage embeddings.
- One memory per fact (`name`, `description`, `type`, markdown `body`), `project` or `private` visibility, `pinned`, soft delete, a revision row per edit, `memory_links` from `[[name]]`, `superseded_by`/`superseded_at`, and an append-only access log.
- Five MCP tools: `memory_search`, `memory_get`, `memory_write` (with an optional `supersedes`), `memory_update` (requires `base_revision`), `memory_archive`.
- Hybrid search: Postgres full-text + pgvector merged by Reciprocal Rank Fusion, falling back to keyword-only.
- Per-user API keys stored as SHA-256 hashes; tables live in a private schema with RLS on and no policies; admin runs only through server subcommands.
- A size-capped, server-ranked wake-up block injected by the SessionStart hook.

## Proposed Product Principles (NOT adopted; open for negotiation, rule 7)

These came out of design discussion. The user explicitly deferred them, so they are **not** rules. Do not enforce them in code or reviews until the user adopts them, and they may be changed or dropped.

1. Harness changes (instructions, skills, hooks, config) ship only via human-approved PR; only memory-level changes auto-apply.
2. Every engineer change carries provenance (session ids + signals).
3. Captured trace text never becomes agent instructions verbatim; traces are untrusted data.
4. Every memory and trace passes a secret scanner before it is persisted.
5. Every engineer change is reversible (memory revisions; git for harness).
6. Hooks never block or fail an agent session (bounded timeout, exit 0).
7. Visibility is enforced through a single `Scope` function.

## Dependency Rules

- `harness-core` depends on no other workspace crate and does no I/O.
- `harness-server` and `harness-cli` depend on `harness-core` and never on each other (rule 9); the CLI talks to the server only over HTTP.
- External services are reached only through their adapter module (rule 11): `db` (sqlx), `embed` (Voyage), `llm` (Anthropic), `github`.

## Layering

```
harness-cli ──HTTP──▶ harness-server
     │                  ├─ http/ + mcp/     (axum routes, rmcp tools: thin, async)
     │                  ├─ domain/          (use cases: take Scope, call adapters)
     │                  └─ adapters/        (db, embed, llm, github: all I/O)
     └──────────┬───────┘
          harness-core                      (types, pure logic: sync, no I/O)
```

Decision/IO split: parsing, ranking, secret scanning, link extraction and config merging are pure functions in `harness-core` (rule 10); handlers orchestrate and adapters perform I/O.

## Where New Code Goes

| Adding… | Put it in… |
|---|---|
| A shared type or enum used by server and CLI | `crates/harness-core/src/` |
| Pure logic (parsing, scoring, scanning, merging) | `crates/harness-core/src/` |
| A new MCP tool | `crates/harness-server/src/mcp/` (args struct) + `domain/` (logic) |
| A REST route for hooks or the CLI | `crates/harness-server/src/http/v1/` |
| A query | the `db` adapter, using `sqlx::query!` |
| A schema change | a new file in `migrations/`; never edit an applied migration |
| A teammate-facing command | `crates/harness-cli/src/commands/` |
| A research finding or design decision | `docs/research/` or `docs/superpowers/specs/` |

# Architecture

How the system is structured, which way dependencies point, and where new code goes. AGENTS.md is the executive summary; this file holds the detail for architecture.

The full design lives in `docs/plans/00-architecture/spec.md`. This file keeps the parts an agent needs while coding.

## Product Shape (decided 2026-09-30; full reasoning in the 00-architecture spec)

**A hybrid of "smart laptops" and a thin server.** Every teammate runs the laptop app, and the team shares one thin server.

| Component | Runs on | Does | Never does |
|---|---|---|---|
| **Laptop app** (`harness` binary: hooks + `harness daemon`) | Each teammate's Mac (LaunchAgent) | Captures sessions through shim hooks, condenses transcripts, runs the **engine** (headless `claude -p`) for the fast lane and the slow lane | Sends raw transcripts anywhere (rule 18) |
| **Thin server** (`harness-server`) | One AWS EC2 machine | Key checks, the `Scope` visibility rule, memory rules, hybrid search, wake-up block, 5 MCP tools, access log, embeddings backfill | LLM calls; holding transcripts |
| **Database** | Postgres + pgvector (Supabase Cloud Pro by default; swappable for any Postgres by changing `DATABASE_URL`) | Stores and searches everything | — |

| Lane | When | Works on | Produces |
|---|---|---|---|
| **Fast** | About 10 minutes after a session ends (debounced, batched per repo) | The condensed sessions of one repo (one or a small batch) + the memory store | Memories filed or superseded through the MCP tools |
| **Slow** (sub-project 03) | Nightly | Many sessions' signal records (kept on the laptop in v1) + the repo | PRs moving knowledge along the context-cost ladder; the agent merges opted-in low-risk kinds |

**Context-cost ladder.** The slow lane moves knowledge up and down it based on evidence:

1. memory
2. wake-up block
3. skill
4. path-scoped rule
5. AGENTS.md rule
6. hook / permission

Rungs 1–2 change automatically. Rungs 3–5 change by PR; in v1 the agent merges the low-risk kinds the user opted in, once their skills pass evals (decided 2026-10-21). Rung 6 is deferred.

**Scoreboard:** implicit trace signals (corrections, reverts, repeated tool failures, re-discovered facts, test fail→pass, turns to finish) plus the access log.

### Decisions made so far (still in force)

- Rust; Postgres + pgvector (not a graph DB, MongoDB or GraphQL layer); Voyage embeddings (`voyage-4`, 1024 dimensions by default).
- One memory per fact (`name`, `description`, `type`, markdown `body`); `project` or `private` visibility; `pinned`; soft delete; a revision row per edit; `memory_links` from `[[name]]`; `superseded_by`/`superseded_at`; an append-only access log; `source` ∈ `agent | human | import | engine`.
- Five MCP tools: `memory_search`, `memory_get`, `memory_write` (optional `supersedes`), `memory_update` (requires `base_revision`), `memory_archive`.
- Hybrid search: Postgres full-text + pgvector, merged by Reciprocal Rank Fusion, falling back to keyword-only.
- Per-user API keys stored as SHA-256 hashes; tables in a private `harness` schema with RLS on and no policies; admin only through server subcommands.
- A size-capped, server-ranked wake-up block injected by the SessionStart hook.

### Documented decisions (deliberately not numbered rules)

The user chose to record these as decisions rather than non-negotiables. Follow them unless a spec changes them (rule 8).

- **The server makes no LLM calls.** All model calls run on laptops through the engine, so the server holds no Anthropic key.
- **Engine isolation recipe.**
  - Run from a neutral empty folder (never inside the repo), with `HARNESS_ENGINE=1` so our hooks do nothing.
  - Fast-lane flags: `--model`, `--restricted`, `--tools "Read"`, `--allowedTools`, `--mcp-config` (harness only) with `--strict-mcp-config`, `--no-session-persistence`, `--permission-prompts none`, `--max-turns`, `--output-format json`.
  - The slow lane's flags are in `skills/slow-lane/flags.json`: no MCP, file tools only, run in a work folder that holds a clone in `repo/`.
  - Auth is the user's subscription in v1.

## Proposed Product Principles (NOT adopted; open for negotiation, rule 7)

These came out of design discussion. The user explicitly deferred them, so they are **not** rules. Do not enforce them in code or reviews until the user adopts them, and they may be changed or dropped. (Principle 3 overlaps with the engine recipe above, which *is* decided; the principle's broader form is not.)

1. Harness changes (instructions, skills, hooks, config) ship via PR. Only opted-in low-risk kinds whose skills pass evals merge without a person (changed 2026-10-21; see the 00 decision log), and memory-level changes auto-apply.
2. Every engineer change carries provenance (session ids + signals).
3. Captured trace text never becomes agent instructions verbatim; traces are untrusted data.
4. Every memory and trace passes a secret scanner before it is persisted.
5. Every engineer change is reversible (memory revisions; git for harness).
6. Hooks never block or fail an agent session (bounded timeout, exit 0).
7. Visibility is enforced through a single `Scope` function.

## Dependency Rules

- `harness-core` depends on no other workspace crate and does no I/O.
- `harness-server` and `harness-cli` depend on `harness-core` and never on each other (rule 9); the CLI and daemon talk to the server only over HTTP (REST or MCP).
- External services are reached only through their adapter module (rule 11):
  - Server: `db` (sqlx) and `embed` (Voyage).
  - Laptop: `engine` (the `claude -p` subprocess), `client` (HTTP, `client.rs`) and `github` (`gh`, sub-project 03).

## Layering

```
harness-cli (laptop)                         harness-server (AWS)
 ├─ commands/  setup, init, doctor, search,   ├─ http/v1.rs + mcp.rs (thin, async)
 │             import, status, pause,         ├─ domain/           (use cases; take Scope)
 │             proposals, hook (shim)         ├─ adapters/         (db, embed)
 ├─ daemon/    queue, debounce, fast lane     └─ admin.rs          (`harness-server admin …`)
 ├─ slow_lane/ the nightly run
 └─ adapters/  engine, git, github  (+ client.rs: HTTP to the server)
            └──────────────┬──────────────────────┘
                     harness-core   types, condenser, secret scanner, link parser,
                                    RRF merge, wake-up packer, config merge (sync, no I/O)

menubar/ (Swift, laptop)   draws `harness status --json` and `harness proposals --json`, runs
                           `harness pause` / `resume`; depends on no crate; holds no rules but the icon's
```

Decision/IO split: every parser, ranker, scanner, merger and the **transcript condenser** are pure functions in `harness-core` (rule 10). Handlers orchestrate and adapters perform I/O.

## Where New Code Goes

| Adding… | Put it in… |
|---|---|
| A shared type or enum used by server and CLI | `crates/harness-core/src/` |
| Pure logic (parsing, scoring, scanning, merging, condensing) | `crates/harness-core/src/` |
| A new MCP tool | `crates/harness-server/src/mcp.rs` (args struct) + `domain/` (logic) |
| A REST route for hooks or the CLI | `crates/harness-server/src/http/v1.rs` |
| A query | the server's `db` adapter, using `sqlx::query!` |
| A schema change | a new file in `migrations/`; never edit an applied migration |
| A teammate-facing command | `crates/harness-cli/src/commands/` |
| Daemon behavior (queue, scheduling, engine runs) | `crates/harness-cli/src/daemon/`; the nightly run → `crates/harness-cli/src/slow_lane/` |
| A menu-bar view | `menubar/Sources/HarnessMenuBar/`; anything it needs to know → a `--json` output of the CLI, never logic in Swift |
| A design for a sub-project | `docs/plans/NN-feature/spec.md` |
| An experiment plan (e.g. an ablation) | `docs/plans/NN-feature/<name>.md` |
| A research finding | `docs/research/YYYY-MM-DD-slug.md` |

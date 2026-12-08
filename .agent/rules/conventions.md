# Conventions

How code and docs are organized, named and formatted in this repo. AGENTS.md is the executive summary; this file holds the detail for conventions.

## Core Principles

- **Succinct over clever.** With several workable approaches, pick the one with less code, fewer moving parts and fewer abstractions (rule 12). The repo owner is also learning Rust through this project, so plain, idiomatic Rust beats macro-heavy or trait-heavy designs.
- **Maintainable over locally optimal.** When simplicity and maintainability conflict, choose what stays readable months from now.
- **YAGNI across sub-projects.** The roadmap is Foundation → Observe → Optimize → Distribute → Close the loop. Each sub-project adds its own tables and endpoints when it is built, not before (rule 13). The only deliberate seams in the foundation are the `source` column, the secret scanner in `harness-core`, versioned `/v1` REST routes, `harness hook <event>` subcommands, the `Embedder` type and the access log.
- **Evidence over assertion.** Research docs cite sources and design docs cite `path:line` (rules 6 and 17).

## Repo Structure

At the start (design phase):

```
harness-engineer/
├── AGENTS.md                 # canonical agent instructions (CLAUDE.md → symlink)
├── .agent/rules/             # detail files, one per topic
├── .claude/rules → ../.agent/rules
└── docs/
    ├── plans/change_logs/    # dated logs of large/autonomous work
    └── error_log/            # debugging investigations (TEMPLATE.md)
```

Now that the code exists:

```
crates/
├── harness-core/     # shared types (Memory, Visibility, MemoryType), secret scanner, link parser (`Scope` is in the server's `domain`)
├── harness-server/   # axum + rmcp server, sqlx queries, embeddings backfill, `harness-server admin …` (no LLM calls)
└── harness-cli/      # `harness` binary: setup, init, doctor, search, get, import, status, pause/resume, proposals, nightly, hook subcommands, `harness daemon`
menubar/              # SwiftPM package: the menu-bar app; draws the CLI's `--json` output (bundle.sh builds Harness.app)
migrations/           # sqlx migrations (private `harness` schema)
.sqlx/                # committed sqlx offline query cache
evals/                # synthetic eval sets + dated results (see agent-evals.md)
docs/plans/
├── README.md                     # roadmap index and status of every sub-project
├── 00-architecture/spec.md       # whole-system design and decision log
├── 01-thin-server-and-install/   # spec.md, plan.md
├── 02-laptop-app-fast-lane/      # spec.md, condenser-ablation.md
├── 03-slow-lane-signals/  04-menubar-ui/  05-close-the-loop/
└── change_logs/
```

(Supersedes the earlier `docs/superpowers/specs/` location: the user chose to keep specs in feature folders under `docs/plans/`.)

## Naming

- **Crates** are `harness-core`, `harness-server` and `harness-cli`, never bare `core`: a crate named `core` shadows Rust's built-in `core` crate.
- **Binaries**: `harness` (teammate CLI) and `harness-server`.
- **Rust**: `snake_case` for modules, functions and files; `CamelCase` for types; enums for closed sets (`Visibility`, `MemoryType`, `Source`) instead of strings.
- **Docs**: `docs/<area>/YYYY-MM-DD-kebab-slug.md` for dated artifacts (research, change logs, error logs). Specs are **not** dated in the filename: `docs/plans/NN-feature/spec.md`, with a status and date header at the top of the file. `NN` is the roadmap order.
- **Laptop files** (product runtime layout):
  - `~/.config/harness/config.toml` (server URL, engine settings) and `~/.config/harness/credentials` (API key, mode 0600).
  - `~/.harness/queue/` (one file per queued session), `~/.harness/work/` (condensed transcripts, deleted after each run), `~/.harness/logs/`, `~/.harness/state/` (per-session processed offsets) and `~/.harness/signals/` (one signal record per processed part of a session).
  - `.harness/config.toml` in each opted-in repo holds its project slug, and is committed.
- **Memory names** (product data): kebab-case slugs, unique per project; `[[name]]` is the link syntax.

## Formatting & Lint

- `cargo fmt` with default rustfmt settings; CI runs `cargo fmt --check`.
- `cargo clippy --all-targets -- -D warnings`; fix lints instead of allowing them, and put any `#[allow]` next to a one-line reason.
- Markdown: one sentence per idea, tables for comparisons, no trailing placeholder text.

## Language Idioms

- **Rust edition 2024**, stable toolchain.
- **Async only at the edges**: `tokio` for the server, HTTP and DB calls; parsing, ranking, secret scanning and config merging are plain synchronous functions (rule 10).
- **Errors**: `thiserror` enums in the server (domain, embed); `harness-core` returns `Result<_, String>`; `anyhow` in the CLI crate and the server's start-up code.
- **SQL**: `sqlx::query!` / `query_as!` macros for compile-time checking; commit the `.sqlx/` cache.
- **No `unwrap()`/`expect()`** outside tests, unless an invariant makes failure impossible and a comment names that invariant.
- **Swift** only under `menubar/` (and one small script, `docs/brand/render.swift`, that draws the logo files): a SwiftPM package with no dependencies, tools version 5.9 (Swift 5 language mode), macOS 13 or newer. It decodes the CLI's JSON and draws it; rules stay in Rust.
- **Serde** for every wire type; MCP tool arguments are structs deriving `Deserialize` + `JsonSchema`, and their doc comments become the agent-facing parameter descriptions.

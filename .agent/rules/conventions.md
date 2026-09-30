# Conventions

How code and docs are organized, named and formatted in this repo. AGENTS.md is the executive summary; this file holds the detail for conventions.

## Core Principles

- **Succinct over clever.** With several workable approaches, pick the one with less code, fewer moving parts and fewer abstractions (rule 12). The repo owner is also learning Rust through this project, so plain, idiomatic Rust beats macro-heavy or trait-heavy designs.
- **Maintainable over locally optimal.** When simplicity and maintainability conflict, choose what stays readable months from now.
- **YAGNI across sub-projects.** The roadmap is Foundation → Observe → Optimize → Distribute → Close the loop. Each sub-project adds its own tables and endpoints when it is built, not before (rule 13). The only deliberate seams in the foundation are the `source` column, the secret scanner in `harness-core`, versioned `/v1` REST routes, `harness hook <event>` subcommands, the `Embedder` trait and the access log.
- **Evidence over assertion.** Research docs cite sources and design docs cite `path:line` (rules 6 and 17).

## Repo Structure

Current (design phase):

```
harness-engineer/
├── AGENTS.md                 # canonical agent instructions (CLAUDE.md → symlink)
├── .agent/rules/             # detail files, one per topic
├── .claude/rules → ../.agent/rules
└── docs/
    ├── plans/change_logs/    # dated logs of large/autonomous work
    └── error_log/            # debugging investigations (TEMPLATE.md)
```

Planned once implementation starts:

```
crates/
├── harness-core/     # shared types (Memory, Visibility, MemoryType, Scope), secret scanner, link parser
├── harness-server/   # axum + rmcp server, sqlx queries, fast-lane worker, `harness-server admin …`
└── harness-cli/      # `harness` binary: setup, deploy, doctor, search, import, hook subcommands
migrations/           # sqlx migrations (private `harness` schema)
.sqlx/                # committed sqlx offline query cache
docs/superpowers/specs/  # approved design specs
```

## Naming

- **Crates** are `harness-core`, `harness-server` and `harness-cli`, never bare `core`: a crate named `core` shadows Rust's built-in `core` crate.
- **Binaries**: `harness` (teammate CLI) and `harness-server`.
- **Rust**: `snake_case` for modules, functions and files; `CamelCase` for types; enums for closed sets (`Visibility`, `MemoryType`, `Source`) instead of strings.
- **Docs**: `docs/<area>/YYYY-MM-DD-kebab-slug.md` for dated artifacts (specs, research, change logs, error logs).
- **Memory names** (product data): kebab-case slugs, unique per project; `[[name]]` is the link syntax.

## Formatting & Lint

- `cargo fmt` with default rustfmt settings; CI runs `cargo fmt --check`.
- `cargo clippy --all-targets -- -D warnings`; fix lints instead of allowing them, and put any `#[allow]` next to a one-line reason.
- Markdown: one sentence per idea, tables for comparisons, no trailing placeholder text.

## Language Idioms

- **Rust edition 2024**, stable toolchain.
- **Async only at the edges**: `tokio` for the server, HTTP and DB calls; parsing, ranking, secret scanning and config merging are plain synchronous functions (rule 10).
- **Errors**: `thiserror` enums in `harness-core` and the server's domain layer; `anyhow` only in binary `main`s and CLI command handlers.
- **SQL**: `sqlx::query!` / `query_as!` macros for compile-time checking; commit the `.sqlx/` cache.
- **No `unwrap()`/`expect()`** outside tests, unless an invariant makes failure impossible and a comment names that invariant.
- **Serde** for every wire type; MCP tool arguments are structs deriving `Deserialize` + `JsonSchema`, and their doc comments become the agent-facing parameter descriptions.

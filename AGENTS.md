# AGENTS.md

harness-engineer: a background app on each teammate's laptop plus a thin shared Rust server. Together they give a repo's coding agents (Claude Code, Codex) shared long-term memory and search, and keep improving their harness from observed sessions. All five sub-projects are built; `docs/plans/README.md` has the state of each.

## Codebase Map

**Stack**: Rust Cargo workspace (`tokio`, `axum`, `rmcp`, `sqlx`, `serde`, `reqwest`, `clap`); Postgres + pgvector (Supabase Cloud Pro by default); Voyage embeddings; a laptop engine that runs headless Claude Code (`claude -p`) on the user's subscription, launched by a macOS LaunchAgent; a macOS menu-bar app in Swift and SwiftUI (SwiftPM, no dependencies); client agents are Claude Code and Codex.

**Key directories:**

- `.agent/rules/` — convention detail files (`conventions.md`, `testing.md`, `debugging.md`, `architecture.md`, `change-logs.md`, `api.md`, `agent-evals.md`, `design.md`); **read the matching file before working in that area**
- `menubar/` — the menu-bar app, a SwiftPM package; it draws what `harness status --json` and `harness proposals --json` print and runs `harness pause` / `resume`, so the rules stay in Rust (only the choice of menu-bar icon is in Swift)
- `docs/plans/` — one folder per sub-project (`NN-feature/spec.md` plus its plans), roadmap in `docs/plans/README.md`; **read the relevant spec before building**; completed autonomous/large work gets a dated change log in `docs/plans/change_logs/`
- `docs/error_log/` — debugging investigation logs (check before investigating any bug)
- `docs/research/` — dated research reports that feed design decisions (read before proposing a product direction)

## Rules

Non-negotiable for every change.

### Security

1. **NEVER commit `.env` files, API keys, database URLs, or any other credential.**
2. **NEVER log or print key material, transcript bodies, or private memory contents.**
3. **ALWAYS use synthetic data in tests and fixtures, never real session transcripts or real memories.**
4. **NEVER paste real transcripts or memory-pool contents into committed docs without redacting them first.**
18. **NEVER send raw session transcripts off the laptop; only memories and signal summaries reach the server.**

### Design Discipline

5. **NEVER write product code before its design spec is approved by the user.**
6. **ALWAYS mark each claim in research and design docs as verified (with a source URL or `path:line`) or explicitly unverified.**
7. **NEVER enforce the proposed product principles in `architecture.md` as rules; they are open for negotiation until the user adopts them.**
8. **ALWAYS record a product decision with its reason in the relevant spec, and say so explicitly when reopening one.**
19. **ALWAYS settle condenser contents and other model-quality defaults with a pre-registered ablation, never by assumption.**

### Architecture

9. **ALWAYS keep shared domain types in `harness-core`; `harness-server` and `harness-cli` depend on it and never on each other.**
10. **ALWAYS keep pure logic (parsing, ranking, scanning, merging) in synchronous functions, separate from async I/O.**
11. **ALWAYS put each external service (Supabase, Voyage, Anthropic, GitHub) behind exactly one adapter module.**

### Code Quality

12. **ALWAYS choose the option with less code and fewer moving parts unless there is a concrete reason not to.**
13. **NEVER add tables, endpoints, or abstractions for a later sub-project before that sub-project needs them.**
14. **ALWAYS write code that reads like the surrounding code; comment only constraints the code cannot express.**

### General

15. **NEVER include time or effort estimates in plans or recommendations.**
16. **ALWAYS run the verification gate and show its output before claiming work is complete.**
17. **ALWAYS cite `path:line` for claims about what code does, after reading it in the current session.**

## Verification

**IMPORTANT: Always run `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace` before claiming work is complete.** After changing a query, also run `cargo sqlx prepare --workspace --check` (needs sqlx-cli and the test database; CI does not run it). Docs changes run `python3 docs/check.py`, which checks every relative link and that every cited `path:line` exists; `--show <file>` prints each cited line beside its claim, to read after code moves. Changes under `menubar/` also run `swift test --package-path menubar`, and are checked by eye in the running app.

## Git Safety

Agents commit and push in this repo without asking, on any branch including `main`. Commit as you go with clear messages; push the branch when the work is ready.

Still NEVER force-push, amend an existing commit, or skip hooks (`--no-verify`) unless explicitly authorized. Commits are NEW commits, not amends, unless asked otherwise. Start new big tasks in a worktree via the `using-git-worktrees` skill.

## Updating These Docs

AGENTS.md is the executive summary; `.agent/rules/<topic>.md` files hold the detail. `CLAUDE.md` is a symlink here — never edit it directly.

- **Adding a non-negotiable rule** → number it under the right domain group above. One sentence, NEVER/ALWAYS voice; the "why" goes in the matching rules file.
- **Adding reference material** → `.agent/rules/<topic>.md`, never here. New topics must be added to the Codebase Map's `.agent/rules/` line.
- **Don't duplicate between tiers** — this file states the rule; the rules file justifies it.
- **Keep this file under ~100 lines.** Length is the smell; the cause is usually pasted-in justification.
- **Numbered rules are append-only** — never renumber; stable numbers keep "rule N" citable.
- Once the codebase matures, add a `CONTEXT.md` domain glossary.

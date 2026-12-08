# Testing

How the Rust workspace is tested and what must have tests. AGENTS.md is the executive summary; this file holds the detail for testing.

## Stack

- `cargo test` with the standard test harness.
- `#[sqlx::test]` for database tests: each test gets its own fresh database with migrations applied, run against a local `pgvector/pgvector` Docker container (CI uses the same image as a service container).
- A fake, deterministic `Embedder` implementation for tests; the Voyage adapter is never called in the default test run.
- `rmcp`'s client for end-to-end MCP tests against an in-process server over streamable HTTP.

## Commands

- Full gate: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace` (plus `cargo sqlx prepare --workspace --check` after changing a query; it needs sqlx-cli and the test database, and CI does not run it).
- One crate: `cargo test -p harness-core`.
- One test: `cargo test -p harness-server is_visible_truth_table`.
- Live Voyage smoke test: an ignored test, run by hand with `VOYAGE_API_KEY=… cargo test -p harness-server -- --ignored voyage_live`.

## What to Test

| Surface | Kind | Must cover |
|---|---|---|
| Secret scanner, `[[link]]` parser, RRF merge, wake-up budget packer, `.harness` config discovery | Unit (pure) | Edge cases and boundary sizes |
| Agent config merging (`settings.json`, `hooks.json`, Codex `config.toml`) | Unit with fixtures | Preserves existing entries, idempotent on re-run, writes a backup |
| `Scope` visibility | `#[sqlx::test]` | Private memories hidden from others, non-members rejected, archived and superseded rows hidden, stale `base_revision` rejected, duplicate names rejected, `supersedes` atomic |
| MCP tools | End-to-end | Every tool, success and error text |
| **Menu-bar app** (sub-project 04) | `swift test --package-path menubar` + manual acceptance | The two JSON contracts, each one fixture file in `menubar/Tests/HarnessMenuBarTests/Fixtures/` read by both the Rust test and the Swift test; `Glance` (every icon state and the count); running a stand-in `harness`. The panel itself: looked at in the running app, with screenshots |
| Real agents | Manual acceptance | Claude Code and Codex both see the wake-up block and can search, write and supersede |
| **Transcript condenser** (sub-project 02) | Unit with synthetic JSONL fixtures | Every config flag; **unknown fields and unknown entry types are ignored, not errors**; truncation limits; the size-ratio tripwire; resumed sessions (processing from a byte offset) |
| **Daemon queue** (02) | Unit + temp-dir integration | An item is kept until the engine exits 0, it runs out of attempts, or its session turns out too short or gone to be worth a run, 10-minute debounce, per-repo batching, daily cap, `HARNESS_ENGINE=1` makes hooks do nothing |
| **Engine runner** (02) | Integration with a **fake `claude`** | A stub script handed to the runner as `claude_path` emits canned `--output-format json`, so the recipe's flags, timeouts and error paths are tested without any model call |

Model outputs (fast-lane extraction, slow-lane proposals) are evaluated, not unit-tested; see `agent-evals.md`. The condenser's *content* defaults are settled by the ablation study in `docs/plans/02-laptop-app-fast-lane/condenser-ablation.md` (rule 19).

## Patterns

- **Synthetic fixtures only** (rule 3): invent memories, transcripts and configs; never copy real sessions or a real memory pool into fixtures, and never name a real project in one.
- **Fixture configs mirror real shapes**: model them on the structure of real Claude Code and Codex config files, with invented values.
- **No network in default tests**: external services sit behind adapter modules (rule 11), and tests use fakes (the `Embedder` enum has a fake variant).
- **Time**: pass timestamps in as arguments rather than calling the clock inside pure functions.

# 03 — Slow lane + signals

**Status:** Draft. Decisions are recorded; the open questions in §8 need a brainstorming pass before this becomes implementation-ready. · **Date:** 2026-09-30 · **Depends on:** 01, 02 · **Architecture:** `../00-architecture/spec.md`

Claims are marked ✅, 📄 or ❓ per rule 6.

## 1. Goal

**Every night, patterns across many sessions and teammates become pull requests** that move knowledge to the right rung of the context-cost ladder. That means adding a skill, a rules-file section or an `AGENTS.md` rule, **or removing or demoting instructions that don't earn their cost.** Every PR carries its evidence.

## 2. Decided

- **Levers in v1: ladder rungs 3–5** (skills, path-scoped rules files, `AGENTS.md` rules), **including removals and demotions.** Rung 6 (hooks and permissions) is deferred.
- **Scoreboard: implicit signals.** Corrections, reverts, repeated tool failures, re-discovered facts, tests going from fail to pass, and turns to finish, plus the 01 access log (searches returning nothing followed by a write, wake-up entries never opened, memories fetched repeatedly).
- **Sharing:** laptops upload **signal summaries**, never transcripts (rule 18).
- **Runs on every teammate's laptop** (the daemon's nightly schedule). Duplicate PRs are avoided by checking open `harness`-labelled PRs first, and by requiring the pattern to recur across sessions or people.
- **Rejection memory: GitHub itself.** Before proposing, the slow lane reads recently **closed** `harness` PRs and their comments, so rejected ideas aren't re-proposed. No new table is needed.
- **Promotion bookkeeping.** When a harness PR merges, the next run marks the source memories `promoted_to: <path#anchor>`. They leave the wake-up block but stay searchable. `promoted_to` is **added in this sub-project** (rule 13).
- **Style.** The engine reads the repo's existing harness first and writes in its conventions. For example, repos set up with `agent-setup` have append-only numbered rules and an `AGENTS.md` capped at about 100 lines.
- **Measured cost.** ✅ About 31% of each raw transcript is the harness being re-logged (instructions 9.3%, hook output 5.7%, memory 2.4%, skills 1.4%, …). The slow lane can use that to report what always-loaded context costs, and to justify demotions.

## 3. Signal summaries (a new server table, shape to finalize)

| Field | Meaning |
|---|---|
| `project_id`, `kind` | e.g. `repeated_tool_failure`, `user_correction`, `rediscovered_fact`, `revert` |
| `fingerprint` | A normalized key so the same friction from different people merges (e.g. the command + error class) |
| `count`, `sessions`, `people` | Recurrence evidence (session ids hashed) |
| `example` | Short, **secret-scanned**, redacted text (≤300 chars) |
| `first_seen`, `last_seen` | Recency |

Which signals Rust can extract deterministically (e.g. repeated identical tool errors) versus which need the engine (e.g. "the user corrected the agent") is open (§8).

## 4. The nightly run

1. Upload new signal summaries from local sessions.
2. Run the engine (Opus) over recent condensed sessions, the team's signal summaries, the current memory store and the repo's harness files.
3. For each candidate ladder move: check the evidence bar, open PRs and closed PRs.
4. Open **one PR per move** (or one digest PR; open, §8). Each has an evidence section (signals, counts, sessions, people), the rung change, and how to undo it.
5. Mark memories from merged PRs as `promoted_to`.

## 5. Engine permissions (different from the fast lane)

The slow lane must edit files and open PRs, so `--tools "Read"` isn't enough. Proposed (open, §8):

- Run in a **dedicated git worktree** of the repo, never the user's checkout.
- `Edit` and `Write` limited by permission rules to harness paths (`AGENTS.md`, `.agent/rules/**`, `.agents/skills/**`, `.claude/skills/**`).
- `Bash` limited to `git` and `gh pr create`/`gh pr list`.
- The daemon, not the engine, pushes the branch.

## 6. Testing and evals

- **Evals** for proposal quality: synthetic repos with planted friction; did the PR address it, stay within rungs 3–5 and cite evidence? (`agent-evals.md`)
- **Online metric:** merged-vs-rejected PR rate.
- **Unit tests** for signal fingerprinting and the evidence-bar logic.

## 7. Prior art that shaped this (📄 research §4)

- Cursor Bugbot's candidate → active → disabled rules.
- claude-diary's two-occurrence threshold.
- CASD's finding that batch analysis beats reflecting on one session at a time.
- Studies showing that context files cost more than they help unless targeted.

## 8. Open questions

1. **Evidence bar.** Recurrence of at least 2 sessions? At least 2 people? Signal-rate thresholds?
2. **One PR per change, or one nightly digest PR?** Also where the nightly markdown digest lives (PR body, local file or `docs/harness/`).
3. **Signal extraction split** between deterministic Rust and the engine.
4. **The exact slow-lane engine permission set**, and whether the engine or the daemon writes the files.
5. **Coordination between several teammates' nightly runs** beyond the open-PR check (e.g. a lease on the server).
6. **Managed Agents Dreams** ✅ (research preview) as an alternative or complementary engine for memory consolidation.

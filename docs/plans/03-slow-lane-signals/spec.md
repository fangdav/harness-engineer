# 03 — Slow lane + signals

**Status:** Draft. Decisions are recorded; the open questions in §8 need a brainstorming pass before this becomes implementation-ready. · **Date:** 2026-09-30 · **Depends on:** 01, 02 · **Architecture:** `../00-architecture/spec.md`

Claims are marked ✅, 📄 or ❓ per rule 6.

## 1. Goal

**Every night, patterns across many sessions and teammates become pull requests** that move knowledge to the right rung of the context-cost ladder. That means adding a skill, a rules-file section or an `AGENTS.md` rule, **or removing or demoting instructions that don't earn their cost.** Every PR carries its evidence. The agent merges the low-risk kinds the user opted in (§2); the rest wait for review.

## 2. Decided

- **Levers in v1: ladder rungs 3–5** (skills, path-scoped rules files, `AGENTS.md` rules), **including removals and demotions.** Rung 6 (hooks and permissions) is deferred.
- **Scoreboard: implicit signals.** Corrections, reverts, repeated tool failures, re-discovered facts, tests going from fail to pass, and turns to finish, plus the 01 access log (searches returning nothing followed by a write, wake-up entries never opened, memories fetched repeatedly).
- **Sharing:** laptops upload **signal summaries**, never transcripts (rule 18).
- **Runs on every teammate's laptop** (the daemon's nightly schedule). Duplicate PRs are avoided by checking open `harness`-labelled PRs first, and by requiring the pattern to recur across sessions or people.
- **Rejection memory: GitHub itself.** Before proposing, the slow lane reads recently **closed** `harness` PRs and their comments, so rejected ideas aren't re-proposed. No new table is needed.
- **Promotion bookkeeping.** When a harness PR merges, the next run marks the source memories `promoted_to: <path#anchor>`. They leave the wake-up block but stay searchable. `promoted_to` is **added in this sub-project** (rule 13).
- **Style.** The engine reads the repo's existing harness first and writes in its conventions. For example, repos set up with `agent-setup` have append-only numbered rules and an `AGENTS.md` capped at about 100 lines.
- **Measured cost.** ✅ About 31% of each raw transcript is the harness being re-logged (instructions 9.3%, hook output 5.7%, memory 2.4%, skills 1.4%, …). The slow lane can use that to report what always-loaded context costs, and to justify demotions.
- **Skills and evals first (2026-10-21).** The engine's instructions are written as skills, one per job. Each skill must pass its eval suite on the AWS machine (§6) before any 03 product code is written. The jobs:
  1. Choosing a ladder move from signals, memories and the repo's harness.
  2. Editing harness files in the repo's own style.
  3. Writing the PR: evidence, the rung change and how to undo it.
  4. Finding instructions that merged code made stale (05).
- **The agent merges low-risk kinds (2026-10-21; reopens "PR review only", rule 8).** The daemon, never the model, merges a PR when all of these hold. Otherwise the PR waits for a person.
  - The user opted that change kind in.
  - That kind's skill passes its eval suite.
  - The evidence bar is met (§8).
  - GitHub's own requirements are met. The daemon calls `gh pr merge --auto --squash`, never `--admin`. ✅ `--auto` merges "only after necessary requirements are met" (`gh pr merge --help`, gh 2.82.0), so the repo's required checks and reviews still apply.

  A squash merge is one commit, so one `git revert` undoes it. Merges happen under the teammate's own GitHub login.
- **05 is in v1 (2026-10-21).** Later runs compare each merged move's targeted signal before and after (`../05-close-the-loop/spec.md`). When a kind's merged changes don't help, it comes off the auto-merge list until the user adds it back, and a revert PR is opened. The threshold is open (05 §4).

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
2. Run the engine (Opus) with its skills over recent condensed sessions, the team's signal summaries, the current memory store and the repo's harness files.
3. For each candidate ladder move: check the evidence bar, open PRs and closed PRs.
4. Open **one PR per move** (or one digest PR; open, §8). Each has an evidence section (signals, counts, sessions, people), the rung change, and how to undo it.
5. Merge each PR that meets §2's merge conditions; the rest wait for review.
6. For moves merged earlier, compare the targeted signal before and after. Take kinds that didn't help off the auto-merge list and open revert PRs (05).
7. Look for instructions that merged code made stale, and open deletion PRs (05).
8. Mark memories from merged PRs as `promoted_to`.

## 5. Engine permissions (different from the fast lane)

The slow lane must edit files and open PRs, so `--tools "Read"` isn't enough. Proposed (open, §8):

- Run in a **dedicated git worktree** of the repo, never the user's checkout.
- `Edit` and `Write` limited by permission rules to harness paths (`AGENTS.md`, `.agent/rules/**`, `.agents/skills/**`, `.claude/skills/**`).
- `Bash` limited to `git` and `gh pr create`/`gh pr list`.
- The daemon, not the engine, pushes the branch and merges (§2).

## 6. Testing and evals

- **Evals before code, on the AWS machine.** An `evals` container runs each skill with `claude -p` on synthetic repos with planted friction (`evals/slow-lane/`). Did the PR address the friction, stay within rungs 3–5 and cite evidence? Results go to dated files in `evals/results/` (`agent-evals.md`).
  - The container joins `deploy/compose.yaml` under its own profile when this work starts, so it never starts with the server.
  - It has its own Claude login and never reads the server's `deploy/.env`.
- **Online metric:** the merged-vs-rejected-or-reverted PR rate, per change kind (05).
- **Unit tests** for signal fingerprinting, the evidence-bar logic and the merge conditions.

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
7. **Which change kinds are opted in to agent merges at launch**, and each kind's eval pass threshold.
8. **The Claude login for the eval container**: a subscription token or an API key.
9. **How the engine loads its skills** (a plugin, or a folder passed at run time), and where they live in this repo. It's the same question as the fast-lane prompt location (`../02-laptop-app-fast-lane/spec.md` §9, question 1).

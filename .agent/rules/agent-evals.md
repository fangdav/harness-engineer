# Agent Evals

How LLM-driven behavior in this repo is evaluated. AGENTS.md is the executive summary; this file holds the detail for agent evals.

## When Evals Matter

Deterministic output gets unit tests (see `testing.md`); model output gets evals. The LLM decision points in this product are:

| Decision point | Lane | Failure looks like |
|---|---|---|
| Extracting durable facts from a session trace | Fast | Misses a real lesson, or files noise and trivia |
| Deciding that a new fact supersedes an old one | Fast | Stale fact kept alive, or a still-true fact buried |
| Detecting implicit signals (corrections, reverts, re-discoveries) | Observe | Wrong signal counts leading to wrong optimizations. *Note (2026-12-08): v1 finds signals with plain Rust rules, so they are unit-tested; this row applies only if detection later becomes model-driven.* |
| Proposing harness changes along the ladder (v1: skills, rules files, AGENTS.md rules, including removals) | Slow | PRs that are wrong, redundant, or would be rejected; a bad change the agent merged itself |
| Finding instructions that merged code made stale (05, in v1) | Slow | A still-true instruction deleted, or a dead one kept |
| Ranking the wake-up block | Fast | Useful memories crowded out by dead weight. *Note (2026-09-30): v1 ranking is deterministic server code (pinned, then recency and in-links), so it is unit-tested; this row applies only if ranking later becomes model-driven.* |
| **What the condenser keeps** (the engine's input) | Fast | Lessons that exist in the transcript but are invisible to the engine because their category was dropped |

## Ablations (rule 19)

Model-quality defaults are chosen by pre-registered ablations: the arms, datasets, metrics and decision rule are all written down **before** any arm runs. The first is the condenser study, `docs/plans/02-laptop-app-fast-lane/condenser-ablation.md`. It uses a synthetic planted-lesson set (each category carries a lesson visible only there), judged real sessions split into dev and holdout, and the rule "cheapest arm within 5% of the best recall". New ablations copy that structure.

## Where Evals Run

Evals are meant to run on the AWS machine, in an `evals` container with its own Claude login that never reads the server's `deploy/.env` (`docs/plans/00-architecture/spec.md` §7). That container is not built: it needs a login only the owner can create, so the runs of record so far were on the owner's laptop (`docs/plans/change_logs/2026-12-02-slow-lane-and-close-the-loop.md`). The slow-lane agent's skills had to pass their suites before any 03 product code was written. The agent may merge a change kind only while that kind's suite passes (`docs/plans/03-slow-lane-signals/spec.md` §2).

## Writing Evals

- **Start from real failures.** Each eval case begins as an observed bad outcome, then gets rebuilt with synthetic content (rules 3 and 4) so no real transcript is committed.
- **Grade outcomes, not paths.** Check which memories exist afterwards, or whether the PR's change addresses the planted friction, not which tool calls the model made.
- **Plant the answer.** Synthetic traces contain a known lesson (e.g. a planted "tests need `--features db`" friction repeated across sessions), so recall is measurable.
- Keep eval cases in `evals/<decision-point>/` once the workspace exists, with the input trace, the starting memory state and the expected outcome.

## Grading

- **Extraction**: precision and recall of planted facts. A fact counts as found when a filed memory's name or description matches the planted one, as judged by an LLM grader with a fixed rubric.
- **Supersede**: exact-match on which memory ids end up superseded.
- **Harness proposals**: a rubric grader asks whether the diff addresses the planted friction, stays within allowed levers and cites provenance. Each change kind the agent may merge has its own pass threshold. Online, the **merged-vs-rejected-or-reverted PR rate** per kind is the real-world metric.
- Record pass thresholds next to each eval suite, and change a threshold only with a written reason.

## Maintenance

- Re-run the affected suite whenever a prompt, skill, model id or extraction schema changes.
- Store results as dated files under `evals/results/` so regressions can be diffed.
- Watch for measurement traps: an eval that stops measuring what it names, or a metric improved by teaching to the test. Add a case whenever a fake improvement is caught.

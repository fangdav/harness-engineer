# Agent Evals

How LLM-driven behavior in this repo is evaluated. AGENTS.md is the executive summary; this file holds the detail for agent evals.

## When Evals Matter

Deterministic output gets unit tests (see `testing.md`); model output gets evals. The LLM decision points in this product are:

| Decision point | Lane | Failure looks like |
|---|---|---|
| Extracting durable facts from a session trace | Fast | Misses a real lesson, or files noise and trivia |
| Deciding that a new fact supersedes an old one | Fast | Stale fact kept alive, or a still-true fact buried |
| Detecting implicit signals (corrections, reverts, re-discoveries) | Observe | Wrong signal counts leading to wrong optimizations |
| Proposing harness changes (instructions, skills, hooks) | Slow | PRs that are wrong, redundant, or would be rejected |
| Ranking the wake-up block | Fast | Useful memories crowded out by dead weight |

## Writing Evals

- **Start from real failures.** Each eval case begins as an observed bad outcome, then gets rebuilt with synthetic content (rules 3 and 4) so no real transcript is committed.
- **Grade outcomes, not paths.** Check which memories exist afterwards, or whether the PR's change addresses the planted friction, not which tool calls the model made.
- **Plant the answer.** Synthetic traces contain a known lesson (e.g. a planted "tests need `--features db`" friction repeated across sessions), so recall is measurable.
- Keep eval cases in `evals/<decision-point>/` once the workspace exists, with the input trace, the starting memory state and the expected outcome.

## Grading

- **Extraction**: precision and recall of planted facts. A fact counts as found when a filed memory's name or description matches the planted one, as judged by an LLM grader with a fixed rubric.
- **Supersede**: exact-match on which memory ids end up superseded.
- **Harness proposals**: a rubric grader asks whether the diff addresses the planted friction, stays within allowed levers and cites provenance. Online, the **merged-vs-rejected PR rate** is the real-world metric.
- Record pass thresholds next to each eval suite, and change a threshold only with a written reason.

## Maintenance

- Re-run the affected suite whenever a prompt, model id or extraction schema changes.
- Store results as dated files under `evals/results/` so regressions can be diffed.
- Watch for measurement traps: an eval that stops measuring what it names, or a metric improved by teaching to the test. Add a case whenever a fake improvement is caught.

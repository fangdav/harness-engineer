# 05 — Close the loop

**Status:** Outline. Goals and constraints only, with no design yet. · **Date:** 2026-09-30 · **Depends on:** 03 · **Architecture:** `../00-architecture/spec.md`

## 1. Goal

Find out whether the harness engineer's changes **actually help**, and use that to earn more autonomy safely:

- **Effect of merged changes.** For each merged ladder move, compare the targeted signal's rate (e.g. "`cargo test` without `--features db` failures per session") before and after the merge.
- **Judgment quality.** The merged-vs-rejected PR rate over time, per kind of change and per rung.
- **Staleness.** Detect instructions that merged code has made stale, and open deletion PRs. 📄 No surveyed tool does this on merge (research §4, gap 6).
- **Earned auto-apply.** Low-risk change kinds with a strong measured record (e.g. re-pinning or re-ranking wake-up entries, demoting unused `AGENTS.md` rules) may move from "PR" to "auto-apply with undo". This needs the user's explicit opt-in per kind.

## 2. Why this matters (📄 research §0, item 7)

Studies found always-loaded context files often add cost without raising success, while targeted, measured changes do help. Without this sub-project the engineer can't tell the difference between the two, and it risks becoming "a background agent that tweaks prompts".

## 3. Known constraints

- **Needs history.** The access log (01), signal summaries (03) and PR outcomes accumulate over time, so this sub-project starts only after 03 has run for a while.
- **Measurement traps apply.** Before/after comparisons need controls for seasonality, such as a card week versus a quiet week in `prediction-market`. Rules are fixed before results are read (rule 19).

## 4. Open questions

1. The attribution method: simple before/after windows, or a holdout (e.g. a change applied to half the sessions)?
2. The minimum sample before a change's effect is reported.
3. Which change kinds are candidates for earned auto-apply, and the threshold for each.

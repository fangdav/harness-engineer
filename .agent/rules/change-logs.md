# Change Logs

When and how to write a durable record of large or autonomous work. AGENTS.md is the executive summary; this file holds the detail for change logs.

## Why

Autonomous runs and multi-session changes leave scattered trails across commits, PRs and chat transcripts. A change log is the one operator-readable record of what changed, where it runs and how it was verified. This matters doubly here: the product itself is an autonomous agent that changes other repos, so this repo should model the audit trail it will one day produce.

## When to Write One

- Any autonomous job (a Ralph loop, an overnight agent, a scheduled engineer run against this repo).
- Any change that spans multiple files **and** multiple sessions, or that changes a deployed surface (server, schema, hooks, installer).
- Skip single-file tweaks and docs-only edits.

## File Naming

`docs/plans/change_logs/YYYY-MM-DD-short-description.md`. If a later session corrects the work, append a dated **Correction** section to the same log instead of starting a new one.

## Format

```markdown
# <Title> — YYYY-MM-DD

## What changed
- <bullet per change, linking the file: [crates/harness-server/src/domain/mod.rs](../../../crates/harness-server/src/domain/mod.rs)>

## Where it runs
<local only | AWS server | teammate machines via installer | CI>

## Verification performed
<exact commands run and their results; manual checks with evidence>

## Follow-ups
- <open items, each specific enough to act on>
```

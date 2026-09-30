# Debugging

How to investigate bugs in this repo and record what was learned. AGENTS.md is the executive summary; this file holds the detail for debugging.

## Before You Start

- **Check `docs/error_log/` first** for prior investigations of the same surface; a past entry may already hold the root cause or the approaches that failed.
- Use the `systematic-debugging` skill for any non-trivial bug.

## Methodology

1. **Reproduce before diagnosing.** Get a reliable reproduction, ideally as a failing test.
2. **Gather evidence, don't guess.** Read logs (`tracing` output), query the database, inspect the actual request; record what you observed, not what you expected.
3. **Test one hypothesis at a time**, changing one thing per experiment.
4. **Fix at the root cause**, not the symptom.
5. **Verify with the gate** (AGENTS.md → Verification) and keep the reproduction as a regression test.

Surfaces with known failure modes to check early:

- **Hooks**: a hook that errors or hangs must degrade silently (exit 0), so hook bugs show up as *missing* context rather than as errors. Check the hook's own log output.
- **Search quality**: compare keyword-only and vector-only results before blaming the RRF merge; a NULL embedding means the backfill task has not run yet.
- **Permissions**: reproduce through the single `Scope` function, never by editing ad-hoc SQL.

## Writing Error-Log Entries

- Write one for any non-trivial investigation, whether or not it ended in a fix.
- Name it `docs/error_log/YYYY-MM-DD-kebab-slug.md` and copy `docs/error_log/TEMPLATE.md`.
- Include the failed approaches; they save the next investigator time.
- Redact any key material or transcript content before committing (rules 2 and 4).

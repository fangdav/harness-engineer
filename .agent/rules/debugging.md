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
- **Daemon "unauthorized" or "command not found"**: launchd does not load shell profiles. The daemon gets no `HARNESS_API_KEY` from `~/.zshrc`, and may have a shorter `PATH` that can't find `claude` or `gh`. Check the daemon's environment (in `harness doctor` output), not your terminal's.
- **Engine or nightly run gets HTTP 403, or cannot reach Claude or GitHub, behind a proxy**: launchd gives the daemon none of the shell's proxy variables. `harness setup` copies the proxy it finds into `~/.config/harness/config.toml`, and the daemon hands it to `claude`, `git` and `gh` as `HTTPS_PROXY`, `HTTP_PROXY` and `ALL_PROXY` (`crates/harness-cli/src/process.rs:34`). Check the `proxy` line of `harness doctor`; re-run `harness setup` in a shell that has the proxy in `HTTPS_PROXY` or `ALL_PROXY` (either case; setup does not read `HTTP_PROXY`, `crates/harness-cli/src/main.rs:291`). `NO_PROXY` is not copied, so a host the shell reaches directly goes through the proxy for the daemon.
- **Engine filed nothing**: check the condenser tripwire first. A condensed file far smaller than usual relative to the raw transcript means the transcript format probably changed. Then read the run's `--output-format json` record in `~/.harness/logs/`.
- **Engine loop** (the queue keeps refilling): an engine run triggered our hooks. Confirm `HARNESS_ENGINE=1` is set on the spawned process and that the run uses `--no-session-persistence`.
- **Server DB errors about prepared statements**: the connection string points at Supabase's transaction-mode pooler. Use a direct connection or session mode (see `api.md`).

## Writing Error-Log Entries

- Write one for any non-trivial investigation, whether or not it ended in a fix.
- Name it `docs/error_log/YYYY-MM-DD-kebab-slug.md` and copy `docs/error_log/TEMPLATE.md`.
- Include the failed approaches; they save the next investigator time.
- Redact any key material or transcript content before committing (rules 2 and 4).

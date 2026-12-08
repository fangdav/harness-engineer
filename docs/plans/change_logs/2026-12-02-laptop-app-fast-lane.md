# Laptop app + fast lane (sub-project 02) — 2026-12-02

Builds sub-project 02 from `docs/plans/02-laptop-app-fast-lane/plan.md` (Tasks 1–9) and proves it with live acceptance B1–B8 on the owner's Mac against the deployed AWS server. Synthetic test content only; no transcript text or key appears in this log.

## Attention

- Reviewed by a separate Sonnet reviewer (same model family as the builder): 2 bugs and 10 risks, fixed in `2553bdb` and the commit after it; see the last Decisions row.
- **Task 10 (the condenser ablation) is not run.** The condenser's content defaults are therefore still the base arm by assumption, which rule 19 does not allow as a final answer. The harness for it exists and is tested without a model (`4fbcb0a`).
- **B8's database counts were run later (see the B8 database row):** 0 in memories, 0 in revisions. The access log holds the canary 3 times, and all 3 are this check's own `harness search <canary>` calls, so the plan's third count cannot be 0 as written. No row came from the engine.
- **The laptop app is now installed for real on the owner's Mac**: `Stop` and `SessionEnd` hooks in `~/.claude/settings.json` (backups beside it), LaunchAgent `com.harness-engineer.daemon`, and `[fast_lane]` keys in `~/.config/harness/config.toml`. It only queues sessions from repos that have a `.harness/config.toml`. To remove: `launchctl bootout gui/$(id -u)/com.harness-engineer.daemon`, delete `~/Library/LaunchAgents/com.harness-engineer.daemon.plist`, and delete the harness hook entries.
- Three synthetic test memories remain in the live project `acme-shop`: `parcelwren-chunk-37`, `fixtures-need-shop-env`, `nightly-export-tz-chatham`. `acme-shop` is a test-only project.
- Deploy order matters from now on: the server refuses engine writes without `X-Harness-Project`, so a laptop binary older than `7254648` cannot file memories.
- Unverified, recorded in spec decision 19: `NO_PROXY` is not copied for the daemon, and the daemon's own `GET /v1/me` does not use the recorded proxy.
- **The condenser ablation (Task 10) stopped at its synthetic gate, twice. Final state: no default was chosen, and the condenser defaults stay the base format, unproven.** Only 4 real sessions qualify, not 16 (older transcripts are gone from this laptop). The first synthetic run failed the gate in every arm. The lead then allowed one revision of the synthetic cases and of how the gate counts (not of the product prompt or the 80% bar), noted in the study before any re-run (`7a41b9a`). The second run failed in every arm again: A0 7/10, A1 7/16, A2 10/16, A3 7/16, A4 14/28, A5 18/30. The condenser is not the cause (216 checks, 0 mismatches; 0 leaks). The engine files 1.7 to 3.0 memories per session where the gate asks for up to 5, it filed nothing from the queued instruction (0 of 18), and it often files the error lesson without the token the check looks for (17 of 22 misses). No dev, holdout, judge or report run was made. The next step is the owner's and is in `docs/plans/02-laptop-app-fast-lane/condenser-ablation.md`.

## What changed

- Hook: `harness hook end` queues a finished session, only in opted-in repos ([hook.rs](../../../crates/harness-cli/src/commands/hook.rs), moved there since).
- Daemon: queue, debounce, per-repo batching, retries with a maximum, pause, single-instance lock ([daemon/](../../../crates/harness-cli/src/daemon/)).
- Condenser: pure function in `harness-core` ([condenser.rs](../../../crates/harness-core/src/condenser.rs)).
- Engine runner: the isolation recipe around `claude -p`, own process group, protocol-only run log ([engine.rs](../../../crates/harness-cli/src/adapters/engine.rs)).
- Setup, doctor, status, pause, resume, and the LaunchAgent ([launchd.rs](../../../crates/harness-cli/src/launchd.rs), [commands/](../../../crates/harness-cli/src/commands/)).
- Ablation harness and synthetic planted-lesson set ([evals/condenser/](../../../evals/condenser/)).
- Server: engine calls are bound to one project and may replace only unpinned engine-written memories ([domain/memories.rs](../../../crates/harness-server/src/domain/memories.rs), [domain/mod.rs](../../../crates/harness-server/src/domain/mod.rs)).

## Decisions

| When | Decision | Why | Evidence | Result |
|---|---|---|---|---|
| 12-02 | Spec 02 open questions resolved by the agent and the spec marked approved | Owner's standing instruction of 2026-12-01 to treat finished specs as approved | `fbb0139`, `b45ea1d`; spec §9 | 14 decisions recorded |
| 12-02 | Recipe gains `--allowedTools` and `--restricted` | A live probe showed every MCP call is denied without the allow list | spec §9 decision 8 | Engine can file |
| 12-02 | Tasks 1–5 built | Plan order | `020a735`, `b4c512e`, `3956c54`, `85dc1a2`, `8709792` | Gate green |
| 12-02 | `ok()` accepts a leading list mark and backticks | First real run replied `- filed: <name>` and was counted as failed; it would have retried forever | `8709792`, test in `engine.rs` | Fixed, red-then-green |
| 12-02 | Review of Tasks 1–5 (separate reviewer): no bugs, eight risks | Review per slice | reviewer report in session; fixes in `11c9697` | All ten items addressed |
| 12-02 | Run log keeps only protocol lines | The whole model reply could carry transcript-derived text (rule 2) | `11c9697` | Done |
| 12-02 | Offsets moved to `state/offsets/` | A session id `paused` would have written the pause marker | `11c9697` | Done |
| 12-02 | Tasks 6–9 built | Plan order | `2796f3f`, `490e047`, `4b42b69`, `4fbcb0a` | Gate green: CLI 128, core 53 at that point |
| 12-02 | Server enforces engine limits instead of a prompt line | Injected transcript text could have replaced any memory or written to another project through `supersedes` | `7254648`; three MCP tests | Deployed; live check below |
| 12-02 | First launchd run failed with HTTP 403; root cause is the missing proxy, not the login | launchd gives the daemon no shell profile; this laptop reaches Anthropic through a proxy set in the shell | run-log line 1 (`is_error: true`, 1 turn, 1.1 s); reproduced with `env -i` | Session kept for retry, nothing lost |
| 12-02 | `harness setup` records the shell's proxy in `[fast_lane] proxy`; the engine passes it to `claude`; the run log keeps `api_error_status` | Setup's job is to copy what launchd cannot see; the failure was not diagnosable from the log | `9eb0cbb`; spec decision 19 | Retry succeeded |
| 12-02 | Live acceptance run on `acme-shop` with a scratch repo | No real project receives test memories | table below | B1–B7 pass; B8 partly |
| 12-02 | Review of Tasks 6–9, the proxy fix and the server limits (separate reviewer, Sonnet): 2 bugs, 10 risks; fixed in `2553bdb` (laptop) and in the commit that adds this row (server and spec) | A failed put-back could lose a queued session; a disk that takes no writes could start an engine run every 30 s; an engine memory a person had edited could still be replaced by the engine | Each finding was checked in the code first and has a test that failed before its fix; spec 02 §9 decisions 20–22. Two pointers in this log are corrected here instead of in their rows: the hook file is `crates/harness-cli/src/commands/hook.rs` (not `src/hook.rs`), and `project()` is at `crates/harness-cli/src/adapters/engine.rs:177` as of `2553bdb` (not `:171`) | All fixed; gate green (CLI 163 tests, core 89, server MCP 11). `proxy_host` already hid the login for values with no scheme, so that part got a test and no code change. Not deployed: the server change takes effect at the next deploy |
| 12-02 | Ablation: one revision of the synthetic cases and of the gate's count, noted in the study before any re-run; prompt and 80% bar unchanged | The lead's decision: the synthetic gate is a validity check of the harness, not the outcome measure. The first run's cases planted lessons the prompt's own rules skip, and the gate asked for more than the prompt's cap | `7a41b9a`; no-model visibility check: 216 checks, 0 mismatches; gate green (CLI 261 tests, core 115, Python 17); the first run's records kept in `evals/condenser/local/runs/synthetic-v1/` | Committed before any engine run |
| 12-02 | Task 10 step 3 again: `python3 -I evals/condenser/ablation.py run synthetic`; the gate failed in every arm, so the study stopped and nothing was revised a second time | The instruction was one revision only; iterating on seen results would be tuning | 36 Sonnet runs, 0 failures, reported cost $1.48. Gate count: A0 7/10, A1 7/16, A2 10/16, A3 7/16, A4 14/28, A5 18/30. Table and reasons in the study's second 2026-12-02 run note | Stopped. Steps 4 to 8 (dev, judge, spot check, freeze, holdout, report, defaults) not run; `FastLane::default()`, spec 02 and `TRIPWIRE_RATIO` unchanged |

## Where it runs

Teammate machines (the owner's Mac today) through `harness setup`; the engine limits run on the AWS server `https://harness-44-211-10-194.sslip.io`.

## Verification performed

Gate, last full run reported by the builder at `9eb0cbb`: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace && cargo sqlx prepare --workspace --check` passed (CLI 149 tests).

Live acceptance, run by the lead on 2026-12-01 (PT) against the deployed server:

| Check | Command or observation | Result |
|---|---|---|
| B1 | `harness setup` twice; hook entries counted in `~/.claude/settings.json`; `launchctl print` | `SessionStart 1, Stop 1, SessionEnd 1`; `state = running`; doctor all PASS in a shell that has the key |
| B2 | Real 3-prompt Claude Code session in `~/harness-b-scratch` (project `acme-shop`); one session in a folder with no config | One queue file; the plain folder added none |
| B3 | `runs.jsonl`, `~/.claude/projects` | One line per run; no folder for a `.harness/work` path |
| B4 | Daemon run after the debounce | `filed: fixtures-need-shop-env`; `GET /v1/memories/acme-shop/fixtures-need-shop-env` → `source: engine`, revision 1; a fresh session answered from it |
| B5 | `daemon.log`, `launchctl print` | `pass: 1 engine runs, 1 sessions processed` under launchd pid; 4 turns, 12.7 s, reported cost $0.044 |
| B6 | Daemon booted out, `server_url` pointed at `127.0.0.1:9`, `harness daemon --once`; then config restored and setup re-run | `server unreachable: queue kept`, attempts 0, no new run line; after restore the queue drained in 70 s |
| B7 | `harness pause`, a real session, wait past the debounce, `harness status` | `paused`, 1 waiting, no new run line; after resume `filed: nightly-export-tz-chatham`, `3 of 20 runs, reported cost $0.07` |
| B8 | Canary in the transcript; in the filed memory; in `harness search` | 5; 0; 0. `~/.harness/work` empty |
| B8 database | Through SSM as `fleet`, `psql` on the server machine with the server's own `DATABASE_URL` (never printed): the plan's three counts, then the matching access-log rows without their query text | `memories` 0; `memory_revisions` 0; `access_log` 2 at first count, 3 after this check's own search. Each matching row: `kind: search`, `source: agent`, query length 22 (the canary alone is 22 characters), at 19:12, 19:28 and 22:43 UTC, the times `harness search <canary>` was run by hand. Controls: 194 memories, 196 access-log rows in all. `grep -rn "reqwest\|client::" crates/harness-cli/src/daemon crates/harness-cli/src/adapters` printed nothing; `~/.harness/work` empty |
| Engine limits, live | `GET /v1/search` with `X-Harness-Source: engine`, `X-Harness-Project: acme-shop` | `project=fight-stack` → 403; `project=acme-shop` → 200 |

Not run: Task 10 past its synthetic stage (`e32968e`, `3b4cd7c`, `cd085cc`; 37 Sonnet runs, reported cost $0.94; then `7a41b9a` and a second synthetic run, 36 Sonnet runs, reported cost $1.48); Codex sessions (out of v1 scope, spec decision 2).

## Follow-ups

- Run the condenser ablation and record the defaults (Task 10, rule 19).
- Reword B8's third count in the plan: exclude `kind = 'search'` rows written by the check's own `harness search <canary>`, or count only `source = 'engine'` rows.
- `harness search <canary>` returns unrelated memories (vector search always returns nearest neighbours), so B8's "finds nothing" really means "no result contains the canary".
- Codex condenser; Linux.
- `.agent/rules/architecture.md` still shows the shorter engine recipe and `WatchPaths`; `api.md` still says `tokio::process`; `debugging.md` should list the proxy under daemon failure modes.
- Copy `NO_PROXY` for the daemon, and decide whether the daemon's own preflight should use the proxy.
- Thread the project slug to the engine as a field instead of parsing it back out of the prompt (`crates/harness-cli/src/adapters/engine.rs:171`).
- Update 02's row in `docs/plans/README.md`.

## Correction — 2026-12-01 21:56 PT: a real session filed by the lighter build

Run again after the binary shrank to 2.69 MB and the daemon moved to a single-thread runtime (see [2026-12-02-lightweight-laptop-binary.md](2026-12-02-lightweight-laptop-binary.md)), against the server redeployed the same evening.

- A real Claude Code session of three prompts in `~/harness-b-scratch` (project `acme-shop`) stated an invented rule: invoice exports only produce rows with the ledger set to `kestrel-north`. Script: `file-live.sh` in scratch.
- The hook queued it (1 item). The daemon's run was recorded 632 s after the session ended, which is the ten-minute quiet period plus the run.
- Run record (`~/.harness/logs/runs.jsonl`, last line): `exit_ok` true, `is_error` false, 5 turns, reported cost $0.0505, 15.7 s, raw 662,010 bytes condensed to 2,564, and its `sessions` is exactly this session's id. It said "filed: invoice-export-ledger-kestrel-north".
- The server's record of that memory: `source` `engine`, `revision` 1, `type` `project`, and it names the invented ledger.
- `harness status` afterwards: queue 0, "today 6 of 20 runs, reported cost $0.15", last run ok.

Also seen the same evening, and by design: three one-prompt sessions from the 01 acceptance re-run were queued and then removed with no run and no log line. A session with fewer than three prompts is dropped (`crates/harness-cli/src/daemon/pass.rs:708`, test `a_session_with_fewer_than_three_prompts_is_dropped_without_moving_its_offset`). Whether that drop should leave a line in `daemon.log` is open; today it is silent.

## Correction — 2026-12-01 22:12 PT: lessons filed from a real working session

Until now every filed lesson came from a session with an invented rule. This one is real work.

- This repo was opted in as project `harness-engineer` (`harness-server admin add-project` and `add-member` over SSM; `harness init --project harness-engineer`; `.harness/config.toml` committed in `e0f2ce4`). `harness doctor`: key in `_team`, `acme-shop`, `fight-stack`, `harness-engineer`.
- The session is the Claude Code session that built this project (id `2f19a56c`, one transcript file). Its Stop hook queued it; the daemon ran 750 s after the watcher started, past the ten-minute quiet period.
- Run record (`~/.harness/logs/runs.jsonl`): raw 30,641,973 bytes condensed to 578,457 (1.9%), `tripwire` false, `exit_ok` true, `is_error` false, 35 turns, 119.6 s, reported cost $1.53.
- It filed four memories, each confirmed on the server with `source` `engine`, `revision` 1, `visibility` `project`: `claude-p-blocks-writes-under-dot-claude-folder`, `launchd-daemon-lacks-shell-env-proxy-path`, `supabase-pooler-host-and-ssm-tunnel-fallback` (type `reference`), `harness-cli-binary-crate-dead-code-gate`. Bodies are 932 to 1,094 characters; none holds a key-shaped string or an `@` (`python3 -I real-check.py` in scratch, which prints no body).
- `harness status`: "today 7 of 20 runs, reported cost $1.68".

What this does not show: whether the four lessons are the right four. Nobody has read them for accuracy or for something private that the scanner does not know. The owner should read them (`harness get <name> --project harness-engineer`).

Cost note: one very long session cost $1.53, against 1 to 5 cents for a short one. The daily cap counts runs, not dollars.

## Correction — 2026-12-02 (later): the format warning fired on a healthy session; threshold reset by the spec's own rule

**Seen.** The menu-bar panel showed "condensed output is far smaller than usual; run `harness doctor`". The run behind it was a healthy three-prompt session: 586,903 raw bytes, 1,056 condensed, 0.18%, under the 0.2% tripwire.

**Measured** (sizes only, no transcript text):

| Sessions | Condensed share of raw |
|---|---|
| 4 from `ablation.py sizes` (2.0 to 8.5 MB raw) | 0.74%, 0.86%, 1.41%, 2.05% |
| 3 long real runs from `~/.harness/logs/runs.jsonl` | 1.89%, 2.18%, 3.30% |
| 7 runs of seeded three-prompt sessions (about 600 KB raw each) | 0.18% to 0.41% |

Median of the 14: 0.57%. The spec's rule (§3) is a tenth of the re-measured median, so the threshold is now 0.05% (spec decision 23, `crates/harness-cli/src/daemon/pass.rs:53`). The test was changed first and failed on the real numbers, then passed.

**Limits.** Half the sample is seeded sessions, which pulls the median down; on the 7 long sessions alone the median is 1.89% and 0.2% would stand. The lower threshold catches fewer partial format breaks on short sessions. The warning already in the panel stays until that run leaves the last ten.

**Gap found, not fixed.** If the transcript format changes so far that no user prompt is read, the session counts as under three prompts and is dropped before any run (`pass.rs:199`). The tripwire only looks at runs (`pass.rs:247`), so it never fires for the break it is named for. Recorded in spec §3 as unverified. A fix needs a decision on what to show when many sessions in a row are dropped.

Gate: 485 Rust tests pass, clippy and fmt clean, sqlx check clean.

## Correction — 2026-12-02 (later): three passes over a real session, seven lessons filed

The real session is this repo's own long working session (not seeded, not an invented rule). The daemon picked it up three times as it grew, each time from the byte offset where the last pass stopped (`~/.harness/logs/runs.jsonl`, sizes and counts only):

| Run (UTC) | Raw bytes read | Condensed | Reported cost | Lessons filed |
|---|---|---|---|---|
| 06:11 | 30,641,973 | 578,457 | $1.53 | 4 |
| 06:41 | 327,606 | 10,799 | $0.05 | 2 |
| 08:47 | 723,944 | 15,753 | $0.07 | 1 |

The seven names, as the SessionStart hook now injects them into new sessions of this repo: `claude-p-blocks-writes-under-dot-claude-folder`, `launchd-daemon-lacks-shell-env-proxy-path`, `supabase-pooler-host-and-ssm-tunnel-fallback`, `harness-cli-binary-crate-dead-code-gate`, `worktree-session-refuses-compound-git-commands`, `fast-lane-daily-cap-counts-runs-not-dollars`, `menubar-panel-ui-testing-needs-ax-api-and-reopen`.

Checked: I read the seven one-line descriptions in the injected block against what happened in the session, and each states something that did happen. The last one was filed from work done an hour earlier and came back in the next block.

Not checked: the bodies. Nobody has read them for accuracy or for anything that should not be shared. All seven come from one session of one repo by one person.

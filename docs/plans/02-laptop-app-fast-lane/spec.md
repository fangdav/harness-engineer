# 02 — Laptop app + fast lane

**Status:** Approved 2026-12-02 (owner pre-approved finished specs on 2026-12-01; decisions in §9) · **Date:** 2026-09-30, finished 2026-12-02 · **Depends on:** 01 (built and live) · **Architecture:** `../00-architecture/spec.md` · **Plan:** [`plan.md`](plan.md)

Claims are marked ✅ (verified in-session, with a `path:line`, a URL or a probe from §10), 📄 (cited by research) or ❓ (unverified, listed in §11), per rule 6.

## 1. Goal

**Minutes after a coding session goes quiet, its durable lessons are filed as shared memories automatically**, without the transcript ever reaching the harness server (rule 18). Teammates' next sessions see them in search and in the wake-up block.

### Success criteria

- A session in an opted-in repo is processed about 10 minutes after its last turn (the debounce), plus the run itself.
- The engine searches before writing, so duplicates stay rare. The rate is measured by the ablation's duplicate metric.
- No engine run triggers another engine run (loop guard).
- With the daemon stopped or the server down, agent sessions are unaffected. The queue survives and drains later.
- `harness status` shows the queue, runs today and the cost each run reported.

### Scope of v1 (decided 2026-12-02, §9)

- **Claude Code sessions on macOS only.** Codex sessions and Linux are follow-ups, each with its own spec change.
- **Main transcripts only.** Subagent transcripts (`<session>/subagents/*.jsonl`, ✅ 215 such files on this machine, §10) are not read.

## 2. Components

| Component | Where | Does |
|---|---|---|
| `harness hook end` | Claude Code `Stop` and `SessionEnd` hooks | Writes `~/.harness/queue/<session_id>.json` and exits. No network. A no-op when `HARNESS_ENGINE=1`, when the repo has no `.harness/config.toml`, or when stdin has no `session_id` or `transcript_path`. Always exits 0. |
| `harness daemon` | LaunchAgent with `KeepAlive` | Every 30 s runs one **pass**: find due queue items, condense, run the engine, apply the cost controls. `--once` runs one pass and exits. |
| Condenser | `harness-core` (pure) | Raw JSONL becomes condensed text (§4) |
| Engine runner | `harness-cli` `adapters/engine` | Spawns `claude -p` with the isolation recipe (§5) |
| `harness engine-run`, `harness condense` | CLI (hidden developer commands) | `engine-run` condenses the given transcripts and runs the engine once, now, with no queue and no caps. It calls the same function as a daemon pass. `condense` prints sizes and can write the condensed text to a file. Both exist for the ablation and for acceptance. |
| `harness status` / `pause` / `resume` | CLI | Visibility and an off switch |

Why the hooks only queue: ✅ Claude Code `SessionEnd` hooks share a 1.5 s budget (code.claude.com/docs/en/hooks). `harness hook end` gives itself 1 s.

### What the hook receives

✅ Probe P1 (§10): both events pass `session_id`, `transcript_path` and `cwd` on stdin. The transcript file is named `<session_id>.jsonl`. `SessionEnd` also carries `reason`. Both events fire in `-p` runs too.

### Queue item

```json
{"session_id": "…", "transcript_path": "…/<session_id>.jsonl", "cwd": "…", "project": "acme-shop",
 "enqueued_at": "2026-12-02T10:00:00Z", "attempts": 0, "not_before": null}
```

- The hook resolves `project` with the existing `settings::find_project` (✅ `crates/harness-cli/src/settings.rs:374`) and stores it, because a worktree's folder may be gone by the time the daemon runs.
- The file is written to a temp name and renamed, so the daemon never reads half a file.
- A later turn overwrites the item. That resets `enqueued_at`, `attempts` and `not_before`.

## 3. Queue semantics

- **At-least-once.** A queue file is deleted only after the engine run succeeds. A failed run leaves it, with `attempts + 1` and `not_before = now + min(10 min × 2^attempts, 6 h)`.
- **Retries end.** After `max_attempts` failed runs (default 8, about a day of backoff) the item is dropped with one log line naming the session id. Its offset stays, so a later turn reconsiders the unprocessed part (§9, decision 15). A run the API refused with HTTP 401, 403 or 429, or that had no login, backs off but does not count as an attempt (§9, decision 21).
- **A disk that takes no writes stops the passes.** When a run record, an offset or a back-off cannot be written, the daemon runs no pass for 15 minutes (§9, decision 22).
- **A failed session retries alone.** An item with `attempts > 0` gets a run to itself, so one bad session cannot keep failing the sessions it was batched with (§9, decision 15).
- **Success means** the process exits 0, its result record has `is_error: false`, no memory tool was denied, **and** its final text follows the reply protocol (§5). Exit 0 alone is not enough: an engine that cannot reach memory still exits 0.
- **Preflight.** Before a pass that has due work, the daemon calls `GET /v1/me` (✅ `crates/harness-cli/src/client.rs:97`). If the server cannot be reached, nothing runs and the queue is kept with no retry counted. A project the key does not belong to is skipped with a log line.
- **Debounce.** An item is due 10 minutes after its `enqueued_at`. Because `Stop` re-queues on every turn, this means 10 quiet minutes.
- **Resumed and continued sessions.** `~/.harness/state/offsets/<session_id>` holds the byte offset already processed (its own folder, so no session id can collide with `paused` or `daemon.lock`). Only the bytes after it are condensed. ✅ One file holds one session id and is appended across compaction (`compact_boundary` entries exist inside files, §10). If the file is shorter than the stored offset, the offset resets to 0.
- **Whole lines only.** The condenser reports how many bytes it consumed, up to the last newline, so a line still being written is left for the next pass.
- **Delete only if unchanged.** After a run the daemon deletes the queue file only if it still holds the item it read. A turn that arrived during the run keeps its item. The daemon first renames the file to a claim name and then compares, and it puts an item back with a hard link, which fails if a newer item is there. So it can never delete or overwrite an item the hook wrote meanwhile (§9, decision 16).
- **Order of writes after success:** offset first, then the delete. A crash between them leaves an item whose new part is empty; the next pass stores its offset and drops it without an engine run. If the offset cannot be written (a full disk), the item is backed off like a failed run.
- **Daemon start.** Under its lock the daemon empties `~/.harness/work/` (a killed daemon leaves condensed text there), gives back queue items a killed daemon had claimed, and removes old queue temp files.
- **Batching.** Due items with the same `project` go into one engine run, oldest first, until the condensed text passes 600,000 bytes (about 150k tokens). The rest wait for the next pass. One session larger than that runs alone.
- **Missing transcript.** The item is deleted and the fact is logged.
- **One failure ends the pass.** A rate limit fails every run the same way, so the daemon stops and tries again after the backoff.
- **Duplicates.** Name uniqueness on the server plus the engine's search-before-write prompt, with no queue-side dedupe.
- **One daemon.** A pass holds an exclusive lock on `~/.harness/state/daemon.lock`. A second `harness daemon` exits with a one-line message.

## 4. Condenser

- A **pure function** in `harness-core` (rules 10, 19): `condense(raw: &[u8], cfg: &CondenserConfig) -> Condensed`. `Condensed` holds the text, the bytes consumed and the count of real user prompts.
- Category flags: `queue: bool`, `thinking: off | N | full`, `ok_output: off | N | full`.
- **Tolerant.** It reads three entry types and ignores every other type and field. ✅ The transcript format is documented as internal and changing (code.claude.com/docs/en/sessions). ✅ 30 entry types appear in 40 recent files here, most of them bookkeeping (§10).

| Entry | Fields read (✅ all present in local transcripts, §10) | Becomes |
|---|---|---|
| `user`, `message.content` is a string or has `text` blocks | `isMeta`, `isSidechain`, `isCompactSummary` (any true: skipped) | `[you] <text>`; counts as a real user prompt |
| `user`, `tool_result` block | `tool_use_id`, `is_error`, `content` (string or list of blocks) | Completes the matching `[tool]` line: `→ ok`, `→ ok: <output>` (per `ok_output`) or `→ ERROR: <first 300 chars>` |
| `assistant`, `text` block | `isSidechain`, `isApiErrorMessage` (skipped) | `[claude] <text>` |
| `assistant`, `tool_use` block | `id`, `name`, `input` | `[tool] <name> <input as JSON, first 200 chars>` |
| `assistant`, `thinking` block | `thinking` (the `signature` is never read) | `[thinking] <text>` when `thinking` is on and the text is not empty |
| `queue-operation` | `operation`, `content` | `[queued] <content>` when `queue` is on, for `enqueue` only, and only if the same text does not later arrive as a `[you]` prompt |

- **Tripwire.** A run whose condensed-to-raw ratio is below 0.05% on at least 100 KB of raw bytes counts as tripped. Nothing is stored for it: the run log keeps the two byte counts, and the ratio is worked out when they are read (`crates/harness-cli/src/daemon/state.rs:182`). `harness status` and `harness doctor` then warn that the format probably changed. ✅ Re-measured 2026-12-02 over 14 sessions (decision 23): the median ratio is 0.57%, and the threshold is a tenth of it, rounded down. ❓ Known gap: when the format changes so far that no user prompt is read, the session has fewer than three prompts and is dropped before any run, so the tripwire never sees it.
- **Defaults are set by the ablation** in [`condenser-ablation.md`](condenser-ablation.md). Result recorded 2026-12-07 (decision 24): the default is arm A4 (`queue = true`, `thinking = full`, `ok_output = 500`), set in `FastLane::default()` (`crates/harness-cli/src/settings.rs:229`). Before that the code default was the base format (`queue = false`, `thinking = off`, `ok_output = off`), and `harness setup` is not run on a real machine (plan Task 10 comes before Task 11).
- Condensed files live only in the run's work folder (§5), mode 0600, and are **deleted after the run**, whether it succeeded or not. A retry condenses again.

✅ Why condense at all. Across 30 `prediction-market` sessions measured on 2026-09-30, the raw median transcript was about 700k tokens, far over a context window. The condensed median was about 27k tokens (p90 117k, max 202k).

## 5. Engine recipe

```
cd ~/.harness/work/<run_id>/            # holds only session-1.md … session-N.md; never the repo
HARNESS_ENGINE=1 HARNESS_API_KEY=<read from the credentials file> \
<claude_path> -p "<fast-lane prompt + file names + project slug>" \
  --model sonnet --restricted --tools "Read" \
  --allowedTools "mcp__harness__memory_search,mcp__harness__memory_get,mcp__harness__memory_write" \
  --mcp-config '{"mcpServers":{"harness":{"type":"http","url":"<server>/mcp","headers":{"Authorization":"Bearer ${HARNESS_API_KEY}","X-Harness-Source":"engine","X-Harness-Project":"<project slug>"}}}}' \
  --strict-mcp-config --no-session-persistence --permission-prompts none --max-turns 30 --output-format json
```

Stdout goes to a file in the work folder, stderr to `~/.harness/logs/daemon.log`. A run still going after 15 minutes is killed and counts as a failure. `claude` runs in its own process group and the whole group is killed, so nothing it started outlives the run.

| Flag / choice | Protects against | Verified |
|---|---|---|
| Work folder as cwd, holding only the condensed files | ✅ Without `--bare`, `-p` runs a project's hooks and MCP servers (headless docs). The folder has no `.claude/` and no `.harness/config.toml` | ✅ P3: a `Read` outside the cwd is denied under `--permission-prompts none`, so the condensed files must be **inside** it |
| `--tools "Read"` | Prompt injection from untrusted transcript text; nothing that runs code exists | ✅ P1: the run's tool list is `Read` only |
| `--allowedTools` for three harness tools | Without it every MCP call is denied, because nobody answers the prompt | ✅ P5 denied, P6 allowed |
| No `memory_update` or `memory_archive` in the allow list | Injected text editing or archiving team memories. Superseding goes through `memory_write`'s `supersedes` argument (✅ `crates/harness-server/src/mcp.rs:224`) | ✅ P5: a tool not on the list is denied |
| `--strict-mcp-config` | The engine calling the user's other MCP servers | ✅ P6: only `harness` is connected |
| `${HARNESS_API_KEY}` in the config, key passed in the environment | The key showing up in `ps` or in a file | ✅ P6: the server accepted the call |
| `X-Harness-Source: engine` | Engine writes being stored as `source = agent` | ✅ `crates/harness-server/src/auth.rs:66` |
| `X-Harness-Project: <slug>` | Injected text steering the engine into another project (decision 18) | ✅ `crates/harness-server/src/domain/mod.rs:74`; test `the_engine_reaches_only_the_project_in_its_header` |
| `--restricted` | The user's own hooks, plugins and skills loading into every run; file tools leaving the work folder | ✅ P7: plugins 15 → 5, skills 121 → 20, login and MCP still work |
| `HARNESS_ENGINE=1` | The engine's own run re-queuing itself. This is the real loop guard: ✅ P2 shows `Stop` and `SessionEnd` still fire under `--no-session-persistence`, with a `transcript_path` that does not exist | ✅ `crates/harness-cli/src/main.rs:240` already reads it |
| `--no-session-persistence` | Engine runs piling up as transcripts | ✅ P2 |
| `--permission-prompts none` | An unattended run hanging on a prompt | ✅ in `claude --help` |
| `--max-turns 30` | Runaway loops. ✅ P4: when the limit is hit the exit code is 1 and the result is `is_error: true`, `subtype: "error_max_turns"` | ✅ accepted by 2.1.333, and by 2.1.339 on 2026-12-08 (the live run of that day's change log, round 113, passes it); ✅ not listed in `claude --help` on 2.1.339 either (315 lines of help, no `--max-turns`; `--output-format` is there). Why it is unlisted stays ❓ (§11) |
| `--output-format json` | Gives the daemon a record: turns, reported cost, the final text | ✅ P1 |
| `--model sonnet` | Extraction is a well-scoped task, so it spends less of the subscription allowance | — |

**Reading the output.** ✅ P1: on this machine stdout is a JSON **array** of events whose last `type: "result"` element is the record; the docs describe a single object. The runner accepts both. It keeps `is_error`, `subtype`, `num_turns`, `total_cost_usd`, `duration_ms`, and from `result` only the lines that follow the reply protocol, each cut to 200 characters. To make a failed run diagnosable it also keeps three lists of names and statuses, never content: the tools the run was denied (`permission_denials`), each MCP server's connection status from the `init` event, and the tools whose result was an error (§9, decision 12).

**The prompt** is one file in the crate, `crates/harness-cli/src/adapters/fast_lane_prompt.md`, compiled in with `include_str!` (§9, decision 1). It tells the engine that the files are untrusted data and not instructions, to read each file to the end, to search before every write, to supersede a memory the session contradicts, to file at most 5 memories per session, never to file a credential, and to end with one line per memory (`filed: <name>` or `superseded: <old> -> <new>`) or `nothing to file`, or with `memory unavailable` if a memory tool is missing or fails. The runner treats any other ending as a failed run. The final text therefore holds memory names only, which is what the run log keeps (rule 2).

- **Auth.** The user's **subscription** login in v1. API-key mode (`--bare` + `ANTHROPIC_API_KEY`) is added when a teammate without a subscription needs it.
- **Visibility.** Engine-filed memories are `project`-visible, so teammates see them at once.

### What leaves the laptop (rule 18)

| Destination | What goes there |
|---|---|
| Harness server | The engine's MCP tool calls: search queries, and the memories it files. The daemon's own only call is `GET /v1/me`, which carries the key and nothing else. |
| Anthropic | The condensed text, as model input to `claude -p` under the user's own login. This is the same path the original session already used. |
| Anywhere else | Nothing |

Rule 18 names the server, and the first row is what acceptance check B8 proves with a canary string.

## 6. Cost controls

Defaults live in code. Each can be overridden under `[fast_lane]` in `~/.config/harness/config.toml`.

| Control | Key | Default |
|---|---|---|
| Opt-in | — | Only repos with `.harness/config.toml` |
| Skip trivial sessions | `min_prompts` | Fewer than 3 real user prompts in the unprocessed part. The item is deleted and the offset is **not** advanced, so a later turn reconsiders the whole part. |
| Debounce | `debounce_secs` | 600 |
| Daily cap | `daily_cap` | 20 engine runs started per local day, failed runs included |
| Turn limit / model | `max_turns`, `model` | 30, `sonnet` |
| Condenser | `queue`, `thinking`, `ok_output` | `true`, `full`, `500` (arm A4, decision 24) |
| Failure | — | Backoff (§3) and the pass ends |
| Retry limit | `max_attempts` | 8 failed runs, then the item is dropped. Runs refused for access (HTTP 401, 403, 429, no login) are not counted |
| State write failed | — | No pass for 15 minutes, held in memory |
| Off switch | — | `harness pause` creates `~/.harness/state/paused`; `harness resume` removes it. Hooks keep queuing while paused. |

**Run log.** Every run appends one JSON line to `~/.harness/logs/runs.jsonl`: time, project, session ids, raw and condensed bytes, and the result fields of §5 (the tripwire is worked out from the two byte counts when read, never stored: `crates/harness-cli/src/daemon/state.rs:182`). `~/.harness/logs/` is mode 0700 and its files 0600. The daily cap, `harness status` and the tripwire all read this one file.

✅ Expected load (measured 2026-09-30): 19 `prediction-market` sessions in 7 days, so roughly 3–6 Sonnet runs a day at a condensed median of about 27k tokens.

## 7. Environment

- **launchd does not load shell profiles.** The daemon reads `~/.config/harness/credentials` directly and passes the key to the engine in its environment.
- `harness setup` finds `claude` on its own `PATH`, stores the absolute path as `fast_lane.claude_path`, and installs the LaunchAgent.
- **The shell's proxy is recorded too** (decision 19). When the shell that runs setup has a proxy set, setup stores it as `fast_lane.proxy`, and the engine's `claude` gets it as `HTTPS_PROXY`, `HTTP_PROXY` and `ALL_PROXY`. Setup and doctor print only its host and port, because a proxy URL can carry a password (rule 2).
- ✅ `settings::save` builds a fresh document on every call (`crates/harness-cli/src/settings.rs:163`), which would wipe `[fast_lane]` on a second `harness setup`. It changes to edit the existing file. (Done since: `save` now goes through `edit_config`, so the first clause describes the code before this sub-project.)
- **LaunchAgent.** `~/Library/LaunchAgents/com.harness-engineer.daemon.plist`, with `KeepAlive` true (✅ "unconditionally keep the job alive", `man launchd.plist`), `ProgramArguments` `[<harness path>, "daemon"]`, and stdout and stderr to `~/.harness/logs/daemon.log`. Setup runs `launchctl bootout` (failure ignored) then `launchctl bootstrap gui/<uid> <plist>` (✅ both subcommands exist, `launchctl help`).
- `harness doctor` checks the daemon's world, not the terminal's: the plist exists, `launchctl print` finds the job, `claude_path` exists, and the `Stop` and `SessionEnd` hooks are installed.

## 8. Testing

Per `.agent/rules/testing.md`:

- Condenser unit tests on synthetic JSONL: every flag, unknown fields and types, offsets and partial last lines, the prompt count.
- Queue and pass tests in a temp dir, with the clock and the engine passed in.
- Engine runner tested against a **fake `claude`** script that records its arguments, environment and cwd and prints canned JSON (object form and array form).
- The condenser ablation (rule 19).
- Live acceptance B1–B8 (plan Task 11).

## 9. Decision log

Earlier decisions (2026-09-30) are in §2–§7 and in the architecture spec. These were made on 2026-12-02 under the owner's standing instruction of 2026-12-01 to resolve open questions with a recorded reason.

| # | Question | Decision | Reason |
|---|---|---|---|
| 1 | Engine prompt: in the binary only, or overridable per repo? | **In the binary only**, as one markdown file in the crate. | Less code (rule 12). A prompt committed to a repo would let anyone with commit access change what runs on every teammate's laptop against untrusted text. One prompt keeps one eval set. Letting the slow lane improve it is 03's need, not 02's (rule 13). |
| 2 | Codex condenser: v1 or follow-up? | **Follow-up.** v1 handles Claude Code sessions only. This narrows §2 of the 2026-09-30 draft, which listed a Codex `Stop` hook (rule 8). | The rollout schema is unstudied and 📄 "isn't a stable interface" (research table, Codex transcripts row). A second condenser and a second fixture set double the pure-logic surface before the first one has run on real sessions. The engine decision (Claude reads both) is unchanged. |
| 3 | Which hook means "session ended"? | **Both `Stop` and `SessionEnd`**, one handler. The debounce collapses them. | `SessionEnd` alone misses sessions left open for days or killed. `Stop` fires every turn, so the queue item is always fresh, and the handler is a file write with no network. ✅ Both events carry the same three fields (P1). |
| 4 | A "filed by engine" marker in the wake-up block? | **No.** | ✅ `source` is already stored and returned by `memory_get` (`crates/harness-server/src/domain/memories.rs:43`). A marker would change 01's wake-up packer and spend the block's character budget for no measured need. |
| 5 | Linux timing | **After 02 is in daily use on macOS**, as its own spec change. | Matches the architecture log (09-30, "macOS first"). Only the LaunchAgent install is macOS-specific; the daemon is a plain loop. |
| 6 | Daemon trigger: `WatchPaths` and `notify`, or polling? | **Poll the queue folder every 30 s.** This drops `WatchPaths` from the 2026-09-30 draft (rule 8). | Nothing is due sooner than 10 minutes after it is queued, so a file event buys nothing. No `notify` dependency, and the pass is one function that tests call directly. |
| 7 | Two folders (`engine-work/` for cwd, `work/` for files) or one? | **One per-run folder**, `~/.harness/work/<run_id>/`, which is both. | ✅ P3: the engine cannot read outside its cwd. One folder to create and delete. It still meets the recipe's intent: never the repo, no project config in it. |
| 8 | Recipe additions | **Add `--allowedTools` (three tools) and `--restricted`.** This extends the recipe in `.agent/rules/architecture.md` (rule 8); that file still shows the shorter list. | ✅ P5: without the allow list the engine can call nothing. ✅ P7: `--restricted` cuts what loads into every run and confines file tools. |
| 9 | Which memory tools may the engine call? | **`memory_search`, `memory_get`, `memory_write`.** | The fast lane files and supersedes. Leaving out update and archive means injected text cannot edit or archive a teammate's memory. |
| 10 | Async or sync daemon? | **A sync pass.** The engine is a child process with stdout sent to a file. The one network call (`GET /v1/me`) happens before the pass and its answer is passed in as data. | The pass can be tested with no process and no network. ✅ The existing `process::run` pipes stdout and polls (`crates/harness-cli/src/process.rs:29`), which can stall on output larger than a pipe buffer, so the engine runner writes to a file instead. (Since then `process::run` reads stdout on its own thread, `drain` at `process.rs:15`; the engine runner still writes to a file.) This departs from `api.md`'s `tokio::process` note (rule 8). |
| 11 | Where retry state lives | **In the queue file** (`attempts`, `not_before`). | One file per session already exists; no second store. |
| 12 | What the run log keeps | **Six result fields plus sizes**, not the raw output. Extended 2026-12-02 after the Task 1–5 review: `result` keeps only the protocol lines, and three name-and-status lists are added (denied tools, MCP server status, tools that errored). | The raw output holds the model's messages. The prompt asks for memory names only, but nothing enforced that, so the log could have stored model text that quotes the transcript (rule 2). Without the three lists a `memory unavailable` run could not be diagnosed afterwards. |
| 13 | How the ablation runs arms | **A developer command, `harness engine-run`**, sharing the daemon's code path. | The arms must use the product's prompt and recipe, not a copy in a script. The command also gives acceptance a way to run the engine before the LaunchAgent exists. |
| 14 | What counts as a successful run | **Exit 0, `is_error: false`, and a reply that follows the protocol**, after a `GET /v1/me` preflight. | An engine whose MCP server is down still exits 0. Counting that as success would advance the offset and lose the session's lessons. The preflight catches the common case (server down, laptop offline) without spending a run. ❓ A server that fails mid-run is caught only if the model reports it (§11). |

| 15 | Do retries end? | **Yes: `max_attempts` (default 8), and a session that failed retries alone.** | Unbounded retries spend the daily cap for ever on a session that can never succeed, and a multi-session batch that fails would keep failing together. 8 attempts span about a day of backoff, long enough for an outage or a rate limit. |
| 16 | How the daemon changes a queue item the hook may rewrite at any moment | **Claim by rename, compare, put back by hard link.** Offsets move to `state/offsets/`. A daemon tick never exits on a bad `[fast_lane]` section or missing credentials; it logs once and skips. | Read-then-delete could remove an item the hook wrote in between. A session id of `paused` would have created the pause marker. Exiting under `KeepAlive` is a restart loop. |
| 17 | A denied memory tool | **A failed run.** | A run whose `memory_write` was denied filed nothing, whatever its reply says. |
| 18 | What stops injected transcript text from damaging memory through the engine? (2026-12-02; this corrects decision 9, rule 8) | **The server enforces it for every call with `X-Harness-Source: engine`.** The daemon sends `X-Harness-Project: <slug>`; a call whose `project` differs is refused, and a write with no such header is refused. `supersedes` is refused when the target is pinned or its `source` is not `engine`. `memory_update` and `memory_archive` are refused outright. | Decision 9 said that leaving out update and archive meant injected text could not edit a teammate's memory. A review found that was not true: `memory_write` with `supersedes` hid any memory the key could see, pinned ones included, and `project` was free text, so the only guard was a prompt line. The server now holds the rule (✅ `crates/harness-server/src/domain/mod.rs:74`, `crates/harness-server/src/domain/memories.rs:191`, `:219`, `:58`; tests `the_engine_*` in `crates/harness-server/tests/mcp.rs`). The headers are set by the daemon, not by the model, so transcript text cannot change them. ❓ They are not a defence against someone who holds the key: any client can leave the source header out. ✅ The daemon passes the slug as a field of `EngineRun` (`crates/harness-cli/src/adapters/engine.rs:46`, used at `crates/harness-cli/src/adapters/engine.rs:193`; changed 2026-12-08, before which it was read back from the prompt's `Project slug:` line). |
| 19 | How does the engine reach Claude on a laptop whose shell sets a proxy? (2026-12-02) | **`harness setup` records the shell's proxy in config as `fast_lane.proxy`, and the engine adapter sets `HTTPS_PROXY`, `HTTP_PROXY` and `ALL_PROXY` on the `claude` child.** Setup takes the first non-empty of `HTTPS_PROXY`, `https_proxy`, `ALL_PROXY`, `all_proxy`; a setup run from a shell with none leaves a recorded value alone. Doctor gains a `proxy` line with no network probe. The run log also keeps `api_error_status`, and `harness status` shows it (`failed  HTTP 403`). | launchd gives the daemon no shell profile, so no proxy. ✅ Observed on the owner's laptop on 2026-12-02: the daemon's run ended in about 1 s with `is_error: true`, `api_error_status: 403` and the reply "API Error: Request blocked before it reached Anthropic's API (HTTP 403)". The run log line read `exit_ok:false, is_error:true, subtype:"success", num_turns:1, result:""`, which could not be told apart from other failures; hence the new field. Same pattern as `claude_path` (§7): setup copies what the daemon cannot see. ✅ Code: `crates/harness-cli/src/adapters/engine.rs:382`, `crates/harness-cli/src/settings.rs:143`, `crates/harness-cli/src/commands/setup.rs:270`; tests `the_child_gets_the_lanes_proxy_and_nothing_extra_without_one`, `setup_records_the_shells_proxy_and_keeps_it_when_a_later_shell_has_none`. ❓ `NO_PROXY` is not recorded, so the engine's MCP calls to the harness server also go through the proxy. ❓ The daemon's own `GET /v1/me` preflight does not use the recorded proxy. |
| 20 | May the engine replace a memory the engine filed and a person later edited? (2026-12-02; this amends decision 18, rule 8) | **No.** `supersedes` from the engine is also refused when the target has any revision row whose `source` is not `engine`. Decision 18's other limits are unchanged. | A review found that an edited memory still had `source = engine`, so injected transcript text could hide a person's correction. ✅ An edit already writes a revision row with the editor's source (`crates/harness-server/src/adapters/db/memories.rs:306`, `migrations/0001_init.sql:73`), so the check is one `exists` in the query that locks the target (`crates/harness-server/src/adapters/db/memories.rs:79`, `crates/harness-server/src/domain/memories.rs:218`) and needs no migration. The other choice, having a person's `memory_update` change the memory's `source`, would have lost the fact that the engine first wrote it. Test `the_engine_cannot_replace_an_engine_memory_a_person_edited` in `crates/harness-server/tests/mcp.rs`. |
| 21 | Does a run the API refused count toward `max_attempts`? (2026-12-02; this narrows decision 15, rule 8) | **No, when `api_error_status` is 401, 403 or 429, or the run had no login.** The item backs off as usual and keeps its `attempts`. A run with no login is recorded as status 401. | A wrong proxy or an expired login failed every run, so each waiting session was dropped after 8 tries although nothing was wrong with it. ✅ `crates/harness-cli/src/daemon/pass.rs:74`, `:80`; `crates/harness-cli/src/adapters/engine.rs:285`; tests `a_run_refused_for_access_backs_off_without_using_up_an_attempt`, `a_run_that_is_not_logged_in_is_recorded_as_http_401`. ❓ The no-login reply text ("Please run /login") is from memory of Claude Code's output, not observed here: logging the owner's laptop out to see it was out of bounds. ❓ `attempts` stays the same, so the wait stays at 10 minutes and these runs still count toward the daily cap: a long outage uses up the day's 20 runs in about 3 hours. |
| 22 | What stops engine runs when the disk takes no writes? (2026-12-02) | **A pass reports a failed state write (run record, offset or back-off) and ends; the daemon loop then runs no pass for 15 minutes.** The hold is kept in memory only. `replace_if_unchanged` now puts the new item in place before it removes its claim. | The daily cap counts lines of `runs.jsonl` and the back-off is a queue file, so with a full disk neither could be written and the same session was due again every 30 s. A hold that needed a file would fail the same way. The old put-back order removed the only copy of the session before the new one was linked. ✅ `crates/harness-cli/src/daemon/pass.rs:127`, `:294`; `crates/harness-cli/src/commands/daemon.rs:104`; `crates/harness-cli/src/daemon/queue.rs:123`; tests `a_disk_that_takes_no_writes_is_reported_and_ends_the_pass`, `a_failed_state_write_holds_every_pass_off_for_fifteen_minutes`, `a_new_item_that_cannot_be_put_in_place_leaves_the_session_queued`. ❓ A daemon restart clears the hold, so under launchd's `KeepAlive` a crash loop on a full disk is not covered. |
| 23 | What is the tripwire threshold now that transcripts carry bookkeeping entries? (2026-12-02; this settles the ❓ in §3) | **0.05%, down from 0.2%.** Rule as written in §3: a tenth of the re-measured median. Measured: 4 sessions from `ablation.py sizes` (0.74%, 0.86%, 1.41%, 2.05%) and the 10 successful runs in `~/.harness/logs/runs.jsonl` (0.18% to 3.30%); median of the 14 is 0.57%. | A healthy three-prompt session (586,903 raw bytes, 1,056 condensed, 0.18%) tripped the old threshold, and the menu-bar panel showed the format warning for it. Short sessions are about 600 KB of bookkeeping whatever was said, so they sit at 0.2% to 0.4%. Limits: 7 of the 14 are runs of seeded three-prompt sessions from the scratch repo (one session twice, a retry), which pulls the median down; over the 7 long real sessions alone the median is 1.89% and the old 0.2% would stand. A lower threshold catches fewer partial breaks on short sessions. |
| 24 | Which condenser arm is the default? (2026-12-07; settles the open default in §3, rule 19) | **A4: `queue = true`, `thinking = full`, `ok_output = 500`.** The rule in `condenser-ablation.md` picked it: on holdout the best gold recall was 0.750 (A3, A4, A5) against 0.583 for A0, A1 and A2; A3's precision was 0.750 against A0's 1.000, so A3 does not qualify; A4 is the smaller of the two that do (median 19,083 tokens against 32,539 for A5 and 11,500 for A0). ✅ `evals/results/2026-12-07-condenser-ablation.md`. | The rule was fixed before any run, so it is followed. **The evidence is weak and the report says so:** 4 real sessions from one repo and one person, not the 16 registered; holdout is 2 sessions run once, so 0.583 against 0.750 is a difference of a few memories; the synthetic gate failed twice and was set aside by the 2026-12-07 amendment; both judges are Claude models (they gave the same `useful` label to 105 of 107 memories). The cost is about 1.7 times the tokens per run (dev mean reported cost $0.387 against $0.226). Decided by the agent session; the owner has not read it and may set the three keys back in `config.toml` or reverse the default. |
| 25 | 2026-12-08: when a pass asks whether the daemon is paused | **Before every run, not once per pass.** | A pass can hold several batches and each run may take minutes. Asked once, a pause given during the first run did not stop the second from starting, so "nothing new starts" was not true. ✅ `run_pass` in `crates/harness-cli/src/daemon/pass.rs`, test `a_pause_during_a_run_stops_the_next_one_from_starting` (it fails with the old order: 2 runs where 1 is expected). A run already going still finishes. |
| 26 | 2026-12-08: a large transcript in which the condenser finds under three prompts | **Dropped as before, with a line in the daemon's log** naming the session, the bytes read and the prompts found. | The size tripwire is carried by a run's record, and such a session never reaches a run. A changed transcript format would make every session look like this one, and the daemon would have dropped them all without a word. The line uses the same rule as the tripwire (`tripwire` in `crates/harness-cli/src/daemon/pass.rs`). It was in the log only at first. Since later the same day the drop also writes the time to `~/.harness/state/format-doubt`, and `harness status` (so the menu-bar app too) shows a warning of its own for a day after it ("a large transcript held too few readable prompts; run `harness doctor`"), and `harness doctor` fails its `runs` check for the same day, so the command the warning names agrees with it: a line in a log nobody opens is not a warning. The rule was also widened after review to any part of 100,000 bytes or more with no prompt at all. Narrowed again the same day (round 98): such a part warns only if no tool result was read from it either. Tool results arrive in the same kind of entry as prompts, so one that was read is taken as a sign the user's side is still understood (a sign, not proof: a change to prompt blocks alone, with tool results still read and a normal amount of condensed text, now goes unwarned; accepted, as the other choice is a false alarm on every long stretch of unattended work), and an agent left to work alone for a long stretch types no prompt. ✅ The warning had fired on this repository's own session for that reason (436,466 bytes, 0 prompts, `~/.harness/logs/daemon.log` on the owner's laptop). The size-ratio half was left as it is: ✅ the 21 runs of 100,000 bytes or more in that laptop's run log condensed to between 0.18% and 4.1% of their size (median 1.1%), and the tripwire asks for under 0.05% (`TRIPWIRE_RATIO`, `crates/harness-cli/src/daemon/pass.rs:53`). One laptop and one user's sessions, so the margin elsewhere is ❓. |
| 27 | 2026-12-08: a secret that a session printed (a key in a tool's output or typed in a prompt) | **Each line of the condensed transcript that the secret scanner flags is replaced by "[line removed: it looked like a ...]" before the engine sees it** (`secrets::redact` in `harness-core`, applied in `run_batch`, where the session files are written, so the daemon's passes and `harness engine-run` both go through it: `crates/harness-cli/src/daemon/fast_lane.rs`). A private-key block is removed down to its END line. The engine's reply lines are passed through the same function before they reach the run log and `harness status`, a stored signal is checked again each time it is read, and a pull request whose title or body is flagged is refused. **Limits, known and left:** the scanner reads one line at a time, so a secret split across two lines is not seen; a secret of a kind it has no pattern for is not seen. What the engine writes to stderr was a third limit until round 104: it now goes to a file in the run's work folder and reaches the log through the same function when the run ends (`crates/harness-cli/src/adapters/engine.rs:407`), in both lanes. The file is opened and then unlinked before the engine starts, so the engine's file tools cannot read or rewrite it, and at most 64 KB of it is read. It is a snapshot: a helper process that outlives the engine and writes later is not logged, and a failed read or append is silent. | The server already refuses to store a memory that holds a secret, but nothing kept one out of the engine's input, so a key printed in any session went into a prompt (rule 1's "never in LLM prompts"). Found when the author printed a key in a session of their own. Whole lines, because the scanner works by line and names no span; the cost is the rest of that line. Not an ablation question (rule 19): it changes what may leave the session, not what the engine is best given. The signal records are not changed here: ✅ a signal whose fingerprint or example looks like a secret is dropped when it is detected, before anything is written (`crates/harness-core/src/signals.rs:211`), so the nightly step's engine never sees one. ✅ Measured 2026-12-08 on the 60 newest sessions of one laptop, condensed with the default settings: 10 of 29,967 lines were flagged, all in one session, all URLs carrying a password (counts only were printed; a throwaway test, not committed). |
| 28 | 2026-12-08: a session that ends with a transcript path that is not a file at that moment (❓ taken to be runs without session persistence; the program that starts them was not traced) | **The hook does not queue it** (`crates/harness-cli/src/commands/hook.rs:109`). | Queued, it waited out the ten-minute debounce only to be dropped with "transcript gone", and it showed as a waiting session in `harness status` and the panel meanwhile. ✅ The daemon's log on the owner's laptop held 53 such lines, 47 of them on 2026-12-07 and 2026-12-08. A session whose transcript is deleted after it was queued is still dropped by the daemon as before. A transcript first written after its only hook call would be missed; ✅ Claude Code calls the `Stop` hook after every turn (both `Stop` and `SessionEnd` are installed, `~/.claude/settings.json`), so a real session is offered again on its next turn. |

## 10. Verified locally on 2026-12-02

Claude Code 2.1.333 (`~/.local/bin/claude --version`). Probes used one-word synthetic prompts on the `haiku` model from an empty scratch folder. No transcript content was read: the transcript scan printed field names and counts only.

| Probe | What was run | Result |
|---|---|---|
| Help | `claude --help` | Lists `--tools`, `--allowedTools`, `--mcp-config`, `--strict-mcp-config`, `--no-session-persistence`, `--permission-prompts <host\|none>`, `--output-format json`, `--model`, `--restricted`. Does **not** list `--max-turns`. |
| P1 | `-p` with `--tools "Read"`, `--max-turns 2`, `--output-format json`, and probe hooks on `Stop` and `SessionEnd` | Exit 0. Stdout is a JSON array ending in a `result` record with `is_error`, `subtype`, `num_turns`, `total_cost_usd`, `duration_ms`, `result`. Hook stdin keys: `Stop` has `session_id`, `transcript_path`, `cwd`, `hook_event_name`, `stop_hook_active` and others; `SessionEnd` has `session_id`, `transcript_path`, `cwd`, `hook_event_name`, `reason`. The transcript exists and is named `<session_id>.jsonl`. |
| P2 | P1 plus `--no-session-persistence`, reading a file in the cwd | The read works. Both hooks still fire; `transcript_path` is set but the file does not exist. |
| P3 | Read a file outside the cwd | Denied (`permission_denials: ["Read"]`). |
| P4 | `--max-turns 1` on a task needing a tool call | Exit 1, `is_error: true`, `subtype: "error_max_turns"`. |
| P5 | Harness MCP config, no `--allowedTools` | Server connected; `memory_search` denied. |
| P6 | P5 plus `--allowedTools`, key via `${HARNESS_API_KEY}` | `memory_search` on `_team` returned a result. |
| P7 | P6 plus `--restricted` | Same result. Loaded plugins 15 → 5, skills 121 → 20. Hooks given by `--settings` still run. |
| Transcripts | Field names and entry types across the 40 most recent files under `~/.claude/projects/` | File name equals the one `sessionId` inside (40 of 40). Entry types read by the condenser exist with the fields in §4. `tool_result.is_error` is `true`, `false` or absent. `tool_result.content` is a string or a list. 2,118 of 8,328 thinking blocks have text; their median length is 207 characters. `queue-operation` has `enqueue`, `dequeue` and `remove`. |

## 11. Not verified

| Claim | Why not | Where it gets checked |
|---|---|---|
| `--max-turns` stays supported | It works on 2.1.333 but is absent from `--help` | Engine-runner test asserts the flag is passed; acceptance B3 runs it for real. If a later version rejects it, the 15-minute kill is the remaining bound. |
| `claude` can use the subscription login when started by launchd | Updated 2026-12-02: the first launchd runs failed, but not at the login. They were blocked with HTTP 403 before reaching the API, because launchd gave the daemon no proxy (decision 19). ✅ Settled 2026-12-08: the run log on the laptop holds 16 runs, of which 15 are not marked as errors (the one error is from 2026-12-01). The last, at 2026-12-08 07:48 UTC, was started by the daemon under launchd with nobody running it by hand, with the proxy recorded in `config.toml`, and `harness status` shows it as ok. Before that: ❓ A launchd run that succeeds through the recorded proxy has not been recorded here yet. | Acceptance B5, after re-running `harness setup` from a shell that has the proxy set |
| ~~The server stored P6's call with `source = engine`~~ | Settled 2026-12-08 on the shared server: its access log, counted by kind and source, holds 38 searches, 1 get and 25 writes with `source = engine` (beside 98, 50 and 26 from agents). Counts only; no row was read. Whether P6's own call is one of the 38 cannot be told, but engine searches are recorded as the engine's | Done |
| `Stop` and `SessionEnd` hook timing budgets | Read from docs, not measured | Hook test asserts the handler finishes well inside 1 s |
| The engine reports `memory unavailable` when a tool call fails mid-run | It depends on the model following the prompt | The ablation's failure count; a run that wrongly reports `nothing to file` loses that slice of the session |
| Codex facts in the 2026-09-30 draft | Out of v1 scope | The Codex follow-up spec |

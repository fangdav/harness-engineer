# 02 — Laptop app + fast lane

**Status:** Draft. Decisions are recorded; the open questions in §9 need a brainstorming pass before this becomes implementation-ready. · **Date:** 2026-09-30 · **Depends on:** 01 · **Architecture:** `../00-architecture/spec.md`

Claims are marked ✅ (verified in-session), 📄 (cited by research) or ❓ (unverified), per rule 6.

## 1. Goal

**Minutes after a coding session ends, its durable lessons are filed as shared memories automatically**, without the transcript ever leaving the laptop (rule 18). Teammates' next sessions see them in search and in the wake-up block.

### Success criteria (draft)

- A session ending in an opted-in repo is processed within about 15 minutes (the 10-minute debounce plus the run).
- The engine searches before writing, so duplicates stay rare. The rate is measured by the ablation's duplicate metric.
- No engine run triggers another engine run (loop guard).
- With the daemon stopped or the server down, agent sessions are unaffected. The queue survives and drains later.
- `harness status` shows the queue, runs today and the cost each run reported.

## 2. Components

| Component | Where | Does |
|---|---|---|
| `harness hook end` | Claude `Stop` + `SessionEnd`; Codex `Stop` | Appends `{session_id, agent, transcript_path, cwd, enqueued_at}` to `~/.harness/queue/<session_id>.json` and exits immediately. A no-op when `HARNESS_ENGINE=1` or when the repo has no `.harness/config.toml`. |
| `harness daemon` | LaunchAgent (`KeepAlive`, `WatchPaths` on the queue dir) 📄 | Debounces, batches, condenses, runs the engine, applies the cost controls |
| Condenser | `harness-core` (pure) | Raw JSONL becomes condensed text (§4) |
| Engine runner | `harness-cli` `adapters/engine` | Spawns `claude -p` with the isolation recipe (§5) |
| `harness status` / `pause` / `resume` | CLI | Visibility and an off switch |

Why the hooks only queue: ✅ Claude Code `SessionEnd` hooks share a 1.5 s budget (code.claude.com/docs/en/hooks), and 📄 Codex's `SessionEnd` defaults to 1 s and fires late (on close, archive or 30 minutes idle). That makes `Stop` the more reliable Codex trigger.

## 3. Queue semantics

- **At-least-once.** A queue file is deleted only after the engine exits 0. Failures stay queued with exponential backoff.
- **Debounce.** Wait 10 minutes after the last enqueue for a session before processing it, so a quickly resumed session is handled once.
- **Resumed sessions.** Claude appends to the same JSONL on resume, so `~/.harness/state/<session_id>` records the byte offset already processed. Only the new part is condensed.
- **Batching.** Sessions queued for the same repo in one run are condensed together into one engine run.
- **Duplicates.** Name uniqueness on the server plus the engine's search-before-write prompt, with no queue-side dedupe.

## 4. Condenser

- A **pure function** in `harness-core` (rules 10, 19), configured by category flags: `queue`, `thinking: off | N | full`, `ok_output: off | N | full`.
- **Tolerant.** It reads only the fields it needs (`type`, `message.content`, `is_error`, …) and **ignores unknown fields and entry types**. ✅ Claude Code documents its transcript format as internal and changing between versions (code.claude.com/docs/en/sessions).
- **Base format.** One line per event: `[you]`, `[claude]`, `[tool] <name> <args ≤200 chars> → ok | ERROR: <≤300 chars>`.
- **Tripwire.** If the condensed-to-raw size ratio falls far below its usual range (✅ a median of 2.3% on 30 real sessions), the daemon logs it and `harness doctor` warns that the format probably changed.
- **Defaults are set by the ablation** in [`condenser-ablation.md`](condenser-ablation.md): 8 arms varying queue operations, thinking and successful tool output, sized on real data ✅.
- **Codex transcripts** (`~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`, ✅ 786 on this machine) use a different schema and need their own condenser module (❓ schema to be studied). 📄 Codex hook input can carry a null `transcript_path`, in which case the daemon finds the rollout file by session id.
- Condensed files go to `~/.harness/work/` with mode 0600 and are **deleted after the run**.

✅ Why condense at all. Across 30 recent `prediction-market` sessions, the raw median transcript is about 700k tokens, far over a context window. The condensed median is about 27k tokens (p90 117k, max 202k).

## 5. Engine recipe

```
cd ~/.harness/engine-work/                       # neutral empty folder, never the repo
HARNESS_ENGINE=1 claude -p "<fast-lane prompt + condensed file path + project slug>" \
  --model sonnet --tools "Read" \
  --mcp-config <harness-only config, header X-Harness-Source: engine> --strict-mcp-config \
  --no-session-persistence --permission-prompts none --max-turns 30 --output-format json
```

Every flag exists in the CLI reference ✅ (code.claude.com/docs/en/cli-reference). Why each one:

| Flag / choice | Protects against |
|---|---|
| Neutral folder | ✅ Without `--bare`, `-p` "runs the hooks in a project's `.claude/settings.json` and connects the servers in its `.mcp.json`, even in a folder you've never trusted" (headless docs) |
| `--tools "Read"` | Prompt injection from untrusted transcript text; nothing dangerous is available. Note that `--allowedTools` only auto-approves; `--tools` restricts what exists |
| `--strict-mcp-config` | The engine calling the user's other MCP servers |
| `HARNESS_ENGINE=1` + `--no-session-persistence` | The engine's own run re-queuing itself (an infinite loop) |
| `--permission-prompts none` | An unattended run hanging on a prompt |
| `--max-turns` | Runaway loops |
| `--output-format json` | Gives the daemon a record: what was filed, turns, reported cost |
| `--model sonnet` | Extraction is a well-scoped task, so it spends less of the subscription allowance |

- **Auth.** The user's **subscription** (OAuth) in v1. API-key mode (`--bare` + `ANTHROPIC_API_KEY`, which unlocks `--max-budget-usd`) is added when a teammate without a subscription needs it.
- **Engine for Codex sessions.** Claude reads condensed Codex transcripts too, so there is one prompt and one eval set.

## 6. Cost controls (defaults, all configurable in `~/.config/harness/config.toml`)

| Control | Default |
|---|---|
| Opt-in | Only repos with `.harness/config.toml` |
| Skip trivial sessions | Fewer than 3 real user prompts |
| Debounce / batching | 10 min; batch per repo |
| Daily cap | 20 engine runs |
| Rate limit hit | Back off and keep the queue |
| Off switch | `harness pause` / `harness resume` |

✅ Expected load: 19 `prediction-market` sessions in the last 7 days, so roughly 3–6 Sonnet runs a day at a condensed median of about 27k tokens.

## 7. Environment

- **launchd does not load shell profiles.** The daemon reads `~/.config/harness/credentials` directly.
- It resolves absolute paths to `claude` (and, for 03, `gh`) at `harness setup` time and stores them in `config.toml`.
- `harness doctor` checks **the daemon's** environment, not the terminal's.

## 8. Testing

Per `.agent/rules/testing.md`:

- Condenser unit tests on synthetic JSONL, including unknown fields and types, every flag, offsets and the tripwire.
- Queue integration tests in a temp dir.
- Engine runner tested against a **fake `claude`** on `PATH` that emits canned JSON.
- The condenser ablation (rule 19), with a synthetic planted-lesson set plus judged real sessions (local only).
- Evals for fact extraction and supersede decisions (`agent-evals.md`).

## 9. Open questions

1. **Engine prompt location.** Embedded in the binary only, or overridable per repo (e.g. `.harness/prompts/fast-lane.md`) so it's reviewable and, later, improvable by the slow lane?
2. **The Codex condenser.** The rollout schema, and whether Codex sessions are v1 or come in a follow-up.
3. **Which Claude hook to trust for "session ended".** `Stop` fires after every turn, `SessionEnd` fires once but with little time. Likely both enqueue, and the debounce collapses them.
4. **Fast-lane memory visibility.** Engine-filed memories go straight to `project` visibility (the decision so far, so teammates see them at once). Should they carry a "filed by engine" marker in the wake-up block?
5. **Linux (systemd user service)** support timing.

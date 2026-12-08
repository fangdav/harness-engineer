# 00 — Architecture

**Status:** Draft, for user review · **Date:** 2026-09-30 · **Scope:** the whole system. Sub-project specs (01–05) hold the details.

Claims are marked ✅ (verified in-session against a primary source or local data), 📄 (cited by research, see `docs/research/2026-09-30-harness-engineer-forms.md`) or ❓ (unverified), per rule 6.

## 1. What we're building

**harness-engineer** gives a repo's coding agents (Claude Code and Codex first) **shared long-term memory and search**. It also **keeps improving their harness**: the instructions, skills, memory and context they work inside. It learns by observing their sessions.

It has two lanes:

- **Fast lane.** Minutes after a session ends, lessons are filed as shared memories that every teammate's next session can use.
- **Slow lane.** Nightly, patterns across many sessions and people become pull requests that move knowledge to where it belongs, such as a skill, a rules file or an `AGENTS.md` rule, or remove what isn't earning its keep. The agent merges the low-risk kinds the user opted in; the rest wait for review.

**Why it's worth building.** 📄 No surveyed product closes this loop across agents, from implicit session signals to reviewed harness changes (research §0, §4). The nearest are Devin (skill PRs, Devin-only), Cursor Bugbot (learning rules, review-only), Letta Code (self-editing, Letta-only) and Stash (a skill optimizer not yet wired to its session data).

## 2. Glossary

| Term | Meaning |
|---|---|
| **Harness** | Everything around the model: instructions (`AGENTS.md`, rules), skills, memory, hooks, what is loaded when |
| **Memory** | One durable fact with `name`, `description`, `type` and a markdown `body`, stored on the server |
| **Wake-up block** | The size-capped list of memories injected at the start of each session |
| **Engine** | A headless Claude Code run (`claude -p`) that the laptop app starts to analyse sessions |
| **Condenser** | Pure Rust code that shrinks a raw transcript to what the engine needs |
| **Signal** | Evidence of friction or success in a session: a correction, revert, repeated failure, re-discovered fact, tests going from fail to pass, turns to finish |
| **Signal summary** | A small, redacted, structured record of a signal. It is what may be shared, never the transcript; in v1 it stays on the laptop and nothing uploads it (flow 5 below). |
| **Context-cost ladder** | Where a piece of knowledge lives, ordered by how much it costs every session (§6) |
| **Tier 1 / Tier 2** | Tier 1: memories on the server, changed automatically. Tier 2: harness files in the repo, changed only by PR (the agent merges opted-in low-risk kinds, 03 §2). |

## 3. System overview

```
┌──────────────────────────── Each teammate's Mac ─────────────────────────────┐
│  Claude Code / Codex session                                                 │
│   ├─ SessionStart hook ─► `harness hook session-start` ── GET /v1/wakeup ────┼──┐
│   ├─ MCP tools (search/get/write/update/archive) ──────── POST /mcp ─────────┼──┤
│   └─ Stop/SessionEnd hook ─► `harness hook end` ─► ~/.harness/queue/  (02)   │  │
│                                                          │                   │  │
│  `harness daemon` (LaunchAgent)                           ▼                   │  │
│   ├─ condense transcript (Rust, local) ─► ~/.harness/work/                   │  │
│   ├─ FAST LANE: engine = `claude -p` (isolated, subscription) ─ MCP ─────────┼──┤
│   └─ SLOW LANE (03): nightly engine ─► signals kept on the laptop; PR ─► GitHub │
│                                                                              │  │
│  raw transcripts never leave this box (rule 18)                              │  │
└──────────────────────────────────────────────────────────────────────────────┘  │
                                                                                  ▼
                   ┌──────────── harness-server (Rust, AWS EC2) ─────────────┐
                   │ key check → Scope → memory rules → hybrid search        │──► Voyage
                   │ /mcp (5 tools) · /v1 REST · wake-up · access log        │   (embeddings only)
                   │ NO LLM calls · NO transcripts                           │
                   └──────────────────────────┬──────────────────────────────┘
                                              ▼
                          Postgres + pgvector (Supabase Cloud Pro by default)
```

## 4. Components and responsibilities

| Component | Crate / home | Responsibilities | Spec |
|---|---|---|---|
| `harness-core` | library crate | Shared types; pure logic (secret scanner, `[[link]]` parser, RRF merge, wake-up packer, config merging, transcript condenser); no I/O | 01, 02 |
| `harness-server` | binary on one AWS EC2 machine | The 9 server jobs: key check, `Scope`, memory rules, hybrid search, wake-up block, MCP, access log, embeddings backfill, admin subcommands | 01 |
| `harness` CLI | binary on laptops | `setup`, `init`, `doctor`, `search`, `get`, `import`, `hook session-start` (01); `hook end`, `daemon`, `status`, `pause`, `resume` (02) | 01, 02 |
| `harness daemon` | the same binary, run as a LaunchAgent | Queue, debounce, condenser, engine runs, cost controls; nightly slow lane (03) | 02, 03 |
| Engine | a `claude -p` subprocess | Reads the condensed session, calls the MCP tools, files and supersedes memories; slow lane: proposes PRs | 02, 03 |
| Postgres + pgvector | Supabase Cloud Pro (swappable) | Storage, full-text search, vector search, constraints | 01 |

## 5. Data flows

1. **Session start.** The hook finds `.harness/config.toml` by walking up from `cwd` (so worktrees work automatically), calls `GET /v1/wakeup` with a 3 s timeout, and injects the block as `additionalContext`.
2. **During a session.** The agent calls the MCP tools. The server applies `Scope`, the memory rules and the access log.
3. **Session end (02).** A shim hook appends `{session_id, transcript_path, cwd, agent}` to the local queue and exits at once. ✅ Claude Code `SessionEnd` hooks share a 1.5 s budget (code.claude.com/docs/en/hooks), so hooks only queue work.
4. **Fast lane (02).** After a 10-minute debounce, the daemon condenses the new part of the transcript and runs the isolated engine. The engine searches before it writes, then files or supersedes memories through MCP with `X-Harness-Source: engine`.
5. **Slow lane (03).** Nightly, the daemon runs the engine over the signals of recent sessions. In v1 those signal records stay on the laptop (03 spec); uploading summaries so that a run can use the whole team's is not built. It proposes ladder moves as PRs, checking open and closed `harness` PRs first.

## 6. Memory tiers and the context-cost ladder

| Rung | Where | Cost per session | Changed by |
|---|---|---|---|
| 1 Memory | Server | Zero until fetched | Fast lane, agents, humans (automatic) |
| 2 Wake-up block | Server, ranked | Small, capped | Automatic (ranking) |
| 3 Skill | `.agents/skills/*/SKILL.md` | Its one-line description | **PR** (v1) |
| 4 Path-scoped rule | `.agent/rules/*.md` | Zero unless touching matching files | **PR** (v1) |
| 5 AGENTS.md rule | repo root | Paid every session by every agent | **PR** (v1), including removals |
| 6 Hook / permission | `.claude/settings.json` etc. | Zero context; enforced | Deferred past v1 |

In v1 the agent merges a rung 3–5 PR itself when its change kind is opted in and its skill passes its evals (03 §2). Otherwise a person merges it.

Why a ladder: 📄 research found always-loaded context files add over 20% cost without generally raising success, while targeted, eval-driven changes do help (research §0 item 7). ✅ About 31% of a raw transcript on this machine is the harness itself being re-logged every session (instructions, hook output, memory, skills), which gives a direct measurement of what rung 5 costs.

## 7. Trust boundaries and secrets

| Boundary | Rule / decision |
|---|---|
| Transcripts ↔ anything off-laptop | **Rule 18**: only memories and signal summaries leave |
| Server ↔ LLMs | **Documented decision**: the server makes no LLM calls; it holds only `DATABASE_URL` and `VOYAGE_API_KEY` |
| Engine ↔ its inputs | Transcripts are untrusted text. The engine runs under the isolation recipe (`.agent/rules/architecture.md`): neutral folder, `--tools "Read"`, `--strict-mcp-config`, `HARNESS_ENGINE=1`, `--no-session-persistence`, `--permission-prompts none`. ✅ Every one of these flags exists in the CLI reference (code.claude.com/docs/en/cli-reference). |
| Anything → memory store | The server's secret scanner rejects writes that look like credentials. This covers agents and the engine alike. |
| Database ↔ internet | A private `harness` schema; RLS on with no policies; only the server connects |
| Eval runner ↔ server | The evals are meant to run in their own container on the AWS machine with their own Claude login, never reading the server's `deploy/.env` (not built as of 2026-12-08: the runs of record were on the owner's laptop, see `.agent/rules/agent-evals.md`), so `harness-server` still makes no LLM calls and holds no Anthropic key |
| Agent merges ↔ repo | Only the daemon merges, with `gh pr merge --auto`, never `--admin`. ✅ `--auto` merges "only after necessary requirements are met" (`gh pr merge --help`, gh 2.82.0), so a repo whose branch protection requires a review keeps the PR waiting for one |

## 8. Decision log

| Date | Decision | Chosen | Rejected (why) |
|---|---|---|---|
| 09-29 | Language | **Rust** (the user wants to learn it) | TypeScript (simpler, but no learning goal), Go (the pragmatic best fit, same) |
| 09-29 | Store kind | **Postgres + pgvector** | Graph DB (graph is small and one-hop: 📄 852/877 memories link, median 2 per memory; ✅ MemPalace keeps its knowledge graph in SQLite tables), MongoDB (✅ search needs a separate `mongot` process when self-hosted; asynchronous index), GraphQL layer (agents speak MCP) |
| 09-29 | Embeddings | **Voyage** (`voyage-4`, 1024 dimensions ✅) | OpenAI |
| 09-29 | Scoreboard | **Implicit trace signals** + access log | Explicit ratings (sparse), replay suite (expensive), approval only |
| 09-29 | Cadence | **Fast + slow lanes** | Live partner, per-session only, sweeps only |
| 09-30 | Form | **Hybrid: laptop app (S1/S2) + thin server (C)** | S3 server-side fast lane and transcript upload (privacy, and the server would need an LLM key); S4 GitHub App (later); S5 Managed Agents (vendor-bound) |
| 09-30 | Shared store | **C: thin Rust server** | B, clients talking to Supabase directly (rules split across SQL and clients; ✅ community-only Rust clients; Voyage key on every laptop); A, git (kept as a fallback) |
| 09-30 | DB host | **Supabase Cloud Pro** | Free tier (✅ paused after 1 week of inactivity), self-hosted Supabase (a dozen unused services); self-hosted Postgres stays a config-only swap |
| 09-30 | Engine | **Claude for both Claude and Codex transcripts**, isolation recipe | Per-agent engines (two prompts, two eval sets) |
| 09-30 | Engine auth | **User's subscription (v1)** | API key + `--bare` (a later addition) |
| 09-30 | Engine input | **Condensed transcript** (✅ raw median ~700k tokens, condensed ~27k) | Engine reads the raw file itself (overflows context) |
| 09-30 | Condenser contents | **Decided by ablation** (rule 19) | Assumption |
| 09-30 | Slow-lane levers (v1) | **Rungs 3–5, including removals** | Hooks and permissions (deferred) |
| 09-30 | Platform | **macOS first** (LaunchAgent) | Linux systemd (later) |
| 09-30 | Spec location | **`docs/plans/NN-feature/spec.md`** | `docs/superpowers/specs/` |
| 10-20 | Server host | **One AWS EC2 machine** running the server and Caddy (HTTPS) under Docker Compose; the database stays on Supabase Cloud Pro. This reopens Fly.io, which the 09-30 design named as the host without a logged reason (rule 8). | Fly.io (one more account and tool; the user already runs AWS machines and wants one server to manage), Postgres on the same machine (backups, upgrades and disk become the user's job, for the same loss window of up to a day as ✅ Supabase Pro's "Daily backups stored for 7 days", supabase.com/pricing), RDS (a second instance) |
| 10-21 | Harness merges | **The agent merges opted-in, low-risk change kinds itself** once their skills pass evals; 05's after-merge checks move into v1 and can take a kind off the list. The user chose this. It reopens two points (rule 8): rungs 3–5 changing only by reviewed PR (§6), and 05 starting only after 03 has run for a while. | Every change waits for a person; auto-merge earned only from a live track record (05's original plan) |
| 10-21 | Slow-lane build order | **Skills and evals first.** The slow-lane agent's skills are written first and must pass their evals on the AWS machine before any 03 product code, so the agent that merges has proven skills before anything is built on them (the user's request). | Writing the engine code first and evaluating afterwards |

## 9. Open questions (cross-cutting)

1. **Proposed product principles** (`.agent/rules/architecture.md`), still open for negotiation (rule 7).
2. **Managed Agents Dreams.** ✅ It exists as a research preview. Worth a comparison against our slow lane once 03 exists.
3. **Linux support** for teammates (systemd user service).
4. **Productization (S4)**: a GitHub App, API-key engine auth, multi-tenant server. Out of scope until the hybrid proves itself.

# Harness Engineer: forms, formats and prior art

**Research date:** 2026-09-30 · **Status:** research input for design decisions, not a spec.

**How claims are marked (rule 6):**
- ✅ = verified in-session against the primary source or local disk (path or line given).
- 📄 = cited from a primary source by a research agent and not re-checked (URL given).
- ❓ = unverified.

Method: three parallel research tracks (prior art, deployment form factors, agent integration surfaces), then spot-checks of every claim a recommendation below depends on.

---

## 0. Bottom line

1. **Nobody closes the full loop yet.** 📄 No product turns implicit signals from coding sessions into reviewed, cross-agent harness changes. The nearest are:
   - Devin: skill PRs, but only for Devin [devs].
   - Cursor Bugbot: rules that learn from reactions, but only for its own reviews [bugbot].
   - Letta Code: rewrites its own prompt, only for Letta [lcb].
   - claude-reflect: CLAUDE.md edits, but Claude-only and triggered by hand [refl].
   - Stash: a GEPA skill pipeline that isn't connected to its session data yet [stashrm].
2. **Hooks can only enqueue work, not do it.**
   - ✅ Claude Code `SessionEnd` hooks share a 1.5 s budget, raisable to 60 s (`code.claude.com/docs/en/hooks` lines 424, 3349–3360).
   - 📄 Codex `SessionEnd` defaults to 1 s (max 3 s) and runs synchronously [cx-hooks].
   - So every form needs a separate worker (daemon, server or CI) for the fast and slow lanes.
3. **Session transcripts live on the developer's laptop, in unstable formats.**
   - ✅ Claude Code calls its JSONL format "internal … changes between versions" (`docs/en/sessions` line 234).
   - 📄 It deletes transcripts after 30 days by default [cc-settings].
   - Anything that runs off-laptop (CI, GitHub App, cloud agents) sees sessions only if something on the laptop uploads them.
4. **Codex gates every hook behind a hash-based trust review.**
   - ✅ A hook runs only when its status is `Managed`/`Trusted` or trust is bypassed (`openai/codex` `codex-rs/hooks/src/engine/discovery.rs:678-720`).
   - A product that keeps rewriting hook definitions stalls on approval prompts. Ship **one stable shim hook** whose behavior is driven by data.
5. **The Claude Code hook format is becoming the shared format.**
   - 📄 Codex copies its input/output schema, and Cursor, Copilot CLI and Devin CLI read `.claude/settings*.json` directly [cursor-3p][cop-hooks][dv-cli-hooks].
   - One Claude-style adapter reaches roughly five agents.
6. **Markdown in files agents already read is the most portable output.**
   - 📄 AGENTS.md is read by Codex, Cursor, Copilot, Gemini (via config) and others [agentsmd].
   - ✅ Claude Code reads it "instead of or alongside" CLAUDE.md (`docs/en/memory` lines 11, 61).
   - Your "produce an md" instinct matches the evidence.
7. **Adding context is not free.**
   - 📄 One study found context files add over 20% cost without generally raising success [evalag].
   - 📄 Another found random rules help about as much as curated ones [guard].
   - 📄 Tuning driven by evals *does* help [arize][gepa][casd].
   - So harness PRs need evidence of effect, and the slow lane must **delete** as well as add.
8. **Anthropic now ships part of the slow lane as a service.** ✅ Managed Agents **Dreams** (research preview) takes a memory store plus 1–100 session transcripts, produces a deduplicated store with stale entries replaced, and never modifies its input (`platform.claude.com/docs/en/managed-agents/dreams`). It is both a possible engine and a competitor.

---

## 1. The design space: six independent axes

Every "style" of this product is one choice on each axis. Seeing them separately stops us conflating, say, "desktop app" (a way to *run* it) with "markdown" (a way to *store and deliver*).

| Axis | Options |
|---|---|
| **A. Capture**: how it observes sessions | Thin hooks forwarding `session_id` + `transcript_path` · transcript file-watcher · Codex OpenTelemetry export 📄 [cx-config] · Claude Agent SDK session APIs 📄 [cc-sdk-sessions] · explicit MCP calls by the agent · PR and review signals |
| **B. Compute**: where the engineer runs | Inside the agent (hooks) · local daemon · desktop/menubar app · GitHub Actions · GitHub App with hosted workers · self-hosted worker · managed cloud agents (Claude routines, Managed Agents, Codex cloud, Cursor) |
| **C. Store**: where memory lives | Markdown in the repo (git) · local files or SQLite · remote Postgres/pgvector · vendor store (Managed Agents memory stores) |
| **D. Deliver**: how agents receive it | Instruction files (AGENTS.md, CLAUDE.md, rules, skills) · SessionStart `additionalContext` · MCP pull (agent calls a tool) · `mcp_tool` hooks · Claude Code `autoMemoryDirectory` 📄 [cc-memory] |
| **E. Change control**: how harness edits land | Direct write · commit · pull request · markdown report or digest for a human · approval queue |
| **F. Distribution**: how people install it | curl or brew binary · Claude Code + Codex plugins/marketplaces · GitHub App install · notarized `.dmg` · `harness deploy` committing a workflow |

---

## 2. Hard constraints that shape every option

| Constraint | Source | Implication |
|---|---|---|
| Claude Code `SessionEnd` budget is 1.5 s shared (≤ 60 s if raised); `Stop`/`PreCompact` default to 600 s and can block | ✅ hooks docs l.424, l.3349 | Queue work in `SessionEnd`; never run the fast lane inside it |
| Codex `SessionEnd` defaults to 1 s (max 3 s), is synchronous, and fires on close, archive or 30 min idle | 📄 [cx-hooks] | Same, and it fires late, so `Stop` is the better Codex trigger |
| Codex hooks need hash-trust review; only `command` and `mcp_tool` handlers run | ✅ `discovery.rs:640-650,678-720` | One stable shim hook; whether editing the *script* a hook calls (not the hook entry) triggers re-review is ❓ |
| Claude Code transcripts: `~/.claude/projects/<slug>/<id>.jsonl`, internal format, 30-day cleanup | ✅ format (sessions l.234); 📄 cleanup [cc-settings]; ✅ on disk: 96 project dirs, 157 `prediction-market` sessions | Capture promptly, version the parser, and prefer SDK/export interfaces where possible |
| Codex transcripts: `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`; path only in source; format "isn't a stable interface" | ✅ on disk: 786 rollouts, **none** `.zst`; 📄 source says `.zst` after 7 days plus an in-progress SQLite migration [cx-src] | Expect format churn; Codex's OTel export is the more stable observation path |
| Injected context caps: Claude Code 10k characters; Codex ≈2.5k tokens | 📄 [cc-hooks][cx-hooks] | The wake-up block needs a hard budget (as designed) |
| Always-loaded caps: Claude `MEMORY.md` 200 lines / 25 KB; Codex AGENTS.md chain 32 KiB | 📄 [cc-memory][cx-agents] | The slow lane must prune and move content into path-scoped rules or skills |
| `claude -p` without `--bare` runs the repo's hooks and MCP servers with no trust prompt; `--bare` needs an API key, not OAuth | 📄 [cc-headless] | Engineer runs against *other* repos must use `--bare` or a sandbox |
| Third parties may not offer claude.ai login without approval | 📄 [cc-agent-sdk] | A product for others uses API keys; subscription auth is fine only for your own use |
| GitHub `GITHUB_TOKEN` PRs don't trigger CI; new personal repos block Actions from creating PRs by default | 📄 [gh-token][gh-actions-settings] | A slow lane in CI wants a GitHub App token (hybrid pattern) |
| Apple notarization requires the $99/yr Developer Program | 📄 [tauri-sign] | A downloadable Mac app carries that cost; a brew-installed daemon avoids it (whether it fully skips Gatekeeper is ❓) |

---

## 3. Form factors compared

Condensed from the deployment track. Build complexity is qualitative, with no time estimates (rule 15).

| Form | Install | Compute | Sees local sessions? | Natural output | Team sharing | Rust fit | Build |
|---|---|---|---|---|---|---|---|
| **Hooks only / plugin** | `/plugin install` | Agent process | Yes (paths) | md, POST | Via marketplace | `bin/` in plugin | Low |
| **Headless daemon** (LaunchAgent/systemd) | brew + plist | Laptop | **Yes** | md, DB, PR | Via git or server | **Best** (`notify`, `tokio`) | Low |
| **Menubar app** (Tauri 2) | Notarized `.dmg` | Laptop | **Yes** | md, DB, PR + UI | Via git or server | Native (Tauri is Rust) | High |
| **Local stdio MCP** | Config entry | Laptop | No (pull only) | Query and writes | No | `rmcp` | Low |
| **Remote MCP server** | Config entry | Server | No | Query and writes | **Yes** | `rmcp` + axum | Low–Med |
| **GitHub Actions** | Workflow + secret | GH runners | No | PR, commit | Via repo | Step binary | Low |
| **Hybrid App + Actions** | App + workflow | Runners + thin server | No | Bot PR (triggers CI) | Native | octocrab | Med |
| **GitHub App + workers** | Click-install | Your servers | No | Bot PR | Native | octocrab | High |
| **Self-hosted worker** | Deploy container | Fly/VM | No | PR, DB | Via server | Good | Med |
| **Managed cloud agents** | Web/API | Vendor | No | Branch/PR | Per account (routines) or API | REST only | Low |
| **Git-only** | Clone | Laptop | Via hooks | md | git | n/a | Low |

Sources: 📄 [cc-plugins][cx-plugins][launchd][notify][tauri-tray][tauri-autostart][tauri-updater][mcp-transports][rmcp][cc-gha][codex-action][gh-app-jwt][create-app-token][fly-machines][cc-routines][ma-sched][codex-cloud][cursor-cloud].

### 3a. "A downloadable app that runs in the background"

There are two ways to build it, and it's worth separating them:

- **Headless daemon.** A Rust binary that runs as a macOS LaunchAgent:
  - **Triggers:** `WatchPaths` fires on transcript changes and `StartCalendarInterval` runs the nightly slow lane 📄 [launchd]. `notify` 8.x uses FSEvents on macOS, and pairing it with a debouncer is recommended 📄 [notify].
  - **Compute:** the engine runs locally as `claude -p` / `codex exec`.
  - **Distribution:** brew or curl.
  - **Strengths:** the only compute option that **sees every local session without uploading and without hook trust prompts**, can backfill history, and costs about nothing to run.
  - **Weaknesses:** per-machine, blind while the laptop sleeps, and parsers break with format changes.
- **Menubar app.** The same daemon plus a Tauri 2 tray UI:
  - **Platform support:** tray icon, launch-at-login via a LaunchAgent, notifications and a signed updater are all first-party plugins 📄 [tauri-tray][tauri-autostart][tauri-notification][tauri-updater].
  - **Strengths:** a real place to **review and approve** proposed changes ("3 agents hit the same schema trap: approve PR?"), which serves the trust principles in `.agent/rules/design.md`.
  - **Costs:** notarization, update infrastructure, and a UI surface to maintain.
  - **Timing:** add it once review volume justifies a UI, not before.

### 3b. "Hooks or whatever, and produce an md"

This is viable, provided the hooks stay thin:
- **Capture:** a stable shim hook sends `{session_id, transcript_path, cwd}` to a local queue. Claude Code can instead use an `http` or `mcp_tool` hook to reach the server directly 📄 [cc-hooks].
- **Where the markdown goes**, in order of how much it gets used:
  1. **Files agents already load.** AGENTS.md sections, `.agent/rules/*.md`, `.agents/skills/*/SKILL.md`, symlinked into `.claude/skills` 📄 [cx-skills][cc-skills]. These are the harness changes, landed as PRs.
  2. **Claude Code's `autoMemoryDirectory`**, pointed at a harness-managed directory 📄 [cc-memory]. This coexists with native memory instead of fighting it.
  3. **A nightly digest.** For example `docs/harness/reports/YYYY-MM-DD.md`: what was learned, what was proposed, the evidence and how to undo it. It doubles as the PR description.
- **Delivery:** an md file in an instruction path loads on its own, so no hook is needed. A SessionStart hook is only needed for *ranked, size-capped* content such as the wake-up block.

---

## 4. Prior art: the closest neighbours

The full survey covers about 30 products. These are the ones that matter most:

| Product | Form | Captures via | Stores as | Improves the harness? |
|---|---|---|---|---|
| **Stash** | OSS + hosted (FastAPI, Postgres, S3) | Hook plugins for Claude Code, Codex, Cursor | Curated "memory wiki"; SKILL.md folders auto-update at session start | Partly: GEPA writes skills from annotated traces, not yet wired to sessions 📄 [stash][stashrm] |
| **MemPalace** | Local CLI + 45-tool MCP + shared hub | Auto-save hooks (Stop every N messages, PreCompact) | Verbatim chunks + SQLite temporal knowledge graph | No ✅ (read `website/concepts/*`, `website/guide/hooks.md`) |
| **Letta Code** | CLI/desktop | "Dreaming" subagents on step count or compaction | Git-backed context repo, defragged to 15–25 files | **Yes**, rewrites its own prompt and skills, Letta-only 📄 [lcr][lcb] |
| **Devin** | SaaS | Chat feedback | Knowledge + repo `SKILL.md` | **Yes**, skill updates as PRs, Devin-only 📄 [devs] |
| **Cursor Bugbot** | Code review | Reactions, replies, human review comments | Candidate → active → disabled rules | **Yes**, signal-driven, review-only 📄 [bugbot] |
| **Gemini CLI Auto Memory** | CLI (experimental) | Mines chats | Patches + SKILL.md drafts | Experimental 📄 [gem-automem] |
| **claude-reflect / claude-diary** | Claude Code plugins | Regex hooks / PreCompact diary | CLAUDE.md, AGENTS.md, skills | Yes, human-triggered, Claude-only 📄 [refl][diary] |
| **cass-memory** | CLI | Mines logs from 5 agents | YAML playbook with confidence decay | Yes, local 📄 [cass] |
| **Claude Code native** | Built in | Agent writes notes | Local `MEMORY.md` + topic files | ✅ `/doctor prompt-audit` proposes edits on demand (memory docs l.96) |
| **Managed Agents Dreams** | Anthropic API | Memory store + ≤100 transcripts | New deduplicated store | Memory only, not harness ✅ |

### Lessons (from the prior-art track, evidence in its sources)

1. **Two tiers, and promotion is the product.** Private or fast recall stays separate from team rules. The fast lane writes *candidates*; only the slow lane promotes them into repo files 📄 [cxmem][wind][cc-memory].
2. **Provenance and a way to switch things off.** Copilot re-checks code citations and expires unused facts after 28 days; Bugbot disables rules based on signal; cass decays confidence 📄 [cpmem][bugbot][cass].
3. **Supersede, don't overwrite.** Graphiti invalidates old facts, and ACE shows whole-context rewrites erode detail 📄 [gr][ace]. This matches the `supersedes` design.
4. **Gate harness PRs on measured effect**, with the pattern recurring at least twice before a change is proposed 📄 [evalag][guard][diary].
5. **Prefer guardrails over prose.** Hard constraints belong in hooks, not in CLAUDE.md text 📄 [guard][cc-memory].
6. **Write to files every agent *and reviewer* already reads.** CodeRabbit and Greptile ingest CLAUDE.md and AGENTS.md too 📄 [crg][grep].
7. **Budget the always-loaded context**, and have the slow lane prune 📄 [cc-memory][cx-agents][lcr].
8. **Capture continuously; analyse the whole corpus offline.** Batch analysis by a coding agent beats reflecting on one session at a time 📄 [casd].

### Gaps harness-engineer could own

1. The full loop, across agents (Claude Code, Codex, and roughly three more through Claude-style hooks).
2. **Implicit** signals: reverts, repeated tool failures, re-discovered facts. None of the surveyed tools document these (❓ absence).
3. **Measuring effect after merge:** did this CLAUDE.md or skill change actually reduce corrections?
4. **Git-native, reviewable team memory.** Existing options are vendor-hosted or machine-local.
5. **Harness changes beyond prose:** proposing hooks and permission allowlists from repeated failures.
6. **Staleness checks** that open deletion PRs when merged code makes an instruction stale.

---

## 5. Candidate styles: coherent combinations of the axes

| # | Style | A Capture | B Compute | C Store | D Deliver | E Change control | Best for |
|---|---|---|---|---|---|---|---|
| **S1** | **Local-first daemon + markdown** | Shim hooks → local queue; watcher backfill | Rust LaunchAgent; engine = local `claude -p` / `codex exec` | md in repo + local SQLite FTS/vector index | Instruction files + local stdio MCP + SessionStart block | Nightly md digest + `gh pr create` | **Solo dogfood**; learning Rust; nothing to host |
| **S2** | **S1 + menubar app** | same | Tauri 2 app wrapping the S1 daemon | same | same | Review and approve in the tray UI → PR | Once review volume justifies a UI |
| **S3** | **Team server + CI slow lane** | Plugins (Claude + Codex) with shim hooks; daemon uploads redacted digests | Rust server (fast lane) + scheduled Action with an App token (slow lane) | Postgres/pgvector for memory; md in repo for promoted team harness | Remote MCP + SessionStart block + instruction files | Bot PRs that trigger CI | **Small team v1** (the Sections 1–4 design fits here) |
| **S4** | **Hosted GitHub App product** | Plugins; Claude `http` hooks POST to the server | Your workers (Fly) or the customer's Actions with their key | Multi-tenant Postgres | Remote MCP + files | App PRs | **A product others install** |
| **S5** | **Buy the engine** | as S3 | Managed Agents (Dreams for memory consolidation; scheduled deployments for the slow lane) | Managed Agents memory stores | via API | PRs through GitHub MCP | Fastest to try the slow lane; vendor-bound; REST only from Rust 📄 [ma-sched][ma-github] |

These styles form a **progression, not a set of forks**. S1 → S3 → S4 reuse the same crates:
- `harness-core`: parsers, secret scanner, ranking, markdown rendering.
- The engine prompts.
- The shim hooks.

What changes is where compute runs and where the store lives. S2 and S5 are optional add-ons at any stage.

---

## 6. Recommendation (for discussion, not adopted)

**Start with S1, and design its store so that S3 can drop in underneath without rewriting anything.**

- **Why S1 first:**
  - It is the only style that sees your sessions directly (constraint 3).
  - It needs no hosting.
  - It produces the markdown you asked for.
  - It fits the Rust learning goal best (`tokio`, `notify`, `clap`, `rusqlite`/`sqlx-sqlite`, `rmcp`).
  - You can dogfood it immediately on `prediction-market` and `fight-model`: ✅ 157 Claude sessions for `prediction-market` alone are on disk.
- **The key architectural move** is lesson 1's **two tiers**:
  - **Tier 1, candidates** (fast lane, automatic): local store now, the Rust server later.
  - **Tier 2, team harness** (slow lane, via PR): markdown in the repo, always.
  - The team server (S3) then replaces only Tier 1's storage. Tier 2 stays git-native, which is gap 4.
- **This reopens an earlier decision (rule 8).** The Sections 1–4 design made Postgres the store from day one. The research suggests the *team-promoted* layer should be markdown in git, with Postgres serving Tier 1 candidates, search and the access log once a team shares them. That needs your call.

---

## 7. Open decisions

1. **Source of truth per tier:** md in git for Tier 2 (recommended), and what Tier 1 lives in for v0 (local SQLite vs going straight to the Supabase server).
2. **First form:** S1 daemon (recommended) vs S3 team server first vs S5 to try Managed Agents Dreams.
3. **Engine:** build our own slow-lane prompts on local `claude -p` / `codex exec`, or request Dreams access and compare.
4. **Agents in v1:** Claude Code + Codex (the Claude-style adapter then covers Cursor, Copilot CLI and Devin CLI roughly for free).
5. **Evidence bar for harness PRs:** the pattern recurs ≥ 2 times? Before/after signal rates? Replay probes? (Lessons 4 and 7, gap 3.)
6. **The proposed product principles** in `.agent/rules/architecture.md`, still open for negotiation.

---

## 8. Decision update (2026-09-30, after discussion with the user)

**Chosen direction: a hybrid of "smart laptops" and a thin server.** This combines S1/S2's simplicity with S3's team sharing.

- **The laptop app (S1, with S2's menu bar later) runs on every teammate's machine.**
  - Shim hooks capture sessions.
  - The fast and slow lanes run **locally** on that teammate's own Claude Code or Codex.
  - **Raw transcripts never leave the laptop.**
  - What gets shared is memories and *signal summaries* (for example "`cargo test` failed 4× across 2 sessions: missing `--features db`").
- **The shared layer is option C: a thin Rust server** (`axum` + `rmcp` + `sqlx`) in front of Postgres + pgvector.
  - It stores and searches memories, signal summaries and the access log.
  - It serves the remote MCP tools and the wake-up block.
  - It makes **no LLM calls**; Voyage embeddings are its only outbound AI call.
- **Database:** Supabase Cloud on the Pro tier by default.
  - The free tier is ruled out: ✅ "Free projects are paused after 1 week of inactivity" (supabase.com/pricing).
  - C uses only standard Postgres + pgvector, so moving to self-hosted Postgres means changing `DATABASE_URL` plus a dump and restore.
  - Self-hosted Supabase is rejected: its Docker stack runs a dozen services C doesn't use.
- **Two memory tiers:**
  - Tier 1 is candidates from the fast lane, stored on the server.
  - Tier 2 is the team harness, kept as markdown in the repo and changed only through PRs.

**Rejected alternatives and why:**
- **B, apps talking to Supabase directly.** The product's rules would be split across SQL policies, SQL functions and every laptop app, which invites version skew. Supabase's Rust clients are community-maintained only ✅ (`supabase-community/postgrest-rs`, `supabase-auth-rs`; official clients are JS, Python, Swift, Flutter and C#). The Voyage key would have to sit on every laptop, or in a TypeScript Edge Function.
- **A, git as the shared store.** Kept as a fallback if running a server becomes a burden.
- **S3's server-side fast lane and transcript upload.** Superseded by local compute. **This reopens the Sections 1–4 server design (rule 8).** Its data model, tools, auth and install flow carry over. The server-side AI worker and transcript store are dropped.

---

## References

**Claude Code** (all under `https://code.claude.com/docs/en/`):
- [cc-hooks] `hooks` · [cc-memory] `memory` · [cc-settings] `settings-reference#cleanupperioddays`
- [cc-headless] `headless` · [cc-plugins] `plugins-reference` · [cc-skills] `skills`
- [cc-gha] `github-actions` · [cc-routines] `routines` · [cc-sdk-sessions] `agent-sdk/sessions` · [cc-agent-sdk] `agent-sdk/overview`

**Codex:**
- [cx-hooks] https://learn.chatgpt.com/docs/hooks · [cx-agents] https://learn.chatgpt.com/docs/agent-configuration/agents-md
- [cx-skills] https://learn.chatgpt.com/docs/build-skills · [cx-config] https://learn.chatgpt.com/docs/config-file/config-advanced
- [cxmem] https://learn.chatgpt.com/docs/customization/memories · [cx-plugins] https://developers.openai.com/codex/plugins/build
- [cx-src] `github.com/openai/codex` `codex-rs/rollout/src/` · [codex-action] https://github.com/openai/codex-action · [codex-cloud] https://learn.chatgpt.com/docs/cloud

**Anthropic platform:**
- [ma-dreams] https://platform.claude.com/docs/en/managed-agents/dreams · [ma-sched] https://platform.claude.com/docs/en/managed-agents/scheduled-deployments · [ma-github] https://platform.claude.com/docs/en/managed-agents/github

**Other agents:**
- [cursor-3p] https://cursor.com/docs/reference/third-party-hooks · [cursor-cloud] https://cursor.com/docs/cloud-agent · [bugbot] https://cursor.com/blog/bugbot-learning
- [cop-hooks] https://docs.github.com/en/copilot/reference/hooks-reference · [cpmem] https://docs.github.com/en/copilot/concepts/agents/copilot-memory
- [dv-cli-hooks] https://docs.devin.ai/cli/extensibility/hooks/overview · [devs] https://docs.devin.ai/product-guides/skills · [wind] https://docs.devin.ai/desktop/cascade/memories
- [gem-automem] https://github.com/google-gemini/gemini-cli/blob/main/docs/cli/auto-memory.md · [agentsmd] https://agents.md

**Memory and harness tools:**
- [stash] https://github.com/Fergana-Labs/stash · [stashrm] https://github.com/Fergana-Labs/stash/blob/main/docs/reward-models/DESIGN.md
- [lcr] https://www.letta.com/blog/context-repositories/ · [lcb] https://www.letta.com/blog/letta-code/
- [gr] https://github.com/getzep/graphiti · [cass] https://github.com/Dicklesworthstone/cass_memory_system
- [refl] https://github.com/BayramAnnakov/claude-reflect · [diary] https://github.com/rlancemartin/claude-diary
- [crg] https://docs.coderabbit.ai/knowledge-base/code-guidelines · [grep] https://www.greptile.com/feature/learning

**Research papers:**
- [ace] https://arxiv.org/abs/2510.04618 · [casd] https://arxiv.org/abs/2609.26261 · [evalag] https://arxiv.org/abs/2602.11988 · [guard] https://arxiv.org/abs/2604.11088
- [gepa] https://gepa-ai.github.io/gepa/blog/2026/02/18/automatically-learning-skills-for-coding-agents/
- [arize] https://arize.com/blog/claude-md-best-practices-learned-from-optimizing-claude-code-with-prompt-learning/

**Platform and runtime:**
- [gh-app-jwt] https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-json-web-token-jwt-for-a-github-app
- [gh-token] https://docs.github.com/en/actions/concepts/security/github_token
- [gh-actions-settings] https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/enabling-features-for-your-repository/managing-github-actions-settings-for-a-repository
- [create-app-token] https://github.com/actions/create-github-app-token
- [launchd] https://developer.apple.com/library/archive/documentation/MacOSX/Conceptual/BPSystemStartup/Chapters/CreatingLaunchdJobs.html · [notify] https://docs.rs/notify/latest/notify/
- [tauri-tray] https://v2.tauri.app/learn/system-tray/ · [tauri-autostart] https://v2.tauri.app/plugin/autostart/ · [tauri-notification] https://v2.tauri.app/plugin/notification/
- [tauri-updater] https://v2.tauri.app/plugin/updater/ · [tauri-sign] https://v2.tauri.app/distribute/sign/macos/
- [mcp-transports] https://modelcontextprotocol.io/specification/2025-11-25/basic/transports · [rmcp] https://github.com/modelcontextprotocol/rust-sdk
- [fly-machines] https://docs.fly.io/machines/flyctl/fly-machine-run/

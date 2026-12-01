# Plans and specs

One folder per sub-project, numbered in roadmap order. Each folder holds a `spec.md` (the design), and later a `plan.md` (the implementation plan written from the approved spec) plus any experiment plans.

**Flow:** spec (draft) → user reviews → spec (approved) → implementation plan → build → change log in `change_logs/`.

Rule 5: no product code before its spec is approved.

## Roadmap

| # | Sub-project | Spec status | What it delivers |
|---|---|---|---|
| 00 | [Architecture](00-architecture/spec.md) | Draft, for review | The whole-system design: components, data flows, trust boundaries, the context-cost ladder, and the log of decisions with reasons |
| 01 | [Thin server + install](01-thin-server-and-install/spec.md) | **Draft, for review (implementation-ready once approved)** | The shared Rust server (memory store, hybrid search, 5 MCP tools, wake-up, access log) and the `harness` CLI's setup, init, doctor, search, import and session-start hook. Imports the fight-stack pool as the first project. |
| 02 | [Laptop app + fast lane](02-laptop-app-fast-lane/spec.md) | **Approved 2026-12-02; [plan](02-laptop-app-fast-lane/plan.md) written, not built** | `harness daemon`, shim hooks, local queue, the transcript condenser, the isolated engine, cost controls; [condenser ablation](02-laptop-app-fast-lane/condenser-ablation.md) (pre-registered, not run) |
| 03 | [Slow lane + signals](03-slow-lane-signals/spec.md) | Draft (decisions + open questions) | Skills for the harness agent, proven by evals on the AWS machine before any code; nightly engine run, shared signal summaries, harness PRs on ladder rungs 3–5, with the agent merging opted-in low-risk kinds |
| 04 | [Menu-bar UI](04-menubar-ui/spec.md) | Outline | Tauri tray app to review and approve proposals, see status, pause |
| 05 | [Close the loop](05-close-the-loop/spec.md) | Outline; built in v1 with 03 | Measure whether merged changes reduced friction, take a kind off agent merges when they don't, and open PRs that delete stale instructions |

## Related

- Research: [`docs/research/2026-09-30-harness-engineer-forms.md`](../research/2026-09-30-harness-engineer-forms.md) covers form factors, prior art, integration surfaces and the decision update.
- Conventions for agents working here: [`AGENTS.md`](../../AGENTS.md) and `.agent/rules/`.

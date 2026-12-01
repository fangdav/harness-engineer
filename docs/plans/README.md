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
| 03 | [Slow lane + signals](03-slow-lane-signals/spec.md) | **Approved 2026-12-02; [plan](03-slow-lane-signals/plan.md) written (covers 03 and 05), not built** | Signals found in each session by plain Rust and kept on the laptop; two slow-lane skills proven by eval suites on the AWS machine before the code that runs them; a daily `harness nightly` run that opens harness PRs on ladder rungs 3–5 with their evidence. The agent may merge only opted-in deletions. |
| 04 | [Menu-bar UI](04-menubar-ui/spec.md) | **Approved 2026-12-02; [plan](04-menubar-ui/plan.md) written, not built** | A small native menu-bar app (Swift `MenuBarExtra`, no dependencies) that is a thin view over the CLI: the daemon's state, the queue, today's runs and reported cost, the last run, warnings and the nightly lines from a new `harness status --json`; the open harness pull requests from a new `harness proposals --json`, each opening on GitHub with a click; Pause and Resume. No approve or merge buttons, no notifications and no signing in v1. |
| 05 | [Close the loop](05-close-the-loop/spec.md) | **Approved 2026-12-02; built in v1 with 03, from [03's plan](03-slow-lane-signals/plan.md); not built** | PRs that delete instructions pointing at paths the repo removed; a before-and-after check on each merged change, with a revert PR when it did not help; a policy PR that takes a kind off agent merges when one of its merges is reverted |

## Related

- Research: [`docs/research/2026-09-30-harness-engineer-forms.md`](../research/2026-09-30-harness-engineer-forms.md) covers form factors, prior art, integration surfaces and the decision update.
- Conventions for agents working here: [`AGENTS.md`](../../AGENTS.md) and `.agent/rules/`.

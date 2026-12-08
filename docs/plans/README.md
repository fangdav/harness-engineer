# Plans and specs

One folder per sub-project, numbered in roadmap order. Each folder holds a `spec.md` (the design), and later a `plan.md` (the implementation plan written from the approved spec) plus any experiment plans.

**Flow:** spec (draft) → user reviews → spec (approved) → implementation plan → build → change log in `change_logs/`.

Rule 5: no product code before its spec is approved.

## Roadmap

| # | Sub-project | Spec status | What it delivers |
|---|---|---|---|
| 00 | [Architecture](00-architecture/spec.md) | Draft, for review | The whole-system design: components, data flows, trust boundaries, the context-cost ladder, and the log of decisions with reasons |
| 01 | [Thin server + install](01-thin-server-and-install/spec.md) | **Built and live; A1–A7 run on AWS (A5 with a failed link sub-check) ([log](change_logs/2026-12-01-thin-server-and-install.md))** | The shared Rust server (memory store, hybrid search, 5 MCP tools, wake-up, access log) and the `harness` CLI's setup, init, doctor, search, import and session-start hook. Imports the fight-stack pool as the first project. |
| 02 | [Laptop app + fast lane](02-laptop-app-fast-lane/spec.md) | **Approved 2026-12-02; built from the [plan](02-laptop-app-fast-lane/plan.md); B1–B8 run live; the ablation ran on 4 real sessions and picked arm A4 (decision 24, weak evidence) ([log](change_logs/2026-12-02-laptop-app-fast-lane.md))** | `harness daemon`, shim hooks, local queue, the transcript condenser, the isolated engine, cost controls; [condenser ablation](02-laptop-app-fast-lane/condenser-ablation.md) (pre-registered; result in `evals/results/2026-12-07-condenser-ablation.md`) |
| 03 | [Slow lane + signals](03-slow-lane-signals/spec.md) | **Approved 2026-12-02; built from the [plan](03-slow-lane-signals/plan.md) (covers 03 and 05); real PRs opened; all five suites pass on the second held-out run, 72 of 72 (the first was 68 of 72; decision 29); the daemon's own nightly run failed on four nights, 2026-12-02 to 12-05, was fixed, and passed under launchd on 2026-12-07 (decision 30) ([log](change_logs/2026-12-02-slow-lane-and-close-the-loop.md))** | Signals found in each session by plain Rust and kept on the laptop; two slow-lane skills proven by eval suites on the AWS machine before the code that runs them; a daily `harness nightly` run that opens harness PRs on ladder rungs 3–5 with their evidence. The agent may merge only opted-in deletions. |
| 04 | [Menu-bar UI](04-menubar-ui/spec.md) | **Approved 2026-12-02; built from the [plan](04-menubar-ui/plan.md); Pause, Resume and click-through checked in the running app on the first panel; panel redesigned on 2026-12-08 (tiles, cards, the nightly verdict first; decisions 17 and 18) and checked in the running app in dark and light mode, running, troubled and paused, with Copy, Pause, Resume and a proposal click tried there (change log of 2026-12-08); the remaining states are drawn off-screen by the tests; the panel does not grow with a text-size setting, and VoiceOver's own voice is not tested ([log](change_logs/2026-12-02-menubar-ui.md), [2026-12-08](change_logs/2026-12-08-polish-and-publish.md))** | A small native menu-bar app (Swift `MenuBarExtra`, no dependencies) that is a thin view over the CLI: the daemon's state, the queue, today's runs and reported cost, the last run, warnings and the nightly lines from a new `harness status --json`; the open harness pull requests from a new `harness proposals --json`, each opening on GitHub with a click; Pause and Resume. No approve or merge buttons, no notifications and no signing in v1. |
| 05 | [Close the loop](05-close-the-loop/spec.md) | **Approved 2026-12-02; built with 03; staleness check, agent merge and policy PR run live; the after-merge check ran live on PR #6 ("too early to say", 0 of 10 later sessions failed); a "did not help" verdict needs 14 days and 10 sessions, earliest 2026-12-16, and is covered by tests until then ([log](change_logs/2026-12-02-slow-lane-and-close-the-loop.md))** | PRs that delete instructions pointing at paths the repo removed; a before-and-after check on each merged change, with a revert PR when it did not help; a policy PR that takes a kind off agent merges when one of its merges is reverted |

## Related

- Research: [`docs/research/2026-09-30-harness-engineer-forms.md`](../research/2026-09-30-harness-engineer-forms.md) covers form factors, prior art, integration surfaces and the decision update.
- Conventions for agents working here: [`AGENTS.md`](../../AGENTS.md) and `.agent/rules/`.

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

## What is still open (2026-12-08)

One list, gathered from every change log and every spec's "Not verified" section by a read-through on 2026-12-08 (change log of that day, round 59). Where an older log still shows an item as open that is not in this list, this list is the newer word; the stale lines are named in that round's rows.

**An engineer with this repository and a Mac can close these** (most valuable first):

1. ~~The engine's tighter limits rest on a header the client sends.~~ Left as it is, 2026-12-08: the header only ever tightens what a key may do (`crates/harness-server/src/domain/memories.rs:59`), the laptop sets it in the engine's MCP config and the engine's tools cannot edit that file, and a second key for the engine would sit on the same laptop as the first. Reopen if a key is ever given to something that should be held to the engine's limits.
2. ~~Real memory names from the first imported pool are still in code and tests.~~ Done 2026-12-08: invented names in all of `crates/`. Left: `docs/presentation/demo.sh` and the older plans and logs still name the real project.
3. ~~If the transcript format changes, sessions are dropped as "under three prompts" with no warning.~~ Done 2026-12-08 (02 spec, decision 26): the daemon's log names each one. Left: `harness status` does not show it.
4. ~~`sslmode` is not enforced on `DATABASE_URL`.~~ Done 2026-12-08 (01 spec, change table): TLS is required to a remote database. Left: the certificate is not checked by default.
5. `harness import`: always project-visible; ~~`[[links]]` written as file stems are not resolved~~ (done 2026-12-08: rewritten to the file's memory name at import); CRLF and zero-width handling undecided.
6. CI runs neither the sqlx check, `swift test` nor `cargo audit`. Not added on 2026-12-08: GitHub runs no job on this account until the billing is fixed, so a new step could not be seen to pass, and `swift test` needs a macOS runner, which is billed at ten times the Linux rate. All three are run by hand before each push and their results are in the change log.
7. Deploy hardening. ~~The image runs as root, `caddy:2` is not pinned, the local test database listens on all interfaces~~ (done 2026-12-08). Left: the secrets bundle rests in S3 for a day.
8. `NO_PROXY` is not copied for the daemon. Looked at 2026-12-08 and left: it needs a second stored setting threaded to three commands, for a set-up nobody has reported. `debugging.md` has no proxy entry.
9. The slow lane names its model `opus` instead of a pinned id (03 spec, decision 28). Not done on purpose: changing `skills/slow-lane/flags.json` changes its hash, which voids every recorded eval pass and closes the agent's merges until all suites are re-run, and which model to pin is a model-quality default (rule 19).
10. A pull request left unlabelled by a failed create is not adopted later; ~~the merge line misleads on a repo with no checks~~ (reworded 2026-12-08).
11. ~~The project slug is parsed back out of the engine's prompt.~~ Done 2026-12-08: the run carries its project as a field.
12. Slow-lane review items (slow-lane log, Follow-ups), looked at 2026-12-08 and left, each with its reason. R7, a label says which pull requests are the agent's: only people GitHub lets label a pull request (triage rights or more) can set one, and they can already merge or close it. R10, examples in the evidence table are cut to 300 characters and scanned for secrets but not otherwise redacted: a person reads every pull request that is not a deletion, and the scanner gained seven kinds on 2026-12-08. R11, some loops over pull requests and signals are quadratic: the lists are tens of items long. R13: the log names it without saying what it is, so nothing can be done from the record (❓). Commit hashes in the engine's words still become links: they lead only to a commit on GitHub (whether such a link notifies anyone is ❓ unverified).
13. Smaller server items. ~~`doctor` passes a revoked key~~ (not so, checked 2026-12-08: its key check calls an authenticated route, `crates/harness-cli/src/commands/doctor.rs:91`, and a revoked key gets 401 there, `crates/harness-server/tests/auth.rs:83`). ~~`memory_update` cannot reach a `_team` memory~~ (it can with project `_team`; the error now says so, 2026-12-08). Left: private and project names can shadow each other; the installer (01 plan, Task 21) is not built.
14. Live checks never run: `gh pr merge --disable-auto`, a push from a nightly run the daemon started, SSH remotes, two real batches with a pause between them, increased contrast. Looked at 2026-12-08: the first cannot be tried safely on the scratch repo (it has no required checks, so asking for auto-merge on an open proposal would merge it at once), and increased contrast is a system setting of the owner's Mac. The other three wait for a real nightly run that has something to push.

**Only the owner or the calendar can close these:**

- GitHub billing, so that CI runs.
- The verdict on pull request #6 (2026-12-16 at the earliest), and with it whether 10 sessions is enough.
- The `claude setup-token` login for the eval container on AWS.
- Approving the hook in Codex's `/hooks`, then repeating acceptance A3 without the bypass flag.
- A licence; whether to keep the AWS machine and the Supabase project; whether to rewrite history.
- Approving the 00 spec, which is still "Draft" while everything is built on it, and adopting or dropping the proposed principles.
- What needs a second laptop, VoiceOver's own voice, or a Mac set to another calendar.
- The two open pull requests on the scratch repo (#1 and #5).

## Related

- Research: [`docs/research/2026-09-30-harness-engineer-forms.md`](../research/2026-09-30-harness-engineer-forms.md) covers form factors, prior art, integration surfaces and the decision update.
- Conventions for agents working here: [`AGENTS.md`](../../AGENTS.md) and `.agent/rules/`.

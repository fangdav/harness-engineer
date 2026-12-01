# Menu-bar app (sub-project 04) — 2026-12-02

Builds sub-project 04 from `docs/plans/04-menubar-ui/plan.md` (Tasks 1–5) and starts live acceptance (Task 6) on the owner's Mac.

## Attention

- `Not reviewed:` no separate reviewer has read the 04 code or this log yet.
- **Nobody has seen the panel drawn.** The app launches and stays up, and the two commands it draws from return the real status and the two real open PRs. But `screencapture` returned an all-black image and a scripted click on the menu-bar icon opened no window, which is what a locked or sleeping display does. Layout, light and dark mode, row click, Pause and Resume from the panel (D2–D7) are **unverified**. The owner needs to open the menu once and look.
- macOS will probably ask for Documents access the first time the app reads a checkout under `~/Documents`. Until Allow is clicked, the proposals list may show "not a checkout with a GitHub remote" (builder's report; not observed live).
- The app is installed at `~/Applications/Harness.app` and was left running. Quit it from its panel or with `pkill -x HarnessMenuBar`. It is not in Login Items.

## What changed

- `harness status --json` ([status.rs](../../../crates/harness-cli/src/commands/status.rs)).
- `harness proposals [--json]`: open harness PRs on the repos under `[slow_lane] repos` ([proposals.rs](../../../crates/harness-cli/src/commands/proposals.rs)).
- A Swift `MenuBarExtra` package with no dependencies that draws those two JSON outputs ([menubar/](../../../menubar/)); design tokens in one file, path recorded in `.agent/rules/design.md`.
- One fixture per JSON contract, read by a Rust test and a Swift test.

## Decisions

| When | Decision | Why | Evidence | Result |
|---|---|---|---|---|
| 12-02 | Spec 04 open questions resolved by the agent; spec marked approved | Owner's standing instruction of 2026-12-01 | `1a9d6eb`, `25c8d45` | Recorded in spec §10 |
| 12-02 | Native Swift `MenuBarExtra`, not Tauri (reopens the earlier decision) | Builds here today with nothing to install; all rules stay in Rust; Tauri adds a web front end and a CLI that is not installed | spec §10 | Built |
| 12-02 | No Approve/Reject, no notifications, no start-at-login code in v1 | "Done" is "shows status and proposals"; GitHub already merges, closes and notifies | spec §10 | Built |
| 12-02 | Tasks 1–5 built | Plan order | `565407c`, `3f39b27`, `1479ccd`, `0b75075`, `e2d9a6e` | Both gates green |
| 12-02 | Live check stopped at the panel | Screenshot black and no window opens by script; display locked or asleep | commands below | D2–D7 left for the owner |

## Where it runs

Each teammate's Mac, built locally with `bash menubar/bundle.sh`.

## Verification performed

- Rust gate at `e2d9a6e`, reported by the builder: fmt, clippy, `cargo test --workspace` (437 pass, 1 ignored), `cargo sqlx prepare --workspace --check`.
- Swift gate: `swift build --package-path menubar && swift test --package-path menubar` (6 tests pass).
- Shared fixture: changing one number in `status.json` made both the Rust and the Swift test fail (builder's report).

Live, run by the lead:

| Check | Command | Result |
|---|---|---|
| D1 launch as Finder would | `bash menubar/bundle.sh`; `plutil -lint …/Info.plist`; `env -i /usr/bin/open -n ~/Applications/Harness.app`; `pgrep -fl HarnessMenuBar` | Bundle built; plist OK; process up; a menu-bar item exists at x=783 |
| Status data | `harness status --json` | `daemon: running`, `waiting: 0`, `runs_today: 5`, `daily_cap: 20`, cost 0.10, last run ok, nightly lines present; matches `harness status` |
| Proposals data | `harness proposals --json` | The two real open PRs on `fangdav/harness-scratch`: #2 `stale-removal`, #1 `agents-rule-add` (2 sessions), no problems |
| D2–D7 panel | `screencapture -x`; scripted click through System Events | Image all black; click returns but no window. **Not verified** |

## Follow-ups

- Owner: open the menu once, confirm it matches `harness status`, click a proposal, try Pause and Resume, and capture a screenshot for this log and for the deck.
- Separate review of the 04 code.
- Decide whether the status refresh should wait behind the proposals call (`keepFresh` runs them in sequence), and whether a failed `git remote get-url` should be shown as a permission problem.
- `Harness.run` has no timeout of its own.

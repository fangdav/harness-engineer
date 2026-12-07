# Menu-bar app (sub-project 04) — 2026-12-02

Builds sub-project 04 from `docs/plans/04-menubar-ui/plan.md` (Tasks 1–5) and starts live acceptance (Task 6) on the owner's Mac.

## Attention

- Reviewed by a separate Sonnet reviewer (same model family as the builder): 2 bugs and 10 risks; fixed in `c1d6213` and the commit that adds this line. Not fixed: colour contrast (waits for the visual check).
- **Nobody has seen the panel drawn.** The app launches and stays up, and the two commands it draws from return the real status and the two real open PRs. But `screencapture` returned an all-black image and a scripted click on the menu-bar icon opened no window, which is what a locked or sleeping display does. Layout, light and dark mode, row click, Pause and Resume from the panel (D2–D7) are **unverified**. The owner needs to open the menu once and look. Also not verified: `gh` login when the app is started by Finder or Login Items; panel refresh on open.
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
| 12-02 | Review (separate Sonnet reviewer, same family as the builder): 2 bugs, 10 risks; fixed in `c1d6213` and the commit that adds this line | Each finding was checked against the code first and all held. Each fix has a test that fails without it. PATH trust (finding 10) is recorded as spec decision 16 and not changed | spec §10 decision 15; "Review fixes" below | Both gates green |
| 12-02 | Later live check, after the review fixes were installed and the app relaunched | The display would not show the panel | `ioreg -n Root -d1` shows `CGSSessionScreenIsLocked`; a `screencapture` after `caffeinate -u` shows the lock screen; System Events names the menu-bar item `Harness: running` | The screen is locked, which the agent must not get past. The icon's spoken state matches `harness status` (`daemon running`). The panel was looked at only as the off-screen picture from the test, with fixture data |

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

## Review fixes — 2026-12-02

What changed is listed in spec §10, decision 15. `cut` moved from the GitHub adapter to [text.rs](../../../crates/harness-core/src/text.rs), because `status.rs` now uses it too.

Verification:

- Seen failing before the fix: the four new Rust tests (a repo listed twice, a bad link, an unreadable checkout, a long reply); in Swift, an empty link (the whole list failed to decode), a failed status with no GitHub answer yet (dotted icon, not the warning), and 300 KB on stderr (the test never returned and had to be killed).
- For the fixes whose tests need the new code to compile, each fix was switched off in turn and its test failed: the time limit, independent refresh, the 2-minute rule, one call in flight, a failed Pause keeping the status, the panel's height limit (986 pt without it, 600 with), and the link's host check.
- Rust gate on a clean export of `c1d6213` (the shared tree held another agent's unfinished work): `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` (441 pass, 1 ignored). `cargo sqlx prepare --workspace --check` passed in the shared tree.
- Swift gate: `swift build --package-path menubar && swift test --package-path menubar` (16 tests pass).
- The panel was drawn off screen by the test `test_the_panel_stays_short_enough_to_keep_its_buttons_on_screen` and the two pictures were looked at: with one proposal the panel is as tall as its content; with 40 long-titled proposals it stops at 600 pt, the report scrolls, and Pause and Quit are in view. This is the light appearance only, and not the real menu-bar window. The "and N more" line is below the fold in that picture and was not seen.
- `sh menubar/bundle.sh` with the owner's copy running printed "Harness is running: quit the running app first, then run this again" and exited 1 before building anything.
- Launch smoke with a stand-in `harness`: the debug build stayed up and called `status` and `proposals` (17 of 17 runs on a quiet machine). While `cargo test -p harness-cli` looped in the background, the first call sometimes came later than 4 seconds, at the same rate for the old build (7 of 15) and the new (6 of 15), and always within 12 seconds (6 of 6). Not caused by these fixes; the cause was not looked for.

## Follow-ups

- Owner: open the menu once, confirm it matches `harness status`, click a proposal, try Pause and Resume, and capture a screenshot for this log and for the deck.
- Colour contrast (review finding 12) waits for the owner's visual check.
- Done in the review fixes: the separate review, independent refresh, the permission wording for a failed `git remote get-url`, and the time limit in `Harness.run`.

## Correction — 2026-12-01 21:40 PT: the panel seen on screen, and a bug only that showed

This replaces the Attention line that nobody has seen the panel drawn.

- The screen was unlocked, so the panel was opened in the running `~/Applications/Harness.app` and its own window captured (the window rectangle only).
- **Bug found by looking.** The panel opened 69 points tall with only Pause and Quit: the whole report was missing. A `MenuBarExtra` window offers its content no room and takes what it asks for. `ViewThatFits` then chose the scrolling variant, and a `ScrollView` is content at height 0. The old test passed because it measured `fittingSize` (327 points), which is not what the window asks.
- **Reproduced first.** `NSHostingController.sizeThatFits(in: .zero)` gave 73 points for the old layout. The panel test now sizes the panel that way and failed on the old layout (lines 268 and 277) before the fix.
- **Fix.** [menubar/Sources/HarnessMenuBar/HarnessMenuBarApp.swift](../../../menubar/Sources/HarnessMenuBar/HarnessMenuBarApp.swift): the report sits in a `ScrollView` whose height is the report's measured natural height, capped at `Tokens.Space.reportMax` (520, was `panelHeight` 600 for the whole panel). `ViewThatFits` is gone.
- **Verified in the real app.** Rebuilt with `sh menubar/bundle.sh`, relaunched, opened the panel: window 360 by 562 points. It shows "Running", the queue, today's runs and cost, the last run, five nightly lines, "Proposals waiting for review (3)" with pull requests #5, #2 and #1 of `fangdav/harness-scratch`, and Pause and Quit. Picture: [panel-live.png](../04-menubar-ui/panel-live.png). `swift test --package-path menubar`: 16 tests, 0 failures.
- Seen in the picture and not changed: pull request #5 (the policy request) shows its kind as "unlabelled".

Not checked by eye: dark versus light mode side by side, larger text, VoiceOver, a click on a proposal row, and Pause then Resume in the real app. A first capture was aimed wrong, caught other windows on the screen, and was deleted without being kept or described.
- **Fixed after the on-screen check:** a pull request labelled `harness:policy` listed its kind as "unlabelled", because `policy` is not a change kind (`crates/harness-cli/src/adapters/github.rs`, `open_prs`). The test `a_policy_pull_request_lists_as_policy_not_unlabelled` failed first (left "unlabelled", right "policy"). Live after `cargo install`: `harness proposals --json` gives #5 `policy`, #2 `stale-removal`, #1 `agents-rule-add`, no problems. Gate: 273 CLI tests pass.

## Correction — 2026-12-02 (later): Pause, Resume and a proposal click done in the real app

This replaces "Not checked by eye: clicking a proposal, Pause/Resume in the real app".

Done in `~/Applications/Harness.app` by pressing the real buttons through the macOS accessibility API (a small Swift script, kept outside the repo). Each press is the same action VoiceOver performs.

| Press | What `harness status --json` said next | Panel after |
|---|---|---|
| start | `paused = False`, `daemon = running` | button reads "Pause" |
| Pause | `paused = True`, `daemon = paused` | button reads "Resume" |
| Resume | `paused = False`, `daemon = running` | button reads "Pause" |
| The row for pull request 6 | Chrome tabs on `https://github.com/fangdav/harness-scratch/pull/6`: 1 before, 2 after | app still the same process a minute later |

**One change.** A proposal row is now spoken as "Open pull request 6 of fangdav/harness-scratch: <title>" ([HarnessMenuBarApp.swift](../../../menubar/Sources/HarnessMenuBar/HarnessMenuBarApp.swift)). I did not read the row's spoken name before adding this, so I cannot say what it was.

**Finding, not explained.** During these checks the app exited by itself with status 0 four times. Three followed a restart within about a second of killing the previous copy. One did not: started with `open`, alive at 28 s, gone by 43 s. Five trials from a settled start (untouched, opened, opened and closed, opened and read twice) all stayed alive for 40 s, and so did the run in the table. No crash report and no system log line. The only quit call in the app is the Quit button (`HarnessMenuBarApp.swift:169`). If the app is ever found not running, this is the first thing to suspect.

Tool note: AppleScript's System Events reports no name for any SwiftUI button in the panel, with or without an explicit label, so it cannot be used to check them.

Verification: `swift test --package-path menubar` 16 tests, 0 failures.

Still not checked: dark and light side by side, larger text, and VoiceOver itself reading the panel aloud.

## Correction — 2026-12-02 (later still): the panel looked at in light and in dark

Done in the real app: the panel captured in dark mode, the Mac switched to light for a few seconds (`tell appearance preferences to set dark mode to false`), captured again, and switched back. Each capture was the panel window's own rectangle (720 x 1178 pixels).

| Mode | What I saw |
|---|---|
| Light | Dark text on a pale panel; headings bold; the secondary lines grey and still readable; the format warning orange; Pause and Quit as grey capsules |
| Dark | Light text on a dark panel; the same hierarchy; the warning orange; the buttons lighter capsules with white labels |

Nothing was clipped or overlapping in either, with three proposals and five nightly lines showing. No colour is named in a view (`.agent/rules/design.md`, Tokens), which is why one layout serves both.

The pictures are not kept: the dark one caught a thin strip of another window along its bottom edge, so both were deleted.

Seen in passing: the proposals list still showed PR #6 three minutes after it was merged, under its own "as of 5:34 PM" line. Proposals are asked for every 10 minutes (`menubar/Sources/HarnessMenuBar/HarnessMenuBarApp.swift:53`), so that is by design, and the time is shown.

Still not checked: larger text, and VoiceOver reading the panel aloud. Both need a person at the screen.

## Correction — 2026-12-07: three of the four "exits" were a restart race, not the app quitting

This replaces "Finding, not explained" for the three exits that followed a restart within about a second.

Reproduced in `~/Applications/Harness.app` with a script outside the repo: `kill` the app, `open` it at once, list its process id each second for 20 s, three times.

| Try | What happened | The system's log |
|---|---|---|
| 1 | `open` printed `_LSOpenURLsWithCompletionHandler() failed with error -600`; no process for all 20 s | loginwindow: "CAS notification for appDeath for com.harness-engineer.menubar"; no check-in of a new copy |
| 2 | No old copy to kill; the new copy stayed alive for 20 s | launchservicesd: "CHECKIN … com.harness-engineer.menubar" |
| 3 | The old copy was killed and the new one stayed alive for 20 s | appDeath, then CHECKIN 61 ms later |

So when `open` runs while the system still lists the dying copy, it tries to bring that copy forward, fails, and starts nothing. The app did not quit: a new copy never started. The only call that ends the app is the Quit button (`menubar/Sources/HarnessMenuBar/HarnessMenuBarApp.swift:169`), and nothing in the product restarts the app with `kill` then `open`. The 04 spec's Start line now says to wait for the old copy to go.

Still not explained: the fourth exit (started with `open`, alive at 28 s, gone by 43 s). It was not reproduced: on 2026-12-07 a copy started at 03:29 was alive and answering five minutes later, until this check killed it.

# Polish rounds and making the repo public — 2026-12-08

The owner's instruction of 2026-12-08: keep improving harness-engineer and its report round after round, commit and push to `main`, skip what only the owner or the calendar can close, and make `fangdav/harness-engineer` public after scanning its history for secrets and real transcripts. The report stays at 10 pages without references and at most 15 with them.

Exit check for every round: the gate passes (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`, `swift test --package-path menubar`), the report builds with the body ending by page 10 and at most 15 pages, and the work is pushed.

## Attention

Not reviewed yet: no outside reviewer has read this log. A review is a later round.

- **An earlier claim was wrong and is now made true.** The 2026-12-07 log said the verdict on PR #6 "arrives by itself" in `harness status` and the menu-bar app. As built on 12-07 it would not have shown: status printed the last five lines of the nightly log, and the verdict is written first in a run of eight. Fixed in round 1 (decision 1 below).
- **The report's body was over 10 pages.** The check on 12-07 only looked at which page the references started on. About six body lines sat above them on page 11 after the 12-07 addition, and eleven after this round's. The body now ends on page 10 and the build script fails loudly otherwise.
- **History holds some of the owner's infrastructure details, none of them a credential.** The server's public address and `sslip.io` name, two EC2 instance ids, the AWS account id, a Supabase pooler host name without the project's credentials, `/Users/davidfang` paths, the names of the owner's other repositories, and three memory names from the owner's own pool used as examples in code comments and tests. Removing them would mean rewriting history with a force-push, which needs the owner's word.
- **CI has failed on every push since 2026-12-07 10:30 UTC, and not because of the code.** GitHub does not start the job: "recent account payments have failed or your spending limit needs to be increased". Making the repo public did not lift it. The repo page shows a red mark until the owner fixes billing.
- **The redesigned panel was checked in dark mode in the running app and in light mode by an off-screen render only.** VoiceOver's own voice is still not tested (the 12-07 log says why).

## What changed

- Nightly lines in status: [crates/harness-cli/src/commands/slow.rs](../../../crates/harness-cli/src/commands/slow.rs) (`Recent`, `recent_actions`), [crates/harness-cli/src/commands/status.rs](../../../crates/harness-cli/src/commands/status.rs), 04 spec decision 17.
- Menu-bar panel: [menubar/Sources/HarnessMenuBar/HarnessMenuBarApp.swift](../../../menubar/Sources/HarnessMenuBar/HarnessMenuBarApp.swift), [Tokens.swift](../../../menubar/Sources/HarnessMenuBar/Tokens.swift), [Harness.swift](../../../menubar/Sources/HarnessMenuBar/Harness.swift), the shared fixture [status.json](../../../menubar/Tests/HarnessMenuBarTests/Fixtures/status.json), pictures [panel.png](../04-menubar-ui/panel.png) and [panel-live.png](../04-menubar-ui/panel-live.png), 04 spec decision 18.
- Logo and app icon: [docs/brand/](../../brand/README.md), [menubar/AppIcon.icns](../../../menubar/AppIcon.icns), [menubar/bundle.sh](../../../menubar/bundle.sh).
- A [README.md](../../../README.md) at the repo root, and the built report at [docs/report/6.harness-engineer.pdf](../../report/6.harness-engineer.pdf).
- Report: a fourth problem in the section on running the system (the hidden verdict), and four passages tightened so the body ends on page 10 ([experiments.tex](../../report/experiments.tex), [conclusion.tex](../../report/conclusion.tex)).
- A compiled Python cache file is no longer tracked, and `__pycache__/` is ignored at the root.

## Decisions

| When | Decision | Why | Evidence | Result |
|---|---|---|---|---|
| 12-08, round 1 | Scan all of history before publishing, with two scanners | The owner's condition for making the repo public | `gitleaks git --log-opts="--all"`: 256 commits, 1,469 hits, 19 distinct strings; a second pass with `git grep` over every commit for key shapes, database URLs, e-mail addresses and hosts | Every hit is a fixture: one alphabet-sequence AWS key and one `sk-ant` key that test the secret scanner, two `hk_` test keys, 17 word-pair canaries that the condenser eval plants, and `postgres://harness:…@localhost:5433` for the test database. No `.env`, key file or credentials file was ever committed |
| 12-08, round 1 | Check for real transcripts and memory contents | Same condition | Every `.jsonl` ever committed is under `evals/condenser/cases/` or `crates/harness-cli/tests/fixtures/` and is written by `evals/condenser/make_cases.py` or by hand; every free-text field in `evals/results/*.json` listed (longest is 64 characters, a hash) | No real transcript. Results hold counts only. Three real memory names appear as examples (see Attention) |
| 12-08, round 1 | Show the last nightly run's lines with the verdict first (04 decision 17) | The verdict was cut off; found by reading `recent_actions` while planning the panel | `harness status` before: five lines, no `effect`; after: "acme-shop effect: #6: too-early (before 0 of 5 sessions, after 0 of 10)" first. Test `recent_actions_are_the_last_run_with_its_verdict_first_and_no_fingerprints`; `cargo test -p harness-cli`: 274 passed | Fixed. The JSON now carries `project`, `what`, `detail` so the app can give the verdict its own place without reading a sentence |
| 12-08, round 1 | Redesign the panel (04 decision 18) | The owner asked for a better-looking interface; the first panel was a column of text of one weight | `swift test --package-path menubar`: 16 tests, 0 failures; live walk through the accessibility API: 0 elements without a spoken name; pictures in `docs/plans/04-menubar-ui/` | Heading with a coloured mark, three tiles, marks on the last run and warnings, nightly bookkeeping behind "N more lines", proposals as cards. Same words as `harness status` |
| 12-08, round 1 | Loosen the panel-height test from 400 to the report's own limit (520) | The new short panel is 440 points; 400 was the old layout's size, not a requirement | `menubar/Tests/HarnessMenuBarTests/HarnessMenuBarTests.swift` (`test_the_panel_stays_short_enough_to_keep_its_buttons_on_screen`) | The test still fails if a short report is padded to the full height |
| 12-08, round 1 | Let long lines wrap beside a picture | In the running app the verdict was cut to one line with "…" where three fit | `panel-live.png` before and after; `external` in `HarnessMenuBarApp.swift` | Fixed with a fixed vertical size |
| 12-08, round 1 | Bring the report's body back to 10 pages | The owner's limit; the old check missed the spill | Build script output: "references start on page 10 … PAGE LIMITS OK"; 13 pages in all; 0 overfull boxes; 0 undefined citations; voice checker exit 0 | Four passages tightened, no finding removed |
| 12-08, round 1 | Write a root README and commit the report PDF | A public repo with no README gives a grader nothing to start from | `README.md`; each claim in it was checked against the CLI's help text, `compose.yaml` and the report's abstract | Done |
| 12-08, round 1 | Make the repo public | The owner's instruction, after the two scans above | `gh repo view fangdav/harness-engineer --json visibility`: PUBLIC; `curl` of the repo page without a login: 200 | Done. A description was added |
| 12-08, round 1 | Rerun CI on the public repo | To see whether a public repo gets past the billing stop | `gh run rerun 47965770460`; the job's annotation again: "The job was not started because recent account payments have failed or your spending limit needs to be increased" | Still not started. Only the owner can fix the account's billing. The gate is run on the laptop for every round instead |
| 12-08, round 2 | Work the small-output warning out from the recorded sizes; stop storing it | One run of 2026-12-02 was flagged at the old 0.2% limit. The limit is 0.05% now, but the stored flag kept the warning in `harness status`, kept `harness doctor` at FAIL, and kept the menu-bar icon on "needs attention" for five days | `crates/harness-cli/src/daemon/state.rs` (`RunRecord::tripped`); test `a_warning_stored_under_an_older_threshold_is_not_shown`; `harness doctor`: "PASS fast lane 13 runs on record"; the icon's spoken name went from "Harness: needs attention" to "Harness: running" | Fixed at the cause: a stored answer cannot go stale when it is not stored |
| 12-08, round 2 | Say verdicts in plain words (05 spec, "How a verdict reads") | `too-early` is a slug; the line is read by a person | `crates/harness-core/src/effect.rs` (`Verdict::as_str`); `harness nightly --repo ~/harness-scratch --dry-run`: "#6: too early to say (failed in 0 of 5 sessions before the merge, 0 of 10 after)"; `cargo test --workspace`: 0 failed | Done. Nothing reads the words back; the revert acts on the enum |
| 12-08, round 3 | Add a logo in the look of Ephor (ephor.dev), which the owner asked for | The repo and the app had no mark of their own | The look was read from the public page's own stylesheet: a rounded-square accent badge with a white line drawing, Schibsted Grotesk for the name, one letter drawn as an accent stroke. Files in `docs/brand/`, made by `docs/brand/make_logo.py`; five candidate drawings were rendered side by side before choosing | An H whose bar is an arch, in our own colour `#5046e5`; the n of "Harness" is the same arch. Nothing of Ephor's drawing is copied. On the README's first line, light and dark |
| 12-08, round 3 | Give `Harness.app` the mark as its icon | It had the blank default icon in Finder and Login Items | `menubar/AppIcon.icns` (made from `docs/brand/app-icon.svg` with `iconutil`); `menubar/bundle.sh` copies it and names it in `Info.plist`; `plutil -lint`: OK; `swift test --package-path menubar`: 16 tests, 0 failures | The menu-bar icon itself stays an SF Symbol, because it shows the state (04 spec §2) |

## Where it runs

This laptop: the `harness` binary in `~/.cargo/bin` (reinstalled), the launchd daemon (restarted) and `~/Applications/Harness.app` (rebuilt and restarted). The server is unchanged.

## Verification performed

- `cargo fmt --check`: clean. `cargo clippy --all-targets -- -D warnings`: clean. `cargo test --workspace` (after round 2): harness-cli 275 passed, harness-core 117 passed, server suites passed, 0 failed.
- `swift test --package-path menubar`: 16 tests, 0 failures.
- Running app: panel opened through the accessibility API, 0 unnamed elements, the picture is of the panel window only.
- Report: 13 pages, body ends on page 10, 47 references, 0 overfull boxes, 0 undefined citations.

Not run: VoiceOver's own voice; light mode in the running app; increased contrast.

## Follow-ups

- The owner fixes the GitHub account's billing so CI runs again.
- An outside review of this log and of the redesigned panel.

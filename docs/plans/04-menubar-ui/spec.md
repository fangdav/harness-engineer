# 04 — Menu-bar UI

**Status:** Approved 2026-12-02 (owner pre-approved finished specs on 2026-12-01) · **Date:** 2026-12-02 · **Depends on:** 02 (status), 03 (proposals) · **Architecture:** `../00-architecture/spec.md` · **Plan:** [`plan.md`](plan.md)

Claims are marked ✅ (verified in this session, with a `path:line`, a URL or a probe from §11), 📄 (cited by research) or ❓ (unverified, listed in §12), per rule 6. Line numbers are as of commit `0d60045`.

## 1. Goal

**A small macOS menu-bar app that shows what harness is doing on this laptop and which harness pull requests wait for review.** The owner's "done" for this part is: "the menu-bar app shows status and proposals".

v1 shows, and nothing more:

- **Status.** Whether the daemon is running, paused or not running. Queue size. Today's runs and their reported cost. The last run and what it said. Warnings. When the nightly run last started and the last few things it did.
- **Proposals.** Every open `harness` pull request on the repos this laptop has opted in to the nightly run: evidence count, title, kind, repo and number. A click opens it on GitHub.
- **Control.** Pause and Resume.

The app is a **thin view**. It holds no rules of its own. Everything it shows is printed by the `harness` CLI as JSON, and every action it takes is a `harness` command.

## 2. What the person sees

### In the menu bar (without opening anything)

One icon, and a number beside it when proposals wait.

| Icon | When |
|---|---|
| `checkmark.circle` | Running, nothing wrong |
| `pause.circle` | Paused, nothing wrong |
| `exclamationmark.triangle.fill` | The daemon is not running, the last run failed, the last nightly run failed, was refused or had a merge stopped (decision 17), there is a warning, a repo could not be read, `harness` itself could not be run, or status has not been refreshed for 2 minutes. A status failure shows at once, without waiting for GitHub (decision 15). |
| `circle.dotted` | Not checked yet (the first moment after launch) |

### In the panel (after a click)

| Line | Example | Comes from |
|---|---|---|
| Daemon | "Running" · "Paused. No runs start until you resume. Sessions keep queuing." · "Not running. Run `harness setup` in a terminal to start it." (red) | `daemon`, §4 |
| Tiles | Three in a row: "Queue 2 waiting", "Runs today 3 of 20" with a bar against the daily cap, "Cost today $0.42 reported". Under them, when anything waits, "1 due now, 1 retrying after a failure". | `waiting`, `due`, `retrying`, `runs_today`, `daily_cap`, `cost_today_usd` |
| Last run | "Last run: 2 Dec 2026 at 10:14, acme-shop, ok" then "filed: orders-tests-need-db-feature". Red when it failed. | `last_run` |
| Warnings | "condensed output is far smaller than usual; run `harness doctor`" and, since 2026-12-08, "a large transcript held too few readable prompts; run `harness doctor`" (orange, one line each). Since round 102 a span between two backticks is drawn as code, without the backticks, in the lines the CLI or GitHub's errors supply (warnings, failures, nightly lines); a pull request's title is not touched. Nothing else in such a line is read as markdown, and text whose backticks do not pair up around something on one line is left as it is (✅ `menubar/Sources/HarnessMenuBar/HarnessMenuBarApp.swift:204`, a Swift test) | `warnings` |
| Nightly | "Nightly: last started by the daemon on Dec 2, 2026" (the day in the Mac's own date style since 2026-12-08), then the lines the CLI marks `trouble` or `news` (`failed`, `refused`, `merge stopped`, `effect`, `opened`, `merged`, `would open`), each with a small picture, and the bookkeeping lines behind "N more lines". Left out when there has been no nightly run. | `nightly_last`, `nightly_actions` |
| Proposals | Heading "Proposals waiting for review (1)", "No proposals waiting", or "Proposals could not be checked" when none are listed and a repo could not be read. One row each: "Seen in 2 sessions · acme/shop #14", then the title, then the kind. | `harness proposals --json`, §4 |
| Problems | "acme/docs: gh pr list: …" (red) | `problems` |
| Buttons | **Pause** or **Resume**, and **Quit** | `harness pause`, `harness resume` |

The wording of the status lines follows `harness status` (✅ `render` at `crates/harness-cli/src/commands/status.rs:109`), so the terminal and the app say the same thing (`design.md` principle 5, ✅ `.agent/rules/design.md:15`).

## 3. How it is built

```
┌──────────────── Harness.app (Swift, about 340 lines) ───────────────┐
│  icon + count  ◄── Glance ◄── Model ◄── Harness.run(["status","--json"])     every 30 s
│  panel                                ◄── Harness.run(["proposals","--json"]) every 10 min, and on open
│  Pause / Resume ─────────────────────► Harness.run(["pause"]) / (["resume"])
└──────────────────────────────┬──────────────────────────────────────┘
                               │ runs the `harness` binary, reads its stdout
┌──────────────────────────────▼──────────────── harness CLI (Rust) ──┐
│  status --json     → the queue, runs.jsonl, nightly.jsonl, the paused marker, launchctl
│  proposals --json  → [slow_lane] repos → git remote → gh pr list --label harness --state open
│  pause / resume    → ~/.harness/state/paused
└─────────────────────────────────────────────────────────────────────┘
```

- **Two new CLI outputs, one new adapter function.** `harness status` gains `--json`. `harness proposals` is new, with `--json`. Both live in `harness-cli`. Nothing changes in `harness-core` or `harness-server`, and there is no new table or endpoint (rule 13, ✅ `AGENTS.md:46`).
- **The app talks to nothing but the `harness` binary.** It makes no network call, reads no file under `~/.harness`, and never sees the API key.
- **GitHub stays behind its one adapter** (rule 11, ✅ `AGENTS.md:41`). `gh` is run only by `crates/harness-cli/src/adapters/github.rs` (✅ `:1`). The new `open_prs` goes there.
- **The app's code lives in `menubar/`**, a SwiftPM package at the repo root, beside `crates/`. It is not a Cargo crate, so rule 9 (✅ `AGENTS.md:39`) is not touched: the app depends on no crate and no crate depends on it.

### Where the data already is

| Shown | Already computed at |
|---|---|
| Running, paused or not running | ✅ `status.rs:58`–`65` (the paused marker and `launchctl print`); the three-way choice is at ✅ `status.rs:110`–`116` |
| Queue counts | ✅ `status.rs:66`–`71` |
| Today's runs and reported cost | ✅ `status.rs:72`–`77`, from `runs.jsonl` (✅ `crates/harness-cli/src/daemon/state.rs:187`, `:210`) |
| Last run | ✅ `status.rs:78`–`90` |
| Tripwire warning | ✅ `status.rs:91`–`95`, text at ✅ `status.rs:16`; the unreadable-transcript warning's text is at ✅ `status.rs:17`, and both are chosen in `warnings` (✅ `status.rs:20`–`28`) |
| Nightly lines | ✅ `status.rs:97`–`105`: the day from `state::nightly_last` (✅ `state.rs:47`) and the last run's actions from `slow::recent_actions` (decision 17; "the last five" until 2026-12-08) (✅ `crates/harness-cli/src/commands/slow.rs:264`), which reads `~/.harness/logs/nightly.jsonl` (✅ `slow.rs:133`) and leaves fingerprints out. Printed at ✅ `status.rs:138`–`146` |
| Pause, resume | ✅ `status.rs:186`, `:191`; commands at ✅ `crates/harness-cli/src/main.rs:341`, `:347`. Pause also stops the nightly run (✅ `slow.rs:147`, and the daemon's own check at ✅ `crates/harness-cli/src/commands/daemon.rs:159`) |
| Opted-in repos | ✅ `crates/harness-cli/src/settings.rs:338`, read by `load_slow_lane` at `:344` (`[slow_lane] repos`) |
| A checkout's GitHub name | ✅ `crates/harness-cli/src/adapters/git.rs:69` (`origin_url`), ✅ `crates/harness-cli/src/slow_lane/mod.rs:133` (`repo_slug`) |
| Harness PRs | ✅ `github.rs:70` lists them by the `harness` label (✅ `github.rs:13`). The fields asked for already include `url` (✅ `github.rs:14`–`15`), and `ListedPr` keeps it since the build (✅ `crates/harness-cli/src/adapters/github.rs:47`; it did not when this was written) |
| Kind | The `harness:<kind>` label (✅ `kind_label` at `github.rs:179`; 03 spec ✅ `../03-slow-lane-signals/spec.md:266`) |
| Evidence count | The trailer's `sessions` list (✅ `crates/harness-core/src/change.rs:306`–`310`, parsed at `:330`) |

**Known limit.** "Running" means launchd has the job loaded (✅ `status.rs:59`–`65`), which is what `harness status` already reports. It does not prove the process is alive this second. launchd restarts it (`KeepAlive`, ✅ `crates/harness-cli/src/launchd.rs:19`).

## 4. The JSON contracts

One fixture file per contract, kept in `menubar/Tests/HarnessMenuBarTests/Fixtures/`. **The Rust test and the Swift test both read the same file**, so the two sides cannot drift apart without a test failing.

### `harness status --json`

```json
{
  "daemon": "running",
  "paused": false,
  "waiting": 2,
  "due": 1,
  "retrying": 1,
  "runs_today": 3,
  "daily_cap": 20,
  "cost_today_usd": 0.42,
  "last_run": {
    "at": "2026-12-02T10:14:00Z",
    "project": "acme-shop",
    "ok": true,
    "said": "filed: orders-tests-need-db-feature"
  },
  "warnings": [],
  "nightly_last": "2026-12-02",
  "nightly_actions": [
    {"project": "acme-shop", "what": "effect", "level": "news", "detail": "#14: helped (failed in 3 of 5 sessions before the merge, 0 of 10 after)"},
    {"project": "acme-shop", "what": "skipped", "level": "other", "detail": "in PR #12 (closed)"}
  ]
}
```

- `daemon` is `running`, `paused` or `not_running`, chosen exactly as `render` chooses its text (✅ `status.rs:110`–`116`): not loaded wins over paused.
- `paused` is the marker alone, so the button says the right thing even when the daemon is not running.
- `last_run` is `null` when there has been no run. `at` is RFC 3339 **with whole seconds**. ✅ The real run log writes fractions of a second (probe N1), and ✅ Swift's `.iso8601` date decoding read the whole-second form in the prototype's test (probe S2). Whether it reads fractions was ❓ when this was written, so the CLI does not send them (it does on macOS 26.7.3, §12).
- `warnings` is a list of ready-to-show sentences. It holds at most two: the tripwire sentence and, since 2026-12-08, the unreadable-transcript sentence (✅ `status.rs:20`–`28`; the JSON carries them at `status.rs:177`).
- `nightly_last` is the local date of the last nightly run the daemon started, as `YYYY-MM-DD`, or `null`. `nightly_actions` is what the **last** nightly run did, the most important first: `failed`, `refused` and `merge stopped`, then `effect` (whether a merged change helped), then `opened`, `merged` and `would open` (all of these, up to 20), then up to five lines of bookkeeping (`counts`, `scanned`, `skipped` and the rest). Each entry carries `level`: `trouble`, `news` or `other`. A log line with no time belongs to no run and is left out. Each has `project`, `what` and `detail`; `harness status` prints the same ones as `project what: detail` (changed 2026-12-08, decision 17).
- It carries counts, costs, a project slug and memory names only, the same as `harness status` (rule 2; ✅ `status.rs:30`).

### `harness proposals --json`

```json
{
  "proposals": [
    {
      "repo": "acme/shop",
      "number": 14,
      "title": "Add the db feature rule",
      "kind": "agents-rule-add",
      "sessions": 2,
      "url": "https://github.com/acme/shop/pull/14"
    }
  ],
  "problems": [
    { "repo": "acme/docs", "detail": "gh pr list: gh failed: gh: boom" }
  ],
  "note": null
}
```

- It reads the checkouts under `[slow_lane] repos`, the same list the nightly run uses (✅ `slow.rs:152`).
- For each one it runs `gh pr list --repo <owner/name> --label harness --state open --limit 1000 --json <the existing fields>`.
- **It never fails because of one repo.** A repo that cannot be read becomes a `problems` entry and the rest still list, the way a nightly run treats a repo (✅ `crates/harness-cli/src/slow_lane/nightly.rs:243`). The command exits 0.
- `kind` is the change kind named by the PR's `harness:<kind>` label, `policy` for a policy PR, or `unlabelled`.
- `sessions` is how many session ids the trailer holds, or 0 when there is no trailer. A `stale-removal` has none by design.
- `title` is text anyone with push access can write. It is cut to 200 characters as `list_prs` already does (✅ `github.rs:18`, `:83`; `crates/harness-core/src/text.rs:6`), and the app shows it as plain text, never as markdown.
- `note` is a sentence to show quietly, or `null`. Today it is set only when no repo is listed: "no repo is listed under [slow_lane] repos in ~/.config/harness/config.toml". That is not a failure, so it does not turn the icon into a warning.
- Without `--json` the command prints one line per pull request, for people at a terminal.
- A repo listed twice, or listed again through a worktree, is asked about once (decision 15).
- `url` is always `https://github.com/<owner>/<name>/pull/<number>`. A pull request whose link from `gh` is anything else is left out, and the repo gets one `problems` entry saying how many were (decision 15).
- `detail` is cut to 300 characters. In `harness status --json`, `said` and each field of a `nightly_actions` entry are cut to 200. Cutting also replaces control characters with spaces (decision 15).

### Refresh

- Status: at launch, every 30 seconds, when the panel opens, and after Pause or Resume.
- Proposals: at launch, every 10 minutes, and when the panel opens. It is the only call that goes to the network.
- The two never wait for each other, each has at most one call in flight, and each call is stopped after a time limit: 20 seconds for status, Pause and Resume, 150 seconds for proposals (decision 15).
- Each section of the panel says "as of" the time its data arrived.

### Finding `harness` and `gh`

An app started from Finder or Login Items gets a short `PATH`. This is the same trap the daemon has (✅ `.agent/rules/debugging.md:23`); the daemon now passes a widened `PATH` to its own nightly commands (✅ `crates/harness-cli/src/commands/daemon.rs:217`).

- The app looks for `harness` in `~/.cargo/bin`, `/opt/homebrew/bin` and `/usr/local/bin`, in that order. `HARNESS_BIN` overrides this, for tests.
- It puts the same three folders at the front of the child's `PATH`, because `harness` runs `gh` by name (✅ `github.rs:21`–`26`).
- ✅ Probe S4: started with an empty environment, the prototype still ran its `harness` and gave it `PATH=~/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin`.
- If `harness` is not found, the panel says so and names the three folders.

## 5. The UI shell

**Decision: a native Swift `MenuBarExtra` app, built with SwiftPM, with no dependencies.**

What is installed on this Mac (probe T1): Swift 6.4.2, Xcode 27.2, Node 24.5.0, cargo 1.100.0, gh 2.82.0. `cargo tauri` is **not** installed. No menu-bar host such as SwiftBar or xbar is in `/Applications`.

| Option | New code | New dependencies | Builds here today | Why or why not |
|---|---|---|---|---|
| (a) Tauri 2 tray app | Rust commands, plus an HTML/CSS/JS front end, plus Tauri config | The Tauri CLI (not installed), the `tauri` crate tree, a web view | No, not without installing the CLI | The UI would be web code, a third language here. The owner would not be writing more Rust, only more glue. The heaviest build of the three. |
| **(b) Swift `MenuBarExtra`** | ✅ 340 lines of Swift in the prototype (probe S1) | **None.** SwiftUI ships with macOS. | ✅ Yes (probes S1–S4) | The system's own API for exactly this. Light and dark mode and contrast come from system colours (larger text does not: the panel does not grow with a text-size setting, see the accessibility section below). All the rules stay in Rust. |
| (c1) Rust `tray-icon` + `tao` inside the workspace | About the same amount, in Rust | ✅ 93 more crates in the tree (probe R1) | Not tried | Stays in Rust and inside the cargo gate. But it gives a plain native menu only, pulls a large Objective-C bridge into the workspace, and its event-loop code is the macro-heavy kind `conventions.md` steers away from (✅ `.agent/rules/conventions.md:7`). |
| (c2) A SwiftBar or xbar plugin script | The least: a short script | A third-party app every teammate must install and trust | No, none installed | Fewest lines, but it adds a moving part we do not control, and its layout, colours and refresh are that app's, not ours. |

Reasons for (b), in order:

1. **Fewest moving parts that we own end to end** (rule 12, ✅ `AGENTS.md:45`). No dependency to install, pin or update.
2. **It is verified on this Mac today.** It builds, its tests pass, the bundle launches, and it runs `harness` from an empty environment.
3. **It does not compete with the owner learning Rust.** Every rule (what counts as running, what a proposal is, the wording of warnings) stays in Rust and is tested there. The Swift is a view over JSON. A Tauri app would add JavaScript and a Rust tray would add Objective-C bridging; neither teaches plain Rust.
4. **`design.md` asks for light and dark from the start.** System colours give both with one table.

The cost, stated plainly: a second language and a second build tool in the repo. The cargo gate does not see `menubar/`. So changes under `menubar/` have their own gate, `swift test --package-path menubar` (plan Task 5 adds it to `AGENTS.md`).

This **reopens** the earlier line "Built with Tauri 2" (rule 8). See decision 5.

### Requirements

- macOS 13 or newer. ✅ The prototype compiled for `arm64-apple-macos13.0` with `MenuBarExtra` (probe S1).
- ✅ Builds with Xcode 27.2 installed. The Command Line Tools alone are enough to build it, though not to run its tests (§12).

## 6. Design

How v1 meets `.agent/rules/design.md`:

| Principle | In v1 |
|---|---|
| Evidence before claims (✅ `design.md:11`) | Each proposal row puts "Seen in N sessions" above the title. The full evidence table is one click away in the PR body. |
| Undo is visible (✅ `design.md:12`) | Pause turns into Resume in the same place. Every harness PR body has a "How to undo" section (✅ `change.rs:501`), and the row's tooltip says so. |
| Plain language (✅ `design.md:13`) | The lines read as sentences. No ids except the PR number a person would search for. |
| Quiet by default (✅ `design.md:14`) | No notifications, no sounds, no badge animation. One icon and one number. |
| Same content in every channel (✅ `design.md:15`) | The status lines mirror `harness status`. A proposal row shows fields in the PR's own order: why, then what. |
| Failures are shown (✅ `design.md:28`, a proposed invariant) | A stopped daemon, a failed run, a warning, an unreadable repo and a missing `harness` each turn the icon into a warning and say why in the panel, in red or orange. |

### Tokens

**All colours, text styles, distances and icon names are in one file: `menubar/Sources/HarnessMenuBar/Tokens.swift`.** No view names a colour, font or number directly, except `Color.clear`, which draws nothing and is used once to measure the report's height.

- Colours are system colours only (`primary`, `secondary`, the accent colour, `green`, `orange`, `red`), and two fills made from `primary` at low opacity. The system swaps them for dark mode and for increased contrast, so there is one table, not two.
- Text styles are system styles (`headline`, `body`, `caption`). ~~So they follow the person's text size.~~ Corrected 2026-12-07: ✅ they do not. The panel with 40 proposals drew the same pixels, 593 points tall, at `.dynamicTypeSize(.large)` and at `.accessibility5` in a throwaway test on macOS 26.7. ❓ Whether the Accessibility text-size setting reaches the app some other way was not tried, because it changes the owner's system setting. Larger text is therefore not a feature of the panel; display scaling and zoom still apply.
- Icons are SF Symbols, which draw as template images in the menu bar.

Light and dark are both checked by screenshot in acceptance D7.

## 7. Install and start at login

- **Install.** `bash menubar/bundle.sh` builds a release binary and wraps it in `~/Applications/Harness.app`. The bundle exists for two reasons: `LSUIElement` hides the Dock icon, and Login Items accepts an app.
- **Start.** `open ~/Applications/Harness.app`. To restart it, wait until the old copy is gone before `open`: ✅ on 2026-12-07, `kill` followed at once by `open` failed with `_LSOpenURLsWithCompletionHandler() failed with error -600` and started no new copy (1 of 3 tries), because the system still listed the dying copy. Nothing in the product restarts the app this way.
- **Start at login: v1 adds no code for it.** A person who wants it adds `Harness.app` once under System Settings → General → Login Items. See decision 7.
- **No Apple Developer account and no notarization in v1.** Each teammate builds the app on their own Mac from the repo. See decision 4.

## 8. Not in v1

Each of these waits for a named reason, not a date.

| Left out | Until |
|---|---|
| Approve, merge or reject buttons | The owner wants to act without leaving the app. GitHub's page already does all three (decision 1). |
| Notifications | A real case where the icon and the count were missed (decision 3). |
| Team-wide fast-lane activity | A server endpoint exists for it. None does, and v1 adds none (decision 2). |
| "Open the latest digest" | Never, as written: 03 decided there is no digest file (✅ `../03-slow-lane-signals/spec.md:347`). |
| A signed, downloadable app with an updater | Sub-project "Distribute" (decision 4). |
| Registering itself as a login item | The app is signed (decision 7). |

## 9. Testing

| Surface | Kind | Covers |
|---|---|---|
| `status::json` | Rust unit test against the shared fixture | The whole JSON; not loaded beats paused; the tripwire becomes a warning; no run gives `null`; the nightly day and lines; whole seconds |
| `github::open_prs` | Rust test with the existing fake `gh` (✅ `github.rs:336`) | The exact `gh` arguments; kind from the label; sessions from the trailer; a PR with no label or trailer |
| `proposals::gather` | Rust unit test with a fake runner, against the shared fixture | A repo that fails does not stop the others; no listed repo is a note; a checkout with no GitHub remote is a problem |
| Swift decoding | `swift test` against the same two fixtures | Both contracts decode; JSON in another shape is one plain sentence |
| Finding `harness` | `swift test` | Order of the three folders; the override; none found |
| `Glance` | `swift test` | Each icon state and the count |
| The panel itself | Manual acceptance D1–D8, with screenshots | Rule: a UI change is verified by looking at it |

Fixtures are synthetic (rule 3): the invented `acme-shop` project and `acme/shop` repo.

## 10. Decision log

All dated 2026-12-02. The owner's instruction of 2026-12-01 was to resolve each open question with a recorded reason and treat the finished spec as approved.

| # | Question | Decision | Reason |
|---|---|---|---|
| 1 | Does Approve mean merge the PR, or only mark it ready? (was open question 1) | **Neither. v1 has no Approve or Reject. A click opens the PR on GitHub.** This narrows the earlier "Review" goal and says so (rule 8). | "Done" is "shows status and proposals". Merging is a high-risk act that `design.md` wants confirmed, and GitHub's page already shows the diff and the evidence and has merge and close. A closed PR's last comment is already how 03 learns a rejection (✅ `../03-slow-lane-signals/spec.md:31`), so an in-app Reject would need its own reason box to do the same job. |
| 2 | Team-wide activity or only this teammate's? (was 2) | **Status is this laptop's. Proposals are every open harness PR on the repos this laptop opted in, whoever's laptop opened them.** | Status comes from local files. Proposals come from GitHub by label, so they are team-wide for free. Team-wide run activity would need a server endpoint that nothing else needs (rule 13). |
| 3 | Which events interrupt? (was 3) | **None. No notifications in v1.** The icon changes and a count appears. | Quiet by default (✅ `design.md:14`). The nightly run opens at most 2 PRs a night and none while 3 are open (✅ `../03-slow-lane-signals/spec.md:347`), and GitHub already notifies reviewers. Notifications also need a permission prompt and more code. |
| 4 | An Apple Developer account: whose, and when? (was 4) | **None in v1. Each teammate builds the app locally with `bash menubar/bundle.sh`.** Revisit in "Distribute". | 📄 Notarization needs the $99/yr programme (`docs/research/2026-09-30-harness-engineer-forms.md:78`), and it only matters for an app people download. ✅ A locally built, unsigned bundle started here without being blocked (probe S3). Every teammate already builds `harness` with cargo, so building one more thing is no new kind of step. |
| 5 | Which UI shell? Reopens "Built with Tauri 2" (rule 8). | **Swift `MenuBarExtra`, SwiftPM, no dependencies.** | §5. Tauri is not installed and would add a web front end; the Swift shell builds and runs here today with nothing to install. |
| 6 | Where do the rules live? | **In the CLI. `harness status --json` and `harness proposals --json` print everything; the app only draws it.** One exception: choosing the icon (`Glance`) is in Swift, and tested there. Which nightly lines matter is the CLI's `level` field (`trouble`, `news`, `other`) since 2026-12-08; Swift only picks the picture for each. | One source of truth for what "running" or "a proposal" means, tested in Rust. The icon also has to show that `harness` itself could not run, which only the app can know. |
| 7 | Start at login? | **No code for it in v1. The person may add `Harness.app` to Login Items by hand.** | Zero code, visible and reversible in System Settings, and no second LaunchAgent to install, check in `doctor` and remove. `SMAppService` would be one line, but whether it works for an unsigned local build is ❓. |
| 8 | When to build? Reopens "when proposal volume makes hand review tedious, not before" (rule 8). | **Now.** | The owner asked for it on 2026-12-01 as part of "done". Two real harness PRs are open (probe N2), so there is something real to show. |
| 9 | One CLI call or two? | **Two: `status --json` (local, fast) and `proposals --json` (network).** | Status must refresh often and never wait on GitHub. Mixing them would make a slow network freeze the status line. |
| 10 | Reuse `list_prs` or add a function? | **Add `github::open_prs`, sharing the `gh` call with `list_prs` through one private helper. `PastPr` is not changed.** | `PastPr` is built in many places (probe N3), and every one would need the new field for something only this command reads. Asking only for open PRs is also less to fetch. |
| 11 | Which repos does `harness proposals` cover? | **`[slow_lane] repos`, nothing else, and no `--repo` flag.** | It is the list of repos this laptop opens PRs on (✅ `settings.rs:338`). The app passes no arguments, so a flag would have no caller (rule 13). |
| 12 | How is the kind shown? | **As the slug on the PR's label, for example `agents-rule-add`.** | It is the same word the person sees on GitHub. A second, friendlier name would be one more table to keep in step. The title already says what the change is in plain words. |
| 14 | Does the panel show the nightly run? (Which lines: superseded by decision 17.) | **Yes: the day it last started and the last five actions, exactly as `harness status` prints them.** | 03 added these lines to `harness status` on 2026-12-02 (✅ `status.rs:138`–`146`). They are already made, so showing them is two JSON fields and a few view lines, and the terminal and the app keep saying the same thing (✅ `design.md:15`). They are small and grey, so the panel stays quiet. |
| 13 | Where does the app's code go? | **`menubar/` at the repo root.** | It is not a crate, so `crates/` would be wrong. Plan Task 5 adds the row to `architecture.md` and the folder to `conventions.md`. |
| 15 | What changes after the code review of 2026-12-02? (2 bugs, 10 risks; line numbers as of the review-fix commits) | **Time limits, independent refresh, a sign of stale data, links and long text checked in Rust, and a panel of bounded height.** (a) The app stops a `harness` command after 20 s (status, Pause, Resume) or 150 s (proposals), and reads its stdout and stderr at the same time (✅ `menubar/Sources/HarnessMenuBar/Harness.swift:92`, `:106`, `:168`). (b) The refresh loop starts status and proposals without waiting for either, and each has at most one call in flight (✅ `menubar/Sources/HarnessMenuBar/HarnessMenuBarApp.swift:29`, `:59`). (c) Each section says "as of HH:mm" (✅ `:233`). A status older than 2 minutes, or a failed status before GitHub has answered, shows the warning icon (✅ `:90`, `:117`). (d) `harness proposals` asks about each repo once (✅ `crates/harness-cli/src/commands/proposals.rs:80`), keeps a pull request only when its link is exactly `https://github.com/<owner>/<name>/pull/<number>`, compared without case, and reports the rest as one problem (✅ `:92`). It says why git could not read a checkout, and names a macOS permission refusal plainly (✅ `:46`). The app opens only `https` links on `github.com` (✅ `menubar/Sources/HarnessMenuBar/Harness.swift:52`). (e) `said`, each nightly line and each problem `detail` are cut in Rust, and `cut` replaces control characters with spaces (✅ `crates/harness-cli/src/commands/status.rs:14`, `crates/harness-cli/src/commands/proposals.rs:16`, `crates/harness-core/src/text.rs:6`). (f) The panel shows at most 8 proposals and then "and N more", at most 3 lines of any text someone else wrote, and its report is at most 520 pt tall (`menubar/Sources/HarnessMenuBar/Tokens.swift:37`), which keeps the whole panel under 600 pt (a Swift test asserts it): the report scrolls and the buttons stay (✅ `menubar/Sources/HarnessMenuBar/HarnessMenuBarApp.swift:142`, `:423`; `menubar/Sources/HarnessMenuBar/Tokens.swift:40`). A failed Pause or Resume keeps the last status and shows its error beside the button (✅ `menubar/Sources/HarnessMenuBar/HarnessMenuBarApp.swift:79`, `:177`). (g) `bundle.sh` takes no argument and stops while the app is running (✅ `menubar/bundle.sh:5`, `:9`). | A hung `harness` froze the panel with no sign of it, and a slow GitHub delayed status. A repo listed twice gave two rows with one id. An empty link made the whole list unreadable, and any link at all would have been opened on a click. Text of any length could push the buttons off the screen. The rules stay in Rust (decision 6). Two checks are in Swift because only the app can make them: how old its own data is, and a last look at a link at the moment of the click. The link rule is stricter than "starts with the repo's pull path" so that nothing can follow the number. |
| 16 | Should the app check the `harness` it runs? (review finding 10) | **No. It runs the first `harness` in `~/.cargo/bin`, `/opt/homebrew/bin` or `/usr/local/bin`, or `HARNESS_BIN`, and trusts those folders.** | Anyone who can write to those folders, or set the app's environment, can already run code as this person. A check here would add code and protect nothing. |

| 17 | Which nightly lines does status show? Reopens decision 14 (rule 8), 2026-12-08. | **The last run's lines, the most important first, as objects with `project`, `what` and `detail`: every line that matters (up to 20), then up to five of bookkeeping.** After the outside review of 2026-12-08: a limit of six over everything could still hide a line that matters behind six others, `refused` and `merge stopped` count as trouble, the last run is the lines at the end of the file with one time, and a nightly run with trouble turns the menu-bar icon into the warning. | Decision 14 showed the last five lines of the log. ✅ A run writes its `effect` verdicts first and eight lines in all on the scratch repo (`~/.harness/logs/nightly.jsonl`, run of 2026-12-07), so the verdict on a merged change, the one line that answers "did it help", was never shown. The app needs `what` apart from the text to give the verdict its own place, and reading it out of a sentence in Swift would be a rule in Swift (decision 6). ✅ `crates/harness-cli/src/commands/slow.rs` (`recent_actions`), with a test that a verdict is not pushed out by the lines after it. |
| 18 | How is the panel laid out? Reopens the line-by-line panel of §2 (rule 8), 2026-12-08. | **A heading with the state and a coloured mark; three tiles (queue, runs today with a bar against the daily cap, reported cost); the last run and warnings each with a mark; the nightly lines as in decision 17; each proposal as a card with the evidence line, the title, the kind as a tag and an arrow.** The words are the same as `harness status` (design principle 5); only the arrangement changed. | The owner asked on 2026-12-08 for a better-looking interface. The first panel was eleven lines of text of one weight, and the bookkeeping lines of the nightly run took as much room as the proposals. The new tokens are still system colours, text styles and SF Symbols, all in `Tokens.swift`; the fills are the text colour at low opacity, so light and dark still share one table. ✅ Checked in the running app in dark mode and by an off-screen render in light mode (`panel-live.png`, `panel.png`); every element has a spoken name (accessibility API walk, 0 unnamed). Added the same day: when the daemon runs but the icon warns for something in status (a failed last run, a warning, nightly trouble), the heading shows the warning mark and "Something below needs a look.", so the panel does not answer a warning icon with a green tick. |
| 19 | How does a person get the rest of a line the panel cut? 2026-12-08. | **Its tooltip shows it and a right-click copies it.** One place does both (`external` in `HarnessMenuBarApp.swift`), for the status lines, warnings, nightly lines and proposal problems. What they give is the line as the CLI prints it, which is already cut: 200 characters for what a run said and for each part of a nightly line (`status.rs`), 300 for a proposal problem (`proposals.rs`). A proposal row has neither: a click opens its pull request. | A button per line would cost panel height on every row for something rarely needed; `harness status` prints the same text for anyone in a terminal. |

## 11. Probes run for this spec

On this Mac, 2026-12-02. The prototype lived in a scratch folder and is not committed; the plan carries its code.

| # | Probe | Result |
|---|---|---|
| T1 | `cargo tauri --version`, `swift --version`, `xcodebuild -version`, `node --version`, `gh --version`, `cargo --version`; a look in `/Applications` for a menu-bar host | `error: no such command: tauri`. Swift 6.4.2. Xcode 27.2. Node v24.5.0. gh 2.82.0. cargo 1.100.0. No SwiftBar or xbar. |
| S1 | A SwiftPM package (tools version 5.9, `platforms: [.macOS(.v13)]`) with the plan's three source files; `swift build -c release` | Builds. 340 lines of Swift. No dependency. The compiler ran with `-target arm64-apple-macos13.0`. |
| S2 | `swift test` with the two fixture files as test resources | 5 tests, 0 failures: both contracts decode (the date too), wrong-shape JSON gives the plain sentence, the binary search order, every `Glance` state. `@testable import` of the executable target works. |
| S3 | The plan's `bundle.sh`, then `open -n Harness.app` with `HARNESS_BIN` set to a script that prints the fixtures and logs its arguments | `plutil -lint` passes. The process started and stayed up, so nothing blocked the unsigned local build. The log shows `status --json` then `proposals --json`, so the icon's refresh loop runs without the panel being opened. |
| S4 | The same, started as `env -i /usr/bin/open -n --env HARNESS_BIN=… Harness.app` | The child saw `PATH=~/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin`. A plain `open` from a terminal passes the terminal's whole `PATH`, so it does **not** test this. |
| S5 | `osascript -e 'tell application "System Events" to tell process "HarnessMenuBar" to click menu bar item 1 of menu bar 2'` | Returned the menu-bar item with no error, so the click was accepted. |
| S6 | `screencapture -x` right after S5 | An all-black image. The display was asleep, or this terminal has no Screen Recording permission. **So no one has yet seen the panel drawn.** |
| R1 | A scratch crate with `cargo add tray-icon tao`, then `cargo tree --prefix none --target aarch64-apple-darwin`, unique lines | 94 lines, so 93 crates besides the scratch crate. tray-icon 0.27.0, tao 0.38.0. Not built. |
| N1 | The last lines of `~/.harness/logs/nightly.jsonl`; `harness status` | Times are written like `2026-12-01T20:36:46.039188Z`. Status printed `daemon running`, `queue 3 waiting (0 due now, 0 retrying after a failure)`, `today 5 of 20 runs, reported cost $0.10`, a `last run` line, then `nightly    last started by the daemon on 2026-12-02` and five action lines. |
| N2 | `gh pr list --repo <the scratch repo> --label harness --state open --json number,title,labels,url,createdAt` | Two open PRs: number 1 with labels `harness` and `harness:agents-rule-add`, and number 2 with `harness` and `harness:stale-removal`. |
| N3 | `grep -rn "PastPr {" crates` | 9 places built a `PastPr`, besides its definition, at commit `e0d58b1`. |
| N4 | `grep slow_lane ~/.config/harness/config.toml` | `[slow_lane] repos` lists one checkout, the scratch repo's. So `harness proposals` will find the two PRs with no setup. |

## 12. Unverified

| Claim | Why unverified | Settled by |
|---|---|---|
| ~~The panel looks right in light and dark mode~~ | Settled 2026-12-08: seen in the running app in dark ([panel-live-round10.png](panel-live-round10.png), with trouble and paused beside it) and in light ([panel-live-light.png](panel-live-light.png); the app was started with `-NSRequiresAquaSystemAppearance YES`, which makes that one app light) | Done |
| ~~A click on a proposal row opens the browser~~ | Settled 2026-12-08: pressing the row for pull request 5 in the running app brought the browser to the front with that pull request as its front tab (change log of 2026-12-08, round 11) | Done |
| ~~The Pause button changes the real marker file~~ | Settled 2026-12-08: Pause in the running app made `~/.harness/state/paused`, Resume removed it (change log of 2026-12-08, round 10) | Done |
| ~~The Rust code in the plan compiles as written~~ | Settled: the code is built and passes the cargo gate | Done |
| `gh` finds its login when `harness` is started by an app that Login Items started | Settled for an app started with `open` 2026-12-08: the app, started that way and not from a shell, listed the two real open pull requests ([panel-live-round10.png](panel-live-round10.png)). A start by Login Items itself was not tried | Adding the app to Login Items and looking after a login |
| ~~Swift's `.iso8601` decoding rejects fractional seconds~~ | Checked 2026-12-08 and wrong on this Mac: on macOS 26.7.3 a `JSONDecoder` with `.iso8601` decoded both `2026-12-02T10:14:00Z` and `2026-12-02T10:14:00.123Z`. Older systems, down to the macOS 13 the app allows, were not tried | Still not needed: the CLI sends whole seconds (§4) |
| ~~The Command Line Tools alone can build the app~~ | Settled 2026-12-08 on this Mac with `DEVELOPER_DIR=/Library/Developer/CommandLineTools` (Swift 6.3.3): `swift build --package-path menubar -c release` ended "Build complete!". `swift test` does not run there ("no such module 'XCTest'"), so the tests need Xcode. A Mac that never had Xcode was not tried | Done for the build |
| `SMAppService` works for an unsigned local build | Not tried | Only matters if decision 7 is reopened |
| Tauri's tray, autostart, notification and updater plugins (📄 `docs/research/2026-09-30-harness-engineer-forms.md:113`) | Research claim, not re-checked | Not needed after decision 5 |

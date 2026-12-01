# 04 — Menu-bar UI: Implementation Plan

> **For agentic workers:** work this plan task by task, in order. Steps use checkbox (`- [ ]`) syntax for tracking. Each task ends with its gate and a commit.

**Goal:** A menu-bar icon on the owner's Mac shows whether harness is running, and its panel shows the real status and the real open harness pull requests, with Pause and Resume that change the real state.

**Architecture:** The app is a thin view over the `harness` CLI.
- `harness status --json` and a new `harness proposals --json` print everything the app shows (Rust, in `harness-cli`).
- `menubar/` is a SwiftPM package with no dependencies. It runs those two commands, decodes the JSON and draws it. Pause and Resume run `harness pause` and `harness resume`.
- One fixture file per JSON contract, read by both the Rust test and the Swift test.

**Tech Stack:** what 02 and 03 use on the Rust side, with **no new crates**. Swift 6.4.2 with Xcode 27.2 (SwiftPM tools version 5.9, Swift 5 language mode), SwiftUI `MenuBarExtra`, macOS 13 or newer. gh 2.82.0.

**Spec:** [`spec.md`](spec.md), approved 2026-12-02. Its §10 decision log and §11 probes are the reasons behind this plan. Line numbers below are as of commit `0d60045`.

**The Swift in this plan was built and tested in a scratch prototype** (spec §11, probes S1–S4): it compiles, its 5 tests pass, and the bundle runs. **The Rust in this plan was not compiled** (this was a docs-only task). If a compile error shows small drift, fix it minimally **without changing behaviour**, and note it in the task's commit message.

## Global Constraints

Every task implicitly includes these.

**Code and layout**
- Rust changes stay in `harness-cli`. `harness-core` and `harness-server` are **not touched**. No new table, endpoint or crate (rule 13).
- `gh` is run only by `crates/harness-cli/src/adapters/github.rs` (rule 11).
- Follow the existing shapes: paths hang off `Home` (`crates/harness-cli/src/settings.rs:6`), external commands go through an injected `Runner` in tests (`crates/harness-cli/src/process.rs:11`), a `gather` that reads and a pure function that prints (`crates/harness-cli/src/commands/status.rs:33`, `:73`).
- No `unwrap()`/`expect()` outside tests.
- The app runs no program but `harness`, makes no network call, and reads no file under `~/.harness` or `~/.config/harness`.
- No view names a colour, font, distance or icon directly. They come from `menubar/Sources/HarnessMenuBar/Tokens.swift`.

**Gates** (rule 16)
- Rust: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace && cargo sqlx prepare --workspace --check`.
- Swift: `swift test --package-path menubar`.
- A UI change is not done until someone has looked at it in the running app (Task 6).
- Commit after each task with a clear message ending in `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`.

**Privacy and safety**
- The JSON carries counts, costs, project slugs, memory names, PR titles and URLs only (rule 2). No transcript text, no key.
- Tests and fixtures are synthetic (rule 3): the invented `acme-shop` project and `acme/shop` repo.
- A PR title is text a stranger may have written. The CLI cuts it to 200 characters and the app shows it as plain text.

**Fixed numbers (spec §4)**
- Status refresh every 30 s. Proposals refresh every 10 minutes (every 20th tick) and when the panel opens.
- `harness` is looked for in `~/.cargo/bin`, `/opt/homebrew/bin`, `/usr/local/bin`, in that order.
- Panel width 360 points.

## Review Focus

Inputs the spec implies but no task would otherwise test. Each has a test or a check in the task that owns it.

1. **The app is started by Finder, not a terminal.** Its `PATH` is short, so `harness` and `gh` are not on it. (Task 3: `test_the_binary_is_found_without_a_shell_path`; Task 6: D1 starts the app with an empty environment.)
2. **Not loaded and paused at once.** The daemon line must say "not running", and the button must still say Resume. (Task 1: `json_says_not_running_before_paused…`; Task 4: `test_the_glance_shows_failure_pause_and_the_count`.)
3. **One repo cannot be read.** The others must still list, and the failure must be shown. (Task 2: `one_repo_failing_is_a_problem_and_the_rest_still_list`.)
4. **No repo is opted in.** That is not a failure and must not turn the icon into a warning. (Task 2: `no_listed_repo_is_a_note_not_a_problem`.)
5. **A PR a person edited.** No kind label, no trailer, a very long title. (Task 2: `open_prs_asks_for_open_ones_and_reads_kind_evidence_and_link`.)
6. **The run log's times have fractions of a second.** The JSON must not. (Task 1: the same test as item 2.)
7. **The CLI and the app were built from different commits.** The panel must say so in one sentence, not show a decoding error. (Task 3: `test_json_in_another_shape_is_a_plain_failure`.)
8. **`harness` itself is missing or fails.** The icon is a warning and the panel says why. (Task 4: the `Glance` test; Task 6: D6.)

---

## File Structure

```
crates/harness-cli/src/
  main.rs                    # CHANGED  `status --json`, `proposals [--json]`
  adapters/github.rs         # CHANGED  listed() helper, Proposal, open_prs(); ListedPr keeps url
  commands/mod.rs            # CHANGED  pub mod proposals
  commands/status.rs         # CHANGED  json(), TRIPWIRE_WARNING
  commands/proposals.rs      # NEW  Proposals, Problem, gather(), render()
menubar/
  Package.swift              # NEW
  .gitignore                 # NEW  .build/
  bundle.sh                  # NEW  builds ~/Applications/Harness.app
  Sources/HarnessMenuBar/
    Harness.swift            # NEW  Status, Proposals, Harness.run / decode / load
    Tokens.swift             # NEW  every colour, text style, distance and icon
    HarnessMenuBarApp.swift  # NEW  Model, Glance, Panel, the MenuBarExtra scene
  Tests/HarnessMenuBarTests/
    HarnessMenuBarTests.swift    # NEW
    Fixtures/status.json         # NEW  the `status --json` contract (read by Rust and Swift tests)
    Fixtures/proposals.json      # NEW  the `proposals --json` contract (read by Rust and Swift tests)
AGENTS.md, .agent/rules/{design,architecture,conventions,testing}.md   # CHANGED (Task 5)
docs/plans/README.md, docs/plans/change_logs/                          # CHANGED / NEW (Task 6)
```

Laptop files at run time:

```
~/Applications/Harness.app                 the app bundle (built locally, not signed)
~/.harness/state/paused                    still the only pause switch
```

---

### Task 1: `harness status --json`

**Files:**
- Create: `menubar/Tests/HarnessMenuBarTests/Fixtures/status.json`
- Modify: `crates/harness-cli/src/commands/status.rs`, `crates/harness-cli/src/main.rs`

**Interfaces:**
- Produces: `status::json(&Status) -> serde_json::Value`, the `--json` flag, and the fixture file that Task 3 decodes.

- [ ] **Step 1: Write the contract fixture**

`menubar/Tests/HarnessMenuBarTests/Fixtures/status.json`. It is the JSON of the `status()` value the existing tests use (`status.rs:135`):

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
  "nightly_last": null,
  "nightly_actions": []
}
```

- [ ] **Step 2: Write the failing tests**

In `status.rs`'s test module:

```rust
    #[test]
    fn json_is_exactly_what_the_menu_bar_app_decodes() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../menubar/Tests/HarnessMenuBarTests/Fixtures/status.json"
        ))
        .unwrap();
        assert_eq!(json(&status()), fixture);
    }

    #[test]
    fn json_says_not_running_before_paused_and_keeps_whole_seconds() {
        let paused = json(&Status {
            paused: true,
            ..status()
        });
        assert_eq!(paused["daemon"], "paused");
        assert_eq!(paused["paused"], true);
        let got = json(&Status {
            paused: true,
            daemon_loaded: false,
            tripwire: true,
            last_run: Some((
                "2026-12-02T10:14:00.039188Z".parse().unwrap(),
                "acme-shop".into(),
                false,
                "HTTP 403".into(),
            )),
            nightly_last: Some("2026-12-02".parse().unwrap()),
            nightly_actions: vec!["acme-shop skipped: in PR #12 (closed)".into()],
            ..status()
        });
        assert_eq!(
            got,
            serde_json::json!({
                "daemon": "not_running",
                "paused": true,
                "waiting": 2,
                "due": 1,
                "retrying": 1,
                "runs_today": 3,
                "daily_cap": 20,
                "cost_today_usd": 0.42,
                "last_run": {"at": "2026-12-02T10:14:00Z", "project": "acme-shop", "ok": false, "said": "HTTP 403"},
                "warnings": ["condensed output is far smaller than usual; run `harness doctor`"],
                "nightly_last": "2026-12-02",
                "nightly_actions": ["acme-shop skipped: in PR #12 (closed)"],
            })
        );
        let never = json(&Status {
            last_run: None,
            ..status()
        });
        assert_eq!(never["last_run"], serde_json::Value::Null);
    }
```

Run: `cargo test -p harness-cli json_`. Expected: does not compile, `json` is not defined.

- [ ] **Step 3: Implement**

In `status.rs`. The warning sentence moves to one constant, so the terminal and the JSON cannot say different things:

```rust
const TRIPWIRE_WARNING: &str = "condensed output is far smaller than usual; run `harness doctor`";

/// What `harness status --json` prints, for the menu-bar app (04 spec §4). The same facts as
/// `render`, so the terminal and the app agree.
pub fn json(s: &Status) -> serde_json::Value {
    let daemon = if !s.daemon_loaded {
        "not_running"
    } else if s.paused {
        "paused"
    } else {
        "running"
    };
    let warnings: Vec<&str> = s.tripwire.then_some(TRIPWIRE_WARNING).into_iter().collect();
    serde_json::json!({
        "daemon": daemon,
        "paused": s.paused,
        "waiting": s.waiting,
        "due": s.due,
        "retrying": s.retrying,
        "runs_today": s.runs_today,
        "daily_cap": s.daily_cap,
        "cost_today_usd": s.cost_today_usd,
        // Whole seconds: the app's date reader is only known to read that form (04 spec §4).
        "last_run": s.last_run.as_ref().map(|(at, project, ok, said)| serde_json::json!({
            "at": at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            "project": project,
            "ok": ok,
            "said": said,
        })),
        "warnings": warnings,
        "nightly_last": s.nightly_last.map(|day| day.to_string()),
        "nightly_actions": s.nightly_actions,
    })
}
```

In `render` (`status.rs:99`–`103`), print the same constant:

```rust
    if s.tripwire {
        out.push_str(&format!("warning    {TRIPWIRE_WARNING}\n"));
    }
```

In `main.rs`, `Status` (`:72`) becomes:

```rust
    /// Show the fast lane: the daemon, the queue, today's runs and their reported cost
    Status {
        /// Print JSON instead of text (the menu-bar app reads this)
        #[arg(long)]
        json: bool,
    },
```

and its arm (`:304`):

```rust
        Cmd::Status { json } => {
            let status = commands::status::gather(&home, chrono::Utc::now(), &mut run)?;
            if json {
                println!("{}", commands::status::json(&status));
            } else {
                print!("{}", commands::status::render(&status));
            }
        }
```

Keep the doc comment that `Status` has today; only the flag is new.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p harness-cli status`. Expected: every status test passes, the old `render` tests included, unchanged.

- [ ] **Step 5: Try it**

Run: `cargo run -q -p harness-cli -- status --json`. Expected: one line of JSON whose `daemon`, `waiting`, `runs_today` and `cost_today_usd` agree with `cargo run -q -p harness-cli -- status`.

- [ ] **Step 6: Gate and commit**

`git commit -m "04 Task 1: harness status --json"`

---

### Task 2: `harness proposals` lists the open harness pull requests

**Files:**
- Create: `crates/harness-cli/src/commands/proposals.rs`, `menubar/Tests/HarnessMenuBarTests/Fixtures/proposals.json`
- Modify: `crates/harness-cli/src/adapters/github.rs`, `crates/harness-cli/src/commands/mod.rs`, `crates/harness-cli/src/main.rs`

**Interfaces:**
- Consumes: `settings::load_slow_lane` (`settings.rs:310`), `git::origin_url` (`adapters/git.rs:40`), `slow_lane::repo_slug` (`slow_lane/mod.rs:141`), `change::parse_trailer` (`harness-core/src/change.rs:287`), `github::kind_label` (`github.rs:104`).
- Produces: `github::{Proposal, open_prs}`, `proposals::{Proposals, Problem, gather, render}`, the `harness proposals` subcommand, and the fixture file that Task 3 decodes.

- [ ] **Step 1: Write the contract fixture**

`menubar/Tests/HarnessMenuBarTests/Fixtures/proposals.json`:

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
    {
      "repo": "acme/docs",
      "detail": "gh pr list: gh failed: gh: boom"
    }
  ],
  "note": null
}
```

- [ ] **Step 2: Write the failing adapter test**

In `github.rs`'s test module, beside `list_prs_parses_gh_json`. It uses the existing `fake_gh` and `calls` helpers (`github.rs:203`):

```rust
    #[test]
    fn open_prs_asks_for_open_ones_and_reads_kind_evidence_and_link() {
        let dir = tempfile::tempdir().unwrap();
        let listed = serde_json::json!([
            {"number": 14, "title": "Add the db feature rule", "state": "OPEN", "headRefName": "harness/22c7e144",
             "mergedAt": null, "mergeCommit": null,
             "labels": [{"name": "harness:auto-merged"}, {"name": "harness"}, {"name": "harness:agents-rule-add"}],
             "body": "## Why (evidence)\n\n<!-- harness {\"v\":1,\"kind\":\"agents-rule-add\",\"fingerprints\":[\"bash:cargo test:x\"],\"sessions\":[\"3f9a1c2e\",\"b71d0a44\"]} -->\n",
             "comments": [], "url": "https://github.com/acme/shop/pull/14"},
            {"number": 15, "title": "t".repeat(900), "state": "OPEN", "headRefName": "harness/0a1b2c3d",
             "mergedAt": null, "mergeCommit": null, "labels": [{"name": "harness"}],
             "body": "I rewrote this description by hand.", "comments": [],
             "url": "https://github.com/acme/shop/pull/15"}
        ])
        .to_string();
        let mut run = fake_gh(dir.path(), &listed, 0);
        let open = open_prs(&mut run, "acme/shop").unwrap();
        assert_eq!(
            open[0],
            Proposal {
                repo: "acme/shop".into(),
                number: 14,
                title: "Add the db feature rule".into(),
                kind: "agents-rule-add".into(),
                sessions: 2,
                url: "https://github.com/acme/shop/pull/14".into(),
            }
        );
        assert_eq!(
            (open[1].kind.as_str(), open[1].sessions, open[1].title.len()),
            ("unlabelled", 0, 200),
            "a pull request a person relabelled and rewrote still lists"
        );
        assert_eq!(calls(dir.path())[0][6..8], ["--state", "open"]);
        let err = open_prs(&mut fake_gh(dir.path(), "", 1), "acme/shop").unwrap_err();
        assert_eq!(err.to_string(), "gh failed: gh: boom");
    }
```

Run: `cargo test -p harness-cli open_prs`. Expected: does not compile.

- [ ] **Step 3: Implement the adapter**

In `github.rs`. `ListedPr` (`:31`) keeps the URL it already asks for. The default is for the existing test JSON that has no `url`:

```rust
    #[serde(default)]
    url: String,
```

The `gh pr list` call moves into one private helper, so `list_prs` and `open_prs` cannot ask in different ways. `list_prs` (`:64`) starts with `let listed = listed(run, repo, "all")?;` and keeps its mapping. Its existing argument test must still pass unchanged.

```rust
fn listed(run: &mut Runner, repo: &str, state: &str) -> anyhow::Result<Vec<ListedPr>> {
    let out = gh(
        run,
        &[
            "pr",
            "list",
            "--repo",
            repo,
            "--label",
            LABEL,
            "--state",
            state,
            "--limit",
            "100",
            "--json",
            LIST_FIELDS,
        ],
    )?;
    serde_json::from_str(&out).context("gh pr list printed JSON in an unexpected shape")
}

/// One open harness pull request, as `harness proposals` lists it (04 spec §4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Proposal {
    pub repo: String,
    pub number: u64,
    pub title: String,
    /// The change kind its `harness:<kind>` label names, or `unlabelled`.
    pub kind: String,
    /// How many sessions its trailer cites. 0 for a staleness removal, or with no trailer.
    pub sessions: usize,
    pub url: String,
}

/// The repo's open `harness` pull requests, newest first. A title is text anyone who can push
/// wrote: it is cut short here and only ever shown as plain text.
pub fn open_prs(run: &mut Runner, repo: &str) -> anyhow::Result<Vec<Proposal>> {
    Ok(listed(run, repo, "open")?
        .into_iter()
        .map(|pr| Proposal {
            repo: repo.to_string(),
            number: pr.number,
            title: cut(&pr.title, TITLE_CHARS),
            kind: ChangeKind::ALL
                .into_iter()
                .find(|kind| pr.labels.iter().any(|l| l.name == kind_label(*kind)))
                .map_or("unlabelled", |kind| kind.as_str())
                .to_string(),
            sessions: change::parse_trailer(&pr.body).map_or(0, |t| t.sessions.len()),
            url: pr.url,
        })
        .collect())
}
```

Change the import to `use serde::{Deserialize, Serialize};`.

Run: `cargo test -p harness-cli github`. Expected: all pass, `list_prs_parses_gh_json` included.

- [ ] **Step 4: Write the failing command tests**

`crates/harness-cli/src/commands/proposals.rs`, test module. The runner is a closure, as in `status.rs:269`; no checkout has to exist on disk.

```rust
#[cfg(test)]
mod tests {
    use super::*;

    const LISTED: &str = r###"[{"number": 14, "title": "Add the db feature rule", "state": "OPEN",
        "headRefName": "harness/22c7e144", "mergedAt": null, "mergeCommit": null,
        "labels": [{"name": "harness"}, {"name": "harness:agents-rule-add"}],
        "body": "<!-- harness {\"v\":1,\"kind\":\"agents-rule-add\",\"fingerprints\":[\"bash:cargo test:x\"],\"sessions\":[\"3f9a1c2e\",\"b71d0a44\"]} -->",
        "comments": [], "url": "https://github.com/acme/shop/pull/14"}]"###;

    fn home_listing(repos: &str) -> (tempfile::TempDir, Home) {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        std::fs::create_dir_all(home.config_dir()).unwrap();
        std::fs::write(home.config_file(), format!("[slow_lane]\nrepos = {repos}\n")).unwrap();
        (dir, home)
    }

    /// `git` answers with an origin per checkout; `gh` lists acme/shop and fails for acme/docs.
    fn world(cmd: &str, args: &[String]) -> anyhow::Result<String> {
        let about = |word: &str| args.iter().any(|a| a.contains(word));
        match cmd {
            "git" if about("acme-shop") => Ok("git@github.com:acme/shop.git\n".into()),
            "git" if about("acme-docs") => Ok("https://github.com/acme/docs\n".into()),
            "git" => Ok("/srv/git/notes.git\n".into()),
            "gh" if about("acme/docs") => anyhow::bail!("gh failed: gh: boom"),
            "gh" => Ok(LISTED.into()),
            other => panic!("nothing should run {other}"),
        }
    }

    #[test]
    fn one_repo_failing_is_a_problem_and_the_rest_still_list() {
        let (_dir, home) = home_listing(r#"["/tmp/acme-docs", "/tmp/acme-shop"]"#);
        let mut run = world;
        let found = gather(&home, &mut run);
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../menubar/Tests/HarnessMenuBarTests/Fixtures/proposals.json"
        ))
        .unwrap();
        assert_eq!(serde_json::to_value(&found).unwrap(), fixture);
        assert_eq!(
            render(&found),
            "acme/shop #14  agents-rule-add  Add the db feature rule  https://github.com/acme/shop/pull/14\n\
             problem    acme/docs: gh pr list: gh failed: gh: boom\n"
        );
    }

    #[test]
    fn no_listed_repo_is_a_note_not_a_problem() {
        let (_dir, home) = home_listing("[]");
        let mut nothing = |cmd: &str, _: &[String]| -> anyhow::Result<String> {
            panic!("nothing should run {cmd}")
        };
        let found = gather(&home, &mut nothing);
        assert_eq!(
            found,
            Proposals {
                note: Some(
                    "no repo is listed under [slow_lane] repos in ~/.config/harness/config.toml"
                        .into()
                ),
                ..Proposals::default()
            }
        );
        assert_eq!(
            render(&found),
            "no open harness pull requests\n\
             note       no repo is listed under [slow_lane] repos in ~/.config/harness/config.toml\n"
        );
    }

    #[test]
    fn a_checkout_without_a_github_remote_and_a_broken_config_are_problems() {
        let (_dir, home) = home_listing(r#"["/tmp/acme-notes"]"#);
        let mut run = world;
        assert_eq!(
            gather(&home, &mut run).problems,
            [Problem {
                repo: "/tmp/acme-notes".into(),
                detail: "not a checkout with a GitHub remote".into()
            }]
        );
        let (_dir, home) = home_listing("7");
        let broken = gather(&home, &mut run);
        assert_eq!(broken.problems.len(), 1, "{broken:?}");
        assert_eq!(broken.note, None);
    }
}
```

Run: `cargo test -p harness-cli proposals`. Expected: does not compile.

- [ ] **Step 5: Implement the command**

The top of `proposals.rs`:

```rust
use crate::{
    adapters::{
        git,
        github::{self, Proposal},
    },
    process::Runner,
    settings::{self, Home},
    slow_lane::repo_slug,
};
use serde::Serialize;

const NO_REPOS: &str = "no repo is listed under [slow_lane] repos in ~/.config/harness/config.toml";

#[derive(Debug, PartialEq, Serialize)]
pub struct Problem {
    /// `owner/name`, or the checkout's path if it has no GitHub name, or empty for the config.
    pub repo: String,
    pub detail: String,
}

/// What `harness proposals` shows: every open harness pull request on the repos this laptop
/// opted in, and each repo that could not be read (04 spec §4).
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Proposals {
    pub proposals: Vec<Proposal>,
    pub problems: Vec<Problem>,
    /// Something to say quietly that is not a failure.
    pub note: Option<String>,
}

/// It never fails: a repo that cannot be read is a problem, so the next one still lists.
pub fn gather(home: &Home, run: &mut Runner) -> Proposals {
    let mut found = Proposals::default();
    let repos = match settings::load_slow_lane(home) {
        Ok(lane) => lane.repos,
        Err(e) => {
            found.problems.push(Problem {
                repo: String::new(),
                detail: format!("{e:#}"),
            });
            return found;
        }
    };
    if repos.is_empty() {
        found.note = Some(NO_REPOS.into());
    }
    for checkout in repos {
        let origin = git::origin_url(run, &checkout).unwrap_or_default();
        let Some(slug) = repo_slug(&origin) else {
            found.problems.push(Problem {
                repo: checkout.display().to_string(),
                detail: "not a checkout with a GitHub remote".into(),
            });
            continue;
        };
        match github::open_prs(run, &slug) {
            Ok(open) => found.proposals.extend(open),
            Err(e) => found.problems.push(Problem {
                repo: slug,
                detail: format!("gh pr list: {e:#}"),
            }),
        }
    }
    found
}

pub fn render(found: &Proposals) -> String {
    let mut out = String::new();
    for p in &found.proposals {
        out.push_str(&format!(
            "{} #{}  {}  {}  {}\n",
            p.repo, p.number, p.kind, p.title, p.url
        ));
    }
    if found.proposals.is_empty() && found.problems.is_empty() {
        out.push_str("no open harness pull requests\n");
    }
    if let Some(note) = &found.note {
        out.push_str(&format!("note       {note}\n"));
    }
    for problem in &found.problems {
        let about = match problem.repo.is_empty() {
            true => String::new(),
            false => format!("{}: ", problem.repo),
        };
        out.push_str(&format!("problem    {about}{}\n", problem.detail));
    }
    out
}
```

Add `pub mod proposals;` to `commands/mod.rs`, in alphabetical order.

In `main.rs`, after `Resume` (`:76`):

```rust
    /// List the open pull requests harness made on the repos under `[slow_lane] repos`
    Proposals {
        /// Print JSON instead of text (the menu-bar app reads this)
        #[arg(long)]
        json: bool,
    },
```

and its arm, with the network timeout the nightly arm uses (`main.rs:406`–`407`):

```rust
        Cmd::Proposals { json } => {
            let mut run =
                |cmd: &str, args: &[String]| process::run(cmd, args, process::NETWORK_TIMEOUT);
            let found = commands::proposals::gather(&home, &mut run);
            if json {
                println!("{}", serde_json::to_string(&found)?);
            } else {
                print!("{}", commands::proposals::render(&found));
            }
        }
```

- [ ] **Step 6: Run the tests**

Run: `cargo test -p harness-cli proposals`. Expected: 3 pass. If `load_slow_lane` accepts `repos = 7` in some way the last test does not expect, read `settings.rs:310` and change the test's broken value, not the function.

- [ ] **Step 7: Try it against GitHub**

Run: `cargo run -q -p harness-cli -- proposals`. Expected on the owner's Mac today: two lines, one per open pull request on the scratch repo, with kinds `stale-removal` and `agents-rule-add` (spec §11, probe N2). Then `cargo run -q -p harness-cli -- proposals --json`: the same two under `"proposals"`, `"problems": []`, `"note": null`.

- [ ] **Step 8: Gate and commit**

`git commit -m "04 Task 2: harness proposals lists the open harness pull requests"`

---

### Task 3: The Swift package decodes both contracts and can run `harness`

**Files:**
- Create: `menubar/Package.swift`, `menubar/.gitignore`, `menubar/Sources/HarnessMenuBar/Harness.swift`, `menubar/Sources/HarnessMenuBar/Tokens.swift`, `menubar/Tests/HarnessMenuBarTests/HarnessMenuBarTests.swift`

**Interfaces:**
- Consumes: the two fixture files from Tasks 1 and 2.
- Produces: `Status`, `Proposals`, `Harness.{binary, decode, run, load}`, `Tokens`.

- [ ] **Step 1: The package**

`menubar/Package.swift`:

```swift
// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "HarnessMenuBar",
    platforms: [.macOS(.v13)],
    targets: [
        .executableTarget(name: "HarnessMenuBar"),
        .testTarget(
            name: "HarnessMenuBarTests",
            dependencies: ["HarnessMenuBar"],
            resources: [.copy("Fixtures")]
        ),
    ]
)
```

`menubar/.gitignore` is one line: `.build/`.

Tools version 5.9 keeps the package in Swift 5 language mode, so Swift 6's strict concurrency checks do not apply. The fixtures are copied in as test resources, which is how the Swift test reads the same files the Rust tests read.

- [ ] **Step 2: Write the failing tests**

`menubar/Tests/HarnessMenuBarTests/HarnessMenuBarTests.swift`, without the last test (`test_the_glance_…`), which belongs to Task 4:

```swift
import XCTest
@testable import HarnessMenuBar

final class HarnessMenuBarTests: XCTestCase {
    private func fixture(_ name: String) throws -> Data {
        let url = try XCTUnwrap(Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures"))
        return try Data(contentsOf: url)
    }

    private func status() throws -> Status {
        try Harness.decode(Status.self, from: fixture("status"))
    }

    private func proposals() throws -> Proposals {
        try Harness.decode(Proposals.self, from: fixture("proposals"))
    }

    private func status(with edits: [String: Any]) throws -> Status {
        var json = try XCTUnwrap(JSONSerialization.jsonObject(with: fixture("status")) as? [String: Any])
        edits.forEach { json[$0] = $1 }
        return try Harness.decode(Status.self, from: JSONSerialization.data(withJSONObject: json))
    }

    func test_status_decodes_what_the_cli_prints() throws {
        let s = try status()
        XCTAssertEqual(s.daemon, .running)
        XCTAssertEqual([s.waiting, s.due, s.retrying, s.runsToday, s.dailyCap], [2, 1, 1, 3, 20])
        XCTAssertEqual(s.costTodayUsd, 0.42)
        XCTAssertEqual(s.lastRun?.said, "filed: orders-tests-need-db-feature")
        XCTAssertEqual(s.lastRun?.at, Date(timeIntervalSince1970: 1_796_206_440))
        XCTAssertEqual(s.warnings, [])
        XCTAssertNil(s.nightlyLast)
        XCTAssertEqual(s.nightlyActions, [])
    }

    func test_proposals_decode_what_the_cli_prints() throws {
        let p = try proposals()
        XCTAssertEqual(p.proposals.map(\.url.absoluteString), ["https://github.com/acme/shop/pull/14"])
        XCTAssertEqual(p.proposals.first?.kind, "agents-rule-add")
        XCTAssertEqual(p.proposals.first?.sessions, 2)
        XCTAssertEqual(p.problems, [.init(repo: "acme/docs", detail: "gh pr list: gh failed: gh: boom")])
        XCTAssertNil(p.note)
    }

    func test_json_in_another_shape_is_a_plain_failure() {
        XCTAssertThrowsError(try Harness.decode(Status.self, from: Data("{}".utf8))) { error in
            XCTAssertEqual(
                (error as? Harness.Failed)?.message,
                "harness printed JSON this app does not understand. Rebuild both from the same commit.")
        }
    }

    func test_the_binary_is_found_without_a_shell_path() {
        let home = NSHomeDirectory()
        XCTAssertEqual(Harness.binary([:]) { $0 == "/opt/homebrew/bin/harness" }, "/opt/homebrew/bin/harness")
        XCTAssertEqual(Harness.binary([:]) { _ in true }, "\(home)/.cargo/bin/harness")
        XCTAssertEqual(Harness.binary(["HARNESS_BIN": "/tmp/fake"]) { _ in false }, "/tmp/fake")
        XCTAssertNil(Harness.binary([:]) { _ in false })
    }

    func test_the_glance_shows_failure_pause_and_the_count() throws {
        let ok = try status()
        let none = Proposals(proposals: [], problems: [], note: nil)
        let glance = { (s: Result<Status, Harness.Failed>?, p: Result<Proposals, Harness.Failed>?) in
            Glance(status: s, proposals: p)
        }
        XCTAssertEqual(glance(nil, nil).icon, Tokens.Icon.unknown)
        XCTAssertEqual(glance(.success(ok), .success(none)).icon, Tokens.Icon.ok)
        XCTAssertEqual(glance(.success(ok), .success(try proposals())).waiting, 1)
        XCTAssertEqual(glance(.success(ok), .success(try proposals())).icon, Tokens.Icon.failure, "a repo GitHub could not be asked about")
        XCTAssertEqual(glance(.success(try status(with: ["daemon": "paused", "paused": true])), .success(none)).icon, Tokens.Icon.paused)
        XCTAssertEqual(glance(.success(try status(with: ["daemon": "not_running", "paused": true])), .success(none)).icon, Tokens.Icon.failure)
        XCTAssertEqual(glance(.success(try status(with: ["warnings": ["condensed output is far smaller than usual"]])), .success(none)).icon, Tokens.Icon.failure)
        XCTAssertEqual(glance(.failure(.init(message: "x")), .success(none)).icon, Tokens.Icon.failure)
    }
}
```

`1_796_206_440` is 2026-12-02T10:14:00Z as seconds since 1970.

Run: `swift test --package-path menubar`. Expected: does not compile, there is no `Harness`.

- [ ] **Step 3: The tokens**

`menubar/Sources/HarnessMenuBar/Tokens.swift`. The group of text styles cannot be called `Type`: Swift refuses that name for a nested type.

```swift
import SwiftUI

/// Every colour, font and distance the app uses. Only system colours and text styles, so light
/// mode, dark mode, increased contrast and larger text follow the system with no second table.
enum Tokens {
    enum Colour {
        static let text = Color.primary
        static let quiet = Color.secondary
        static let ok = Color.green
        static let warning = Color.orange
        static let failure = Color.red
    }
    enum TextStyle {
        static let heading = Font.headline
        static let body = Font.body
        static let detail = Font.caption
    }
    enum Space {
        static let tight: CGFloat = 4
        static let row: CGFloat = 8
        static let section: CGFloat = 12
        static let panelWidth: CGFloat = 360
    }
    enum Icon {
        static let ok = "checkmark.circle"
        static let paused = "pause.circle"
        static let failure = "exclamationmark.triangle.fill"
        static let unknown = "circle.dotted"
    }
}
```

- [ ] **Step 4: Implement**

`menubar/Sources/HarnessMenuBar/Harness.swift`:

```swift
import Foundation

/// What `harness status --json` prints.
struct Status: Decodable, Equatable {
    enum Daemon: String, Decodable {
        case running, paused
        case notRunning = "not_running"
    }
    struct LastRun: Decodable, Equatable {
        let at: Date
        let project: String
        let ok: Bool
        let said: String
    }
    let daemon: Daemon
    let paused: Bool
    let waiting: Int
    let due: Int
    let retrying: Int
    let runsToday: Int
    let dailyCap: Int
    let costTodayUsd: Double
    let lastRun: LastRun?
    let warnings: [String]
    let nightlyLast: String?
    let nightlyActions: [String]
}

/// What `harness proposals --json` prints.
struct Proposals: Decodable, Equatable {
    struct Proposal: Decodable, Equatable, Identifiable {
        let repo: String
        let number: Int
        let title: String
        let kind: String
        let sessions: Int
        let url: URL
        var id: URL { url }
    }
    struct Problem: Decodable, Equatable {
        let repo: String
        let detail: String
    }
    let proposals: [Proposal]
    let problems: [Problem]
    let note: String?
}

/// The only place the app runs a program. Everything it shows comes from `harness`.
enum Harness {
    struct Failed: Error, Equatable {
        let message: String
    }

    /// An app started from Finder or Login Items gets a short PATH with none of these on it.
    static let places = ["\(NSHomeDirectory())/.cargo/bin", "/opt/homebrew/bin", "/usr/local/bin"]

    static func binary(_ env: [String: String], isExecutable: (String) -> Bool) -> String? {
        if let set = env["HARNESS_BIN"] { return set }
        return places.map { "\($0)/harness" }.first(where: isExecutable)
    }

    static func decode<T: Decodable>(_ type: T.Type, from data: Data) throws -> T {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        decoder.dateDecodingStrategy = .iso8601
        do {
            return try decoder.decode(type, from: data)
        } catch {
            throw Failed(message: "harness printed JSON this app does not understand. Rebuild both from the same commit.")
        }
    }

    static func run(_ args: [String]) throws -> Data {
        var env = ProcessInfo.processInfo.environment
        guard let bin = binary(env, isExecutable: FileManager.default.isExecutableFile(atPath:)) else {
            throw Failed(message: "Could not find the harness command. Looked in \(places.joined(separator: ", ")).")
        }
        // `harness` runs `gh` by name, so it needs the same folders.
        env["PATH"] = (places + [env["PATH"] ?? "/usr/bin:/bin"]).joined(separator: ":")
        let process = Process()
        process.executableURL = URL(fileURLWithPath: bin)
        process.arguments = args
        process.environment = env
        let (out, err) = (Pipe(), Pipe())
        process.standardOutput = out
        process.standardError = err
        do {
            try process.run()
        } catch {
            throw Failed(message: "Could not start \(bin): \(error.localizedDescription)")
        }
        // stdout is read first: a `harness` error is a line or two, far below a pipe's buffer.
        let printed = out.fileHandleForReading.readDataToEndOfFile()
        let complaint = String(decoding: err.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        process.waitUntilExit()
        guard process.terminationStatus == 0 else {
            let why = complaint.trimmingCharacters(in: .whitespacesAndNewlines)
            throw Failed(message: "harness \(args.joined(separator: " ")) failed: \(why)")
        }
        return printed
    }

    static func load<T: Decodable & Sendable>(_ type: T.Type, _ args: [String]) async -> Result<T, Failed> {
        await Task.detached {
            do {
                return .success(try decode(type, from: try run(args)))
            } catch let failed as Failed {
                return .failure(failed)
            } catch {
                return .failure(Failed(message: error.localizedDescription))
            }
        }.value
    }
}
```

Three things here are not obvious:
- `.convertFromSnakeCase` turns `cost_today_usd` into `costTodayUsd`, so the Swift names need no table.
- `binary` takes the environment and the "is it executable" check as arguments, so the test needs no real files.
- The child's `PATH` gets the three folders in front. Without that, an app started by Finder runs `harness` but `harness` cannot find `gh`.

A SwiftPM executable needs an entry point, so until Task 4 add a placeholder `menubar/Sources/HarnessMenuBar/HarnessMenuBarApp.swift`:

```swift
import SwiftUI

@main
struct HarnessMenuBarApp: App {
    var body: some Scene {
        MenuBarExtra("Harness", systemImage: Tokens.Icon.unknown) { Text("Harness") }
    }
}
```

- [ ] **Step 5: Run the tests**

Run: `swift test --package-path menubar`. Expected: `Executed 4 tests, with 0 failures`.

Then prove the fixture really is shared: change `"waiting": 2` to `3` in `status.json`. Expected: `cargo test -p harness-cli json_is_exactly` fails **and** `swift test --package-path menubar` fails. Change it back.

- [ ] **Step 6: Gate and commit**

Swift gate. `git commit -m "04 Task 3: the menu-bar package decodes status and proposals"`

---

### Task 4: The app shows status and proposals

**Files:**
- Modify: `menubar/Sources/HarnessMenuBar/HarnessMenuBarApp.swift` (replace the placeholder), `menubar/Tests/HarnessMenuBarTests/HarnessMenuBarTests.swift`

**Interfaces:**
- Produces: `Model`, `Glance`, `Panel`, the `MenuBarExtra` scene.

- [ ] **Step 1: Write the failing test**

Add the last test from Task 3's listing, `test_the_glance_shows_failure_pause_and_the_count`. It fixes which icon each state gets: not checked yet, fine, paused, and the five kinds of failure.

Run: `swift test --package-path menubar`. Expected: does not compile, there is no `Glance`.

- [ ] **Step 2: Implement**

`menubar/Sources/HarnessMenuBar/HarnessMenuBarApp.swift`, whole file:

```swift
import SwiftUI

@MainActor
final class Model: ObservableObject {
    @Published var status: Result<Status, Harness.Failed>?
    @Published var proposals: Result<Proposals, Harness.Failed>?

    func refreshStatus() async {
        status = await Harness.load(Status.self, ["status", "--json"])
    }

    func refreshProposals() async {
        proposals = await Harness.load(Proposals.self, ["proposals", "--json"])
    }

    /// Status every 30 s; proposals every 10 minutes, because that call goes to GitHub.
    func keepFresh() async {
        var tick = 0
        while !Task.isCancelled {
            await refreshStatus()
            if tick % 20 == 0 { await refreshProposals() }
            tick += 1
            try? await Task.sleep(nanoseconds: 30_000_000_000)
        }
    }

    func setPaused(_ paused: Bool) async {
        let failed: Harness.Failed? = await Task.detached {
            do {
                _ = try Harness.run([paused ? "pause" : "resume"])
                return nil
            } catch {
                return (error as? Harness.Failed) ?? Harness.Failed(message: error.localizedDescription)
            }
        }.value
        if let failed {
            status = .failure(failed)
        } else {
            await refreshStatus()
        }
    }
}

/// What the menu bar shows without being opened: one icon, and how many proposals wait.
struct Glance: Equatable {
    let icon: String
    let waiting: Int

    init(status: Result<Status, Harness.Failed>?, proposals: Result<Proposals, Harness.Failed>?) {
        waiting = (try? proposals?.get().proposals.count) ?? 0
        guard let status, let proposals else {
            icon = Tokens.Icon.unknown
            return
        }
        guard case .success(let s) = status, case .success(let p) = proposals else {
            icon = Tokens.Icon.failure
            return
        }
        let failing = s.daemon == .notRunning || s.lastRun?.ok == false || !s.warnings.isEmpty || !p.problems.isEmpty
        icon = failing ? Tokens.Icon.failure : s.paused ? Tokens.Icon.paused : Tokens.Icon.ok
    }
}

struct Panel: View {
    @ObservedObject var model: Model
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(alignment: .leading, spacing: Tokens.Space.section) {
            statusSection
            Divider()
            proposalsSection
            Divider()
            HStack {
                if case .success(let s) = model.status {
                    Button(s.paused ? "Resume" : "Pause") {
                        Task { await model.setPaused(!s.paused) }
                    }
                }
                Spacer()
                Button("Quit") { NSApplication.shared.terminate(nil) }
            }
        }
        .font(Tokens.TextStyle.body)
        .foregroundStyle(Tokens.Colour.text)
        .padding(Tokens.Space.section)
        .frame(width: Tokens.Space.panelWidth, alignment: .leading)
        .task {
            await model.refreshStatus()
            await model.refreshProposals()
        }
    }

    @ViewBuilder private var statusSection: some View {
        switch model.status {
        case nil:
            Text("Checking…").foregroundStyle(Tokens.Colour.quiet)
        case .failure(let failed):
            Text(failed.message).foregroundStyle(Tokens.Colour.failure)
        case .success(let s):
            VStack(alignment: .leading, spacing: Tokens.Space.tight) {
                switch s.daemon {
                case .running:
                    Text("Running").font(Tokens.TextStyle.heading)
                case .paused:
                    Text("Paused").font(Tokens.TextStyle.heading)
                    Text("No runs start until you resume. Sessions keep queuing.")
                        .font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                case .notRunning:
                    Text("Not running").font(Tokens.TextStyle.heading).foregroundStyle(Tokens.Colour.failure)
                    Text("Run `harness setup` in a terminal to start it.")
                        .font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.failure)
                }
                Text(s.waiting == 0
                    ? "Queue: 0 waiting"
                    : "Queue: \(s.waiting) waiting (\(s.due) due now, \(s.retrying) retrying after a failure)")
                Text("Today: \(s.runsToday) of \(s.dailyCap) runs, reported cost $\(String(format: "%.2f", s.costTodayUsd))")
                if let last = s.lastRun {
                    Text("Last run: \(last.at.formatted(date: .abbreviated, time: .shortened)), \(last.project), \(last.ok ? "ok" : "failed")")
                        .foregroundStyle(last.ok ? Tokens.Colour.text : Tokens.Colour.failure)
                    Text(last.said).font(Tokens.TextStyle.detail)
                        .foregroundStyle(last.ok ? Tokens.Colour.quiet : Tokens.Colour.failure)
                }
                ForEach(s.warnings, id: \.self) { warning in
                    Text(warning).foregroundStyle(Tokens.Colour.warning)
                }
                if s.nightlyLast != nil || !s.nightlyActions.isEmpty {
                    Text(s.nightlyLast.map { "Nightly: last started by the daemon on \($0)" }
                        ?? "Nightly: not started by the daemon yet")
                    ForEach(Array(s.nightlyActions.enumerated()), id: \.offset) { action in
                        Text(action.element).font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                    }
                }
            }
        }
    }

    @ViewBuilder private var proposalsSection: some View {
        switch model.proposals {
        case nil:
            Text("Checking GitHub…").foregroundStyle(Tokens.Colour.quiet)
        case .failure(let failed):
            Text(failed.message).foregroundStyle(Tokens.Colour.failure)
        case .success(let p):
            VStack(alignment: .leading, spacing: Tokens.Space.row) {
                Text(p.proposals.isEmpty ? "No proposals waiting" : "Proposals waiting for review (\(p.proposals.count))")
                    .font(Tokens.TextStyle.heading)
                ForEach(p.proposals) { proposal in
                    Button {
                        openURL(proposal.url)
                    } label: {
                        VStack(alignment: .leading, spacing: Tokens.Space.tight) {
                            Text(proposal.sessions == 0
                                ? "\(proposal.repo) #\(proposal.number)"
                                : "Seen in \(proposal.sessions) sessions · \(proposal.repo) #\(proposal.number)")
                                .font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                            Text(proposal.title).multilineTextAlignment(.leading)
                            Text(proposal.kind).font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help("Open the pull request. Its page shows the evidence and how to undo it.")
                }
                if let note = p.note {
                    Text(note).font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                }
                ForEach(p.problems, id: \.repo) { problem in
                    Text(problem.repo.isEmpty ? problem.detail : "\(problem.repo): \(problem.detail)")
                        .foregroundStyle(Tokens.Colour.failure)
                }
            }
        }
    }
}

@main
struct HarnessMenuBarApp: App {
    @StateObject private var model = Model()

    var body: some Scene {
        MenuBarExtra {
            Panel(model: model)
        } label: {
            let glance = Glance(status: model.status, proposals: model.proposals)
            HStack(spacing: Tokens.Space.tight) {
                Image(systemName: glance.icon)
                if glance.waiting > 0 { Text("\(glance.waiting)") }
            }
            .task { await model.keepFresh() }
        }
        .menuBarExtraStyle(.window)
    }
}
```

What is not obvious:
- **The refresh loop hangs off the menu-bar label, not the panel.** The panel's view exists only while it is open; the label is always there. The prototype's log showed both commands running with the panel never opened (spec §11, probe S3).
- **`Text(proposal.title)` with a `String` value shows it as written.** SwiftUI reads markdown only from a literal, so a title cannot inject a link.
- **`Glance` is the only rule in Swift.** It has to be here because it also covers "`harness` could not be run", which no JSON can report.
- **A failed Pause or Resume replaces the status with its error**, so it is seen. The next tick shows the status again.

- [ ] **Step 3: Run the tests**

Run: `swift test --package-path menubar`. Expected: `Executed 5 tests, with 0 failures`.

- [ ] **Step 4: Look at it**

Run: `swift run --package-path menubar`. An icon appears in the menu bar (and, for this unbundled run only, a Dock icon). Click it. Expected: the real status lines and the real proposals. Stop it with the panel's Quit button.

To see the failure states without breaking anything, run it against a stand-in. Save this as an executable script outside the repo and start the app with `HARNESS_BIN=<that script> swift run --package-path menubar`:

```sh
#!/bin/sh
case "$1" in
  status) cat menubar/Tests/HarnessMenuBarTests/Fixtures/status.json ;;
  proposals) cat menubar/Tests/HarnessMenuBarTests/Fixtures/proposals.json ;;
  *) echo "stand-in: no $1" >&2; exit 2 ;;
esac
```

Expected: the icon is the warning triangle with a `1` beside it (the fixture has a repo that could not be read), the row reads "Seen in 2 sessions · acme/shop #14", and clicking Pause shows "harness pause failed: stand-in: no pause" in red.

- [ ] **Step 5: Gate and commit**

Swift gate. `git commit -m "04 Task 4: the menu-bar app shows status and proposals"`

---

### Task 5: The bundle, and the repo's own docs

**Files:**
- Create: `menubar/bundle.sh`
- Modify: `AGENTS.md`, `.agent/rules/design.md`, `.agent/rules/architecture.md`, `.agent/rules/conventions.md`, `.agent/rules/testing.md`

- [ ] **Step 1: The bundle script**

`menubar/bundle.sh`. `LSUIElement` is what removes the Dock icon. The prototype's `Info.plist` passed `plutil -lint` (spec §11, probe S3).

```sh
#!/bin/sh
# Builds the app and wraps it in a bundle, so it has no Dock icon and can be a Login Item.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
app="${1:-$HOME/Applications/Harness.app}"
swift build --package-path "$here" -c release
bin=$(swift build --package-path "$here" -c release --show-bin-path)
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$bin/HarnessMenuBar" "$app/Contents/MacOS/HarnessMenuBar"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>com.harness-engineer.menubar</string>
  <key>CFBundleName</key><string>Harness</string>
  <key>CFBundleExecutable</key><string>HarnessMenuBar</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST
echo "built $app"
```

Run: `bash menubar/bundle.sh`. Expected: `built /Users/<you>/Applications/Harness.app`. Then `plutil -lint ~/Applications/Harness.app/Contents/Info.plist` prints `OK`.

- [ ] **Step 2: Record it where agents look**

- `AGENTS.md`, Verification: add one sentence. "Changes under `menubar/` also run `swift test --package-path menubar`, and are checked by eye in the running app." Add `menubar/` to the Codebase Map's key directories, and Swift and SwiftUI to the stack line. Keep the file under about 100 lines.
- `.agent/rules/design.md`, Tokens: replace the "No UI exists yet" paragraph (`:19`) with the path `menubar/Sources/HarnessMenuBar/Tokens.swift`, and say that it uses system colours and text styles only, so light and dark share one table.
- `.agent/rules/architecture.md`: in "Where New Code Goes", add "A menu-bar view → `menubar/Sources/HarnessMenuBar/`; anything it needs to know → a `--json` output of the CLI, never logic in Swift." In the layering block, add `proposals` to the CLI's commands and one line for the app.
- `.agent/rules/conventions.md`: add `menubar/` to the repo structure, and one line under Language Idioms: SwiftPM, no dependencies, Swift 5 language mode.
- `.agent/rules/testing.md`: add a "Menu-bar app" row to "What to Test": the two shared fixtures, `Glance`, and manual acceptance with screenshots.

- [ ] **Step 3: Gate and commit**

Both gates. Check every link and `path:line` in the changed docs. `git commit -m "04 Task 5: the app bundle script; docs name the menubar folder, its gate and its tokens"`

---

### Task 6: Live acceptance D1–D8

Run on the owner's Mac, with the real daemon and the real scratch repo. The screen must be awake and unlocked. Record each check's command and result in `docs/plans/change_logs/YYYY-MM-DD-menubar-ui.md` (format in `.agent/rules/change-logs.md`).

**How to take the screenshots.** The terminal needs two permissions in System Settings → Privacy & Security: Accessibility (to click the icon by script) and Screen Recording. Without Screen Recording the image is black; that happened in the spec's probe S6.

1. Open the panel: click the icon, or run `osascript -e 'tell application "System Events" to tell process "HarnessMenuBar" to click menu bar item 1 of menu bar 2'`.
2. Find the icon: `osascript -e 'tell application "System Events" to tell process "HarnessMenuBar" to get position of menu bar item 1 of menu bar 2'` prints `x, y` in points.
3. Capture: `screencapture -x /tmp/harness-menubar-full.png`. If the panel closed first, use `screencapture -x -T 5 /tmp/harness-menubar-full.png` and click the icon by hand inside the 5 seconds.
4. Crop to the panel. On a Retina screen one point is two pixels, so start about `2 × (x − 200)` pixels from the left: `sips -c 900 960 --cropOffset 0 <left> /tmp/harness-menubar-full.png --out docs/plans/change_logs/assets/<name>.png`.
5. **Look at the cropped image** before believing it, and check it shows nothing private. Then `rm /tmp/harness-menubar-full.png`. Only crops are committed.

- [ ] **D1 — It launches the way Finder would launch it.** `cargo install --path crates/harness-cli`, then `bash menubar/bundle.sh`, then `env -i /usr/bin/open -n ~/Applications/Harness.app`. Expected: `pgrep -fl HarnessMenuBar` prints the process; an icon is in the menu bar; there is no Dock icon. The empty environment matters: a plain `open` from a terminal hands over the terminal's `PATH` and would hide a missing-`gh` bug (spec §11, probe S4).

- [ ] **D2 — The status is the real status.** Run `harness status` and open the panel. Expected, line for line: the daemon state, the queue counts, "N of 20 runs" and the reported cost, the last run's project, ok or failed, and what it said, and the nightly day and its lines. The only allowed difference is the last run's time, which the app shows in local time. Screenshot: `d2-status.png`.

- [ ] **D3 — The proposals are the real proposals.** Run `harness proposals`. Expected: the panel lists the same pull requests from the scratch repo, each with the same title, kind and number; today that is two, kinds `agents-rule-add` and `stale-removal`, and the menu bar shows `2` beside the icon. The `agents-rule-add` row starts "Seen in N sessions". Click one row. Expected: the default browser opens that pull request's page. It is on the same screenshot as D2 if both fit, else `d3-proposals.png`.

- [ ] **D4 — Pause and Resume change the real state.** Click Pause. Expected within a second or two: `ls ~/.harness/state/paused` finds the file, `harness status` starts with `daemon     paused`, the icon is the pause circle, the panel says "Paused" and the button says Resume. Click Resume. Expected: the file is gone, `harness status` says `running`, the icon is the check mark again. Screenshot while paused: `d4-paused.png`.

- [ ] **D5 — A stopped daemon is shown as a failure.** `launchctl bootout gui/$(id -u)/com.harness-engineer.daemon`. Expected within 30 seconds, without touching the app: the icon turns into the warning triangle. Open the panel: "Not running" and "Run `harness setup` in a terminal to start it.", both red. Screenshot: `d5-not-running.png`. Then put it back: `launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.harness-engineer.daemon.plist`, which is the command `harness setup` itself runs (`crates/harness-cli/src/launchd.rs:65`). Expected within 30 seconds: the check mark returns, and `harness status` says `running`.

- [ ] **D6 — A broken `harness` is shown as a failure.** Quit the app. `env -i /usr/bin/open -n --env HARNESS_BIN=/nonexistent ~/Applications/Harness.app`. Expected: the warning triangle, and a red sentence in the panel that starts "Could not start /nonexistent". Quit it and start it normally again.

- [ ] **D7 — Light and dark.** Switch System Settings → Appearance to the other mode. Expected: the panel's text is readable, red and orange are still clearly red and orange, and nothing is the wrong colour for its background. Screenshot: `d7-other-appearance.png`. Switch back.

- [ ] **D8 — Gates and leftovers.** Both gates pass. `git status` shows no `menubar/.build`. The daemon is running and not paused. `/tmp/harness-menubar-full.png` is gone.

- [ ] **Finish.**
  - Write the change log. Follow-ups must at least list: every row of spec §12 that acceptance did not settle; start at login is by hand (spec §10, decision 7); Approve and Reject are not in the app (decision 1); no notifications (decision 3); the app is unsigned and built locally (decision 4).
  - Update 04's row in `docs/plans/README.md` to "built" with a link to the change log.
  - Say in the change log what the owner should do with the app: leave it running, and add it under System Settings → General → Login Items if they want it after a restart.
  - Gate and commit: `git commit -m "Change log: sub-project 04 build and live acceptance D1-D8"`.

---

## Self-review notes (writer's checklist, completed)

- Every spec section has an owning task: §2 what is seen → 4; §3 and §4 the two JSON outputs → 1, 2; the shared fixtures → 1, 2, 3; finding `harness` and `gh` → 3, D1; §5 the shell → 3, 4; §6 tokens → 3, 5; §7 install → 5; §9 testing → each task; acceptance → 6.
- Every Review Focus item names a test or a check that exists in a task above.
- Each of the first four tasks ends in something observable: a JSON line, a list of real pull requests, a failing-then-passing shared fixture, a panel.
- The owner's five acceptance asks each have a check: launches (D1), status matches `harness status` (D2), the real open PR from the scratch repo (D3), Pause and Resume change real state (D4), a stopped daemon is a failure (D5), and screenshots with the exact commands (the box above D1).
- No task changes `harness-core` or `harness-server`, or adds a table, endpoint or crate (rule 13).
- No time or effort estimates appear (rule 15). The durations in this plan are product settings.

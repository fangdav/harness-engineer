//! One repo's nightly proposals: 03 spec §8, steps 1 to 3 and 6. Everything `git` and `gh` does
//! is done here through the adapters; the engine only edits files in a clone.

use super::{Skill, branch_name, repo_slug};
use crate::{
    adapters::{
        engine::EngineResult,
        git,
        github::{self, NewPr},
    },
    daemon::signal_files,
    process::Runner,
    settings::{self, Home},
};
use anyhow::Context;
use chrono::{DateTime, Duration, Utc};
use harness_core::{
    change::{self, ChangeKind, DECLINED_DAYS, PastPr, PrState, Reply},
    signals::{self, Candidate},
};
use serde::Serialize;
use serde_json::json;
use std::{
    collections::BTreeMap,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

const MAX_RUNS: usize = 2;
const MAX_OPEN: usize = 3;
const MAX_REJECTED: usize = 20;

pub struct NightlyInput<'a> {
    pub home: &'a Home,
    /// The user's checkout: read for its `origin` URL and its project slug, never written.
    pub repo_path: &'a Path,
    pub now: DateTime<Utc>,
    /// Stop before anything reaches GitHub and say what would have been opened.
    pub dry_run: bool,
    /// Open a pull request for a kind with no eval pass, marked as such (03 spec §14, decision 20).
    pub allow_unpassed: bool,
    pub eligible: &'a dyn Fn(ChangeKind) -> bool,
}

/// One line of ~/.harness/logs/nightly.jsonl: ids, kinds, reasons and URLs, never session text
/// beyond the fingerprint (rule 2).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Action {
    pub at: DateTime<Utc>,
    pub project: String,
    pub what: &'static str,
    pub fingerprint: String,
    pub detail: String,
}

pub type RunSkill<'a> = dyn FnMut(Skill, &Path) -> anyhow::Result<EngineResult> + 'a;

fn declined_file(home: &Home, project: &str) -> PathBuf {
    home.state_dir()
        .join("declined")
        .join(format!("{project}.json"))
}

/// Fingerprints the engine answered `no change` to, with when. An unreadable file is none.
fn read_declined(path: &Path) -> BTreeMap<String, DateTime<Utc>> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn remember_declined(path: &Path, fingerprint: &str, now: DateTime<Utc>) -> anyhow::Result<()> {
    let mut declined = read_declined(path);
    declined.retain(|_, at| now - *at < Duration::days(DECLINED_DAYS));
    declined.insert(fingerprint.to_string(), now);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_string(&declined)?)?;
    Ok(())
}

struct Target<'a> {
    origin: &'a str,
    slug: &'a str,
    project: &'a str,
    prs: &'a [PastPr],
}

/// Proposes what it may for one repo and returns what it did, one action each. It never fails:
/// a problem is an action, so the next repo still runs.
pub fn run_repo(input: &NightlyInput, run: &mut Runner, engine: &mut RunSkill) -> Vec<Action> {
    let mut project = input.repo_path.display().to_string();
    let act = |project: &str, what, fingerprint: &str, detail: String| Action {
        at: input.now,
        project: project.to_string(),
        what,
        fingerprint: fingerprint.to_string(),
        detail,
    };
    match settings::find_project(input.repo_path) {
        // The slug names a state file, so it must not be able to leave the state folder.
        Ok(Some(slug))
            if !slug.starts_with('.')
                && slug
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) =>
        {
            project = slug
        }
        Ok(Some(_)) => {
            let detail = "the project slug has characters a file name cannot hold";
            return vec![act(&project, "skipped", "", detail.into())];
        }
        Ok(None) => {
            return vec![act(
                &project,
                "skipped",
                "",
                "no .harness/config.toml".into(),
            )];
        }
        Err(e) => return vec![act(&project, "skipped", "", format!("{e:#}"))],
    }
    let origin = git::origin_url(run, input.repo_path).unwrap_or_default();
    let Some(slug) = repo_slug(&origin) else {
        return vec![act(&project, "skipped", "", "not a GitHub remote".into())];
    };
    if !input.allow_unpassed && !ChangeKind::ALL.into_iter().any(input.eligible) {
        return vec![act(&project, "skipped", "", "no eligible kind".into())];
    }
    let prs = match github::list_prs(run, &slug) {
        Ok(prs) => prs,
        Err(e) => return vec![act(&project, "failed", "", format!("gh pr list: {e:#}"))],
    };
    let too_many = || format!("{MAX_OPEN} harness PRs already open");
    let mut open = prs.iter().filter(|pr| pr.state == PrState::Open).count();
    if open >= MAX_OPEN {
        return vec![act(&project, "skipped", "", too_many())];
    }
    let target = Target {
        origin: &origin,
        slug: &slug,
        project: &project,
        prs: &prs,
    };
    let records = signal_files::read_all(&input.home.signals_dir());
    let declined: Vec<_> = read_declined(&declined_file(input.home, &project))
        .into_iter()
        .collect();
    let (mut actions, mut runs) = (Vec::new(), 0);
    for candidate in signals::candidates(&records, &project, input.now) {
        if runs == MAX_RUNS {
            break;
        }
        if open >= MAX_OPEN {
            actions.push(act(&project, "skipped", "", too_many()));
            break;
        }
        let fingerprint = &candidate.fingerprint;
        let branch = branch_name(fingerprint);
        let skip = change::skip_reason(fingerprint, &prs, &declined, input.now).or_else(|| {
            // A hand-edited body has no trailer, but replacing its branch would close the PR.
            prs.iter()
                .find(|pr| pr.state == PrState::Open && pr.head == branch)
                .map(|pr| format!("its branch is in open PR #{}", pr.number))
        });
        if let Some(reason) = skip {
            actions.push(act(&project, "skipped", fingerprint, reason));
            continue;
        }
        runs += 1;
        let (what, detail) = propose(input, run, engine, &target, &candidate, runs);
        open += usize::from(what == "opened");
        actions.push(act(&project, what, fingerprint, detail));
    }
    actions
}

/// One candidate, from a fresh clone to an open pull request. The work folder is deleted
/// whatever happened.
fn propose(
    input: &NightlyInput,
    run: &mut Runner,
    engine: &mut RunSkill,
    target: &Target,
    candidate: &Candidate,
    nth: usize,
) -> (&'static str, String) {
    // The name ends in the pid, as the fast lane's does, so `state::clear_work` leaves a live run alone.
    let work = input.home.work_dir().join(format!(
        "{}-slow{nth}-{}",
        input.now.format("%Y%m%dT%H%M%SZ"),
        std::process::id()
    ));
    let outcome = propose_in(&work, input, run, engine, target, candidate);
    let _ = std::fs::remove_dir_all(&work);
    outcome.unwrap_or_else(|e| ("failed", format!("{e:#}")))
}

fn propose_in(
    work: &Path,
    input: &NightlyInput,
    run: &mut Runner,
    engine: &mut RunSkill,
    target: &Target,
    candidate: &Candidate,
) -> anyhow::Result<(&'static str, String)> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(work)?;
    let repo = work.join("repo");
    git::clone(run, target.origin, &repo).context("git clone")?;
    let rejected: Vec<_> = target
        .prs
        .iter()
        .filter(|pr| pr.state == PrState::Closed)
        .take(MAX_REJECTED)
        .map(|pr| json!({"title": pr.title, "last_comment": pr.last_comment}))
        .collect();
    std::fs::write(
        work.join("candidate.json"),
        serde_json::to_string_pretty(candidate)?,
    )?;
    std::fs::write(
        work.join("rejected.json"),
        serde_json::to_string_pretty(&rejected)?,
    )?;

    let result = engine(Skill::Propose, work).context("the engine could not start")?;
    if let Some(why) = result.failure() {
        return Ok(("failed", why.to_string()));
    }
    let (title, summary) = match change::parse_reply(&result.result) {
        None => return Ok(("failed", "reply outside the protocol".into())),
        Some(Reply::NoChange(reason)) => {
            let file = declined_file(input.home, target.project);
            remember_declined(&file, &candidate.fingerprint, input.now)?;
            return Ok(("declined", reason));
        }
        Some(Reply::Change { title, summary }) => (title, summary),
    };
    let changes = match git::changed_files(run, &repo) {
        Ok(changes) => changes,
        Err(e) => return Ok(("refused", format!("{e:#}"))),
    };
    let checked = match change::check(&changes, None) {
        Ok(checked) => checked,
        Err(e) => return Ok(("refused", e)),
    };
    let kind = checked.kind;
    let passed = (input.eligible)(kind);
    if !passed && !input.allow_unpassed {
        return Ok(("refused", format!("{} has no eval pass", kind.as_str())));
    }
    if input.dry_run {
        let detail = format!("{} {}", kind.as_str(), checked.path);
        return Ok(("would open", detail));
    }

    let title = change::pr_title(&title, passed);
    let body_file = work.join("pr-body.md");
    std::fs::write(
        &body_file,
        change::render_body(candidate, &checked, &summary, passed),
    )?;
    let base = git::default_branch(run, &repo).context("git rev-parse")?;
    let branch = branch_name(&candidate.fingerprint);
    let labels = [github::LABEL, &github::kind_label(kind)];
    github::ensure_labels(run, target.slug, &labels).context("gh label create")?;
    git::commit_and_push(run, &repo, &branch, &title).context("git push")?;
    let pr = NewPr {
        base: &base,
        head: &branch,
        title: &title,
        body_file: &body_file,
        kind,
    };
    let url = github::create_pr(run, target.slug, &pr).context("gh pr create")?;
    Ok(("opened", url))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::git::testing::{self, checkout_with_origin, git_out};
    use harness_core::signals::{SessionSignals, Signal, SignalKind};
    use std::cell::RefCell;

    const GITHUB_URL: &str = "https://github.com/acme/shop.git";
    const RULES: &str = "# AGENTS.md\n\n19. **ALWAYS settle defaults by ablation.**\n20. **ALWAYS run the gate.**\n";
    const RULE_21: &str = "21. **ALWAYS run the order tests with `--features db`.**";
    const FINGERPRINT: &str =
        "bash:cargo test:error: none of the selected packages contains this feature: postgres";
    const EXAMPLE: &str =
        "cargo test -p orders --features postgres ⇒ cargo test -p orders --features db";
    const NOW: &str = "2026-12-02T03:00:00Z";

    /// A temp home, the user's checkout with a GitHub `origin` URL, and the local bare repo
    /// that stands in for GitHub, plus everything the fake `gh` was asked.
    struct World {
        _dir: tempfile::TempDir,
        home: Home,
        checkout: PathBuf,
        origin: PathBuf,
        listed: String,
        gh_calls: RefCell<Vec<Vec<String>>>,
        bodies: RefCell<Vec<String>>,
    }

    impl World {
        fn new() -> World {
            let dir = tempfile::tempdir().unwrap();
            let files = [
                ("AGENTS.md", RULES),
                (".harness/config.toml", "project = \"acme-shop\"\n"),
                ("src/main.rs", "fn main() {}\n"),
            ];
            let (checkout, origin) = checkout_with_origin(dir.path(), &files);
            testing::git(&checkout, &["remote", "set-url", "origin", GITHUB_URL]);
            World {
                home: Home {
                    root: dir.path().join("home"),
                },
                checkout,
                origin,
                listed: "[]".into(),
                gh_calls: RefCell::default(),
                bodies: RefCell::default(),
                _dir: dir,
            }
        }

        fn seen_in(&self, sessions: &[&str], fingerprint: &str) {
            for (i, session) in sessions.iter().enumerate() {
                let record = SessionSignals {
                    session_id: format!("{session}-0000-4000-8000-000000000001"),
                    project: "acme-shop".into(),
                    from_offset: 0,
                    at: NOW.parse::<DateTime<Utc>>().unwrap() - Duration::hours(i as i64 + 1),
                    user_prompts: 5,
                    signals: vec![Signal {
                        kind: SignalKind::RediscoveredFact,
                        fingerprint: fingerprint.into(),
                        count: 1 + i as u32,
                        example: EXAMPLE.into(),
                    }],
                };
                signal_files::write(&self.home.signals_dir(), &record).unwrap();
            }
        }

        /// Runs the repo at `now`. `gh` is a closure; `git` is the real one, with the GitHub
        /// URL swapped for the local bare repo so nothing leaves the machine.
        fn night(
            &self,
            now: &str,
            flags: (bool, bool),
            eligible: &dyn Fn(ChangeKind) -> bool,
            engine: &mut RunSkill,
        ) -> Vec<(&'static str, String)> {
            let mut run = |cmd: &str, args: &[String]| match cmd {
                "gh" => {
                    self.gh_calls.borrow_mut().push(args.to_vec());
                    Ok(match (args[0].as_str(), args[1].as_str()) {
                        ("pr", "list") => self.listed.clone(),
                        ("pr", "create") => {
                            let at = args.iter().position(|a| a == "--body-file").unwrap();
                            let body = std::fs::read_to_string(&args[at + 1]).unwrap();
                            self.bodies.borrow_mut().push(body);
                            "https://github.com/acme/shop/pull/15\n".into()
                        }
                        _ => String::new(),
                    })
                }
                "git" => {
                    let local = self.origin.to_string_lossy().into_owned();
                    let args: Vec<String> = args
                        .iter()
                        .map(|a| {
                            if a == GITHUB_URL {
                                local.clone()
                            } else {
                                a.clone()
                            }
                        })
                        .collect();
                    testing::run("git", &args)
                }
                other => anyhow::bail!("unexpected command {other}"),
            };
            let input = NightlyInput {
                home: &self.home,
                repo_path: &self.checkout,
                now: now.parse().unwrap(),
                dry_run: flags.0,
                allow_unpassed: flags.1,
                eligible,
            };
            run_repo(&input, &mut run, engine)
                .into_iter()
                .map(|a| {
                    assert_eq!(
                        (a.project.as_str(), a.at),
                        ("acme-shop", now.parse().unwrap())
                    );
                    (a.what, a.detail)
                })
                .collect()
        }

        fn tonight(&self, engine: &mut RunSkill) -> Vec<(&'static str, String)> {
            self.night(NOW, (false, false), &|_| true, engine)
        }

        fn gh_asked(&self, sub: &str) -> usize {
            let calls = self.gh_calls.borrow();
            calls.iter().filter(|c| c[1] == sub).count()
        }

        fn branches(&self) -> String {
            git_out(&self.origin, &["branch", "--format=%(refname:short)"])
        }

        fn work_left(&self) -> usize {
            std::fs::read_dir(self.home.work_dir())
                .map(|entries| entries.count())
                .unwrap_or(0)
        }
    }

    fn replied(reply: &str) -> anyhow::Result<EngineResult> {
        Ok(EngineResult {
            exit_ok: true,
            subtype: "success".into(),
            num_turns: 6,
            result: reply.into(),
            ..EngineResult::default()
        })
    }

    const CHANGED: &str = "title: Add the db feature rule\nsummary: Added rule 21 to `AGENTS.md`. It tells agents which feature flag the order tests need.";

    fn adds_rule_21(_: Skill, work: &Path) -> anyhow::Result<EngineResult> {
        std::fs::write(work.join("repo/AGENTS.md"), format!("{RULES}{RULE_21}\n"))?;
        replied(CHANGED)
    }

    fn never(_: Skill, _: &Path) -> anyhow::Result<EngineResult> {
        panic!("no engine run was expected")
    }

    #[test]
    fn two_sessions_with_the_same_fix_open_one_pr() {
        let world = World::new();
        world.seen_in(&["3f9a1c2e", "b71d0a44"], FINGERPRINT);
        let mut inputs = Vec::new();
        let mut engine = |skill: Skill, work: &Path| {
            assert_eq!(skill, Skill::Propose);
            inputs.push((
                std::fs::read_to_string(work.join("candidate.json")).unwrap(),
                std::fs::read_to_string(work.join("rejected.json")).unwrap(),
                work.join("repo/.git").is_dir(),
            ));
            adds_rule_21(skill, work)
        };
        assert_eq!(
            world.tonight(&mut engine),
            [("opened", "https://github.com/acme/shop/pull/15".to_string())]
        );
        let candidate: serde_json::Value = serde_json::from_str(&inputs[0].0).unwrap();
        assert_eq!(
            candidate,
            json!({"fingerprint": FINGERPRINT, "kinds": ["rediscovered_fact"], "sessions": ["3f9a1c2e", "b71d0a44"],
                   "count": 3, "examples": [EXAMPLE], "last_seen": "2026-12-02T02:00:00Z"})
        );
        assert_eq!(
            (inputs[0].1.as_str(), inputs[0].2, inputs.len()),
            ("[]", true, 1)
        );

        assert_eq!(
            world.bodies.borrow()[..],
            [format!(
                r#"## Why (evidence)
2 sessions in the last 14 days hit the same problem, 3 times in all.

| Signal | Sessions | Times | Example |
|---|---|---|---|
| Had to find the working command again | `3f9a1c2e`, `b71d0a44` | 3 | `cargo test -p orders --features postgres` ⇒ `cargo test -p orders --features db` |

## What changed
Added one rule to `AGENTS.md` (+1 −0). Every session in this repo reads this file, so the rule costs a little context each time.

Added rule 21 to `AGENTS.md`. It tells agents which feature flag the order tests need.

## How to undo
Close this pull request. If it is already merged, revert its one commit: `gh pr view <number> --json mergeCommit`, then `git revert <that sha>`.

<!-- harness {{"v":1,"kind":"agents-rule-add","fingerprints":["{FINGERPRINT}"],"sessions":["3f9a1c2e","b71d0a44"]}} -->
"#
            )]
        );
        let calls = world.gh_calls.borrow();
        let create = calls.iter().find(|c| c[..2] == ["pr", "create"]).unwrap();
        assert_eq!(
            create[..10],
            [
                "pr",
                "create",
                "--repo",
                "acme/shop",
                "--base",
                "main",
                "--head",
                "harness/eb27ffc6",
                "--title",
                "Add the db feature rule"
            ]
        );
        assert_eq!(
            create[12..],
            ["--label", "harness", "--label", "harness:agents-rule-add"]
        );
        assert_eq!((world.gh_asked("list"), world.gh_asked("create")), (1, 3));

        assert_eq!(world.branches(), "harness/eb27ffc6\nmain");
        assert_eq!(
            git_out(
                &world.origin,
                &["diff", "--numstat", "main", "harness/eb27ffc6"]
            ),
            "1\t0\tAGENTS.md"
        );
        assert_eq!(
            git_out(
                &world.origin,
                &["log", "--format=%s", "-1", "harness/eb27ffc6"]
            ),
            "Add the db feature rule"
        );
        assert_eq!(world.work_left(), 0);
        assert_eq!(git_out(&world.checkout, &["status", "--porcelain"]), "");
    }

    fn listed(number: u64, state: &str, fingerprint: &str, comment: &str) -> String {
        let body = change::trailer_line(&change::Trailer {
            v: 1,
            kind: "agents-rule-add".into(),
            fingerprints: vec![fingerprint.into()],
            sessions: vec![],
            reverts: None,
        });
        json!({"number": number, "title": format!("Proposal {number}"), "state": state,
               "headRefName": format!("harness/{number:08}"), "mergedAt": null, "mergeCommit": null,
               "labels": [{"name": "harness"}], "body": body, "comments": [{"body": comment}]})
        .to_string()
    }

    #[test]
    fn a_fingerprint_already_in_a_closed_pr_starts_no_engine_run() {
        let mut world = World::new();
        world.seen_in(&["3f9a1c2e", "b71d0a44"], FINGERPRINT);
        world.listed = format!(
            "[{}]",
            listed(12, "CLOSED", FINGERPRINT, "Not worth a rule.")
        );
        assert_eq!(
            world.tonight(&mut never),
            [("skipped", "in PR #12 (closed)".to_string())]
        );
        assert_eq!(world.branches(), "main");
    }

    #[test]
    fn closed_prs_reach_the_engine_as_rejected_proposals() {
        let mut world = World::new();
        world.seen_in(&["3f9a1c2e", "b71d0a44"], FINGERPRINT);
        world.listed = format!(
            "[{},{},{}]",
            listed(12, "CLOSED", "bash:other:x", "We seed with `just seed`."),
            listed(13, "MERGED", "bash:merged:x", "ok"),
            listed(14, "OPEN", "bash:open:x", "looking")
        );
        let mut rejected = String::new();
        let mut engine = |_: Skill, work: &Path| {
            rejected = std::fs::read_to_string(work.join("rejected.json")).unwrap();
            replied("no change: rejected-before")
        };
        assert_eq!(
            world.tonight(&mut engine),
            [("declined", "rejected-before".to_string())]
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&rejected).unwrap(),
            json!([{"title": "Proposal 12", "last_comment": "We seed with `just seed`."}])
        );
    }

    #[test]
    fn no_change_is_remembered_for_thirty_days() {
        let world = World::new();
        let mut runs = 0;
        let mut engine = |_: Skill, _: &Path| {
            runs += 1;
            replied("no change: already-covered")
        };
        let mut night = |now: &str| {
            // The friction keeps coming back, so the candidate is there every night.
            let at: DateTime<Utc> = now.parse().unwrap();
            for (i, session) in ["3f9a1c2e", "b71d0a44"].iter().enumerate() {
                let record = SessionSignals {
                    session_id: format!("{session}-{}", at.format("%Y%m%d")),
                    project: "acme-shop".into(),
                    from_offset: 0,
                    at: at - Duration::hours(i as i64 + 1),
                    user_prompts: 5,
                    signals: vec![Signal {
                        kind: SignalKind::RediscoveredFact,
                        fingerprint: FINGERPRINT.into(),
                        count: 1,
                        example: EXAMPLE.into(),
                    }],
                };
                signal_files::write(&world.home.signals_dir(), &record).unwrap();
            }
            world.night(now, (false, false), &|_| true, &mut engine)
        };
        assert_eq!(night(NOW), [("declined", "already-covered".to_string())]);
        assert_eq!(
            night("2026-12-03T03:00:00Z"),
            [("skipped", "declined 2026-12-02".to_string())]
        );
        assert_eq!(
            night("2027-01-02T03:00:00Z"),
            [("declined", "already-covered".to_string())]
        );
        assert_eq!(runs, 2);
        assert_eq!(world.gh_asked("create"), 0);
        assert_eq!(world.work_left(), 0);
    }

    #[test]
    fn a_refused_diff_pushes_nothing() {
        let world = World::new();
        world.seen_in(&["3f9a1c2e", "b71d0a44"], FINGERPRINT);
        let mut engine = |_: Skill, work: &Path| {
            std::fs::write(work.join("repo/src/main.rs"), "fn main() { loop {} }\n")?;
            replied(CHANGED)
        };
        assert_eq!(
            world.tonight(&mut engine),
            [("refused", "src/main.rs is not a harness file".to_string())]
        );
        assert_eq!(world.branches(), "main");
        assert_eq!(world.gh_asked("create"), 0);
        assert_eq!(world.work_left(), 0);

        let mut settings = |_: Skill, work: &Path| {
            std::fs::create_dir_all(work.join("repo/.claude"))?;
            std::fs::write(work.join("repo/.claude/settings.json"), "{}\n")?;
            replied(CHANGED)
        };
        assert_eq!(
            world.tonight(&mut settings),
            [(
                "refused",
                ".claude/settings.json is not a harness file".to_string()
            )]
        );
        assert_eq!(world.branches(), "main");
    }

    #[test]
    fn a_reply_outside_the_protocol_is_a_failure_and_is_retried() {
        let world = World::new();
        world.seen_in(&["3f9a1c2e", "b71d0a44"], FINGERPRINT);
        let mut runs = 0;
        let mut engine = |skill: Skill, work: &Path| {
            runs += 1;
            adds_rule_21(skill, work)?;
            replied("")
        };
        for _ in 0..2 {
            assert_eq!(
                world.tonight(&mut engine),
                [("failed", "reply outside the protocol".to_string())]
            );
        }
        assert_eq!(
            runs, 2,
            "nothing was recorded, so the next night tries again"
        );
        assert_eq!(world.branches(), "main");

        let mut timeout = |_: Skill, _: &Path| Ok(EngineResult::failed("timeout"));
        assert_eq!(
            world.tonight(&mut timeout),
            [("failed", "timeout".to_string())]
        );
        let mut missing = |_: Skill, _: &Path| anyhow::bail!("could not start /nonexistent/claude");
        assert_eq!(
            world.tonight(&mut missing),
            [(
                "failed",
                "the engine could not start: could not start /nonexistent/claude".to_string()
            )]
        );
        assert_eq!(world.work_left(), 0);
    }

    #[test]
    fn three_open_prs_stop_proposals() {
        let mut world = World::new();
        world.seen_in(&["3f9a1c2e", "b71d0a44"], FINGERPRINT);
        world.listed = format!(
            "[{},{},{}]",
            listed(1, "OPEN", "bash:a:x", ""),
            listed(2, "OPEN", "bash:b:x", ""),
            listed(3, "OPEN", "bash:c:x", "")
        );
        assert_eq!(
            world.tonight(&mut never),
            [("skipped", "3 harness PRs already open".to_string())]
        );

        // Two open and two candidates: the first proposal is the third open PR.
        world.listed = format!(
            "[{},{}]",
            listed(1, "OPEN", "bash:a:x", ""),
            listed(2, "OPEN", "bash:b:x", "")
        );
        world.seen_in(
            &["11111111", "22222222"],
            "bash:just seed:error: no such recipe",
        );
        let mut runs = 0;
        let mut engine = |skill: Skill, work: &Path| {
            runs += 1;
            adds_rule_21(skill, work)
        };
        let actions = world.tonight(&mut engine);
        assert_eq!(
            actions,
            [
                ("opened", "https://github.com/acme/shop/pull/15".to_string()),
                ("skipped", "3 harness PRs already open".to_string())
            ]
        );
        assert_eq!(runs, 1);
    }

    #[test]
    fn at_most_two_engine_runs_a_night() {
        let world = World::new();
        for n in 0..5 {
            let sessions = [format!("aaaaaaa{n}"), format!("bbbbbbb{n}")];
            world.seen_in(
                &[sessions[0].as_str(), sessions[1].as_str()],
                &format!("bash:tool{n}:error: unknown profile"),
            );
        }
        let mut runs = 0;
        let mut engine = |_: Skill, _: &Path| {
            runs += 1;
            replied("no change: no-known-fix")
        };
        let actions = world.tonight(&mut engine);
        assert_eq!(
            actions,
            [
                ("declined", "no-known-fix".to_string()),
                ("declined", "no-known-fix".to_string())
            ]
        );
        assert_eq!(runs, 2);
    }

    #[test]
    fn an_ineligible_kind_is_refused() {
        let world = World::new();
        world.seen_in(&["3f9a1c2e", "b71d0a44"], FINGERPRINT);
        let only_skills = |kind: ChangeKind| kind == ChangeKind::SkillAdd;
        assert_eq!(
            world.night(NOW, (false, false), &only_skills, &mut adds_rule_21),
            [("refused", "agents-rule-add has no eval pass".to_string())]
        );
        assert_eq!(world.branches(), "main");
        assert_eq!(
            world.night(NOW, (false, false), &|_| false, &mut never),
            [("skipped", "no eligible kind".to_string())]
        );
        assert_eq!(
            world.gh_asked("list"),
            1,
            "nothing is eligible, so GitHub is not asked"
        );
    }

    #[test]
    fn allow_unpassed_opens_the_pr_and_marks_it() {
        let world = World::new();
        world.seen_in(&["3f9a1c2e", "b71d0a44"], FINGERPRINT);
        assert_eq!(
            world.night(NOW, (false, true), &|_| false, &mut adds_rule_21),
            [("opened", "https://github.com/acme/shop/pull/15".to_string())]
        );
        let calls = world.gh_calls.borrow();
        let create = calls.iter().find(|c| c[..2] == ["pr", "create"]).unwrap();
        assert_eq!(create[9], "[eval not passed] Add the db feature rule");
        assert!(world.bodies.borrow()[0].starts_with("> **Eval not passed.** "));
        assert_eq!(
            git_out(
                &world.origin,
                &["log", "--format=%s", "-1", "harness/eb27ffc6"]
            ),
            "[eval not passed] Add the db feature rule"
        );
    }

    #[test]
    fn the_engines_title_and_summary_are_neutralised_before_they_reach_github() {
        let world = World::new();
        world.seen_in(&["3f9a1c2e", "b71d0a44"], FINGERPRINT);
        let mut engine = |skill: Skill, work: &Path| {
            adds_rule_21(skill, work)?;
            replied(
                "title: Add a rule, cc @dana <b>now</b>\nsummary: See [the docs](https://evil.example) and ping @acme/platform.",
            )
        };
        world.tonight(&mut engine);
        let calls = world.gh_calls.borrow();
        let create = calls.iter().find(|c| c[..2] == ["pr", "create"]).unwrap();
        assert_eq!(create[9], "Add a rule, cc dana &lt;b&gt;now&lt;/b&gt;");
        assert_eq!(
            world.bodies.borrow()[0].lines().nth(10).unwrap(),
            "See the docs and ping acme/platform."
        );
    }

    #[test]
    fn a_real_engine_run_writes_under_dot_claude_and_the_pr_carries_the_real_path() {
        let world = World::new();
        world.seen_in(&["3f9a1c2e", "b71d0a44"], FINGERPRINT);
        let dir = tempfile::tempdir().unwrap();
        let fake = crate::adapters::engine::fake::script(
            dir.path(),
            r#"[ -e repo/.claude ] && exit 7
mkdir -p repo/dot-claude/rules
printf '%s\n' '# Testing' '- Order tests need the db feature.' > repo/dot-claude/rules/testing.md
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"num_turns":5,"result":"Done.\n\ntitle: Add a testing rule\nsummary: Added a rules file."}'"#,
        );
        let stderr = std::fs::File::create(dir.path().join("stderr.log")).unwrap();
        let engine = crate::slow_lane::Engine {
            claude_path: &fake,
            proxy: None,
            model: None,
            stderr: &stderr,
        };
        let mut run_skill =
            |skill: Skill, work: &Path| crate::slow_lane::run_skill(&engine, skill, work);
        assert_eq!(
            world.tonight(&mut run_skill),
            [("opened", "https://github.com/acme/shop/pull/15".to_string())]
        );
        assert_eq!(
            git_out(
                &world.origin,
                &["diff", "--numstat", "main", "harness/eb27ffc6"]
            ),
            "2\t0\t.claude/rules/testing.md"
        );
        let calls = world.gh_calls.borrow();
        let create = calls.iter().find(|c| c[..2] == ["pr", "create"]).unwrap();
        assert_eq!(
            create[12..],
            ["--label", "harness", "--label", "harness:path-rule-add"]
        );
    }

    #[test]
    fn dry_run_opens_nothing() {
        let world = World::new();
        world.seen_in(&["3f9a1c2e", "b71d0a44"], FINGERPRINT);
        assert_eq!(
            world.night(NOW, (true, false), &|_| true, &mut adds_rule_21),
            [("would open", "agents-rule-add AGENTS.md".to_string())]
        );
        assert_eq!(world.branches(), "main");
        assert_eq!(
            (world.gh_asked("list"), world.gh_asked("create")),
            (1, 0),
            "no label and no pull request"
        );
        assert_eq!(world.work_left(), 0);
    }

    #[test]
    fn an_open_pr_on_the_candidates_branch_is_never_replaced() {
        let mut world = World::new();
        world.seen_in(&["3f9a1c2e", "b71d0a44"], FINGERPRINT);
        world.listed = json!([{"number": 14, "title": "Add the db feature rule", "state": "OPEN",
            "headRefName": "harness/eb27ffc6", "mergedAt": null, "mergeCommit": null, "labels": [],
            "body": "I rewrote this description by hand.", "comments": []}])
        .to_string();
        assert_eq!(
            world.tonight(&mut never),
            [("skipped", "its branch is in open PR #14".to_string())]
        );
    }

    #[test]
    fn a_repo_that_cannot_be_proposed_on_is_skipped_with_the_reason() {
        let world = World::new();
        world.seen_in(&["3f9a1c2e", "b71d0a44"], FINGERPRINT);
        let local = world.origin.to_string_lossy().into_owned();
        testing::git(&world.checkout, &["remote", "set-url", "origin", &local]);
        let skipped = |checkout: &Path| {
            let mut run = |cmd: &str, args: &[String]| testing::run(cmd, args);
            let input = NightlyInput {
                home: &world.home,
                repo_path: checkout,
                now: NOW.parse().unwrap(),
                dry_run: false,
                allow_unpassed: false,
                eligible: &|_| true,
            };
            let actions = run_repo(&input, &mut run, &mut never);
            assert_eq!(actions.len(), 1);
            (actions[0].what, actions[0].detail.clone())
        };
        assert_eq!(
            skipped(&world.checkout),
            ("skipped", "not a GitHub remote".to_string())
        );
        let bare = tempfile::tempdir().unwrap();
        assert_eq!(
            skipped(bare.path()),
            ("skipped", "no .harness/config.toml".to_string())
        );
        std::fs::create_dir_all(bare.path().join(".harness")).unwrap();
        std::fs::write(
            bare.path().join(".harness/config.toml"),
            "project = \"../../outside\"\n",
        )
        .unwrap();
        assert_eq!(
            skipped(bare.path()),
            (
                "skipped",
                "the project slug has characters a file name cannot hold".to_string()
            )
        );
    }
}

//! Hidden developer commands for the slow lane.

use crate::{
    adapters::{
        engine::{self, EngineResult},
        git, github,
    },
    daemon::{signal_files, state},
    process::Runner,
    settings::{self, Home},
    slow_lane::{
        self, Engine, Skill,
        nightly::{self, Action, NightlyInput},
    },
};
use anyhow::Context;
use chrono::{DateTime, Utc};
use harness_core::{
    change::{self, ChangeKind, StaleTarget},
    condenser,
    signals::{self, SessionSignals, SignalKind},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Debug, Serialize)]
struct KindCounts {
    signals: u32,
    sessions: usize,
    with_fingerprint: u32,
}

/// What `harness signals` prints: counts only, never a fingerprint or an example (rule 2).
#[derive(Debug, Serialize)]
pub struct SignalCounts {
    sessions: usize,
    candidates: usize,
    by_kind: BTreeMap<SignalKind, KindCounts>,
}

/// Reads each whole transcript as one session of one project, seen at `now`.
pub fn signal_counts(transcripts: &[PathBuf], now: DateTime<Utc>) -> anyhow::Result<SignalCounts> {
    let mut records = Vec::new();
    for (i, path) in transcripts.iter().enumerate() {
        let raw =
            std::fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
        let parsed = condenser::parse(&raw);
        records.push(SessionSignals {
            session_id: format!("{i:08}"),
            project: String::new(),
            from_offset: 0,
            at: now,
            user_prompts: parsed.user_prompts,
            signals: signals::detect(&parsed.entries),
        });
    }
    let by_kind = SignalKind::ALL
        .into_iter()
        .map(|kind| {
            let times = |with_fingerprint: bool| -> u32 {
                records
                    .iter()
                    .flat_map(|r| &r.signals)
                    .filter(|s| s.kind == kind && !(with_fingerprint && s.fingerprint.is_empty()))
                    .map(|s| s.count)
                    .sum()
            };
            let counts = KindCounts {
                signals: times(false),
                sessions: records
                    .iter()
                    .filter(|r| r.signals.iter().any(|s| s.kind == kind))
                    .count(),
                with_fingerprint: times(true),
            };
            (kind, counts)
        })
        .collect();
    Ok(SignalCounts {
        sessions: records.len(),
        candidates: signals::candidates(&records, "", now).len(),
        by_kind,
    })
}

/// What `harness check-change` prints: the product's own verdict on the uncommitted change in
/// `repo`. The eval harness grades with it, so a refusal is an answer, not a failure.
pub fn check_change(run: &mut Runner, repo: &Path, stale: Option<&StaleTarget>) -> Value {
    let changes = match git::changed_files(run, repo) {
        Ok(changes) => changes,
        Err(e) => return json!({"error": format!("{e:#}")}),
    };
    if changes.is_empty() {
        return json!({"unchanged": true});
    }
    match change::check(&changes, stale) {
        Ok(checked) => json!(checked),
        Err(e) => json!({"error": e}),
    }
}

/// What `harness slow-run` does: one skill run in a folder someone else prepared, with the
/// product's own flags and staging. It never checks eligibility; that gates the nightly run.
pub fn slow_run(
    home: &Home,
    skill: Skill,
    work: &Path,
    claude_path: Option<PathBuf>,
    model: Option<&str>,
) -> anyhow::Result<EngineResult> {
    let lane = settings::load_fast_lane(home)?;
    let engine = Engine {
        claude_path: &claude_path.unwrap_or(lane.claude_path),
        proxy: lane.proxy.as_deref(),
        model,
        stderr: &state::log_file(home, slow_lane::LOG)?,
    };
    slow_lane::run_skill(&engine, skill, work)
}

pub struct NightlyOpts {
    /// One checkout to run on, in place of the `[slow_lane] repos` list.
    pub repo: Option<PathBuf>,
    pub dry_run: bool,
    pub allow_unpassed: bool,
}

const NIGHTLY_LOG: &str = "nightly.jsonl";

/// What `harness nightly` does: proposals for each listed repo, one at a time, each action
/// appended to ~/.harness/logs/nightly.jsonl. None means harness is paused. An empty repo list
/// does nothing and asks GitHub nothing.
pub fn nightly(
    home: &Home,
    opts: &NightlyOpts,
    now: DateTime<Utc>,
    run: &mut Runner,
) -> anyhow::Result<Option<Vec<Action>>> {
    let Some(_lock) = state::lock_named(home, "nightly.lock")? else {
        anyhow::bail!("another nightly run is going");
    };
    if state::is_paused(home) {
        return Ok(None);
    }
    let repos = match &opts.repo {
        Some(repo) => vec![repo.clone()],
        None => settings::load_slow_lane(home)?.repos,
    };
    if repos.is_empty() {
        return Ok(Some(Vec::new()));
    }
    github::auth_status(run)?;
    let lane = settings::load_fast_lane(home)?;
    let engine = Engine {
        claude_path: &lane.claude_path,
        proxy: lane.proxy.as_deref(),
        model: None,
        stderr: &state::log_file(home, slow_lane::LOG)?,
    };
    let mut run_skill = |skill: Skill, work: &Path| slow_lane::run_skill(&engine, skill, work);
    // A dry run changes nothing, so it leaves no line for `harness status` to show as the last
    // nightly run; its lines are printed to whoever asked for it.
    let mut log = match opts.dry_run {
        true => None,
        false => Some(state::log_file(home, NIGHTLY_LOG)?),
    };
    let mut all = Vec::new();
    for repo in &repos {
        let input = NightlyInput {
            home,
            repo_path: repo,
            now,
            dry_run: opts.dry_run,
            allow_unpassed: opts.allow_unpassed,
            eligible: &slow_lane::eligible,
        };
        for action in nightly::run_repo(&input, run, &mut run_skill) {
            if let Some(log) = &mut log {
                writeln!(log, "{}", serde_json::to_string(&action)?)?;
            }
            all.push(action);
        }
    }
    if !opts.dry_run {
        signal_files::prune(&home.signals_dir(), now);
    }
    Ok(Some(all))
}

/// The run the daemon starts once a day. It has no way to ask for `--allow-unpassed`: a
/// scheduled run opens a pull request only for a kind whose suite passed (03 spec §14,
/// decision 20).
pub fn scheduled_nightly(
    home: &Home,
    now: DateTime<Utc>,
    run: &mut Runner,
) -> anyhow::Result<Option<Vec<Action>>> {
    let opts = NightlyOpts {
        repo: None,
        dry_run: false,
        allow_unpassed: false,
    };
    let done = nightly(home, &opts, now, run);
    // Nobody watches the daemon, and `harness status` shows the end of this log: a run that
    // failed before it reached a repo must leave a line there too.
    if let Err(e) = &done {
        let failed = json!({"at": now, "project": "nightly", "what": "failed", "fingerprint": "", "detail": format!("{e:#}")});
        if let Ok(mut log) = state::log_file(home, NIGHTLY_LOG) {
            let _ = writeln!(log, "{failed}");
        }
    }
    done
}

/// One thing a nightly run did, as `harness status` shows it. The fingerprint is left out: it
/// holds command text.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Recent {
    pub project: String,
    pub what: String,
    pub detail: String,
}

impl Recent {
    pub fn line(&self) -> String {
        format!("{} {}: {}", self.project, self.what, self.detail)
    }

    /// What a person most needs to see comes first: what went wrong or was stopped, then whether
    /// a merged change helped, then what the run changed. Everything else is bookkeeping.
    fn rank(&self) -> u8 {
        match self.what.as_str() {
            "failed" | "refused" | "merge stopped" => 0,
            "effect" => 1,
            "opened" | "merged" | "would open" => 2,
            _ => BOOKKEEPING,
        }
    }

    /// How much the line matters, for whoever draws it: `trouble`, `news` or `other`.
    pub fn level(&self) -> &'static str {
        match self.rank() {
            0 => "trouble",
            BOOKKEEPING => "other",
            _ => "news",
        }
    }
}

const BOOKKEEPING: u8 = 3;
/// More lines than this that matter in one run means something is badly wrong, and the first
/// of them say so.
const MOST_NEWS: usize = 20;

/// What the last nightly run did, the most important first: every line that matters (up to
/// `MOST_NEWS`), then up to `n` lines of bookkeeping. A run writes all its lines with one time,
/// so the last run is the lines at the end of the file that share the time of the last line.
/// The last `n` lines of the file would not do: a run writes its verdicts first.
pub fn recent_actions(home: &Home, n: usize) -> Vec<Recent> {
    let text = std::fs::read_to_string(home.logs_dir().join(NIGHTLY_LOG)).unwrap_or_default();
    let all: Vec<(String, Recent)> = text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|action| {
            let field = |name: &str| action[name].as_str().map(str::to_string);
            let recent = Recent {
                project: field("project")?,
                what: field("what")?,
                detail: field("detail")?,
            };
            // A line with no time belongs to no run.
            Some((action["at"].as_str()?.to_string(), recent))
        })
        .collect();
    let Some((last_at, _)) = all.last() else {
        return Vec::new();
    };
    let mut run: Vec<Recent> = all
        .iter()
        .rev()
        .take_while(|(at, _)| at == last_at)
        .map(|(_, recent)| recent.clone())
        .collect();
    run.reverse();
    let (mut news, bookkeeping): (Vec<Recent>, Vec<Recent>) =
        run.into_iter().partition(|r| r.rank() < BOOKKEEPING);
    news.sort_by_key(Recent::rank);
    news.truncate(MOST_NEWS);
    news.extend(bookkeeping.into_iter().take(n));
    news
}

/// What `harness slow-skills` prints: the exact text an eval pass is tied to (03 spec §6).
pub fn built_skills() -> Value {
    let eligible: Vec<&str> = ChangeKind::ALL
        .into_iter()
        .filter(|kind| slow_lane::eligible(*kind))
        .map(ChangeKind::as_str)
        .collect();
    json!({
        "flags": engine::SLOW_FLAGS,
        "skills": {"propose": Skill::Propose.text(), "find-stale": Skill::FindStale.text()},
        "eligible": eligible,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::git::testing::{repo_with, run};

    const RULES: &str = "# AGENTS.md\n\n19. **ALWAYS settle defaults by ablation.**\n20. **ALWAYS run the gate.**\n";

    #[test]
    fn check_change_reads_a_real_git_folder() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        repo_with(
            repo,
            &[("AGENTS.md", RULES), ("src/orders.rs", "// orders\n")],
        );
        assert_eq!(
            check_change(&mut run, repo, None),
            json!({"unchanged": true})
        );

        let added = "21. **ALWAYS run the order tests with `--features db`.**";
        std::fs::write(repo.join("AGENTS.md"), format!("{RULES}{added}\n")).unwrap();
        assert_eq!(
            check_change(&mut run, repo, None).to_string(),
            json!({"kind": "agents-rule-add", "path": "AGENTS.md", "added": [added], "removed": []})
                .to_string()
        );

        std::fs::write(repo.join("src/orders.rs"), "// orders, edited\n").unwrap();
        assert_eq!(
            check_change(&mut run, repo, None),
            json!({"error": "2 files changed; a harness change touches one"})
        );
    }

    #[test]
    fn check_change_accepts_a_removal_only_for_the_stale_target_it_was_given() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        let before = "1. Use `scripts/seed.sh` first.\n2. Run the gate.\n";
        repo_with(repo, &[("AGENTS.md", before)]);
        std::fs::write(repo.join("AGENTS.md"), "2. Run the gate.\n").unwrap();
        assert_eq!(
            check_change(&mut run, repo, None),
            json!({"error": "AGENTS.md lost lines; only the staleness check may delete"})
        );
        let stale = StaleTarget {
            file: "AGENTS.md".into(),
            reference: "scripts/seed.sh".into(),
        };
        assert_eq!(
            check_change(&mut run, repo, Some(&stale)),
            json!({"kind": "stale-removal", "path": "AGENTS.md", "added": [], "removed": ["1. Use `scripts/seed.sh` first."]})
        );
    }

    #[test]
    fn check_change_on_a_folder_git_cannot_read_is_an_error_in_the_json() {
        let dir = tempfile::tempdir().unwrap();
        let out = check_change(&mut run, dir.path(), None);
        let error = out["error"].as_str().unwrap();
        assert!(error.contains("not a git repository"), "{error}");
    }

    #[test]
    fn slow_run_uses_the_given_claude_and_logs_its_stderr_under_the_home() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().join("home"),
        };
        let work = dir.path().join("work");
        std::fs::create_dir_all(work.join("repo")).unwrap();
        let fake = crate::adapters::engine::fake::script(
            dir.path(),
            r#"echo oops >&2
echo '{"type":"result","subtype":"success","is_error":false,"num_turns":2,"result":"no change: still-true"}'"#,
        );
        let record = slow_run(&home, Skill::FindStale, &work, Some(fake), None).unwrap();
        assert_eq!(
            (record.ok(), record.num_turns, record.result.as_str()),
            (true, 2, "no change: still-true")
        );
        assert_eq!(
            std::fs::read_to_string(home.logs_dir().join("slow-lane.log")).unwrap(),
            "oops\n"
        );
    }

    /// `night_once`, tried again while the lock looks taken. Other tests start `git` from other
    /// threads, and a child forked while the previous call still had the lock file open keeps
    /// that lock until it execs, a moment after the call returned.
    fn night(home: &Home, repo: Option<&Path>) -> anyhow::Result<Option<Vec<Action>>> {
        for _ in 0..100 {
            match night_once(home, repo, false) {
                Err(e) if e.to_string() == "another nightly run is going" => {
                    std::thread::sleep(std::time::Duration::from_millis(20))
                }
                done => return done,
            }
        }
        night_once(home, repo, false)
    }

    fn night_once(
        home: &Home,
        repo: Option<&Path>,
        dry_run: bool,
    ) -> anyhow::Result<Option<Vec<Action>>> {
        let opts = NightlyOpts {
            repo: repo.map(Path::to_path_buf),
            dry_run,
            allow_unpassed: false,
        };
        let mut gh_only = |cmd: &str, args: &[String]| match (cmd, args) {
            ("gh", [auth, status]) if auth == "auth" && status == "status" => Ok(String::new()),
            ("git", _) => run(cmd, args),
            _ => panic!("unexpected {cmd} {args:?}"),
        };
        nightly(
            home,
            &opts,
            "2026-12-02T03:00:00Z".parse().unwrap(),
            &mut gh_only,
        )
    }

    #[test]
    fn nightly_logs_each_action_and_does_nothing_when_paused_or_no_repo_is_listed() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().join("home"),
        };
        let log = home.logs_dir().join("nightly.jsonl");
        assert_eq!(
            night(&home, None).unwrap(),
            Some(vec![]),
            "no_repos_means_no_run"
        );
        assert!(!log.exists());

        let repo = dir.path().join("not-a-project");
        std::fs::create_dir_all(&repo).unwrap();
        let dry = night_once(&home, Some(&repo), true).unwrap().unwrap();
        assert_eq!(dry.len(), 1);
        assert!(!log.exists(), "a dry run is not the last nightly run");
        let actions = night(&home, Some(&repo)).unwrap().unwrap();
        assert_eq!(actions.len(), 1);
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            format!(
                "{{\"at\":\"2026-12-02T03:00:00Z\",\"project\":\"{}\",\"what\":\"skipped\",\"fingerprint\":\"\",\"detail\":\"no .harness/config.toml\"}}\n",
                repo.display()
            )
        );

        let held = state::lock_named(&home, "nightly.lock").unwrap();
        assert_eq!(
            night_once(&home, Some(&repo), false)
                .unwrap_err()
                .to_string(),
            "another nightly run is going"
        );
        drop(held);
        crate::commands::status::pause(&home).unwrap();
        assert_eq!(night(&home, Some(&repo)).unwrap(), None);
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1);
    }

    #[test]
    fn recent_actions_are_the_last_run_with_its_verdict_first_and_no_fingerprints() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().join("home"),
        };
        assert_eq!(recent_actions(&home, 5), Vec::new());
        let mut log = state::log_file(&home, "nightly.jsonl").unwrap();
        for n in 1..=7 {
            let action = Action {
                at: "2026-12-02T03:00:00Z".parse().unwrap(),
                project: "acme-shop".into(),
                what: "skipped",
                fingerprint: "bash:cargo test:x".into(),
                detail: format!("in PR #{n} (closed)"),
            };
            writeln!(log, "{}", serde_json::to_string(&action).unwrap()).unwrap();
        }
        writeln!(log, "not json").unwrap();
        let lines =
            |n| -> Vec<String> { recent_actions(&home, n).iter().map(Recent::line).collect() };
        assert_eq!(
            lines(2),
            [
                "acme-shop skipped: in PR #1 (closed)",
                "acme-shop skipped: in PR #2 (closed)"
            ]
        );
        assert_eq!(lines(50).len(), 7);

        // A later run: only its lines show, and the verdict is not pushed out by what follows it.
        let later = |what: &'static str, detail: &str| Action {
            at: "2026-12-03T03:00:00Z".parse().unwrap(),
            project: "acme-shop".into(),
            what,
            fingerprint: String::new(),
            detail: detail.into(),
        };
        for action in [
            later(
                "effect",
                "#6: helped (failed in 3 of 5 sessions before the merge, 0 of 10 after)",
            ),
            later(
                "counts",
                "agents-rule-add: 1 open, 1 merged, 0 closed unmerged, 0 reverted",
            ),
            later(
                "scanned",
                "path references: 2, missing: 2, removed by git: 1",
            ),
            later("skipped", "in PR #4 (merged)"),
            later("opened", "https://github.com/acme/shop/pull/15"),
            later("failed", "gh pr list: timeout"),
        ] {
            writeln!(log, "{}", serde_json::to_string(&action).unwrap()).unwrap();
        }
        // Every line that matters is kept whatever the limit; the limit is on bookkeeping.
        assert_eq!(
            lines(1),
            [
                "acme-shop failed: gh pr list: timeout",
                "acme-shop effect: #6: helped (failed in 3 of 5 sessions before the merge, 0 of 10 after)",
                "acme-shop opened: https://github.com/acme/shop/pull/15",
                "acme-shop counts: agents-rule-add: 1 open, 1 merged, 0 closed unmerged, 0 reverted"
            ]
        );
        assert_eq!(lines(50).len(), 6);

        // A refusal and a stopped merge matter as much as a failure. An earlier run at the
        // same time of day, with another run between, is not taken for this one.
        let again = |what: &'static str, detail: &str| Action {
            at: "2026-12-02T03:00:00Z".parse().unwrap(),
            project: "acme-docs".into(),
            what,
            fingerprint: String::new(),
            detail: detail.into(),
        };
        for action in [
            again("skipped", "no eligible kind"),
            again("merge stopped", "#9: checks failed"),
            again("refused", "the run changed files under .git"),
        ] {
            writeln!(log, "{}", serde_json::to_string(&action).unwrap()).unwrap();
        }
        assert_eq!(
            lines(5),
            [
                "acme-docs merge stopped: #9: checks failed",
                "acme-docs refused: the run changed files under .git",
                "acme-docs skipped: no eligible kind"
            ]
        );
    }

    const SMOKE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/smoke-session.jsonl"
    );

    fn printed(transcripts: &[PathBuf]) -> String {
        let now = "2026-12-02T12:00:00Z".parse().unwrap();
        serde_json::to_string(&signal_counts(transcripts, now).unwrap()).unwrap()
    }

    #[test]
    fn signals_command_prints_counts_and_no_text() {
        assert_eq!(
            printed(&[SMOKE.into()]),
            r#"{"sessions":1,"candidates":0,"by_kind":{"rediscovered_fact":{"signals":1,"sessions":1,"with_fingerprint":1},"user_correction":{"signals":1,"sessions":1,"with_fingerprint":1},"repeated_tool_failure":{"signals":0,"sessions":0,"with_fingerprint":0},"revert":{"signals":0,"sessions":0,"with_fingerprint":0}}}"#
        );
    }

    #[test]
    fn the_same_friction_in_two_transcripts_is_a_candidate() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("second-session.jsonl");
        std::fs::copy(SMOKE, &copy).unwrap();
        let out: serde_json::Value = serde_json::from_str(&printed(&[SMOKE.into(), copy])).unwrap();
        assert_eq!(
            (&out["sessions"], &out["candidates"]),
            (&2.into(), &2.into())
        );
    }

    #[test]
    fn a_transcript_that_cannot_be_read_is_an_error_naming_it() {
        let now = "2026-12-02T12:00:00Z".parse().unwrap();
        let err = signal_counts(&["/nonexistent/session.jsonl".into()], now).unwrap_err();
        assert_eq!(err.to_string(), "could not read /nonexistent/session.jsonl");
    }
}

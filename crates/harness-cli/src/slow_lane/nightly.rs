//! One repo's nightly run: 03 spec §8, steps 1 to 7. Everything `git` and `gh` does is done
//! here through the adapters; the engine only edits files in a clone.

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
    change::{
        self, ChangeKind, Checked, DECLINED_DAYS, MergeCheck, PastPr, PrState, Reply, StaleTarget,
        Trailer,
    },
    effect::{self, Verdict},
    frontmatter,
    signals::{self, Candidate},
    stale::{self, DeadRef},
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

struct Log {
    at: DateTime<Utc>,
    project: String,
    actions: Vec<Action>,
}

impl Log {
    fn add(&mut self, what: &'static str, fingerprint: &str, detail: impl Into<String>) {
        self.actions.push(Action {
            at: self.at,
            project: self.project.clone(),
            what,
            fingerprint: fingerprint.to_string(),
            detail: detail.into(),
        });
    }
}

/// A run's folder under ~/.harness/work/. It is deleted when this goes out of scope, whatever
/// happened in between.
struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A new work folder holding a fresh clone in `repo/`.
fn fresh_clone(
    input: &NightlyInput,
    run: &mut Runner,
    origin: &str,
    tag: &str,
) -> anyhow::Result<Work> {
    // The name ends in the pid, as the fast lane's does, so `state::clear_work` leaves a live run alone.
    let work = Work(input.home.work_dir().join(format!(
        "{}-{tag}-{}",
        input.now.format("%Y%m%dT%H%M%SZ"),
        std::process::id()
    )));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&work.0)?;
    git::clone(run, origin, &work.0.join("repo")).context("git clone")?;
    Ok(work)
}

/// What one engine run is about. The two differ in their skill, their input files, what the
/// diff check allows and the evidence in the pull request; everything else is the same path.
enum Job<'a> {
    Proposal(&'a Candidate),
    Stale(&'a DeadRef),
}

impl Job<'_> {
    fn fingerprint(&self) -> String {
        match self {
            Job::Proposal(candidate) => candidate.fingerprint.clone(),
            Job::Stale(dead) => dead.fingerprint(),
        }
    }

    fn skill(&self) -> Skill {
        match self {
            Job::Proposal(_) => Skill::Propose,
            Job::Stale(_) => Skill::FindStale,
        }
    }

    fn stale(&self) -> Option<&StaleTarget> {
        match self {
            Job::Proposal(_) => None,
            Job::Stale(dead) => Some(&dead.target),
        }
    }

    fn write_inputs(&self, work: &Path, prs: &[PastPr]) -> anyhow::Result<()> {
        match self {
            Job::Proposal(candidate) => {
                let rejected: Vec<_> = prs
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
            }
            Job::Stale(dead) => std::fs::write(
                work.join("stale.json"),
                serde_json::to_string_pretty(&dead.input())?,
            )?,
        }
        Ok(())
    }

    fn body(&self, checked: &Checked, summary: &str, passed: bool) -> String {
        match self {
            Job::Proposal(candidate) => change::render_body(candidate, checked, summary, passed),
            Job::Stale(dead) => change::render_stale_body(dead, checked, passed),
        }
    }
}

/// Why `fingerprint` gets no engine run tonight, if it does not.
fn skip(
    fingerprint: &str,
    prs: &[PastPr],
    declined: &[(String, DateTime<Utc>)],
    now: DateTime<Utc>,
) -> Option<String> {
    let branch = branch_name(fingerprint);
    change::skip_reason(fingerprint, prs, declined, now).or_else(|| {
        // A hand-edited body has no trailer, but replacing its branch would close the PR.
        prs.iter()
            .find(|pr| pr.state == PrState::Open && pr.head == branch)
            .map(|pr| format!("its branch is in open PR #{}", pr.number))
    })
}

fn declined(input: &NightlyInput, project: &str) -> Vec<(String, DateTime<Utc>)> {
    read_declined(&declined_file(input.home, project))
        .into_iter()
        .collect()
}

/// Runs what it may for one repo and returns what it did, one action each. It never fails: a
/// problem is an action, so the next repo still runs.
pub fn run_repo(input: &NightlyInput, run: &mut Runner, engine: &mut RunSkill) -> Vec<Action> {
    let mut log = Log {
        at: input.now,
        project: input.repo_path.display().to_string(),
        actions: Vec::new(),
    };
    night(input, run, engine, &mut log);
    log.actions
}

fn night(input: &NightlyInput, run: &mut Runner, engine: &mut RunSkill, log: &mut Log) {
    match settings::find_project(input.repo_path) {
        // The slug names a state file, so it must not be able to leave the state folder.
        Ok(Some(slug))
            if !slug.starts_with('.')
                && slug
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) =>
        {
            log.project = slug
        }
        Ok(Some(_)) => {
            let detail = "the project slug has characters a file name cannot hold";
            return log.add("skipped", "", detail);
        }
        Ok(None) => return log.add("skipped", "", "no .harness/config.toml"),
        Err(e) => return log.add("skipped", "", format!("{e:#}")),
    }
    let project = log.project.clone();
    let origin = git::origin_url(run, input.repo_path).unwrap_or_default();
    let Some(slug) = repo_slug(&origin) else {
        return log.add("skipped", "", "not a GitHub remote");
    };
    if !input.allow_unpassed && !ChangeKind::ALL.into_iter().any(input.eligible) {
        return log.add("skipped", "", "no eligible kind");
    }
    let mut prs = match github::list_prs(run, &slug) {
        Ok(prs) => prs,
        Err(e) => return log.add("failed", "", format!("gh pr list: {e:#}")),
    };
    // Read-only until the staleness run, which is the last to use it.
    let work = match fresh_clone(input, run, &origin, "checks") {
        Ok(work) => work,
        Err(e) => return log.add("failed", "", format!("{e:#}")),
    };
    let repo = work.0.join("repo");
    // The list as committed on the default branch, so the team has reviewed it.
    let auto_merge = std::fs::read_to_string(repo.join(".harness/config.toml"))
        .map(|text| frontmatter::auto_merge_kinds(&text))
        .unwrap_or_default();
    let seen = Target {
        origin: &origin,
        slug: &slug,
        project: &project,
        prs: &prs,
    };
    let opened = after_merge(input, run, &seen, &repo, &auto_merge, log);
    // Tonight's revert and policy pull requests count as open for everything that follows.
    prs.extend(opened);
    let target = Target {
        origin: &origin,
        slug: &slug,
        project: &project,
        prs: &prs,
    };
    let mut open = prs.iter().filter(|pr| pr.state == PrState::Open).count();
    if input.allow_unpassed || (input.eligible)(ChangeKind::StaleRemoval) {
        match staleness(input, run, engine, &target, &work, &auto_merge, log) {
            Ok(opened) => open += opened,
            Err(e) => log.add("failed", "", format!("staleness check: {e:#}")),
        }
    }
    drop(work);
    proposals(input, run, engine, &target, open, log);
}

/// A pull request made by code alone: no engine run and no diff check, because no model wrote it.
struct CodePr {
    tag: &'static str,
    branch: String,
    title: String,
    body: String,
    label: &'static str,
    trailer: Trailer,
}

enum CodeChange<'a> {
    /// `git revert` of this commit.
    Revert(&'a str),
    /// Take the kind off `auto_merge` in `.harness/config.toml`: the one non-harness file the
    /// daemon ever changes.
    NoAutoMerge(ChangeKind),
}

fn open_code_pr(
    input: &NightlyInput,
    run: &mut Runner,
    target: &Target,
    pr: CodePr,
    change: CodeChange,
) -> anyhow::Result<(String, PastPr)> {
    let work = fresh_clone(input, run, target.origin, pr.tag)?;
    let repo = work.0.join("repo");
    let body_file = work.0.join("pr-body.md");
    std::fs::write(&body_file, &pr.body)?;
    let base = git::default_branch(run, &repo).context("git rev-parse")?;
    github::ensure_labels(run, target.slug, &[github::LABEL, pr.label])
        .context("gh label create")?;
    match change {
        CodeChange::Revert(sha) => {
            git::revert_and_push(run, &repo, &pr.branch, sha).context("git revert")?
        }
        CodeChange::NoAutoMerge(kind) => {
            let file = repo.join(".harness/config.toml");
            let config = std::fs::read_to_string(&file)?;
            let without = frontmatter::without_auto_merge(&config, kind.as_str())
                .context("the kind is not on auto_merge")?;
            std::fs::write(&file, without)?;
            git::commit_and_push(run, &repo, &pr.branch, &pr.title).context("git push")?
        }
    }
    let new = NewPr {
        base: &base,
        head: &pr.branch,
        title: &pr.title,
        body_file: &body_file,
        label: pr.label,
    };
    let url = github::create_pr(run, target.slug, &new).context("gh pr create")?;
    let opened = PastPr {
        number: github::pr_number(&url).unwrap_or_default(),
        state: PrState::Open,
        title: pr.title,
        head: pr.branch,
        last_comment: String::new(),
        merged_at: None,
        merge_commit: None,
        labels: vec![github::LABEL.to_string(), pr.label.to_string()],
        trailer: Some(pr.trailer),
    };
    Ok((url, opened))
}

/// Step 4, the checks on merged pull requests that need no engine (05 spec §4 to §6): a verdict
/// for each merged change that came from signals, a revert pull request for one that did not
/// help, a policy pull request when an agent merge was undone, and the counts per kind. Returns
/// the pull requests it opened.
fn after_merge(
    input: &NightlyInput,
    run: &mut Runner,
    target: &Target,
    repo: &Path,
    auto_merge: &[String],
    log: &mut Log,
) -> Vec<PastPr> {
    let reverts = match git::revert_commits(run, repo) {
        Ok(reverts) => reverts,
        Err(e) => {
            log.add("failed", "", format!("git log: {e:#}"));
            return Vec::new();
        }
    };
    let records = signal_files::read_all(&input.home.signals_dir());
    let mut opened: Vec<PastPr> = Vec::new();
    let mut undone = Vec::new();
    for pr in target.prs {
        let (PrState::Merged, Some(sha), Some(trailer)) = (pr.state, &pr.merge_commit, &pr.trailer)
        else {
            continue;
        };
        let Some(kind) = ChangeKind::parse(&trailer.kind) else {
            continue;
        };
        let n = pr.number;
        let known = |opened: &[PastPr], branch: &str, same: &dyn Fn(&Trailer) -> bool| {
            // The branch is checked too: a body a person rewrote has no trailer.
            let mut all = target.prs.iter().chain(opened);
            all.any(|p| p.head == branch || p.trailer.as_ref().is_some_and(same))
        };
        let (fingerprint, new, change) = if let Some(reverted_by) = effect::undone(sha, &reverts) {
            undone.push(n);
            let fingerprint = change::policy_fingerprint(kind, n);
            let branch = format!("harness/policy-{}-{n}", kind.as_str());
            let all: Vec<PastPr> = target.prs.iter().chain(&opened).cloned().collect();
            if !pr.labels.iter().any(|l| l == change::AUTO_MERGED_LABEL)
                || !auto_merge.iter().any(|listed| listed == kind.as_str())
                || change::suspended(kind, &all)
                || known(&opened, &branch, &|t| t.fingerprints.contains(&fingerprint))
            {
                continue;
            }
            let new = CodePr {
                tag: "policy",
                branch,
                title: format!("Stop agent merges of {}: #{n} was reverted", kind.as_str()),
                body: change::render_policy_body(kind, pr, reverted_by),
                label: change::POLICY_LABEL,
                trailer: change::policy_trailer(kind, n),
            };
            (fingerprint, new, CodeChange::NoAutoMerge(kind))
        } else {
            let (Some(merged_at), false) = (pr.merged_at, kind == ChangeKind::StaleRemoval) else {
                continue;
            };
            let fingerprint = trailer.fingerprints.first().cloned().unwrap_or_default();
            let (before, after) = effect::windows(
                &records,
                target.project,
                &trailer.fingerprints,
                merged_at,
                input.now,
            );
            let verdict = effect::verdict(before, after, input.now - merged_at);
            log.add(
                "effect",
                &fingerprint,
                format!(
                    "#{n}: {} (before {} of {} sessions, after {} of {})",
                    verdict.as_str(),
                    before.hits,
                    before.sessions,
                    after.hits,
                    after.sessions
                ),
            );
            let branch = format!("harness/revert-{n}");
            if verdict != Verdict::DidNotHelp || known(&opened, &branch, &|t| t.reverts == Some(n))
            {
                continue;
            }
            let new = CodePr {
                tag: "revert",
                branch,
                title: format!("Revert harness PR #{n}: it did not help"),
                body: change::render_revert_body(pr, sha, before, after),
                label: change::REVERT_LABEL,
                trailer: change::revert_trailer(n),
            };
            (fingerprint, new, CodeChange::Revert(sha))
        };
        if input.dry_run {
            log.add("would open", &fingerprint, new.title);
            continue;
        }
        match open_code_pr(input, run, target, new, change) {
            Ok((url, pr)) => {
                log.add("opened", &fingerprint, url);
                opened.push(pr);
            }
            Err(e) => log.add("failed", &fingerprint, format!("{e:#}")),
        }
    }
    for line in change::kind_counts(target.prs, &undone) {
        log.add("counts", "", line);
    }
    opened
}

/// Step 7 for one pull request opened tonight: ask GitHub to merge it and say the agent did.
fn merge(run: &mut Runner, slug: &str, url: &str) -> anyhow::Result<u64> {
    let number = github::pr_number(url).context("the pull request URL has no number")?;
    github::ensure_labels(run, slug, &[change::AUTO_MERGED_LABEL]).context("gh label create")?;
    github::merge_auto(run, slug, number).context("gh pr merge")?;
    github::add_label(run, slug, number, change::AUTO_MERGED_LABEL).context("gh pr edit")?;
    Ok(number)
}

/// What the harness files of a clone point at.
struct Scan {
    refs: usize,
    missing: usize,
    /// The missing paths git says a commit removed, one per file and path.
    removed: Vec<DeadRef>,
}

/// 05 spec §3, steps 1 to 4. A harness file that is a symlink is skipped: its target is scanned
/// under its own name, and an edit through the link would show up as a change to the target.
fn scan(run: &mut Runner, repo: &Path) -> anyhow::Result<Scan> {
    let mut found = Scan {
        refs: 0,
        missing: 0,
        removed: Vec::new(),
    };
    let exists = |path: PathBuf| path.symlink_metadata().is_ok();
    for file in git::tracked_files(run, repo)? {
        let on_disk = repo.join(&file);
        let is_link = on_disk.symlink_metadata().is_ok_and(|m| m.is_symlink());
        if !change::is_harness_path(&file) || is_link {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&on_disk) else {
            continue;
        };
        for reference in stale::path_refs(&text) {
            found.refs += 1;
            let beside = on_disk.parent().map(|dir| dir.join(&reference.path));
            if exists(repo.join(&reference.path)) || beside.is_some_and(exists) {
                continue;
            }
            found.missing += 1;
            let target = StaleTarget {
                file: file.clone(),
                reference: reference.path,
            };
            if found.removed.iter().any(|dead| dead.target == target) {
                continue;
            }
            if let Some(removed_by) = git::removed_by(run, repo, &target.reference)? {
                found.removed.push(DeadRef {
                    target,
                    line: reference.line,
                    removed_by,
                });
            }
        }
    }
    Ok(found)
}

/// Step 5: at most one `find-stale` run, and at most one pull request from it, which the agent
/// merges if the repo opted in (step 7). Returns how many pull requests it opened.
fn staleness(
    input: &NightlyInput,
    run: &mut Runner,
    engine: &mut RunSkill,
    target: &Target,
    work: &Work,
    auto_merge: &[String],
    log: &mut Log,
) -> anyhow::Result<usize> {
    let found = scan(run, &work.0.join("repo"))?;
    log.add(
        "scanned",
        "",
        format!(
            "path references: {}, missing: {}, removed by git: {}",
            found.refs,
            found.missing,
            found.removed.len()
        ),
    );
    let declined = declined(input, target.project);
    for dead in &found.removed {
        let fingerprint = dead.fingerprint();
        let days = (input.now - dead.removed_by.date).num_days();
        if days < stale::REMOVAL_AGE_DAYS {
            let wait = format!(
                "removed {days} days ago; waits for {}",
                stale::REMOVAL_AGE_DAYS
            );
            log.add("skipped", &fingerprint, wait);
            continue;
        }
        if let Some(reason) = skip(&fingerprint, target.prs, &declined, input.now) {
            log.add("skipped", &fingerprint, reason);
            continue;
        }
        let (what, detail) = carry_out(&work.0, input, run, engine, target, &Job::Stale(dead))
            .unwrap_or_else(|e| ("failed", format!("{e:#}")));
        log.add(what, &fingerprint, detail.clone());
        if what != "opened" {
            return Ok(0);
        }
        let check = MergeCheck {
            kind: ChangeKind::StaleRemoval,
            auto_merge,
            eligible: (input.eligible)(ChangeKind::StaleRemoval),
            removed_at: dead.removed_by.date,
            now: input.now,
            prs: target.prs,
        };
        if change::may_merge(&check) {
            match merge(run, target.slug, &detail) {
                Ok(number) => {
                    let detail = format!("#{number} merges once GitHub's own requirements are met");
                    log.add("merged", &fingerprint, detail)
                }
                Err(e) => log.add("failed", &fingerprint, format!("{e:#}")),
            }
        }
        return Ok(1);
    }
    Ok(0)
}

/// Step 6: up to `MAX_RUNS` proposals, and none while `MAX_OPEN` harness PRs are open.
fn proposals(
    input: &NightlyInput,
    run: &mut Runner,
    engine: &mut RunSkill,
    target: &Target,
    mut open: usize,
    log: &mut Log,
) {
    let too_many = || format!("{MAX_OPEN} harness PRs already open");
    if open >= MAX_OPEN {
        return log.add("skipped", "", too_many());
    }
    let records = signal_files::read_all(&input.home.signals_dir());
    let declined = declined(input, target.project);
    let mut runs = 0;
    for candidate in signals::candidates(&records, target.project, input.now) {
        if runs == MAX_RUNS {
            break;
        }
        if open >= MAX_OPEN {
            log.add("skipped", "", too_many());
            break;
        }
        let fingerprint = &candidate.fingerprint;
        if let Some(reason) = skip(fingerprint, target.prs, &declined, input.now) {
            log.add("skipped", fingerprint, reason);
            continue;
        }
        runs += 1;
        let job = Job::Proposal(&candidate);
        let (what, detail) = fresh_clone(input, run, target.origin, &format!("slow{runs}"))
            .and_then(|work| carry_out(&work.0, input, run, engine, target, &job))
            .unwrap_or_else(|e| ("failed", format!("{e:#}")));
        open += usize::from(what == "opened");
        log.add(what, fingerprint, detail);
    }
}

/// One job in `work`, which holds a fresh clone: from the engine run to an open pull request.
fn carry_out(
    work: &Path,
    input: &NightlyInput,
    run: &mut Runner,
    engine: &mut RunSkill,
    target: &Target,
    job: &Job,
) -> anyhow::Result<(&'static str, String)> {
    let repo = work.join("repo");
    let fingerprint = job.fingerprint();
    job.write_inputs(work, target.prs)?;

    let result = engine(job.skill(), work).context("the engine could not start")?;
    if let Some(why) = result.failure() {
        return Ok(("failed", why.to_string()));
    }
    let (title, summary) = match change::parse_reply(&result.result) {
        None => return Ok(("failed", "reply outside the protocol".into())),
        Some(Reply::NoChange(reason)) => {
            let file = declined_file(input.home, target.project);
            remember_declined(&file, &fingerprint, input.now)?;
            return Ok(("declined", reason));
        }
        Some(Reply::Change { title, summary }) => (title, summary),
    };
    let changes = match git::changed_files(run, &repo) {
        Ok(changes) => changes,
        Err(e) => return Ok(("refused", format!("{e:#}"))),
    };
    let checked = match change::check(&changes, job.stale()) {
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
    std::fs::write(&body_file, job.body(&checked, &summary, passed))?;
    let base = git::default_branch(run, &repo).context("git rev-parse")?;
    let branch = branch_name(&fingerprint);
    let labels = [github::LABEL, &github::kind_label(kind)];
    github::ensure_labels(run, target.slug, &labels).context("gh label create")?;
    git::commit_and_push(run, &repo, &branch, &title).context("git push")?;
    let pr = NewPr {
        base: &base,
        head: &branch,
        title: &title,
        body_file: &body_file,
        label: &github::kind_label(kind),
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

        /// A night's actions without the two kinds of count line.
        fn night(
            &self,
            now: &str,
            flags: (bool, bool),
            eligible: &dyn Fn(ChangeKind) -> bool,
            engine: &mut RunSkill,
        ) -> Vec<(&'static str, String)> {
            let mut actions = self.night_all(now, flags, eligible, engine);
            actions.retain(|(what, _)| !["scanned", "counts"].contains(what));
            actions
        }

        /// Commits what `edit` does to the checkout, as if at `date`, and pushes it to origin.
        fn push(&self, date: &str, message: &str, edit: impl FnOnce(&Path)) {
            edit(&self.checkout);
            testing::commit_at(&self.checkout, date, message);
            self.send();
        }

        fn send(&self) {
            let origin = self.origin.to_string_lossy();
            testing::git(&self.checkout, &["push", "-q", &origin, "main"]);
        }

        /// The repo's committed config lets the agent merge `kinds`.
        fn opt_in(&self, kinds: &str) {
            self.push("2026-11-21T10:00:00Z", "let the agent merge", |repo| {
                let config =
                    format!("project = \"acme-shop\"\n\n[slow_lane]\nauto_merge = [{kinds}]\n");
                std::fs::write(repo.join(".harness/config.toml"), config).unwrap();
            });
        }

        /// `total` sessions recorded on `day`, the first `hits` of them with a repeated failure.
        fn sessions(&self, day: &str, total: usize, hits: usize) {
            for i in 0..total {
                let signals = vec![Signal {
                    kind: SignalKind::RepeatedToolFailure,
                    fingerprint: FINGERPRINT.into(),
                    count: 2,
                    example: "cargo test -p orders --features postgres".into(),
                }];
                let record = SessionSignals {
                    session_id: format!("{day}-{i:02}"),
                    project: "acme-shop".into(),
                    from_offset: 0,
                    at: format!("{day}T12:00:00Z").parse().unwrap(),
                    user_prompts: 4,
                    signals: if i < hits { signals } else { vec![] },
                };
                signal_files::write(&self.home.signals_dir(), &record).unwrap();
            }
        }

        fn creates(&self) -> Vec<Vec<String>> {
            let calls = self.gh_calls.borrow();
            let creates = calls.iter().filter(|c| c[..2] == ["pr", "create"]);
            creates.cloned().collect()
        }

        /// Runs the repo at `now`. `gh` is a closure; `git` is the real one, with the GitHub
        /// URL swapped for the local bare repo so nothing leaves the machine.
        fn night_all(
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
                // Network git commands arrive as `env GIT_TERMINAL_PROMPT=0 git …`.
                "git" | "env" => {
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
                    testing::run(cmd, &args)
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

    const SEED_RULE: &str =
        "2. **ALWAYS load fixtures with `scripts/seed.sh` before running the order tests.**";
    const STALE: &str = "stale:AGENTS.md:scripts/seed.sh";
    const REMOVED: &str =
        "title: Remove the seed rule\nsummary: The rule named a script that is gone.";

    fn seed_rules(extra: &str) -> String {
        format!(
            "# AGENTS.md\n\n1. **ALWAYS run the gate.**\n{SEED_RULE}\n3. **NEVER commit secrets.**\n{extra}"
        )
    }

    /// A repo whose `AGENTS.md` still names `scripts/seed.sh`, deleted by a commit on `removed`.
    fn world_with_a_dead_reference(removed: &str) -> World {
        let world = World::new();
        world.push("2026-11-01T10:00:00Z", "add the seed script", |repo| {
            std::fs::write(repo.join("AGENTS.md"), seed_rules("")).unwrap();
            std::fs::create_dir_all(repo.join("scripts")).unwrap();
            std::fs::write(repo.join("scripts/seed.sh"), "#!/bin/sh\n").unwrap();
        });
        world.push(removed, "drop seed", |repo| {
            std::fs::remove_file(repo.join("scripts/seed.sh")).unwrap();
        });
        world
    }

    fn deletes_line(
        text: &'static str,
    ) -> impl FnMut(Skill, &Path) -> anyhow::Result<EngineResult> {
        move |skill: Skill, work: &Path| {
            assert_eq!(skill, Skill::FindStale);
            let file = work.join("repo/AGENTS.md");
            let kept = std::fs::read_to_string(&file)?.replace(&format!("{text}\n"), "");
            std::fs::write(file, kept)?;
            replied(REMOVED)
        }
    }

    #[test]
    fn a_dead_reference_older_than_seven_days_opens_a_removal_pr() {
        let world = world_with_a_dead_reference("2026-11-20T10:00:00Z");
        let removing = git_out(&world.checkout, &["rev-parse", "--short=7", "HEAD"]);
        let mut inputs = Vec::new();
        let mut delete = deletes_line(SEED_RULE);
        let mut engine = |skill: Skill, work: &Path| {
            let names: Vec<_> = std::fs::read_dir(work)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            inputs.push((
                std::fs::read_to_string(work.join("stale.json")).unwrap(),
                names.len(),
            ));
            delete(skill, work)
        };
        assert_eq!(
            world.night_all(NOW, (false, false), &|_| true, &mut engine),
            [
                (
                    "scanned",
                    "path references: 1, missing: 1, removed by git: 1".to_string()
                ),
                ("opened", "https://github.com/acme/shop/pull/15".to_string())
            ]
        );
        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0].1, 2, "the work folder holds repo/ and stale.json");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&inputs[0].0).unwrap(),
            json!({"file": "AGENTS.md", "line": 4, "reference": "scripts/seed.sh",
                   "removed_by": {"commit": removing, "date": "2026-11-20", "subject": "drop seed"}})
        );
        assert_eq!(
            world.bodies.borrow()[..],
            [format!(
                r#"## Why (evidence)
`scripts/seed.sh` was removed by commit `{removing}` on 2026-11-20 ("drop seed"). `AGENTS.md` line 4 still tells agents to use it.

## What changed
Deleted one instruction from `AGENTS.md` (+0 −1):

> {SEED_RULE}

## How to undo
Close this pull request. If it is already merged, revert its one commit: `gh pr view <number> --json mergeCommit`, then `git revert <that sha>`.

<!-- harness {{"v":1,"kind":"stale-removal","fingerprints":["{STALE}"],"sessions":[]}} -->
"#
            )]
        );
        let calls = world.gh_calls.borrow();
        let create = calls.iter().find(|c| c[..2] == ["pr", "create"]).unwrap();
        // printf '%s' 'stale:AGENTS.md:scripts/seed.sh' | shasum -a 256
        assert_eq!(create[7], "harness/aa1c2d01");
        assert_eq!(create[9], "Remove the seed rule");
        assert_eq!(
            create[12..],
            ["--label", "harness", "--label", "harness:stale-removal"]
        );
        assert_eq!(world.branches(), "harness/aa1c2d01\nmain");
        assert_eq!(
            git_out(
                &world.origin,
                &["diff", "--numstat", "main", "harness/aa1c2d01"]
            ),
            "0\t1\tAGENTS.md"
        );
        assert_eq!(world.work_left(), 0);
    }

    #[test]
    fn a_reference_removed_three_days_ago_waits() {
        let world = world_with_a_dead_reference("2026-11-29T02:00:00Z");
        assert_eq!(
            world.tonight(&mut never),
            [("skipped", "removed 3 days ago; waits for 7".to_string())]
        );
        assert_eq!(
            world.night(
                "2026-12-06T01:59:59Z",
                (false, false),
                &|_| true,
                &mut never
            ),
            [("skipped", "removed 6 days ago; waits for 7".to_string())]
        );
        assert_eq!(
            world.night(
                "2026-12-06T02:00:00Z",
                (true, false),
                &|_| true,
                &mut deletes_line(SEED_RULE)
            ),
            [("would open", "stale-removal AGENTS.md".to_string())]
        );
        assert_eq!(world.branches(), "main");
        assert_eq!(world.gh_asked("create"), 0);
        assert_eq!(world.work_left(), 0);
    }

    #[test]
    fn a_removal_that_keeps_the_dead_line_is_refused() {
        let world = world_with_a_dead_reference("2026-11-20T10:00:00Z");
        assert_eq!(
            world.tonight(&mut deletes_line("1. **ALWAYS run the gate.**")),
            [(
                "refused",
                "no deleted line holds scripts/seed.sh".to_string()
            )]
        );
        let mut adds = |_: Skill, work: &Path| {
            std::fs::write(work.join("repo/AGENTS.md"), seed_rules("4. A new rule.\n"))?;
            replied(REMOVED)
        };
        assert_eq!(
            world.tonight(&mut adds),
            [(
                "refused",
                "the staleness check may only delete lines".to_string()
            )]
        );
        assert_eq!(world.branches(), "main");
        assert_eq!(world.gh_asked("create"), 0);
    }

    #[test]
    fn a_closed_staleness_pr_is_not_opened_again() {
        let mut world = world_with_a_dead_reference("2026-11-20T10:00:00Z");
        world.listed = format!("[{}]", listed(12, "CLOSED", STALE, "We still want it."));
        assert_eq!(
            world.tonight(&mut never),
            [("skipped", "in PR #12 (closed)".to_string())]
        );
    }

    #[test]
    fn one_find_stale_run_a_night() {
        let world = World::new();
        let rules = "# AGENTS.md\n\n1. Seed with `scripts/seed.sh`.\n2. Lint with `scripts/lint.sh`.\n3. Ship with `scripts/ship.sh`.\n";
        world.push("2026-11-01T10:00:00Z", "add three scripts", |repo| {
            std::fs::write(repo.join("AGENTS.md"), rules).unwrap();
            std::fs::create_dir_all(repo.join("scripts")).unwrap();
            for name in ["seed", "lint", "ship"] {
                std::fs::write(repo.join(format!("scripts/{name}.sh")), "#!/bin/sh\n").unwrap();
            }
        });
        world.push("2026-11-20T10:00:00Z", "drop the scripts", |repo| {
            std::fs::remove_dir_all(repo.join("scripts")).unwrap();
        });
        let mut asked = Vec::new();
        let mut engine = |_: Skill, work: &Path| {
            let stale = std::fs::read_to_string(work.join("stale.json")).unwrap();
            let stale: serde_json::Value = serde_json::from_str(&stale).unwrap();
            asked.push(stale["reference"].as_str().unwrap().to_string());
            replied("no change: still-true")
        };
        assert_eq!(
            world.night_all(NOW, (false, false), &|_| true, &mut engine),
            [
                (
                    "scanned",
                    "path references: 3, missing: 3, removed by git: 3".to_string()
                ),
                ("declined", "still-true".to_string())
            ]
        );
        // The engine's answer is remembered, so the next night asks about the next reference.
        assert_eq!(
            world.night(
                "2026-12-03T03:00:00Z",
                (false, false),
                &|_| true,
                &mut engine
            ),
            [
                ("skipped", "declined 2026-12-02".to_string()),
                ("declined", "still-true".to_string())
            ]
        );
        assert_eq!(asked, ["scripts/seed.sh", "scripts/lint.sh"]);
    }

    #[test]
    fn stale_removal_without_an_eval_pass_runs_no_engine() {
        let world = world_with_a_dead_reference("2026-11-20T10:00:00Z");
        let only_rules = |kind: ChangeKind| kind == ChangeKind::AgentsRuleAdd;
        assert_eq!(
            world.night_all(NOW, (false, false), &only_rules, &mut never),
            []
        );
        assert_eq!(world.work_left(), 0);
    }

    #[test]
    fn a_path_that_still_exists_is_not_asked_about() {
        let world = World::new();
        world.push("2026-11-01T10:00:00Z", "add the seed script", |repo| {
            let rules = "1. Seed with `scripts/seed.sh`.\n2. Soon: `docs/planned.md`.\n";
            std::fs::write(repo.join("AGENTS.md"), rules).unwrap();
            std::os::unix::fs::symlink("AGENTS.md", repo.join("CLAUDE.md")).unwrap();
            std::fs::create_dir_all(repo.join("scripts")).unwrap();
            std::fs::write(repo.join("scripts/seed.sh"), "#!/bin/sh\n").unwrap();
            std::fs::create_dir_all(repo.join(".agent/rules/fixtures")).unwrap();
            std::fs::write(repo.join(".agent/rules/fixtures/orders.json"), "[]\n").unwrap();
            let beside = "Copy `fixtures/orders.json`, as `src/main.rs` does.\n";
            std::fs::write(repo.join(".agent/rules/testing.md"), beside).unwrap();
        });
        world.push("2026-11-10T10:00:00Z", "drop seed", |repo| {
            std::fs::remove_file(repo.join("scripts/seed.sh")).unwrap();
        });
        world.push("2026-11-12T10:00:00Z", "bring seed back", |repo| {
            std::fs::write(repo.join("scripts/seed.sh"), "#!/bin/sh\n").unwrap();
        });
        // Four references in two files: the link to AGENTS.md is not read a second time. Only
        // the planned path is missing, and git never had it.
        assert_eq!(
            world.night_all(NOW, (false, false), &|_| true, &mut never),
            [(
                "scanned",
                "path references: 4, missing: 1, removed by git: 0".to_string()
            )]
        );
    }

    const PR_URL: &str = "https://github.com/acme/shop/pull/15";

    /// One pull request as `gh pr list` prints it, with a trailer for `kind`.
    fn pr_json(number: u64, state: &str, kind: &str, fingerprint: &str) -> serde_json::Value {
        let body = change::trailer_line(&change::Trailer {
            v: 1,
            kind: kind.into(),
            fingerprints: vec![fingerprint.into()],
            sessions: vec![],
            reverts: None,
        });
        json!({"number": number, "title": format!("Proposal {number}"), "state": state,
               "headRefName": format!("harness/{number:08}"), "mergedAt": null, "mergeCommit": null,
               "labels": [{"name": "harness"}], "body": body, "comments": []})
    }

    fn merged(
        mut pr: serde_json::Value,
        sha: &str,
        at: &str,
        labels: &[&str],
    ) -> serde_json::Value {
        pr["mergedAt"] = json!(at);
        pr["mergeCommit"] = json!({"oid": sha});
        pr["labels"] = labels.iter().map(|name| json!({"name": name})).collect();
        pr
    }

    #[test]
    fn an_opted_in_stale_removal_is_merged_and_labelled() {
        let world = world_with_a_dead_reference("2026-11-20T10:00:00Z");
        world.opt_in("\"stale-removal\"");
        assert_eq!(
            world.tonight(&mut deletes_line(SEED_RULE)),
            [
                ("opened", PR_URL.to_string()),
                (
                    "merged",
                    "#15 merges once GitHub's own requirements are met".to_string()
                )
            ]
        );
        let calls = world.gh_calls.borrow();
        assert_eq!(
            calls[calls.len() - 2..],
            [
                vec![
                    "pr",
                    "merge",
                    "15",
                    "--repo",
                    "acme/shop",
                    "--auto",
                    "--squash"
                ],
                vec![
                    "pr",
                    "edit",
                    "15",
                    "--repo",
                    "acme/shop",
                    "--add-label",
                    "harness:auto-merged"
                ],
            ]
        );
        assert!(!calls.iter().flatten().any(|arg| arg == "--admin"));
    }

    #[test]
    fn a_repo_that_did_not_opt_in_merges_nothing() {
        let world = world_with_a_dead_reference("2026-11-20T10:00:00Z");
        assert_eq!(
            world.tonight(&mut deletes_line(SEED_RULE)),
            [("opened", PR_URL.to_string())]
        );
        assert_eq!(world.gh_asked("merge"), 0);

        // Opted in, but the kind has no eval pass: opened with the flag, and still not merged.
        let unpassed = world_with_a_dead_reference("2026-11-20T10:00:00Z");
        unpassed.opt_in("\"stale-removal\"");
        assert_eq!(
            unpassed.night(NOW, (false, true), &|_| false, &mut deletes_line(SEED_RULE)),
            [("opened", PR_URL.to_string())]
        );
        assert_eq!(unpassed.gh_asked("merge"), 0);
    }

    #[test]
    fn an_addition_is_never_merged_even_if_listed() {
        let world = World::new();
        world.opt_in("\"agents-rule-add\", \"stale-removal\"");
        world.seen_in(&["3f9a1c2e", "b71d0a44"], FINGERPRINT);
        assert_eq!(
            world.tonight(&mut adds_rule_21),
            [("opened", PR_URL.to_string())]
        );
        assert_eq!(world.gh_asked("merge"), 0);
    }

    /// A repo where #12 added rule 21 on 2026-11-10 and the friction was in 6 of 12 sessions
    /// before that. Returns the world and #12 as `gh` lists it.
    fn world_with_a_merged_proposal() -> (World, serde_json::Value) {
        let world = World::new();
        world.push(
            "2026-11-10T08:30:00Z",
            "Add the db feature rule (#12)",
            |repo| {
                std::fs::write(repo.join("AGENTS.md"), format!("{RULES}{RULE_21}\n")).unwrap();
            },
        );
        let sha = git_out(&world.checkout, &["rev-parse", "HEAD"]);
        world.sessions("2026-11-05", 12, 6);
        let pr = merged(
            pr_json(12, "MERGED", "agents-rule-add", FINGERPRINT),
            &sha,
            "2026-11-10T08:30:00Z",
            &["harness", "harness:agents-rule-add"],
        );
        (world, pr)
    }

    #[test]
    fn a_merged_change_that_did_not_help_gets_one_revert_pr() {
        let (mut world, pr) = world_with_a_merged_proposal();
        world.sessions("2026-11-20", 20, 10);
        world.listed = json!([pr]).to_string();
        let effect = (
            "effect",
            "#12: did-not-help (before 6 of 12 sessions, after 10 of 20)".to_string(),
        );
        let title = "Revert harness PR #12: it did not help";
        assert_eq!(
            world.night(NOW, (true, false), &|_| true, &mut never),
            [effect.clone(), ("would open", title.to_string())]
        );
        assert_eq!(world.branches(), "main");

        assert_eq!(
            world.tonight(&mut never),
            [effect.clone(), ("opened", PR_URL.to_string())]
        );
        assert_eq!(world.branches(), "harness/revert-12\nmain");
        assert_eq!(
            git_out(
                &world.origin,
                &["diff", "--numstat", "main", "harness/revert-12"]
            ),
            "0\t1\tAGENTS.md"
        );
        let creates = world.creates();
        assert_eq!(creates.len(), 1);
        assert_eq!(
            creates[0][6..10],
            ["--head", "harness/revert-12", "--title", title]
        );
        assert_eq!(
            creates[0][12..],
            ["--label", "harness", "--label", "harness:revert"]
        );
        let body = world.bodies.borrow()[0].clone();
        assert!(body.contains("it showed up in 6 of 12 sessions"), "{body}");
        assert!(body.ends_with(
            "<!-- harness {\"v\":1,\"kind\":\"revert\",\"fingerprints\":[],\"sessions\":[],\"reverts\":12} -->\n"
        ));
        assert_eq!(world.work_left(), 0);

        // The next night GitHub lists the revert pull request, so it is not opened again.
        let revert = json!({"number": 15, "title": title, "state": "OPEN", "headRefName": "harness/other",
            "mergedAt": null, "mergeCommit": null, "labels": [{"name": "harness"}, {"name": "harness:revert"}],
            "body": body, "comments": []});
        world.listed = json!([pr, revert]).to_string();
        assert_eq!(
            world.night(
                "2026-12-03T03:00:00Z",
                (false, false),
                &|_| true,
                &mut never
            ),
            [effect]
        );
        assert_eq!(world.creates().len(), 1);
    }

    #[test]
    fn every_verdict_is_logged() {
        let (mut world, pr) = world_with_a_merged_proposal();
        world.listed = json!([pr]).to_string();
        let effect_on = |world: &World, now: &str| {
            let actions = world.night_all(now, (false, false), &|_| true, &mut never);
            let effects: Vec<_> = actions.iter().filter(|a| a.0 == "effect").collect();
            assert_eq!(effects.len(), 1, "{actions:?}");
            effects[0].1.clone()
        };
        assert_eq!(
            effect_on(&world, "2026-11-20T03:00:00Z"),
            "#12: too-early (before 6 of 12 sessions, after 0 of 0)"
        );
        world.sessions("2026-11-20", 9, 9);
        assert_eq!(
            effect_on(&world, NOW),
            "#12: too-early (before 6 of 12 sessions, after 9 of 9)"
        );
        assert_eq!(
            effect_on(&world, "2026-12-26T03:00:00Z"),
            "#12: not-enough-data (before 6 of 12 sessions, after 9 of 9)"
        );
        world.sessions("2026-11-21", 11, 0);
        assert_eq!(
            effect_on(&world, NOW),
            "#12: unclear (before 6 of 12 sessions, after 9 of 20)"
        );
        world.sessions("2026-11-22", 20, 0);
        assert_eq!(
            effect_on(&world, NOW),
            "#12: helped (before 6 of 12 sessions, after 9 of 40)"
        );
        assert_eq!(world.creates().len(), 0, "only did-not-help acts");
    }

    /// A repo that opted in, where the agent merged #9 (a removal) and a person reverted it,
    /// and which has a dead reference waiting tonight. Returns the world and #9 as `gh` lists it.
    fn world_with_an_undone_agent_merge() -> (World, serde_json::Value) {
        let world = world_with_a_dead_reference("2026-11-20T10:00:00Z");
        world.opt_in("\"stale-removal\"");
        world.push("2026-11-22T10:00:00Z", "Remove a stale rule (#9)", |repo| {
            let rules = seed_rules("").replace("3. **NEVER commit secrets.**\n", "");
            std::fs::write(repo.join("AGENTS.md"), rules).unwrap();
        });
        let sha = git_out(&world.checkout, &["rev-parse", "HEAD"]);
        testing::git(&world.checkout, &["revert", "--no-edit", &sha]);
        world.send();
        let pr = merged(
            pr_json(
                9,
                "MERGED",
                "stale-removal",
                "stale:AGENTS.md:scripts/old.sh",
            ),
            &sha,
            "2026-11-22T10:00:00Z",
            &["harness", "harness:stale-removal", "harness:auto-merged"],
        );
        (world, pr)
    }

    #[test]
    fn an_undone_agent_merge_opens_a_policy_pr() {
        let (mut world, pr) = world_with_an_undone_agent_merge();
        world.listed = json!([pr]).to_string();
        assert_eq!(
            world.tonight(&mut deletes_line(SEED_RULE)),
            [
                ("opened", PR_URL.to_string()),
                ("opened", PR_URL.to_string())
            ]
        );
        let creates = world.creates();
        assert_eq!(creates.len(), 2);
        assert_eq!(
            creates[0][6..10],
            [
                "--head",
                "harness/policy-stale-removal-9",
                "--title",
                "Stop agent merges of stale-removal: #9 was reverted"
            ]
        );
        assert_eq!(
            creates[0][12..],
            ["--label", "harness", "--label", "harness:policy"]
        );
        assert!(world.bodies.borrow()[0].ends_with(
            "<!-- harness {\"v\":1,\"kind\":\"policy\",\"fingerprints\":[\"policy:stale-removal:#9\"],\"sessions\":[]} -->\n"
        ));
        let branch = "harness/policy-stale-removal-9";
        assert_eq!(
            git_out(&world.origin, &["diff", "--numstat", "main", branch]),
            "1\t1\t.harness/config.toml"
        );
        assert_eq!(
            git_out(
                &world.origin,
                &["show", &format!("{branch}:.harness/config.toml")]
            ),
            "project = \"acme-shop\"\n\n[slow_lane]\nauto_merge = []"
        );
        assert_eq!(creates[1][7], "harness/aa1c2d01", "tonight's staleness PR");
        assert_eq!(world.gh_asked("merge"), 0, "the right is suspended");

        // While that policy pull request is open, nothing more is opened about #9 and nothing
        // of the kind is merged.
        let policy = json!({"number": 20, "title": "Stop agent merges", "state": "OPEN",
            "headRefName": branch, "mergedAt": null, "mergeCommit": null,
            "labels": [{"name": "harness"}, {"name": "harness:policy"}],
            "body": world.bodies.borrow()[0], "comments": []});
        world.listed = json!([pr, policy]).to_string();
        let fresh = world_with_an_undone_agent_merge().0;
        let fresh = World {
            listed: world.listed.clone(),
            ..fresh
        };
        assert_eq!(
            fresh.tonight(&mut deletes_line(SEED_RULE)),
            [("opened", PR_URL.to_string())]
        );
        assert_eq!((fresh.creates().len(), fresh.gh_asked("merge")), (1, 0));
    }

    #[test]
    fn a_closed_policy_pr_restores_the_right() {
        let (mut world, pr) = world_with_an_undone_agent_merge();
        let mut policy = pr_json(20, "CLOSED", "policy", "policy:stale-removal:#9");
        policy["labels"] = json!([{"name": "harness"}, {"name": "harness:policy"}]);
        world.listed = json!([pr, policy]).to_string();
        assert_eq!(
            world.tonight(&mut deletes_line(SEED_RULE)),
            [
                ("opened", PR_URL.to_string()),
                (
                    "merged",
                    "#15 merges once GitHub's own requirements are met".to_string()
                )
            ]
        );
        assert_eq!(world.creates().len(), 1, "no second policy pull request");
    }

    #[test]
    fn the_run_prints_counts_per_kind() {
        let (mut world, undone) = world_with_an_undone_agent_merge();
        world.listed = json!([
            undone,
            pr_json(10, "CLOSED", "stale-removal", STALE),
            pr_json(11, "OPEN", "agents-rule-add", "bash:a:x"),
            pr_json(12, "CLOSED", "agents-rule-add", "bash:b:x"),
            pr_json(13, "MERGED", "agents-rule-add", "bash:c:x"),
            pr_json(20, "CLOSED", "policy", "policy:stale-removal:#9"),
        ])
        .to_string();
        let actions = world.night_all(NOW, (false, false), &|_| true, &mut never);
        let counts: Vec<&str> = actions
            .iter()
            .filter(|a| a.0 == "counts")
            .map(|a| a.1.as_str())
            .collect();
        assert_eq!(
            counts,
            [
                "agents-rule-add: 1 open, 1 merged, 1 closed unmerged, 0 reverted",
                "policy: 0 open, 0 merged, 1 closed unmerged, 0 reverted",
                "stale-removal: 0 open, 1 merged, 1 closed unmerged, 1 reverted"
            ]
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

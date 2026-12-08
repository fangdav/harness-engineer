//! The only module that runs `gh` (rule 11). GitHub is reached under the teammate's own login.

use crate::process::Runner;
use anyhow::Context;
use chrono::{DateTime, Utc};
use harness_core::{
    change::{self, ChangeKind, PastPr, PrState},
    text::cut,
};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const LABEL: &str = "harness";
const LIST_FIELDS: &str =
    "number,title,state,headRefName,mergedAt,closedAt,mergeCommit,labels,body,comments,url";
/// `gh` lists the newest first and stops here.
const LIST_LIMIT: &str = "1000";
const TITLE_CHARS: usize = 200;
const COMMENT_CHARS: usize = 500;

fn gh(run: &mut Runner, args: &[&str]) -> anyhow::Result<String> {
    run(
        "gh",
        &args.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
    )
}

pub fn auth_status(run: &mut Runner) -> anyhow::Result<()> {
    gh(run, &["auth", "status"])
        .map(drop)
        .context("gh could not confirm its login (logged out, or GitHub could not be reached): run `gh auth status`")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedPr {
    number: u64,
    title: String,
    state: PrState,
    head_ref_name: String,
    merged_at: Option<DateTime<Utc>>,
    merge_commit: Option<Oid>,
    labels: Vec<Named>,
    body: String,
    comments: Vec<Comment>,
    #[serde(default)]
    url: String,
}

#[derive(Deserialize)]
struct Oid {
    oid: String,
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct Comment {
    body: String,
}

/// The repo's `harness` pull requests: the open ones first, then the closed and merged ones.
/// The open ones are asked for by themselves, so that however many old ones there are, an open
/// policy pull request or a duplicate is never the one that falls off the end of a list. Titles
/// and comments are text anyone who can comment wrote: they are cut short here and only ever
/// handed to the engine as data.
pub fn list_prs(run: &mut Runner, repo: &str) -> anyhow::Result<Vec<PastPr>> {
    let open = listed(run, repo, "open")?;
    let all = listed(run, repo, "all")?;
    let closed = all
        .into_iter()
        .filter(|pr| pr.state != PrState::Open && open.iter().all(|o| o.number != pr.number))
        .collect::<Vec<_>>();
    Ok(open
        .into_iter()
        .chain(closed)
        .map(|pr| PastPr {
            number: pr.number,
            state: pr.state,
            title: cut(&pr.title, TITLE_CHARS),
            head: pr.head_ref_name,
            last_comment: pr
                .comments
                .last()
                .map(|c| cut(&c.body, COMMENT_CHARS))
                .unwrap_or_default(),
            merged_at: pr.merged_at,
            merge_commit: pr.merge_commit.map(|c| c.oid),
            labels: pr.labels.into_iter().map(|l| l.name).collect(),
            trailer: change::parse_trailer(&pr.body),
        })
        .collect())
}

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
            LIST_LIMIT,
            "--json",
            LIST_FIELDS,
        ],
    )?;
    serde_json::from_str(&out).context("gh pr list printed JSON in an unexpected shape")
}

/// True when any open pull request, labelled or not, has `branch` as its head.
pub fn has_open_pr(run: &mut Runner, repo: &str, branch: &str) -> anyhow::Result<bool> {
    Ok(open_pr_number(run, repo, branch)?.is_some())
}

fn open_pr_number(run: &mut Runner, repo: &str, branch: &str) -> anyhow::Result<Option<u64>> {
    #[derive(Deserialize)]
    struct Numbered {
        number: u64,
    }
    let out = gh(
        run,
        &[
            "pr", "list", "--repo", repo, "--head", branch, "--state", "open", "--limit", "1",
            "--json", "number",
        ],
    )?;
    let open: Vec<Numbered> =
        serde_json::from_str(&out).context("gh pr list printed JSON in an unexpected shape")?;
    Ok(open.first().map(|pr| pr.number))
}

/// One open harness pull request, as `harness proposals` lists it (04 spec §4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Proposal {
    pub repo: String,
    pub number: u64,
    pub title: String,
    /// The change kind its `harness:<kind>` label names, `policy`, or `unlabelled`.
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
                .map(|kind| kind.as_str())
                .or_else(|| {
                    let policy = pr.labels.iter().any(|l| l.name == change::POLICY_LABEL);
                    policy.then_some("policy")
                })
                .unwrap_or("unlabelled")
                .to_string(),
            sessions: change::parse_trailer(&pr.body).map_or(0, |t| t.sessions.len()),
            url: pr.url,
        })
        .collect())
}

pub fn kind_label(kind: ChangeKind) -> String {
    format!("{LABEL}:{}", kind.as_str())
}

/// Creates each label, or leaves it as it is: `--force` makes an existing label a success.
pub fn ensure_labels(run: &mut Runner, repo: &str, labels: &[&str]) -> anyhow::Result<()> {
    for label in labels {
        gh(
            run,
            &[
                "label",
                "create",
                label,
                "--repo",
                repo,
                "--force",
                "--color",
                "5319e7",
                "--description",
                "Opened by harness from coding-session evidence",
            ],
        )?;
    }
    Ok(())
}

pub struct NewPr<'a> {
    pub base: &'a str,
    pub head: &'a str,
    pub title: &'a str,
    /// The body is passed as a file, so nothing in it is ever an argument.
    pub body_file: &'a Path,
    /// The second label, beside `harness`: what kind of pull request this is.
    pub label: &'a str,
}

/// Opens the pull request and returns its URL. `gh` opens it and labels it in two requests, so
/// a failure can leave it open with no labels, where no later night would see it: a pull request
/// found on the head after a failure is labelled and counted as opened.
pub fn create_pr(run: &mut Runner, repo: &str, pr: &NewPr) -> anyhow::Result<String> {
    let created = gh(
        run,
        &[
            "pr",
            "create",
            "--repo",
            repo,
            "--base",
            pr.base,
            "--head",
            pr.head,
            "--title",
            pr.title,
            "--body-file",
            &pr.body_file.to_string_lossy(),
            "--label",
            LABEL,
            "--label",
            pr.label,
        ],
    );
    let out = match created {
        Ok(out) => out,
        Err(failed) => {
            let Ok(Some(number)) = open_pr_number(run, repo, pr.head) else {
                return Err(failed);
            };
            add_label(run, repo, number, LABEL)?;
            add_label(run, repo, number, pr.label)?;
            return Ok(format!("https://github.com/{repo}/pull/{number}"));
        }
    };
    out.lines()
        .rev()
        .map(str::trim)
        .find(|line| line.starts_with("https://"))
        .map(String::from)
        .context("gh pr create printed no URL")
}

/// The number at the end of a pull request URL.
pub fn pr_number(url: &str) -> Option<u64> {
    url.trim_end_matches('/').rsplit('/').next()?.parse().ok()
}

/// Asks GitHub to squash-merge the pull request once its own requirements are met, and only
/// while its head is still `head`, the commit the diff check read. Never `--admin`: the agent
/// does not go around branch protection.
pub fn merge_auto(run: &mut Runner, repo: &str, number: u64, head: &str) -> anyhow::Result<()> {
    let number = number.to_string();
    gh(
        run,
        &[
            "pr",
            "merge",
            &number,
            "--repo",
            repo,
            "--auto",
            "--squash",
            "--match-head-commit",
            head,
        ],
    )
    .map(drop)
}

/// Whether GitHub merged the pull request, or holds a request to merge it at `head`. Asked after
/// a `merge_auto` that reported an error, because an answer can be lost after the request was
/// taken. A request held for another head is someone else's, not the one just made.
pub fn merge_took(run: &mut Runner, repo: &str, number: u64, head: &str) -> anyhow::Result<bool> {
    let number = number.to_string();
    let fields = "state,autoMergeRequest,headRefOid";
    let out = gh(
        run,
        &["pr", "view", &number, "--repo", repo, "--json", fields],
    )?;
    let pr: serde_json::Value = serde_json::from_str(&out).context("gh pr view")?;
    Ok(pr["state"] == "MERGED" || (!pr["autoMergeRequest"].is_null() && pr["headRefOid"] == head))
}

/// Takes back a `merge_auto` that GitHub has not carried out yet.
pub fn disable_auto_merge(run: &mut Runner, repo: &str, number: u64) -> anyhow::Result<()> {
    let number = number.to_string();
    gh(
        run,
        &["pr", "merge", &number, "--repo", repo, "--disable-auto"],
    )
    .map(drop)
}

pub fn add_label(run: &mut Runner, repo: &str, number: u64, label: &str) -> anyhow::Result<()> {
    edit_label(run, repo, number, "--add-label", label)
}

pub fn remove_label(run: &mut Runner, repo: &str, number: u64, label: &str) -> anyhow::Result<()> {
    edit_label(run, repo, number, "--remove-label", label)
}

fn edit_label(
    run: &mut Runner,
    repo: &str,
    number: u64,
    flag: &str,
    label: &str,
) -> anyhow::Result<()> {
    let number = number.to_string();
    gh(run, &["pr", "edit", &number, "--repo", repo, flag, label]).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use harness_core::change::Trailer;
    use std::os::unix::fs::PermissionsExt;

    /// A `gh` first on a PATH of its own: records its arguments, prints `stdout`, exits `exit`.
    fn fake_gh(
        dir: &Path,
        stdout: &str,
        exit: i32,
    ) -> impl FnMut(&str, &[String]) -> anyhow::Result<String> {
        std::fs::write(dir.join("canned"), stdout).unwrap();
        let d = dir.display();
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{d}/args'\necho ---- >> '{d}/args'\ncat '{d}/canned'\necho 'gh: boom' >&2\nexit {exit}\n"
        );
        std::fs::write(dir.join("gh"), script).unwrap();
        std::fs::set_permissions(dir.join("gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{d}:/usr/bin:/bin");
        move |cmd: &str, args: &[String]| {
            let out = std::process::Command::new("/usr/bin/env")
                .arg(format!("PATH={path}"))
                .arg(cmd)
                .args(args)
                .output()?;
            if !out.status.success() {
                anyhow::bail!(
                    "{cmd} failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        }
    }

    fn calls(dir: &Path) -> Vec<Vec<String>> {
        std::fs::read_to_string(dir.join("args"))
            .unwrap()
            .split("----\n")
            .filter(|call| !call.is_empty())
            .map(|call| call.lines().map(String::from).collect())
            .collect()
    }

    const LISTED: &str = r###"[
      {"number": 14, "title": "Add the db feature rule", "state": "OPEN", "headRefName": "harness/22c7e144",
       "mergedAt": null, "closedAt": null, "mergeCommit": null,
       "labels": [{"id": "L1", "name": "harness", "color": "5319e7"}, {"id": "L2", "name": "harness:agents-rule-add"}],
       "body": "## Why (evidence)\n\n<!-- harness {\"v\":1,\"kind\":\"agents-rule-add\",\"fingerprints\":[\"bash:cargo test:x\"],\"sessions\":[\"3f9a1c2e\",\"b71d0a44\"]} -->\n",
       "comments": [], "url": "https://github.com/acme/shop/pull/14"},
      {"number": 12, "title": "Add a seeding skill", "state": "CLOSED", "headRefName": "harness/0a1b2c3d",
       "mergedAt": null, "closedAt": "2026-11-20T09:00:00Z", "mergeCommit": null,
       "labels": [{"name": "harness"}],
       "body": "I rewrote this description by hand.",
       "comments": [{"author": {"login": "dana"}, "body": "first"}, {"author": {"login": "sam"}, "body": "We seed with `just seed`; a skill is too much for this."}],
       "url": "https://github.com/acme/shop/pull/12"},
      {"number": 9, "title": "Remove a stale rule", "state": "MERGED", "headRefName": "harness/99887766",
       "mergedAt": "2026-11-10T08:30:00Z", "closedAt": "2026-11-10T08:30:00Z", "mergeCommit": {"oid": "4c1d9e0f"},
       "labels": [{"name": "harness"}, {"name": "harness:stale-removal"}, {"name": "harness:auto-merged"}],
       "body": "<!-- harness {\"v\":1,\"kind\":\"stale-removal\",\"fingerprints\":[\"stale:AGENTS.md:scripts/seed.sh\"],\"sessions\":[]} -->",
       "comments": [], "url": "https://github.com/acme/shop/pull/9"}
    ]"###;

    #[test]
    fn list_prs_parses_gh_json() {
        let dir = tempfile::tempdir().unwrap();
        let mut run = fake_gh(dir.path(), LISTED, 0);
        let prs = list_prs(&mut run, "acme/shop").unwrap();
        let trailer = |kind: &str, fingerprint: &str, sessions: &[&str]| Trailer {
            v: 1,
            kind: kind.into(),
            fingerprints: vec![fingerprint.into()],
            sessions: sessions.iter().map(|s| s.to_string()).collect(),
            reverts: None,
        };
        assert_eq!(
            prs,
            [
                PastPr {
                    number: 14,
                    state: PrState::Open,
                    title: "Add the db feature rule".into(),
                    head: "harness/22c7e144".into(),
                    last_comment: String::new(),
                    merged_at: None,
                    merge_commit: None,
                    labels: vec!["harness".into(), "harness:agents-rule-add".into()],
                    trailer: Some(trailer(
                        "agents-rule-add",
                        "bash:cargo test:x",
                        &["3f9a1c2e", "b71d0a44"]
                    )),
                },
                PastPr {
                    number: 12,
                    state: PrState::Closed,
                    title: "Add a seeding skill".into(),
                    head: "harness/0a1b2c3d".into(),
                    last_comment: "We seed with `just seed`; a skill is too much for this.".into(),
                    merged_at: None,
                    merge_commit: None,
                    labels: vec!["harness".into()],
                    trailer: None,
                },
                PastPr {
                    number: 9,
                    state: PrState::Merged,
                    title: "Remove a stale rule".into(),
                    head: "harness/99887766".into(),
                    last_comment: String::new(),
                    merged_at: Some("2026-11-10T08:30:00Z".parse().unwrap()),
                    merge_commit: Some("4c1d9e0f".into()),
                    labels: vec![
                        "harness".into(),
                        "harness:stale-removal".into(),
                        "harness:auto-merged".into()
                    ],
                    trailer: Some(trailer(
                        "stale-removal",
                        "stale:AGENTS.md:scripts/seed.sh",
                        &[]
                    )),
                },
            ]
        );
        let asked: Vec<String> = calls(dir.path()).iter().map(|c| c.join(" ")).collect();
        let fields =
            "number,title,state,headRefName,mergedAt,closedAt,mergeCommit,labels,body,comments,url";
        assert_eq!(
            asked,
            ["open", "all"].map(|state| format!(
                "pr list --repo acme/shop --label harness --state {state} --limit 1000 --json {fields}"
            ))
        );
    }

    #[test]
    fn open_pull_requests_are_listed_by_themselves_so_old_ones_cannot_crowd_them_out() {
        let pr = |number: u64, state: &str| {
            serde_json::json!({"number": number, "title": "t", "state": state,
                "headRefName": format!("harness/{number}"), "mergedAt": null, "mergeCommit": null,
                "labels": [], "body": "", "comments": []})
        };
        // The list of every state is full of old pull requests and has lost the open one.
        let mut run = |_: &str, args: &[String]| {
            let state = &args[args.iter().position(|a| a == "--state").unwrap() + 1];
            Ok(match state.as_str() {
                "open" => serde_json::json!([pr(40, "OPEN")]),
                _ => serde_json::json!([pr(39, "CLOSED"), pr(38, "MERGED"), pr(37, "OPEN")]),
            }
            .to_string())
        };
        let prs = list_prs(&mut run, "acme/shop").unwrap();
        let seen: Vec<(u64, PrState)> = prs.iter().map(|pr| (pr.number, pr.state)).collect();
        assert_eq!(
            seen,
            [
                (40, PrState::Open),
                (39, PrState::Closed),
                (38, PrState::Merged)
            ],
            "only the open list says what is open"
        );
        let mut open_fails = |_: &str, args: &[String]| match args.iter().any(|a| a == "open") {
            true => anyhow::bail!("gh: rate limited"),
            false => Ok("[]".to_string()),
        };
        let err = list_prs(&mut open_fails, "acme/shop").unwrap_err();
        assert_eq!(err.to_string(), "gh: rate limited");
    }

    #[test]
    fn a_branch_is_asked_about_by_name_in_any_open_pull_request() {
        let dir = tempfile::tempdir().unwrap();
        let mut some = fake_gh(dir.path(), r#"[{"number": 14}]"#, 0);
        assert!(has_open_pr(&mut some, "acme/shop", "harness/abcd1234").unwrap());
        assert_eq!(
            calls(dir.path())[0].join(" "),
            "pr list --repo acme/shop --head harness/abcd1234 --state open --limit 1 --json number"
        );
        assert!(!has_open_pr(&mut fake_gh(dir.path(), "[]", 0), "acme/shop", "harness/x").unwrap());
        assert!(has_open_pr(&mut fake_gh(dir.path(), "", 1), "acme/shop", "harness/x").is_err());
    }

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

    #[test]
    fn a_policy_pull_request_lists_as_policy_not_unlabelled() {
        let dir = tempfile::tempdir().unwrap();
        let listed =
            serde_json::json!([{"number": 17, "title": "Stop agent merges", "state": "OPEN",
            "headRefName": "harness/policy-stale-removal-16", "mergedAt": null, "mergeCommit": null,
            "labels": [{"name": "harness"}, {"name": "harness:policy"}], "body": "", "comments": [],
            "url": "https://github.com/acme/shop/pull/17"}])
            .to_string();
        let open = open_prs(&mut fake_gh(dir.path(), &listed, 0), "acme/shop").unwrap();
        assert_eq!(open[0].kind, "policy");
    }

    #[test]
    fn a_long_comment_or_title_is_cut_before_it_reaches_the_engine() {
        let dir = tempfile::tempdir().unwrap();
        let listed = serde_json::json!([{"number": 1, "title": "t".repeat(900), "state": "CLOSED",
            "headRefName": "harness/x", "mergedAt": null, "mergeCommit": null, "labels": [], "body": "",
            "comments": [{"body": "c".repeat(9000)}]}]);
        let listed = listed.to_string();
        let mut run = fake_gh(dir.path(), &listed, 0);
        let prs = list_prs(&mut run, "acme/shop").unwrap();
        assert_eq!((prs[0].title.len(), prs[0].last_comment.len()), (200, 500));
    }

    #[test]
    fn gh_failing_or_printing_something_else_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let err = list_prs(&mut fake_gh(dir.path(), "", 1), "acme/shop").unwrap_err();
        assert_eq!(err.to_string(), "gh failed: gh: boom");
        let err = list_prs(&mut fake_gh(dir.path(), "{}", 0), "acme/shop").unwrap_err();
        assert_eq!(
            err.to_string(),
            "gh pr list printed JSON in an unexpected shape"
        );
        let err = auth_status(&mut fake_gh(dir.path(), "", 1)).unwrap_err();
        assert_eq!(
            err.to_string(),
            "gh could not confirm its login (logged out, or GitHub could not be reached): run `gh auth status`"
        );
    }

    #[test]
    fn an_agent_merge_is_auto_squash_and_never_admin() {
        let dir = tempfile::tempdir().unwrap();
        let mut run = fake_gh(dir.path(), "", 0);
        let number = pr_number("https://github.com/acme/shop/pull/15\n".trim()).unwrap();
        add_label(&mut run, "acme/shop", number, "harness:auto-merged").unwrap();
        merge_auto(&mut run, "acme/shop", number, "4c1d9e0f55aa").unwrap();
        disable_auto_merge(&mut run, "acme/shop", number).unwrap();
        remove_label(&mut run, "acme/shop", number, "harness:auto-merged").unwrap();
        let asked: Vec<String> = calls(dir.path()).iter().map(|c| c.join(" ")).collect();
        assert_eq!(
            asked,
            [
                "pr edit 15 --repo acme/shop --add-label harness:auto-merged",
                "pr merge 15 --repo acme/shop --auto --squash --match-head-commit 4c1d9e0f55aa",
                "pr merge 15 --repo acme/shop --disable-auto",
                "pr edit 15 --repo acme/shop --remove-label harness:auto-merged",
            ]
        );
        assert_eq!(pr_number("https://github.com/acme/shop/pull/15/"), Some(15));
        assert_eq!(pr_number("https://github.com/acme/shop/pulls"), None);
        let err = merge_auto(&mut fake_gh(dir.path(), "", 1), "acme/shop", 15, "4c1d").unwrap_err();
        assert_eq!(err.to_string(), "gh failed: gh: boom");
    }

    #[test]
    fn a_pull_request_opened_by_a_create_that_then_failed_is_labelled_and_kept() {
        let mut calls = Vec::new();
        let mut run = |_: &str, args: &[String]| {
            calls.push(args.join(" "));
            match args[1].as_str() {
                "create" => anyhow::bail!("gh failed: Post graphql: unexpected EOF"),
                "list" => Ok(r#"[{"number":3}]"#.to_string()),
                _ => Ok(String::new()),
            }
        };
        let new = NewPr {
            base: "main",
            head: "harness/29679c7e",
            title: "Remove a dead instruction",
            body_file: Path::new("/work/pr-body.md"),
            label: "harness:stale-removal",
        };
        let url = create_pr(&mut run, "acme/shop", &new).unwrap();
        assert_eq!(url, "https://github.com/acme/shop/pull/3");
        assert_eq!(
            calls[1..],
            [
                "pr list --repo acme/shop --head harness/29679c7e --state open --limit 1 --json number",
                "pr edit 3 --repo acme/shop --add-label harness",
                "pr edit 3 --repo acme/shop --add-label harness:stale-removal",
            ]
        );

        let mut nothing_opened = |_: &str, args: &[String]| match args[1].as_str() {
            "create" => anyhow::bail!("gh failed: no route"),
            _ => Ok("[]".to_string()),
        };
        let err = create_pr(&mut nothing_opened, "acme/shop", &new).unwrap_err();
        assert_eq!(err.to_string(), "gh failed: no route");
    }

    #[test]
    fn create_pr_passes_exactly_these_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let mut run = fake_gh(
            dir.path(),
            "Creating pull request for harness/22c7e144 into main in acme/shop\n\nhttps://github.com/acme/shop/pull/15\n",
            0,
        );
        ensure_labels(&mut run, "acme/shop", &["harness", "harness:skill-add"]).unwrap();
        let url = create_pr(
            &mut run,
            "acme/shop",
            &NewPr {
                base: "main",
                head: "harness/22c7e144",
                title: "Add a seeding skill; echo $(id) `id`",
                body_file: Path::new("/work/pr-body.md"),
                label: &kind_label(ChangeKind::SkillAdd),
            },
        )
        .unwrap();
        assert_eq!(url, "https://github.com/acme/shop/pull/15");
        let label = |name: &str| {
            [
                "label",
                "create",
                name,
                "--repo",
                "acme/shop",
                "--force",
                "--color",
                "5319e7",
                "--description",
                "Opened by harness from coding-session evidence",
            ]
            .map(String::from)
            .to_vec()
        };
        assert_eq!(
            calls(dir.path()),
            [
                label("harness"),
                label("harness:skill-add"),
                [
                    "pr",
                    "create",
                    "--repo",
                    "acme/shop",
                    "--base",
                    "main",
                    "--head",
                    "harness/22c7e144",
                    "--title",
                    "Add a seeding skill; echo $(id) `id`",
                    "--body-file",
                    "/work/pr-body.md",
                    "--label",
                    "harness",
                    "--label",
                    "harness:skill-add",
                ]
                .map(String::from)
                .to_vec(),
            ]
        );
    }
}

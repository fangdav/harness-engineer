//! The only module that runs `git` (rule 11).

use crate::process::Runner;
use anyhow::{Context, bail};
use chrono::{DateTime, Utc};
use harness_core::{change::FileChange, stale::Removal};
use std::path::Path;

fn git(run: &mut Runner, repo: &Path, args: &[&str]) -> anyhow::Result<String> {
    let mut all = vec!["-C".to_string(), repo.to_string_lossy().into_owned()];
    all.extend(args.iter().map(|a| a.to_string()));
    run("git", &all)
}

/// A git command that talks to the remote (03 spec §14, decision 21). Plain git may have no
/// credential helper for an HTTPS remote and then waits for someone to type a password, so:
/// `GIT_TERMINAL_PROMPT=0` makes a missing credential fail at once, and the two `-c` options
/// make git ask `gh`, whose login the nightly run already needs. The empty helper comes first
/// because it clears any inherited ones. SSH remotes never ask a helper. The variable is set
/// through `env` because a `Runner` takes a command and its arguments and nothing else.
fn network(run: &mut Runner, repo: Option<&Path>, args: &[&str]) -> anyhow::Result<String> {
    let mut all: Vec<String> = [
        "GIT_TERMINAL_PROMPT=0",
        "git",
        "-c",
        "credential.helper=",
        "-c",
        "credential.helper=!gh auth git-credential",
    ]
    .map(String::from)
    .to_vec();
    if let Some(repo) = repo {
        all.extend(["-C".to_string(), repo.to_string_lossy().into_owned()]);
    }
    all.extend(args.iter().map(|a| a.to_string()));
    run("env", &all)
}

/// The `origin` URL of the user's checkout. With `find_project`, the only things read from it.
pub fn origin_url(run: &mut Runner, checkout: &Path) -> anyhow::Result<String> {
    Ok(git(run, checkout, &["remote", "get-url", "origin"])?
        .trim()
        .to_string())
}

/// A fresh clone of the remote's default branch. It has its own `.git`, so nothing done in it
/// can touch the user's branches, stash, index or hooks.
pub fn clone(run: &mut Runner, url: &str, dest: &Path) -> anyhow::Result<()> {
    let args = [
        "clone",
        "--quiet",
        "--filter=blob:none",
        "--single-branch",
        "--",
        url,
        &dest.to_string_lossy(),
    ];
    network(run, None, &args)?;
    Ok(())
}

/// The branch a fresh clone is on: the remote's default branch.
pub fn default_branch(run: &mut Runner, repo: &Path) -> anyhow::Result<String> {
    Ok(git(run, repo, &["rev-parse", "--abbrev-ref", "HEAD"])?
        .trim()
        .to_string())
}

/// Commits everything changed in the clone to a new `branch` and pushes it. A branch of that
/// name left on the remote by a run that died before opening its PR is deleted first; the caller
/// has checked that no open PR is on it. Never a force-push.
pub fn commit_and_push(
    run: &mut Runner,
    repo: &Path,
    branch: &str,
    message: &str,
) -> anyhow::Result<()> {
    git(run, repo, &["checkout", "--quiet", "-b", branch])?;
    git(run, repo, &["add", "-A"])?;
    git(run, repo, &["commit", "--quiet", "-m", message])?;
    push_branch(run, repo, branch)
}

/// Reverts commit `sha` on a new `branch` and pushes it, as `commit_and_push` does. The revert
/// counts as a network command: in a clone made without blobs, git fetches the ones it needs.
pub fn revert_and_push(
    run: &mut Runner,
    repo: &Path,
    branch: &str,
    sha: &str,
) -> anyhow::Result<()> {
    // The hash came from GitHub's JSON; anything else could be read by git as an option.
    if sha.is_empty() || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("{sha} is not a commit hash");
    }
    git(run, repo, &["checkout", "--quiet", "-b", branch])?;
    network(run, Some(repo), &["revert", "--no-edit", sha])?;
    push_branch(run, repo, branch)
}

/// Each commit on the clone's branch whose message says it reverts another, as (hash, message).
pub fn revert_commits(run: &mut Runner, repo: &Path) -> anyhow::Result<Vec<(String, String)>> {
    let said = ["--fixed-strings", "--grep", "This reverts commit "];
    let out = git(
        run,
        repo,
        &["log", said[0], said[1], said[2], "--format=%H%x1f%B%x1e"],
    )?;
    Ok(out
        .split('\x1e')
        .filter_map(|commit| commit.trim().split_once('\x1f'))
        .map(|(hash, message)| (hash.to_string(), message.to_string()))
        .collect())
}

fn push_branch(run: &mut Runner, repo: &Path, branch: &str) -> anyhow::Result<()> {
    let head = format!("refs/heads/{branch}");
    let on_remote = network(run, Some(repo), &["ls-remote", "origin", &head])?;
    if !on_remote.is_empty() {
        let delete = ["push", "--quiet", "origin", "--delete", &head];
        network(run, Some(repo), &delete)?;
    }
    network(run, Some(repo), &["push", "--quiet", "origin", &head])?;
    Ok(())
}

/// Stages everything in `repo` and returns each path that differs from `HEAD`, with its text
/// before and after. Staging first is what makes new files show up.
pub fn changed_files(run: &mut Runner, repo: &Path) -> anyhow::Result<Vec<FileChange>> {
    let mut git = |args: &[&str]| git(run, repo, args);
    git(&["add", "-A"])?;
    // Without --no-renames a moved file shows only its new path, hiding the path it left.
    let names = git(&["diff", "--cached", "--name-only", "--no-renames", "-z"])?;
    let mut changes = Vec::new();
    for path in names.split('\0').filter(|p| !p.is_empty()) {
        let in_head = !git(&["ls-tree", "-z", "HEAD", "--", path])?.is_empty();
        let before = match in_head {
            true => Some(git(&["show", &format!("HEAD:{path}")])?),
            false => None,
        };
        let on_disk = repo.join(path);
        let after = match std::fs::symlink_metadata(&on_disk) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e).with_context(|| format!("could not read {path}")),
            Ok(meta) if meta.is_symlink() => bail!("{path} is a symlink"),
            Ok(_) => Some(
                std::fs::read_to_string(&on_disk)
                    .with_context(|| format!("could not read {path} as text"))?,
            ),
        };
        changes.push(FileChange {
            path: path.to_string(),
            before,
            after,
        });
    }
    Ok(changes)
}

/// Every path git tracks in `repo`.
pub fn tracked_files(run: &mut Runner, repo: &Path) -> anyhow::Result<Vec<String>> {
    let names = git(run, repo, &["ls-files", "-z"])?;
    Ok(names
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect())
}

/// The last commit that deleted `path` or renamed it away. None for a path git never had, which
/// is what keeps example paths and planned paths from ever looking stale (05 spec §3).
pub fn removed_by(run: &mut Runner, repo: &Path, path: &str) -> anyhow::Result<Option<Removal>> {
    let format = "--format=%H%x09%cI%x09%s";
    let out = git(
        run,
        repo,
        &["log", "--diff-filter=D", format, "-1", "--", path],
    )?;
    let mut fields = out.trim_end_matches('\n').splitn(3, '\t');
    let (Some(commit), Some(date), Some(subject)) = (fields.next(), fields.next(), fields.next())
    else {
        return Ok(None);
    };
    let date = DateTime::parse_from_rfc3339(date)
        .with_context(|| format!("git printed a date that is not one: {date}"))?;
    Ok(Some(Removal {
        commit: commit.to_string(),
        date: date.with_timezone(&Utc),
        subject: subject.to_string(),
    }))
}

#[cfg(test)]
pub mod testing {
    use std::{
        path::{Path, PathBuf},
        process::Command,
    };

    /// Runs the real `git`, reading no config from the home folder or the machine.
    pub fn run(cmd: &str, args: &[String]) -> anyhow::Result<String> {
        run_with(cmd, args, &[])
    }

    fn run_with(cmd: &str, args: &[String], env: &[(&str, &str)]) -> anyhow::Result<String> {
        let out = Command::new(cmd)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Dana")
            .env("GIT_AUTHOR_EMAIL", "dana@acme-shop.example")
            .env("GIT_COMMITTER_NAME", "Dana")
            .env("GIT_COMMITTER_EMAIL", "dana@acme-shop.example")
            .envs(env.iter().copied())
            .output()?;
        if !out.status.success() {
            anyhow::bail!(
                "{cmd} {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn git(repo: &Path, args: &[&str]) {
        let mut all = vec!["-C".to_string(), repo.to_string_lossy().into_owned()];
        all.extend(args.iter().map(|a| a.to_string()));
        run("git", &all).unwrap();
    }

    /// A new repo in `dir` with one commit holding `files`.
    pub fn repo_with(dir: &Path, files: &[(&str, &str)]) {
        git(dir, &["init", "-q", "-b", "main"]);
        for (path, text) in files {
            let file = dir.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", "start"]);
    }

    /// Commits everything changed in `repo`, as if at `date`.
    pub fn commit_at(repo: &Path, date: &str, message: &str) {
        git(repo, &["add", "-A"]);
        let args = ["-C", &repo.to_string_lossy(), "commit", "-q", "-m", message].map(String::from);
        let env = [("GIT_COMMITTER_DATE", date), ("GIT_AUTHOR_DATE", date)];
        run_with("git", &args, &env).unwrap();
    }

    /// What `git -C repo <args>` prints, trimmed.
    pub fn git_out(repo: &Path, args: &[&str]) -> String {
        let mut all = vec!["-C".to_string(), repo.to_string_lossy().into_owned()];
        all.extend(args.iter().map(|a| a.to_string()));
        run("git", &all).unwrap().trim().to_string()
    }

    /// A checkout holding `files` and the bare repo that is its `origin`, both under `dir`.
    /// Clone, commit and push against it are real, and nothing leaves the machine.
    pub fn checkout_with_origin(dir: &Path, files: &[(&str, &str)]) -> (PathBuf, PathBuf) {
        let (checkout, origin) = (dir.join("checkout"), dir.join("origin.git"));
        std::fs::create_dir_all(&checkout).unwrap();
        repo_with(&checkout, files);
        let bare = ["init", "-q", "--bare", "-b", "main"].map(String::from);
        run(
            "git",
            &[&bare[..], &[origin.to_string_lossy().into_owned()]].concat(),
        )
        .unwrap();
        git(
            &checkout,
            &["remote", "add", "origin", &origin.to_string_lossy()],
        );
        git(&checkout, &["push", "-q", "origin", "main"]);
        (checkout, origin)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        testing::{git, *},
        *,
    };

    fn change(path: &str, before: Option<&str>, after: Option<&str>) -> FileChange {
        FileChange {
            path: path.into(),
            before: before.map(String::from),
            after: after.map(String::from),
        }
    }

    #[test]
    fn changed_files_gives_the_text_before_and_after_of_each_changed_path() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        repo_with(
            repo,
            &[
                ("AGENTS.md", "1. Run the gate.\n"),
                ("docs/old.md", "old\n"),
                ("src/moved.rs", "fn main() {}\n"),
                ("untouched.md", "same\n"),
            ],
        );
        assert_eq!(changed_files(&mut run, repo).unwrap(), vec![]);

        std::fs::write(repo.join("AGENTS.md"), "1. Run the gate.\n2. Seed first.\n").unwrap();
        std::fs::remove_file(repo.join("docs/old.md")).unwrap();
        std::fs::create_dir_all(repo.join(".claude/skills/seed")).unwrap();
        std::fs::write(repo.join(".claude/skills/seed/SKILL.md"), "new\n").unwrap();
        std::fs::rename(repo.join("src/moved.rs"), repo.join("CLAUDE.md")).unwrap();

        assert_eq!(
            changed_files(&mut run, repo).unwrap(),
            vec![
                change(".claude/skills/seed/SKILL.md", None, Some("new\n")),
                change(
                    "AGENTS.md",
                    Some("1. Run the gate.\n"),
                    Some("1. Run the gate.\n2. Seed first.\n")
                ),
                change("CLAUDE.md", None, Some("fn main() {}\n")),
                change("docs/old.md", Some("old\n"), None),
                change("src/moved.rs", Some("fn main() {}\n"), None),
            ]
        );
    }

    const RULES: &str = "1. Run the gate.\n";

    #[test]
    fn clone_then_commit_and_push_puts_the_branch_on_origin() {
        let dir = tempfile::tempdir().unwrap();
        let (checkout, origin) = checkout_with_origin(dir.path(), &[("AGENTS.md", RULES)]);
        let url = origin_url(&mut run, &checkout).unwrap();
        assert_eq!(url, origin.to_string_lossy());
        let repo = dir.path().join("work/repo");
        clone(&mut run, &url, &repo).unwrap();
        assert_eq!(default_branch(&mut run, &repo).unwrap(), "main");

        std::fs::write(repo.join("AGENTS.md"), format!("{RULES}2. Seed first.\n")).unwrap();
        commit_and_push(&mut run, &repo, "harness/abcd1234", "Add the seed rule").unwrap();
        assert_eq!(
            git_out(&origin, &["log", "--format=%s", "harness/abcd1234"]),
            "Add the seed rule\nstart"
        );
        assert_eq!(
            git_out(&origin, &["diff", "--numstat", "main", "harness/abcd1234"]),
            "1\t0\tAGENTS.md"
        );
        assert_eq!(git_out(&origin, &["log", "--format=%s", "main"]), "start");
    }

    #[test]
    fn network_commands_use_ghs_login_and_never_prompt_and_local_ones_do_not() {
        let mut calls: Vec<(String, Vec<String>)> = Vec::new();
        let mut record = |cmd: &str, args: &[String]| {
            calls.push((cmd.to_string(), args.to_vec()));
            // Any output makes `ls-remote` say the branch is already on the remote.
            Ok("0a1b2c3d\trefs/heads/harness/abcd1234\n".to_string())
        };
        let url = "https://github.com/acme/shop.git";
        clone(&mut record, url, Path::new("/work/repo")).unwrap();
        commit_and_push(
            &mut record,
            Path::new("/work/repo"),
            "harness/abcd1234",
            "Add the seed rule",
        )
        .unwrap();
        removed_by(&mut record, Path::new("/work/repo"), "scripts/seed.sh").unwrap();
        revert_commits(&mut record, Path::new("/work/repo")).unwrap();
        revert_and_push(
            &mut record,
            Path::new("/work/repo"),
            "harness/revert-12",
            "4c1d9e0f",
        )
        .unwrap();

        let guarded = [
            "GIT_TERMINAL_PROMPT=0",
            "git",
            "-c",
            "credential.helper=",
            "-c",
            "credential.helper=!gh auth git-credential",
        ];
        let (network, local): (Vec<_>, Vec<_>) = calls.iter().partition(|(cmd, _)| cmd == "env");
        let after_guard: Vec<String> = network
            .iter()
            .map(|(_, args)| {
                assert_eq!(args[..6], guarded);
                args[6..].join(" ")
            })
            .collect();
        assert_eq!(
            after_guard,
            [
                "clone --quiet --filter=blob:none --single-branch -- https://github.com/acme/shop.git /work/repo",
                "-C /work/repo ls-remote origin refs/heads/harness/abcd1234",
                "-C /work/repo push --quiet origin --delete refs/heads/harness/abcd1234",
                "-C /work/repo push --quiet origin refs/heads/harness/abcd1234",
                "-C /work/repo revert --no-edit 4c1d9e0f",
                "-C /work/repo ls-remote origin refs/heads/harness/revert-12",
                "-C /work/repo push --quiet origin --delete refs/heads/harness/revert-12",
                "-C /work/repo push --quiet origin refs/heads/harness/revert-12",
            ]
        );
        let local: Vec<String> = local
            .iter()
            .map(|(cmd, args)| {
                assert_eq!(cmd, "git");
                assert!(!args.iter().any(|a| a.contains("credential")), "{args:?}");
                args[2..4].join(" ")
            })
            .collect();
        assert_eq!(
            local,
            [
                "checkout --quiet",
                "add -A",
                "commit --quiet",
                "log --diff-filter=D",
                "log --fixed-strings",
                "checkout --quiet"
            ]
        );
    }

    #[test]
    fn a_merge_commit_can_be_reverted_onto_a_branch_and_a_revert_is_seen() {
        let dir = tempfile::tempdir().unwrap();
        let (checkout, origin) = checkout_with_origin(dir.path(), &[("AGENTS.md", RULES)]);
        std::fs::write(
            checkout.join("AGENTS.md"),
            format!("{RULES}2. Seed first.\n"),
        )
        .unwrap();
        commit_at(&checkout, "2026-11-10T08:30:00Z", "Add the seed rule (#12)");
        let merge = git_out(&checkout, &["rev-parse", "HEAD"]);
        git(&checkout, &["push", "-q", "origin", "main"]);

        let repo = dir.path().join("work/repo");
        clone(&mut run, &origin.to_string_lossy(), &repo).unwrap();
        assert_eq!(revert_commits(&mut run, &repo).unwrap(), vec![]);
        revert_and_push(&mut run, &repo, "harness/revert-12", &merge).unwrap();
        assert_eq!(
            git_out(&origin, &["diff", "--numstat", "main", "harness/revert-12"]),
            "0\t1\tAGENTS.md"
        );
        assert_eq!(
            git_out(&origin, &["log", "--format=%s", "-1", "harness/revert-12"]),
            "Revert \"Add the seed rule (#12)\""
        );

        // Someone merges that revert: the default branch now says the merge was undone.
        git(&checkout, &["pull", "-q", "origin", "harness/revert-12"]);
        git(&checkout, &["push", "-q", "origin", "main"]);
        let again = dir.path().join("work/again");
        clone(&mut run, &origin.to_string_lossy(), &again).unwrap();
        let reverts = revert_commits(&mut run, &again).unwrap();
        assert_eq!(reverts.len(), 1);
        assert_eq!(
            reverts[0].1,
            format!("Revert \"Add the seed rule (#12)\"\n\nThis reverts commit {merge}.")
        );
        assert_eq!(reverts[0].0, git_out(&origin, &["rev-parse", "main"]));

        let err = revert_and_push(&mut run, &again, "harness/x", "--abort").unwrap_err();
        assert_eq!(err.to_string(), "--abort is not a commit hash");
    }

    #[test]
    fn a_leftover_branch_with_no_pr_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let (checkout, origin) = checkout_with_origin(dir.path(), &[("AGENTS.md", RULES)]);
        git(&checkout, &["checkout", "-q", "-b", "harness/abcd1234"]);
        std::fs::write(
            checkout.join("AGENTS.md"),
            format!("{RULES}2. Left behind.\n"),
        )
        .unwrap();
        git(&checkout, &["commit", "-q", "-am", "left behind"]);
        git(&checkout, &["push", "-q", "origin", "harness/abcd1234"]);
        git(&checkout, &["checkout", "-q", "main"]);

        let repo = dir.path().join("work/repo");
        clone(&mut run, &origin.to_string_lossy(), &repo).unwrap();
        std::fs::write(repo.join("AGENTS.md"), format!("{RULES}2. Seed first.\n")).unwrap();
        commit_and_push(&mut run, &repo, "harness/abcd1234", "Add the seed rule").unwrap();
        assert_eq!(
            git_out(&origin, &["log", "--format=%s", "harness/abcd1234"]),
            "Add the seed rule\nstart"
        );
    }

    #[test]
    fn the_users_checkout_is_never_written() {
        let dir = tempfile::tempdir().unwrap();
        let (checkout, _origin) = checkout_with_origin(dir.path(), &[("AGENTS.md", RULES)]);
        std::fs::write(checkout.join("notes.md"), "work in progress\n").unwrap();
        std::fs::write(
            checkout.join("AGENTS.md"),
            format!("{RULES}edited by hand\n"),
        )
        .unwrap();
        let seen = || {
            [
                git_out(&checkout, &["status", "--porcelain"]),
                git_out(&checkout, &["stash", "list"]),
                git_out(&checkout, &["branch", "--list"]),
                git_out(&checkout, &["rev-parse", "HEAD"]),
            ]
        };
        let before = seen();
        assert_eq!(before[0], "M AGENTS.md\n?? notes.md");

        let url = origin_url(&mut run, &checkout).unwrap();
        let repo = dir.path().join("work/repo");
        clone(&mut run, &url, &repo).unwrap();
        std::fs::write(repo.join("AGENTS.md"), format!("{RULES}2. Seed first.\n")).unwrap();
        commit_and_push(&mut run, &repo, "harness/abcd1234", "Add the seed rule").unwrap();
        assert_eq!(seen(), before);
    }

    #[test]
    fn removed_by_names_the_commit_that_deleted_a_path_or_renamed_it() {
        let dir = tempfile::tempdir().unwrap();
        let (checkout, origin) = checkout_with_origin(
            dir.path(),
            &[
                ("AGENTS.md", RULES),
                ("scripts/seed.sh", "#!/bin/sh\n"),
                ("services/soap-bridge/stubs/orders.xml", "<orders/>\n"),
                ("services/soap-bridge/stubs/stock.xml", "<stock/>\n"),
                ("docs/kept.md", "kept\n"),
            ],
        );
        std::fs::remove_file(checkout.join("scripts/seed.sh")).unwrap();
        commit_at(
            &checkout,
            "2026-11-20T10:00:00+02:00",
            "drop seed\twith a tab",
        );
        git(
            &checkout,
            &["mv", "services/soap-bridge", "services/rest-bridge"],
        );
        commit_at(&checkout, "2026-11-25T09:30:00Z", "rename the bridge");
        git(&checkout, &["push", "-q", "origin", "main"]);

        let repo = dir.path().join("work/repo");
        clone(&mut run, &origin.to_string_lossy(), &repo).unwrap();
        let deleted = removed_by(&mut run, &repo, "scripts/seed.sh")
            .unwrap()
            .unwrap();
        assert_eq!(
            deleted,
            Removal {
                commit: git_out(&checkout, &["rev-parse", "HEAD~1"]),
                date: "2026-11-20T08:00:00Z".parse().unwrap(),
                subject: "drop seed\twith a tab".into(),
            }
        );
        for old_name in [
            "services/soap-bridge/stubs/",
            "services/soap-bridge/stubs/stock.xml",
        ] {
            let renamed = removed_by(&mut run, &repo, old_name).unwrap().unwrap();
            assert_eq!(
                (renamed.date.to_rfc3339().as_str(), &*renamed.subject),
                ("2026-11-25T09:30:00+00:00", "rename the bridge"),
                "{old_name}"
            );
        }
        assert_eq!(
            removed_by(&mut run, &repo, "docs/kept.md").unwrap(),
            None,
            "a path that still exists"
        );
    }

    #[test]
    fn a_path_git_never_had_is_not_stale() {
        let dir = tempfile::tempdir().unwrap();
        repo_with(dir.path(), &[("AGENTS.md", RULES)]);
        for never in ["scripts/planned.sh", "path/to/file.ts:123", "-x/--flag"] {
            assert_eq!(removed_by(&mut run, dir.path(), never).unwrap(), None);
        }
    }

    #[test]
    fn tracked_files_lists_what_git_tracks() {
        let dir = tempfile::tempdir().unwrap();
        repo_with(
            dir.path(),
            &[("AGENTS.md", RULES), (".agent/rules/a b.md", "x\n")],
        );
        std::fs::write(dir.path().join("untracked.md"), "x\n").unwrap();
        assert_eq!(
            tracked_files(&mut run, dir.path()).unwrap(),
            [".agent/rules/a b.md", "AGENTS.md"]
        );
    }

    #[test]
    fn a_changed_path_that_is_a_symlink_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        repo_with(repo, &[("AGENTS.md", "1. Run the gate.\n")]);
        std::os::unix::fs::symlink("AGENTS.md", repo.join("CLAUDE.md")).unwrap();
        let err = changed_files(&mut run, repo).unwrap_err();
        assert_eq!(err.to_string(), "CLAUDE.md is a symlink");
    }

    #[test]
    fn a_folder_that_is_not_a_git_repo_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let err = changed_files(&mut run, dir.path()).unwrap_err();
        assert!(err.to_string().contains("not a git repository"), "{err}");
    }
}

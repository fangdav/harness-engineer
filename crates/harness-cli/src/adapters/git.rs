//! The only module that runs `git` (rule 11).

use crate::process::Runner;
use anyhow::{Context, bail};
use harness_core::change::FileChange;
use std::path::Path;

/// Stages everything in `repo` and returns each path that differs from `HEAD`, with its text
/// before and after. Staging first is what makes new files show up.
pub fn changed_files(run: &mut Runner, repo: &Path) -> anyhow::Result<Vec<FileChange>> {
    let mut git = |args: &[&str]| {
        let mut all = vec!["-C".to_string(), repo.to_string_lossy().into_owned()];
        all.extend(args.iter().map(|a| a.to_string()));
        run("git", &all)
    };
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

#[cfg(test)]
pub mod testing {
    use std::{path::Path, process::Command};

    /// Runs the real `git`, reading no config from the home folder or the machine.
    pub fn run(cmd: &str, args: &[String]) -> anyhow::Result<String> {
        let out = Command::new(cmd)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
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
        git(
            dir,
            &[
                "-c",
                "user.name=Dana",
                "-c",
                "user.email=dana@acme-shop.example",
                "commit",
                "-q",
                "-m",
                "start",
            ],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{testing::*, *};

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

//! The slow lane: one skill run on a fresh clone (03 spec §6, §7).

use crate::adapters::engine::{self, EngineResult, SkillRun};
use std::{fs::File, io::ErrorKind, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Skill {
    Propose,
    FindStale,
}

impl Skill {
    pub fn text(self) -> &'static str {
        match self {
            Skill::Propose => include_str!("../../../../skills/slow-lane/propose/SKILL.md"),
            Skill::FindStale => include_str!("../../../../skills/slow-lane/find-stale/SKILL.md"),
        }
    }
}

/// The name the clone's `.claude` folder has while the engine runs. Under `--restricted` with
/// nobody to answer prompts, Claude Code refuses every write below a folder called `.claude`
/// (03 spec §14, decision 19), and both skills name this folder, so it is part of the eval pass.
const STAGED: &str = "dot-claude";
/// Where the engine's stderr goes, under ~/.harness/logs/.
pub const LOG: &str = "slow-lane.log";

fn stage(repo: &Path) -> std::io::Result<()> {
    if repo.join(STAGED).symlink_metadata().is_ok() {
        return Err(std::io::Error::new(
            ErrorKind::AlreadyExists,
            format!("the repo has its own {STAGED}"),
        ));
    }
    match std::fs::rename(repo.join(".claude"), repo.join(STAGED)) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// Puts the folder back under its real name, so the diff check sees real harness paths.
fn unstage(repo: &Path) -> std::io::Result<()> {
    match std::fs::rename(repo.join(STAGED), repo.join(".claude")) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

pub struct Engine<'a> {
    pub claude_path: &'a Path,
    pub proxy: Option<&'a str>,
    /// Developer runs only; see `SkillRun::model`.
    pub model: Option<&'a str>,
    pub stderr: &'a File,
}

/// Runs `skill` in `work`, which holds `repo/` and the skill's input files.
pub fn run_skill(engine: &Engine, skill: Skill, work: &Path) -> anyhow::Result<EngineResult> {
    let repo = work.join("repo");
    stage(&repo)?;
    let result = engine::run_skill(&SkillRun {
        claude_path: engine.claude_path,
        proxy: engine.proxy,
        skill_text: skill.text(),
        model: engine.model,
        work_dir: work,
        timeout: engine::SLOW_TIMEOUT,
        stderr: engine.stderr,
    });
    unstage(&repo)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::engine::fake::script;

    const DONE: &str = r#"{"type":"result","subtype":"success","is_error":false,"num_turns":3,"result":"title: Add a skill\nsummary: Added one skill."}"#;

    fn run_with(fake_body: &str, work: &Path) -> anyhow::Result<EngineResult> {
        let dir = tempfile::tempdir().unwrap();
        let stderr = File::create(dir.path().join("stderr.log")).unwrap();
        let engine = Engine {
            claude_path: &script(dir.path(), fake_body),
            proxy: None,
            model: None,
            stderr: &stderr,
        };
        run_skill(&engine, Skill::Propose, work)
    }

    #[test]
    fn the_engine_sees_dot_claude_and_the_clone_gets_dot_claude_back() {
        let work = tempfile::tempdir().unwrap();
        let repo = work.path().join("repo");
        std::fs::create_dir_all(repo.join(".claude/rules")).unwrap();
        std::fs::write(repo.join(".claude/rules/testing.md"), "# Testing\n").unwrap();
        let fake = format!(
            "[ -e repo/.claude ] && exit 7\n\
             echo '- Use the db feature.' >> repo/dot-claude/rules/testing.md\n\
             mkdir -p repo/dot-claude/skills/seed\n\
             echo new > repo/dot-claude/skills/seed/SKILL.md\n\
             printf '%s\\n' '{DONE}'"
        );
        let out = run_with(&fake, work.path()).unwrap();
        assert!(out.ok(), "{out:?}");
        assert!(!repo.join("dot-claude").exists());
        assert_eq!(
            std::fs::read_to_string(repo.join(".claude/rules/testing.md")).unwrap(),
            "# Testing\n- Use the db feature.\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo.join(".claude/skills/seed/SKILL.md")).unwrap(),
            "new\n"
        );
    }

    #[test]
    fn a_repo_with_no_claude_folder_gets_one_only_if_the_engine_made_it() {
        let work = tempfile::tempdir().unwrap();
        let repo = work.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        run_with(&format!("printf '%s\\n' '{DONE}'"), work.path()).unwrap();
        assert_eq!(std::fs::read_dir(&repo).unwrap().count(), 0);

        let fake = format!(
            "mkdir -p repo/dot-claude/skills/seed\necho new > repo/dot-claude/skills/seed/SKILL.md\nprintf '%s\\n' '{DONE}'"
        );
        run_with(&fake, work.path()).unwrap();
        assert!(repo.join(".claude/skills/seed/SKILL.md").is_file());
        assert!(!repo.join("dot-claude").exists());
    }

    #[test]
    fn a_failed_engine_run_still_puts_the_folder_back() {
        let work = tempfile::tempdir().unwrap();
        let repo = work.path().join("repo");
        std::fs::create_dir_all(repo.join(".claude")).unwrap();
        let out = run_with("exit 3", work.path()).unwrap();
        assert_eq!(out.failure(), Some("no_result"));
        assert!(repo.join(".claude").is_dir());
        assert!(!repo.join("dot-claude").exists());
    }

    #[test]
    fn a_repo_that_has_its_own_dot_claude_is_not_run() {
        let work = tempfile::tempdir().unwrap();
        let repo = work.path().join("repo");
        std::fs::create_dir_all(repo.join("dot-claude")).unwrap();
        std::fs::create_dir_all(repo.join(".claude")).unwrap();
        let err = run_with("exit 9", work.path()).unwrap_err();
        assert_eq!(err.to_string(), "the repo has its own dot-claude");
        assert!(repo.join(".claude").is_dir());
    }
}

//! The slow lane: one skill run on a fresh clone (03 spec §6, §7), and the nightly run around it.

pub mod nightly;

use crate::adapters::engine::{self, EngineResult, SkillRun};
use harness_core::change::ChangeKind;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs::File, io::ErrorKind, path::Path};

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

/// evals/slow-lane/passed.json, written by `run.py record` after a holdout run.
const PASSED: &str = include_str!("../../../../evals/slow-lane/passed.json");

#[derive(Deserialize)]
struct Passed {
    flags_sha256: String,
    skills: HashMap<String, String>,
    suites: HashMap<String, SuitePass>,
}

#[derive(Deserialize)]
struct SuitePass {
    pass: bool,
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn eligible_with(
    passed_json: &str,
    propose_text: &str,
    find_stale_text: &str,
    flags_text: &str,
    kind: ChangeKind,
) -> bool {
    let Ok(passed) = serde_json::from_str::<Passed>(passed_json) else {
        return false;
    };
    let (skill, text, suites) = match kind {
        ChangeKind::StaleRemoval => ("find-stale", find_stale_text, vec![kind.as_str()]),
        _ => ("propose", propose_text, vec![kind.as_str(), "no-change"]),
    };
    passed.flags_sha256 == sha256_hex(flags_text)
        && passed.skills.get(skill) == Some(&sha256_hex(text))
        && suites
            .iter()
            .all(|suite| passed.suites.get(*suite).is_some_and(|s| s.pass))
}

/// True only if every suite `kind` needs passed its holdout run with the skill and flags this
/// binary holds (03 spec §6). Editing a skill turns its kinds off until the suite is run again.
pub fn eligible(kind: ChangeKind) -> bool {
    eligible_with(
        PASSED,
        Skill::Propose.text(),
        Skill::FindStale.text(),
        engine::SLOW_FLAGS,
        kind,
    )
}

/// `harness/` + the first 8 hex characters of SHA-256 of the fingerprint, so every laptop gives
/// the same friction the same branch.
pub fn branch_name(fingerprint: &str) -> String {
    format!("harness/{}", &sha256_hex(fingerprint)[..8])
}

/// `owner/name` of a GitHub remote, in any of the forms `git remote get-url` prints.
pub fn repo_slug(remote_url: &str) -> Option<String> {
    let path = [
        "git@github.com:",
        "https://github.com/",
        "ssh://git@github.com/",
    ]
    .iter()
    .find_map(|prefix| remote_url.trim().strip_prefix(prefix))?;
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let named = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    match path.split('/').collect::<Vec<_>>()[..] {
        [owner, name] if named(owner) && named(name) => Some(format!("{owner}/{name}")),
        _ => None,
    }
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

    // The three hashes are the ones evals/slow-lane/test_run.py expects for the same texts, so
    // the binary and `run.py record` agree on what a hash is.
    fn passed(suites: &[(&str, bool)]) -> String {
        let suites: serde_json::Map<String, serde_json::Value> = suites
            .iter()
            .map(|(name, pass)| (name.to_string(), serde_json::json!({"passed": 11, "runs": 12, "needed": 10, "pass": pass, "result": "evals/results/x.json"})))
            .collect();
        serde_json::json!({
            "flags_sha256": "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945",
            "skills": {"propose": "148de9c5a7a44d19e56cd9ae1a554bf67847afb0c58f6e12fa29ac7ddfca9940",
                       "find-stale": "252f10c83610ebca1a059c0bae8255eba2f95be4d1d7bcfa89d7248a82d9f111"},
            "suites": suites,
        })
        .to_string()
    }

    const ALL_PASS: [(&str, bool); 5] = [
        ("agents-rule-add", true),
        ("path-rule-add", true),
        ("skill-add", true),
        ("no-change", true),
        ("stale-removal", true),
    ];

    #[test]
    fn a_skill_that_changed_since_its_pass_is_not_eligible() {
        let all = passed(&ALL_PASS);
        let rule = ChangeKind::AgentsRuleAdd;
        assert!(eligible_with(&all, "p", "f", "[]", rule));
        assert!(!eligible_with(&all, "p ", "f", "[]", rule));
        assert!(!eligible_with(&all, "p", "f", "[ ]", rule));
        assert!(
            eligible_with(&all, "p", "f ", "[]", rule),
            "the other skill changing does not matter"
        );
        assert!(!eligible_with(
            &all,
            "p",
            "f ",
            "[]",
            ChangeKind::StaleRemoval
        ));
        let empty = r#"{"flags_sha256": "", "skills": {}, "suites": {}}"#;
        for kind in ChangeKind::ALL {
            assert!(!eligible_with(empty, "p", "f", "[]", kind));
            assert!(!eligible_with("not json", "p", "f", "[]", kind));
        }
    }

    #[test]
    fn each_kind_needs_its_own_suite() {
        let eligible_without = |failed: &str| -> Vec<&str> {
            let suites = ALL_PASS.map(|(name, _)| (name, name != failed));
            ChangeKind::ALL
                .into_iter()
                .filter(|kind| eligible_with(&passed(&suites), "p", "f", "[]", *kind))
                .map(ChangeKind::as_str)
                .collect()
        };
        assert_eq!(
            eligible_without(""),
            [
                "skill-add",
                "path-rule-add",
                "agents-rule-add",
                "stale-removal"
            ]
        );
        assert_eq!(
            eligible_without("skill-add"),
            ["path-rule-add", "agents-rule-add", "stale-removal"]
        );
        assert_eq!(
            eligible_without("path-rule-add"),
            ["skill-add", "agents-rule-add", "stale-removal"]
        );
        assert_eq!(
            eligible_without("agents-rule-add"),
            ["skill-add", "path-rule-add", "stale-removal"]
        );
        assert_eq!(eligible_without("no-change"), ["stale-removal"]);
        assert_eq!(
            eligible_without("stale-removal"),
            ["skill-add", "path-rule-add", "agents-rule-add"]
        );
        // A suite that never ran is the same as one that failed.
        let only_rule = passed(&[("agents-rule-add", true)]);
        assert!(!eligible_with(
            &only_rule,
            "p",
            "f",
            "[]",
            ChangeKind::AgentsRuleAdd
        ));
    }

    #[test]
    fn the_committed_pass_file_reads_and_matches_nothing_it_was_not_run_on() {
        assert!(serde_json::from_str::<Passed>(PASSED).is_ok());
        for kind in ChangeKind::ALL {
            assert!(!eligible_with(PASSED, "p", "f", "[]", kind));
        }
    }

    #[test]
    fn a_branch_is_named_after_the_fingerprints_hash() {
        // printf '%s' 'bash:check.sh:error: unknown profile' | shasum -a 256
        assert_eq!(
            branch_name("bash:check.sh:error: unknown profile"),
            "harness/22c7e144"
        );
    }

    #[test]
    fn repo_slug_reads_github_remotes_and_nothing_else() {
        for url in [
            "git@github.com:acme/shop.git",
            "https://github.com/acme/shop.git",
            "https://github.com/acme/shop",
            "https://github.com/acme/shop/\n",
            "ssh://git@github.com/acme/shop.git",
        ] {
            assert_eq!(repo_slug(url).as_deref(), Some("acme/shop"), "{url}");
        }
        for url in [
            "git@gitlab.com:acme/shop.git",
            "https://github.com.evil.example/acme/shop",
            "https://github.com/acme",
            "https://github.com/acme/shop/extra",
            "https://github.com/acme/--repo=x y",
            "/srv/git/shop.git",
            "",
        ] {
            assert_eq!(repo_slug(url), None, "{url}");
        }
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

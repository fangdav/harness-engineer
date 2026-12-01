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
        std::fs::write(
            home.config_file(),
            format!("[slow_lane]\nrepos = {repos}\n"),
        )
        .unwrap();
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

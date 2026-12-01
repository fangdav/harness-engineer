use crate::{
    adapters::{
        git,
        github::{self, Proposal},
    },
    process::Runner,
    settings::{self, Home},
    slow_lane::repo_slug,
};
use harness_core::text::cut;
use serde::Serialize;
use std::collections::HashSet;

const NO_REPOS: &str = "no repo is listed under [slow_lane] repos in ~/.config/harness/config.toml";
const NOT_GITHUB: &str = "not a checkout with a GitHub remote";
const DETAIL_CHARS: usize = 300;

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

/// A problem's detail is often another program's error text: it is cut short and loses its
/// control characters here, so every reader gets one clean line.
fn problem(repo: &str, detail: &str) -> Problem {
    Problem {
        repo: repo.to_string(),
        detail: cut(detail, DETAIL_CHARS),
    }
}

/// Why git could not read a checkout. An app started from Finder is refused folders such as
/// `~/Documents` until the person allows it, and git reports that as one of these two errors.
fn unreadable(error: &str) -> String {
    let refused = ["Operation not permitted", "Permission denied"]
        .iter()
        .any(|sign| error.contains(sign));
    match refused {
        true => format!("macOS has not allowed Harness to read this folder. git said: {error}"),
        false => format!("git could not read this checkout: {error}"),
    }
}

/// It never fails: a repo that cannot be read is a problem, so the next one still lists. A repo
/// listed twice, or listed again through a worktree, is asked about once.
pub fn gather(home: &Home, run: &mut Runner) -> Proposals {
    let mut found = Proposals::default();
    let repos = match settings::load_slow_lane(home) {
        Ok(lane) => lane.repos,
        Err(e) => {
            found.problems.push(problem("", &format!("{e:#}")));
            return found;
        }
    };
    if repos.is_empty() {
        found.note = Some(NO_REPOS.into());
    }
    let mut seen = HashSet::new();
    for checkout in repos {
        let path = checkout.display().to_string();
        let (name, slug) = match git::origin_url(run, &checkout) {
            Err(e) => (path, Err(unreadable(&format!("{e:#}")))),
            Ok(origin) => match repo_slug(&origin) {
                Some(slug) => (slug.clone(), Ok(slug)),
                None => (path, Err(NOT_GITHUB.to_string())),
            },
        };
        if !seen.insert(name.clone()) {
            continue;
        }
        let listed = slug.and_then(|slug| {
            github::open_prs(run, &slug).map_err(|e| format!("gh pr list: {e:#}"))
        });
        match listed {
            Ok(open) => {
                // The app opens this link on a click, so only the pull request's own page passes.
                let page = format!("https://github.com/{name}/pull/");
                let (ours, other): (Vec<_>, Vec<_>) = open
                    .into_iter()
                    .partition(|p| p.url.eq_ignore_ascii_case(&format!("{page}{}", p.number)));
                found.proposals.extend(ours);
                if !other.is_empty() {
                    let count = match other.len() {
                        1 => "1 pull request".to_string(),
                        n => format!("{n} pull requests"),
                    };
                    found.problems.push(problem(
                        &name,
                        &format!("{count} left out: gh gave a link that is not {page}<number>"),
                    ));
                }
            }
            Err(detail) => found.problems.push(problem(&name, &detail)),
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

    #[test]
    fn a_repo_listed_twice_or_through_a_worktree_is_asked_about_once() {
        let (_dir, home) = home_listing(
            r#"["/tmp/acme-shop", "/tmp/acme-shop", "/tmp/worktrees/acme-shop-2",
                "/tmp/acme-docs", "/tmp/acme-docs", "/tmp/acme-notes", "/tmp/acme-notes"]"#,
        );
        let mut run = world;
        let found = gather(&home, &mut run);
        let numbers: Vec<u64> = found.proposals.iter().map(|p| p.number).collect();
        assert_eq!(numbers, [14]);
        let about: Vec<&str> = found.problems.iter().map(|p| p.repo.as_str()).collect();
        assert_eq!(about, ["acme/docs", "/tmp/acme-notes"]);
    }

    #[test]
    fn a_pull_request_whose_link_is_not_its_page_on_github_is_left_out_and_said() {
        let listed = |number: u64, url: &str| {
            serde_json::json!({"number": number, "title": "t", "state": "OPEN",
                "headRefName": "harness/x", "mergedAt": null, "mergeCommit": null, "labels": [],
                "body": "", "comments": [], "url": url})
        };
        let prs = serde_json::Value::Array(vec![
            listed(1, ""),
            listed(2, "http://github.com/acme/shop/pull/2"),
            listed(3, "https://github.com.evil.example/acme/shop/pull/3"),
            listed(4, "file:///Applications/Calculator.app"),
            listed(5, "https://github.com/acme/shop/pull/5\u{1b}[31m"),
            listed(6, "https://github.com/Acme/Shop/pull/6"),
        ])
        .to_string();
        let (_dir, home) = home_listing(r#"["/tmp/acme-shop"]"#);
        let mut run = |cmd: &str, _: &[String]| -> anyhow::Result<String> {
            Ok(match cmd {
                "git" => "git@github.com:acme/shop.git\n".into(),
                _ => prs.clone(),
            })
        };
        let found = gather(&home, &mut run);
        let urls: Vec<&str> = found.proposals.iter().map(|p| p.url.as_str()).collect();
        assert_eq!(urls, ["https://github.com/Acme/Shop/pull/6"]);
        assert_eq!(
            found.problems,
            [Problem {
                repo: "acme/shop".into(),
                detail: "5 pull requests left out: gh gave a link that is not \
                         https://github.com/acme/shop/pull/<number>"
                    .into()
            }]
        );
    }

    #[test]
    fn a_checkout_git_cannot_read_says_why_in_a_short_clean_line() {
        let (_dir, home) = home_listing(r#"["/tmp/acme-shop", "/tmp/acme-docs"]"#);
        let mut run = |_: &str, args: &[String]| -> anyhow::Result<String> {
            match args.iter().any(|a| a.contains("acme-shop")) {
                true => anyhow::bail!(
                    "git remote get-url origin failed: fatal: cannot change to '/tmp/acme-shop': Operation not permitted"
                ),
                false => anyhow::bail!("fatal: \u{1b}[31mnot a git repository{}", "!".repeat(900)),
            }
        };
        let found = gather(&home, &mut run);
        assert_eq!(
            found.problems,
            [
                Problem {
                    repo: "/tmp/acme-shop".into(),
                    detail: "macOS has not allowed Harness to read this folder. git said: git \
                             remote get-url origin failed: fatal: cannot change to \
                             '/tmp/acme-shop': Operation not permitted"
                        .into()
                },
                Problem {
                    repo: "/tmp/acme-docs".into(),
                    detail: format!(
                        "git could not read this checkout: fatal:  [31mnot a git repository{}",
                        "!".repeat(234)
                    )
                },
            ]
        );
    }
}

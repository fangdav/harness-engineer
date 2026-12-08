use crate::{
    adapters::{git, github},
    client::Client,
    daemon::state,
    launchd,
    process::Runner,
    settings::{self, Home},
    slow_lane,
};
use harness_core::agent_config::{has_codex_mcp_server, has_hook, parse_json_config};
use std::{os::unix::fs::PermissionsExt, path::Path, time::Duration};

#[derive(Debug)]
pub struct Check {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
}

fn check(name: &'static str, ok: bool, detail: impl Into<String>) -> Check {
    Check {
        name,
        ok,
        detail: detail.into(),
    }
}

const START_HOOK: (&str, &str) = ("SessionStart", "harness hook session-start");
const END_HOOKS: [(&str, &str); 2] = [
    ("Stop", "harness hook end"),
    ("SessionEnd", "harness hook end"),
];
const TRIPWIRE_WINDOW: usize = 10;

/// The events among `wanted` that have no harness hook in the config file at `path`.
fn missing_hooks(path: &Path, wanted: &[(&'static str, &str)]) -> Vec<&'static str> {
    let doc = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| parse_json_config(&t).ok());
    wanted
        .iter()
        .filter(|(event, command)| !doc.as_ref().is_some_and(|d| has_hook(d, event, command)))
        .map(|(event, _)| *event)
        .collect()
}

/// What doctor needs to know about the shell that launched it.
pub struct Env<'a> {
    pub shell: &'a str,
    pub key_in_env: bool,
    /// Setup runs doctor in a process that cannot see the export it just added.
    pub just_set_up: bool,
    /// Whether this system has launchd, so the daemon should be a loaded LaunchAgent (macOS).
    pub check_agent: bool,
}

pub async fn doctor(home: &Home, cwd: &Path, env: &Env<'_>, run: &mut Runner<'_>) -> Vec<Check> {
    let mut out = Vec::new();
    let cred = home.credentials_file();
    let mode = std::fs::metadata(&cred)
        .map(|m| m.permissions().mode() & 0o777)
        .ok();
    out.push(check(
        "credentials",
        mode == Some(0o600),
        match mode {
            Some(m) => format!("{} mode {m:o}", cred.display()),
            None => "missing: run `harness setup`".into(),
        },
    ));
    let mut projects = Vec::new();
    let loaded = settings::load(home).and_then(|(cfg, key)| {
        let client = Client::new(&cfg.server_url, &key, Duration::from_secs(5))?;
        Ok((cfg, client))
    });
    match loaded {
        Ok((cfg, client)) => {
            let health = client.healthz().await;
            out.push(check(
                "server",
                health.is_ok(),
                format!(
                    "{} {}",
                    cfg.server_url,
                    health
                        .err()
                        .map(|e| e.to_string())
                        .unwrap_or_else(|| "ok".into())
                ),
            ));
            match client.me().await {
                Ok(me) => {
                    out.push(check(
                        "key",
                        true,
                        format!("{} in {:?}", me.handle, me.projects),
                    ));
                    projects = me.projects;
                }
                Err(e) => out.push(check("key", false, e.to_string())),
            }
        }
        Err(e) => out.push(check("server", false, e.to_string())),
    }
    let get = ["mcp", "get", "harness"].map(String::from);
    out.push(match run("claude", &get) {
        Ok(_) => check("claude mcp", true, "harness registered"),
        Err(e) => check(
            "claude mcp",
            false,
            format!(
                "{}; run `harness setup` if it is not registered",
                e.to_string().trim_end_matches('.')
            ),
        ),
    });
    let profile = home.shell_profile(env.shell);
    out.push(match (&profile, env.key_in_env, env.just_set_up) {
        (_, true, _) => check("key env", true, "HARNESS_API_KEY is set"),
        (Some(p), false, true) => check(
            "key env",
            true,
            format!(
                "new terminals get HARNESS_API_KEY (setup added it to {})",
                p.display()
            ),
        ),
        (Some(p), false, false) if exports_key(p) => check(
            "key env",
            false,
            format!(
                "HARNESS_API_KEY is not set: open a new terminal (setup added it to {})",
                p.display()
            ),
        ),
        (Some(_), false, false) => check(
            "key env",
            false,
            "HARNESS_API_KEY is not set and your shell profile does not export it: run `harness setup`",
        ),
        (None, false, _) => check(
            "key env",
            false,
            "HARNESS_API_KEY is not set: have your shell's profile set it to what ~/.config/harness/credentials holds (in sh-like shells: `export HARNESS_API_KEY=$(cat ~/.config/harness/credentials)`)",
        ),
    });
    let codex_mcp = std::fs::read_to_string(home.codex_config())
        .ok()
        .and_then(|t| t.parse::<toml_edit::DocumentMut>().ok())
        .is_some_and(|d| has_codex_mcp_server(&d));
    out.push(check(
        "codex mcp",
        codex_mcp,
        home.codex_config().display().to_string(),
    ));
    let missing = missing_hooks(
        &home.claude_settings(),
        &[START_HOOK, END_HOOKS[0], END_HOOKS[1]],
    );
    out.push(check(
        "claude hook",
        missing.is_empty(),
        if missing.is_empty() {
            home.claude_settings().display().to_string()
        } else {
            format!("missing {}: run `harness setup`", missing.join(", "))
        },
    ));
    let codex_hook = missing_hooks(&home.codex_hooks(), &[START_HOOK]).is_empty();
    out.push(check(
        "codex hook",
        codex_hook,
        if codex_hook {
            "installed in hooks.json; approve it once in Codex's /hooks (doctor cannot check approval)"
        } else {
            "missing SessionStart: run `harness setup`"
        },
    ));
    // The daemon's world, not the terminal's: launchd gives it no PATH and no shell profile.
    let lane = settings::load_fast_lane(home);
    out.push(match &lane {
        Ok(lane) => check(
            "claude path",
            lane.claude_path.is_file(),
            if lane.claude_path.is_file() {
                lane.claude_path.display().to_string()
            } else {
                format!(
                    "{} is not a file: install Claude Code and run `harness setup`",
                    lane.claude_path.display()
                )
            },
        ),
        Err(e) => check("claude path", false, e.to_string()),
    });
    out.push(check(
        "proxy",
        true,
        match lane.ok().and_then(|lane| lane.proxy) {
            Some(proxy) => settings::proxy_host(&proxy).to_string(),
            None => "none set (fine unless your shell needs one to reach Claude)".into(),
        },
    ));
    if env.check_agent {
        let loaded = launchd::domain(home).is_ok_and(|domain| {
            run(
                "launchctl",
                &["print".into(), format!("{domain}/{}", launchd::LABEL)],
            )
            .is_ok()
        });
        out.push(check(
            "daemon",
            loaded,
            if loaded {
                format!("{} is loaded", launchd::LABEL)
            } else {
                "not loaded: run `harness setup`".into()
            },
        ));
    }
    let runs = state::runs(home);
    let tripped = runs
        .iter()
        .rev()
        .take(TRIPWIRE_WINDOW)
        .any(state::RunRecord::tripped);
    // `harness status` sends its warning here, so both of its causes must fail this check.
    let unreadable = state::format_doubt(home, chrono::Utc::now());
    out.push(check(
        "runs",
        !tripped && !unreadable,
        if tripped {
            "condensed output is far smaller than usual: the transcript format probably changed"
                .into()
        } else if unreadable {
            "a session was dropped in the last day because its large transcript held too few readable prompts: the transcript format probably changed"
                .into()
        } else {
            format!("{} runs on record", runs.len())
        },
    ));
    match settings::load_slow_lane(home) {
        Err(e) => out.push(check("nightly", false, e.to_string())),
        // Nothing listed means the nightly run does nothing, so there is nothing to check.
        Ok(lane) if lane.repos.is_empty() => {}
        Ok(lane) => {
            out.push(match github::auth_status(run) {
                Ok(()) => check("gh login", true, "gh is logged in"),
                Err(e) => check("gh login", false, e.to_string()),
            });
            for repo in &lane.repos {
                let origin = git::origin_url(run, repo).unwrap_or_default();
                out.push(match slow_lane::repo_slug(&origin) {
                    Some(slug) => {
                        check("nightly repo", true, format!("{} → {slug}", repo.display()))
                    }
                    None => check(
                        "nightly repo",
                        false,
                        format!("{}: its origin is not a GitHub remote", repo.display()),
                    ),
                });
            }
        }
    }
    match settings::find_project(cwd) {
        Err(e) => out.push(check("project", false, e.to_string())),
        Ok(Some(p)) => out.push(check(
            "project",
            projects.contains(&p),
            format!("{} → {p}", cwd.display()),
        )),
        Ok(None) => out.push(check(
            "project",
            true,
            "no .harness/config.toml here (fine outside opted-in repos)",
        )),
    }
    out
}

/// Whether the shell profile still has the line setup adds.
fn exports_key(profile: &Path) -> bool {
    std::fs::read_to_string(profile).is_ok_and(|text| {
        text.lines()
            .any(|line| line.trim_start().starts_with("export HARNESS_API_KEY="))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(key_in_env: bool) -> Env<'static> {
        Env {
            shell: "/bin/zsh",
            key_in_env,
            just_set_up: false,
            check_agent: true,
        }
    }

    fn temp_home() -> (tempfile::TempDir, Home) {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        (dir, home)
    }

    #[tokio::test]
    async fn the_claude_hook_check_names_the_hooks_that_are_missing() {
        let (dir, home) = temp_home();
        let mut run = |_: &str, _: &[String]| Ok(String::new());
        let checks = doctor(&home, dir.path(), &env(true), &mut run).await;
        assert_eq!(
            find(&checks, "claude hook").detail,
            "missing SessionStart, Stop, SessionEnd: run `harness setup`"
        );
        let codex = find(&checks, "codex hook");
        assert_eq!(
            (codex.ok, codex.detail.as_str()),
            (false, "missing SessionStart: run `harness setup`")
        );
        std::fs::create_dir_all(dir.path().join(".claude")).unwrap();
        let hook = |command: &str| serde_json::json!([{"hooks": [{"type": "command", "command": command}]}]);
        let mut doc = serde_json::json!({"hooks": {
            "SessionStart": hook("/opt/bin/harness hook session-start"),
            "Stop": hook("/opt/bin/harness hook end"),
            "SessionEnd": hook("/opt/bin/harness hook session-start"),
        }});
        std::fs::write(home.claude_settings(), doc.to_string()).unwrap();
        let c = doctor(&home, dir.path(), &env(true), &mut run).await;
        let c = find(&c, "claude hook");
        assert_eq!(
            (c.ok, c.detail.as_str()),
            (false, "missing SessionEnd: run `harness setup`")
        );
        doc["hooks"]["SessionEnd"] = hook("/opt/bin/harness hook end");
        std::fs::write(home.claude_settings(), doc.to_string()).unwrap();
        assert!(
            find(
                &doctor(&home, dir.path(), &env(true), &mut run).await,
                "claude hook"
            )
            .ok
        );
    }

    #[tokio::test]
    async fn the_claude_path_check_wants_a_real_file() {
        let (dir, home) = temp_home();
        let mut run = |_: &str, _: &[String]| Ok(String::new());
        let c = doctor(&home, dir.path(), &env(true), &mut run).await;
        let c = find(&c, "claude path");
        assert_eq!(
            (c.ok, c.detail.as_str()),
            (
                false,
                "claude is not a file: install Claude Code and run `harness setup`"
            )
        );
        let claude = dir.path().join("claude");
        std::fs::write(&claude, "").unwrap();
        settings::set_claude_path(&home, &claude).unwrap();
        let c = doctor(&home, dir.path(), &env(true), &mut run).await;
        let c = find(&c, "claude path");
        assert_eq!(
            (c.ok, c.detail.clone()),
            (true, claude.display().to_string())
        );
        std::fs::write(home.config_file(), "[fast_lane]\nclaude_path = 7\n").unwrap();
        let c = doctor(&home, dir.path(), &env(true), &mut run).await;
        assert_eq!(
            find(&c, "claude path").detail,
            "fast_lane.claude_path must be a string"
        );
    }

    #[tokio::test]
    async fn the_proxy_check_shows_the_host_and_never_the_login() {
        let (dir, home) = temp_home();
        let mut run = |_: &str, _: &[String]| Ok(String::new());
        let c = doctor(&home, dir.path(), &env(true), &mut run).await;
        let c = find(&c, "proxy");
        assert_eq!(
            (c.ok, c.detail.as_str()),
            (
                true,
                "none set (fine unless your shell needs one to reach Claude)"
            )
        );
        settings::set_proxy(&home, "http://alice:s3cret@proxy.example:8080").unwrap();
        let c = doctor(&home, dir.path(), &env(true), &mut run).await;
        let c = find(&c, "proxy");
        assert_eq!((c.ok, c.detail.as_str()), (true, "proxy.example:8080"));
    }

    #[tokio::test]
    async fn the_daemon_check_asks_launchd_about_the_users_own_job() {
        use std::os::unix::fs::MetadataExt;
        let (dir, home) = temp_home();
        let uid = std::fs::metadata(dir.path()).unwrap().uid();
        let mut asked = Vec::new();
        let mut loaded = |cmd: &str, args: &[String]| {
            if cmd == "launchctl" {
                asked.push(args.join(" "));
            }
            Ok(String::new())
        };
        let c = doctor(&home, dir.path(), &env(true), &mut loaded).await;
        let c = find(&c, "daemon");
        assert_eq!(
            (c.ok, c.detail.as_str()),
            (true, "com.harness-engineer.daemon is loaded")
        );
        assert_eq!(
            asked,
            [format!("print gui/{uid}/com.harness-engineer.daemon")]
        );

        let mut not_loaded = |cmd: &str, _: &[String]| {
            if cmd == "launchctl" {
                anyhow::bail!("launchctl print failed: Could not find service")
            }
            Ok(String::new())
        };
        let c = doctor(&home, dir.path(), &env(true), &mut not_loaded).await;
        let c = find(&c, "daemon");
        assert_eq!(
            (c.ok, c.detail.as_str()),
            (false, "not loaded: run `harness setup`")
        );

        let off_mac = Env {
            check_agent: false,
            ..env(true)
        };
        let c = doctor(&home, dir.path(), &off_mac, &mut not_loaded).await;
        assert!(c.iter().all(|c| c.name != "daemon"));
    }

    #[tokio::test]
    async fn a_tripwire_in_the_last_ten_runs_fails_the_fast_lane_check() {
        let (dir, home) = temp_home();
        let mut run = |_: &str, _: &[String]| Ok(String::new());
        let c = doctor(&home, dir.path(), &env(true), &mut run).await;
        let c = find(&c, "runs");
        assert_eq!((c.ok, c.detail.as_str()), (true, "0 runs on record"));
        let record = |tripwire: bool| state::RunRecord {
            at: "2026-12-02T10:00:00Z".parse().unwrap(),
            project: "acme-shop".into(),
            sessions: vec!["11111111-aaaa".into()],
            raw_bytes: 200_000,
            condensed_bytes: if tripwire { 50 } else { 300 },
            engine: crate::adapters::engine::EngineResult::default(),
        };
        state::append_run(&home, &record(true)).unwrap();
        for _ in 0..9 {
            state::append_run(&home, &record(false)).unwrap();
        }
        let c = doctor(&home, dir.path(), &env(true), &mut run).await;
        let c = find(&c, "runs");
        assert_eq!(
            (c.ok, c.detail.as_str()),
            (
                false,
                "condensed output is far smaller than usual: the transcript format probably changed"
            )
        );
        state::append_run(&home, &record(false)).unwrap();
        let c = doctor(&home, dir.path(), &env(true), &mut run).await;
        let c = find(&c, "runs");
        assert_eq!((c.ok, c.detail.as_str()), (true, "11 runs on record"));
        state::mark_format_doubt(&home, chrono::Utc::now()).unwrap();
        let c = doctor(&home, dir.path(), &env(true), &mut run).await;
        let c = find(&c, "runs");
        assert!(
            !c.ok
                && c.detail
                    .starts_with("a session was dropped in the last day")
        );
    }

    fn find<'a>(checks: &'a [Check], name: &str) -> &'a Check {
        checks.iter().find(|c| c.name == name).unwrap()
    }

    #[tokio::test]
    async fn listed_nightly_repos_need_a_gh_login_and_a_github_origin() {
        let (_dir, home) = temp_home();
        let nightly = |checks: &[Check]| -> Vec<(&'static str, bool, String)> {
            let ours = checks
                .iter()
                .filter(|c| ["nightly", "gh login", "nightly repo"].contains(&c.name));
            ours.map(|c| (c.name, c.ok, c.detail.clone())).collect()
        };
        let mut run = |cmd: &str, args: &[String]| match (cmd, args.last().map(String::as_str)) {
            ("gh", _) => anyhow::bail!("gh auth status failed: not logged in"),
            ("git", Some("origin")) if args.iter().any(|a| a == "/code/acme-shop") => {
                Ok("git@github.com:acme/shop.git\n".to_string())
            }
            ("git", _) => Ok("/srv/git/docs.git\n".to_string()),
            _ => Ok(String::new()),
        };
        let checks = doctor(&home, &home.root, &env(true), &mut run).await;
        assert_eq!(
            nightly(&checks),
            [],
            "no repo is listed, so nothing is checked"
        );

        std::fs::create_dir_all(home.config_dir()).unwrap();
        std::fs::write(
            home.config_file(),
            "[slow_lane]\nrepos = [\"/code/acme-shop\", \"/code/acme-docs\"]\n",
        )
        .unwrap();
        let checks = doctor(&home, &home.root, &env(true), &mut run).await;
        assert_eq!(
            nightly(&checks),
            [
                (
                    "gh login",
                    false,
                    "gh could not confirm its login (logged out, or GitHub could not be reached): run `gh auth status`".to_string()
                ),
                (
                    "nightly repo",
                    true,
                    "/code/acme-shop → acme/shop".to_string()
                ),
                (
                    "nightly repo",
                    false,
                    "/code/acme-docs: its origin is not a GitHub remote".to_string()
                ),
            ]
        );

        std::fs::write(home.config_file(), "[slow_lane]\nhour = 30\n").unwrap();
        let checks = doctor(&home, &home.root, &env(true), &mut run).await;
        assert_eq!(
            nightly(&checks),
            [(
                "nightly",
                false,
                "slow_lane.hour must be a whole number from 0 to 23".to_string()
            )]
        );
    }

    #[tokio::test]
    async fn doctor_fails_cleanly_when_nothing_is_set_up() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        let mut run =
            |_: &str, _: &[String]| Err(anyhow::anyhow!("claude mcp get harness failed: nope"));
        let checks = doctor(&home, dir.path(), &env(false), &mut run).await;
        assert!(!find(&checks, "credentials").ok);
        assert!(!find(&checks, "claude mcp").ok);
        assert!(
            checks.iter().all(|c| !c.detail.contains("hk_")),
            "never prints the key"
        );
    }

    #[tokio::test]
    async fn a_hung_claude_is_a_timeout_failure() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        let mut run = |_: &str, _: &[String]| {
            Err(anyhow::anyhow!(
                "claude mcp get harness timed out after 10s"
            ))
        };
        let checks = doctor(&home, dir.path(), &env(true), &mut run).await;
        let c = find(&checks, "claude mcp");
        assert!(!c.ok);
        assert!(
            c.detail
                .starts_with("claude mcp get harness timed out after 10s")
        );
    }

    #[tokio::test]
    async fn a_missing_key_in_the_environment_fails_with_the_profile_path() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        let mut run = |_: &str, _: &[String]| Ok(String::new());
        let checks = doctor(&home, dir.path(), &env(false), &mut run).await;
        let c = find(&checks, "key env");
        assert!(!c.ok);
        assert_eq!(
            c.detail,
            "HARNESS_API_KEY is not set and your shell profile does not export it: run `harness setup`"
        );
        // A line that is commented out exports nothing.
        std::fs::write(dir.path().join(".zshrc"), "# export HARNESS_API_KEY=old\n").unwrap();
        let checks = doctor(&home, dir.path(), &env(false), &mut run).await;
        assert!(
            find(&checks, "key env")
                .detail
                .ends_with("run `harness setup`")
        );
        std::fs::write(
            dir.path().join(".zshrc"),
            "export HARNESS_API_KEY=\"$(cat \"$HOME/.config/harness/credentials\")\"\n",
        )
        .unwrap();
        let checks = doctor(&home, dir.path(), &env(false), &mut run).await;
        let c = find(&checks, "key env");
        assert!(!c.ok);
        assert_eq!(
            c.detail,
            format!(
                "HARNESS_API_KEY is not set: open a new terminal (setup added it to {}/.zshrc)",
                dir.path().display()
            )
        );
        assert!(
            find(
                &doctor(&home, dir.path(), &env(true), &mut run).await,
                "key env"
            )
            .ok
        );
    }

    #[tokio::test]
    async fn a_malformed_project_config_fails_the_project_check() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        std::fs::create_dir_all(dir.path().join(".harness")).unwrap();
        std::fs::write(dir.path().join(".harness/config.toml"), "project = [oops").unwrap();
        let mut run = |_: &str, _: &[String]| Ok(String::new());
        let checks = doctor(&home, dir.path(), &env(true), &mut run).await;
        let c = find(&checks, "project");
        assert!(!c.ok);
        assert!(
            c.detail.contains(".harness/config.toml is invalid"),
            "{}",
            c.detail
        );
    }
}

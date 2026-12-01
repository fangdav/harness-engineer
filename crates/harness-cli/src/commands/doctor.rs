use crate::{
    client::Client,
    process::Runner,
    settings::{self, Home},
};
use harness_core::agent_config::{has_codex_mcp_server, has_harness_hook, parse_json_config};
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

fn has_hook(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| parse_json_config(&t).ok())
        .is_some_and(|doc| has_harness_hook(&doc))
}

/// What doctor needs to know about the shell that launched it.
pub struct Env<'a> {
    pub shell: &'a str,
    pub key_in_env: bool,
    /// Setup runs doctor in a process that cannot see the export it just added.
    pub just_set_up: bool,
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
    match settings::load(home) {
        Ok((cfg, key)) => {
            let client = Client::new(&cfg.server_url, &key, Duration::from_secs(5));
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
            format!("{e}; run `harness setup` if it is not registered"),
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
        _ => check(
            "key env",
            false,
            format!(
                "HARNESS_API_KEY is not set: open a new terminal (setup added it to {})",
                profile.map_or("your shell profile".into(), |p| p.display().to_string())
            ),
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
    out.push(check(
        "claude hook",
        has_hook(&home.claude_settings()),
        home.claude_settings().display().to_string(),
    ));
    out.push(check(
        "codex hook",
        has_hook(&home.codex_hooks()),
        "installed in hooks.json; approve it once in Codex's /hooks (doctor cannot check approval)",
    ));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn env(key_in_env: bool) -> Env<'static> {
        Env {
            shell: "/bin/zsh",
            key_in_env,
            just_set_up: false,
        }
    }

    fn find<'a>(checks: &'a [Check], name: &str) -> &'a Check {
        checks.iter().find(|c| c.name == name).unwrap()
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

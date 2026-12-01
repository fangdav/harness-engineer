use crate::{
    client::Client,
    settings::{self, Config, Home},
};
use anyhow::Context;
use harness_core::agent_config::{
    add_codex_mcp_server, add_session_start_hook, parse_json_config, upsert_shell_block,
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub struct SetupOpts {
    pub server: String,
    pub key: String,
    pub shell: String,
    pub harness_bin: PathBuf,
}

/// Claude Code expands `${HARNESS_API_KEY}` when it connects, so the key never lands in `~/.claude.json`.
const MCP_AUTH_HEADER: &str = "Authorization: Bearer ${HARNESS_API_KEY}";
const SHELL_EXPORT: &str =
    "export HARNESS_API_KEY=\"$(cat \"$HOME/.config/harness/credentials\")\"";

fn read_or_empty(path: &Path) -> anyhow::Result<String> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

fn backup_and_write(path: &Path, contents: &str) -> anyhow::Result<()> {
    if path.exists() {
        let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S");
        std::fs::copy(path, format!("{}.harness-backup-{stamp}", path.display()))?;
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, contents)?;
    Ok(())
}

fn args(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

/// Validates EVERYTHING first (key, every config file), then writes. A bad file aborts with nothing written.
pub async fn setup(
    home: &Home,
    opts: &SetupOpts,
    run: &mut dyn FnMut(&str, &[String]) -> anyhow::Result<()>,
) -> anyhow::Result<Vec<String>> {
    let server = opts.server.trim_end_matches('/').to_string();
    let me = Client::new(&server, &opts.key, Duration::from_secs(10))
        .me()
        .await
        .with_context(|| format!("could not verify the key against {server}"))?;

    let hook_cmd = format!("{} hook session-start", opts.harness_bin.display());
    let claude_path = home.claude_settings();
    let hooks_path = home.codex_hooks();
    let codex_path = home.codex_config();
    let at = |path: &Path| {
        let path = path.display().to_string();
        move |e: String| anyhow::anyhow!("{path}: {e}")
    };

    let mut claude = parse_json_config(&read_or_empty(&claude_path)?).map_err(at(&claude_path))?;
    let mut codex_hooks =
        parse_json_config(&read_or_empty(&hooks_path)?).map_err(at(&hooks_path))?;
    let mut codex_config: toml_edit::DocumentMut =
        read_or_empty(&codex_path)?.parse().with_context(|| {
            format!(
                "{} is not valid TOML; nothing was written",
                codex_path.display()
            )
        })?;
    let claude_changed =
        add_session_start_hook(&mut claude, &hook_cmd).map_err(at(&claude_path))?;
    let codex_hook_changed =
        add_session_start_hook(&mut codex_hooks, &hook_cmd).map_err(at(&hooks_path))?;
    let codex_mcp_changed = add_codex_mcp_server(&mut codex_config, &format!("{server}/mcp"))
        .map_err(at(&codex_path))?;
    let profile = home.shell_profile(&opts.shell);
    let profile_text = match &profile {
        Some(p) => Some(read_or_empty(p)?),
        None => None,
    };

    let mut done = vec![format!(
        "verified key for {} ({} projects)",
        me.handle,
        me.projects.len()
    )];
    settings::save(
        home,
        &Config {
            server_url: server.clone(),
        },
        &opts.key,
    )?;
    done.push(format!("wrote {}", home.credentials_file().display()));

    match (profile, profile_text) {
        (Some(path), Some(old)) => {
            let new = upsert_shell_block(&old, SHELL_EXPORT);
            if new != old {
                backup_and_write(&path, &new)?;
            }
            done.push(format!("exported HARNESS_API_KEY in {}", path.display()));
        }
        _ => done.push(format!(
            "unknown shell {}: add `export HARNESS_API_KEY=$(cat ~/.config/harness/credentials)` yourself",
            opts.shell
        )),
    }

    // Removing first keeps re-runs idempotent; "not found" on a first run is expected.
    let _ = run(
        "claude",
        &args(&["mcp", "remove", "--scope", "user", "harness"]),
    );
    let mut add = args(&[
        "mcp",
        "add",
        "--scope",
        "user",
        "--transport",
        "http",
        "harness",
    ]);
    add.extend([
        format!("{server}/mcp"),
        "--header".into(),
        MCP_AUTH_HEADER.into(),
    ]);
    run("claude", &add)
        .context("registering the MCP server with Claude Code (is `claude` on PATH?)")?;
    done.push("registered MCP server `harness` with Claude Code (user scope)".into());

    if codex_mcp_changed {
        backup_and_write(&codex_path, &codex_config.to_string())?;
        done.push(format!(
            "added [mcp_servers.harness] to {}",
            codex_path.display()
        ));
    }
    if claude_changed {
        backup_and_write(&claude_path, &serde_json::to_string_pretty(&claude)?)?;
        done.push("installed Claude Code SessionStart hook".into());
    }
    if codex_hook_changed {
        backup_and_write(&hooks_path, &serde_json::to_string_pretty(&codex_hooks)?)?;
        done.push("installed Codex SessionStart hook: approve it once in Codex's /hooks".into());
    }
    if me.projects.iter().all(|p| p == "_team") {
        done.push(
            "note: you belong to no projects yet besides _team; ask an admin to add you".into(),
        );
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, routing::get};

    async fn fake_server() -> String {
        let app = Router::new().route(
            "/v1/me",
            get(|| async { Json(serde_json::json!({"handle": "alice", "projects": ["_team"]})) }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    fn opts(server: String) -> SetupOpts {
        SetupOpts {
            server,
            key: "hk_test".into(),
            shell: "/bin/zsh".into(),
            harness_bin: "/opt/bin/harness".into(),
        }
    }

    #[tokio::test]
    async fn setup_writes_every_config_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        std::fs::create_dir_all(dir.path().join(".claude")).unwrap();
        std::fs::write(
            home.claude_settings(),
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"keep-me"}]}]}}"#,
        )
        .unwrap();
        let server = fake_server().await;
        let mut calls: Vec<Vec<String>> = Vec::new();
        let mut run = |cmd: &str, args: &[String]| {
            calls.push([vec![cmd.to_string()], args.to_vec()].concat());
            Ok(())
        };
        setup(&home, &opts(server.clone()), &mut run).await.unwrap();
        setup(&home, &opts(server.clone()), &mut run).await.unwrap();

        let claude: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(home.claude_settings()).unwrap())
                .unwrap();
        assert_eq!(claude["hooks"]["Stop"][0]["hooks"][0]["command"], "keep-me");
        assert_eq!(
            claude["hooks"]["SessionStart"].as_array().unwrap().len(),
            1,
            "idempotent"
        );
        assert_eq!(
            claude["hooks"]["SessionStart"][0]["hooks"][0]["command"],
            "/opt/bin/harness hook session-start"
        );
        assert!(
            std::fs::read_to_string(home.codex_hooks())
                .unwrap()
                .contains("/opt/bin/harness hook session-start")
        );
        assert!(
            std::fs::read_to_string(home.codex_config())
                .unwrap()
                .contains("bearer_token_env_var = \"HARNESS_API_KEY\"")
        );
        let zshrc = std::fs::read_to_string(dir.path().join(".zshrc")).unwrap();
        assert_eq!(zshrc.matches("# >>> harness >>>").count(), 1);
        assert!(zshrc.contains("export HARNESS_API_KEY="));
        let add = calls
            .iter()
            .find(|c| c.get(2).map(String::as_str) == Some("add"))
            .unwrap();
        assert!(add.contains(&format!("{server}/mcp")));
        assert!(add.contains(&"Authorization: Bearer ${HARNESS_API_KEY}".to_string()));
        assert!(
            !calls.iter().flatten().any(|a| a.contains("hk_test")),
            "the raw key is never passed to claude"
        );
        assert_eq!(
            calls
                .iter()
                .filter(|c| c.get(2).map(String::as_str) == Some("remove"))
                .count(),
            2,
            "re-register by removing first"
        );
        assert!(
            std::fs::read_dir(dir.path().join(".claude"))
                .unwrap()
                .any(|e| e
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .contains("harness-backup")),
            "a backup was written"
        );
    }

    #[tokio::test]
    async fn setup_aborts_on_invalid_settings() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        std::fs::create_dir_all(dir.path().join(".claude")).unwrap();
        std::fs::write(home.claude_settings(), "{ not json").unwrap();
        let server = fake_server().await;
        let err = setup(&home, &opts(server), &mut |_: &str, _: &[String]| Ok(()))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("settings.json"));
        assert_eq!(
            std::fs::read_to_string(home.claude_settings()).unwrap(),
            "{ not json",
            "user file untouched"
        );
        assert!(
            !home.credentials_file().exists(),
            "nothing written when validation fails"
        );
    }

    #[tokio::test]
    async fn setup_aborts_when_codex_mcp_servers_is_not_a_table() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        std::fs::create_dir_all(dir.path().join(".codex")).unwrap();
        std::fs::write(home.codex_config(), "mcp_servers = 3\n").unwrap();
        let server = fake_server().await;
        let err = setup(&home, &opts(server), &mut |_: &str, _: &[String]| Ok(()))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("config.toml"));
        assert_eq!(
            std::fs::read_to_string(home.codex_config()).unwrap(),
            "mcp_servers = 3\n"
        );
        assert!(
            !home.credentials_file().exists(),
            "nothing written when validation fails"
        );
    }

    #[tokio::test]
    async fn setup_refuses_a_bad_key_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        let err = setup(
            &home,
            &opts("http://127.0.0.1:9".into()),
            &mut |_: &str, _: &[String]| Ok(()),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("could not verify"));
        assert!(!home.config_file().exists());
    }
}

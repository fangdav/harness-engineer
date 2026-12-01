use crate::{
    client::Client,
    commands::doctor::{self, Check},
    process::Runner,
    settings::{self, Config, Home},
};
use anyhow::{Context, bail};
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
    pub cwd: PathBuf,
    /// Whether `HARNESS_API_KEY` is already set in the environment setup runs in.
    pub key_in_env: bool,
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

/// One line from `input`, trimmed. This is how a key arrives when `--key` is not on the command line.
pub fn read_key(input: &mut impl std::io::BufRead) -> anyhow::Result<String> {
    let mut line = String::new();
    input.read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// The error never echoes `key`.
fn validate_key(key: &str) -> anyhow::Result<()> {
    let ok = key.strip_prefix("hk_").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    });
    anyhow::ensure!(
        ok,
        "that is not a valid harness API key (expected hk_ followed by 64 lowercase hex characters)"
    );
    Ok(())
}

/// Claude Code is the last step: a failed `add` after a `remove` must not skip the file writes.
fn register_claude_mcp(run: &mut Runner<'_>, url: &str) -> anyhow::Result<String> {
    let get = args(&["mcp", "get", "harness"]);
    if run("claude", &get).is_ok_and(|out| out.split_whitespace().any(|t| t == url)) {
        return Ok("Claude Code already has MCP server `harness` at this URL".into());
    }
    // "not found" on a first run is expected.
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
    add.extend([url.to_string(), "--header".into(), MCP_AUTH_HEADER.into()]);
    run("claude", &add).map_err(|e| {
        anyhow::anyhow!(
            "registering the MCP server with Claude Code failed: {e}\nEverything else is written. Re-run: claude mcp remove --scope user harness; claude mcp add --scope user --transport http harness {url} --header '{MCP_AUTH_HEADER}'"
        )
    })?;
    Ok("registered MCP server `harness` with Claude Code (user scope)".into())
}

/// Validates EVERYTHING first (key, binary path, every config file), then writes. A bad input aborts with nothing written.
/// Progress lines go to `done` as they happen, so they survive a later error.
pub async fn setup(
    home: &Home,
    opts: &SetupOpts,
    run: &mut Runner<'_>,
    done: &mut Vec<String>,
) -> anyhow::Result<Vec<Check>> {
    validate_key(&opts.key)?;
    let bin = opts.harness_bin.display().to_string();
    if bin.contains(char::is_whitespace) {
        bail!(
            "the harness binary path {bin:?} contains whitespace, and agents run the hook command unquoted; install harness at a path without spaces and re-run setup"
        );
    }
    let server = opts.server.trim_end_matches('/').to_string();
    let me = Client::new(&server, &opts.key, Duration::from_secs(10))
        .me()
        .await
        .with_context(|| format!("could not verify the key against {server}"))?;

    let hook_cmd = format!("{bin} hook session-start");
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
    let mcp_url = format!("{server}/mcp");
    let codex_mcp_changed =
        add_codex_mcp_server(&mut codex_config, &mcp_url).map_err(at(&codex_path))?;
    let profile = home.shell_profile(&opts.shell);
    let profile_text = match &profile {
        Some(p) => Some(read_or_empty(p)?),
        None => None,
    };

    done.push(format!(
        "verified key for {} ({} projects)",
        me.handle,
        me.projects.len()
    ));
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
    done.push(register_claude_mcp(run, &mcp_url)?);

    let env = doctor::Env {
        shell: &opts.shell,
        key_in_env: opts.key_in_env,
        just_set_up: true,
    };
    Ok(doctor::doctor(home, &opts.cwd, &env, run).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, routing::get};
    use std::os::unix::fs::PermissionsExt;

    const KEY: &str = "hk_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    async fn fake_server() -> String {
        let app = Router::new()
            .route("/healthz", get(|| async { "ok" }))
            .route(
                "/v1/me",
                get(|| async {
                    Json(serde_json::json!({"handle": "alice", "projects": ["_team"]}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    fn opts(server: String, cwd: &Path) -> SetupOpts {
        SetupOpts {
            server,
            key: KEY.into(),
            shell: "/bin/zsh".into(),
            harness_bin: "/opt/bin/harness".into(),
            cwd: cwd.to_path_buf(),
            key_in_env: false,
        }
    }

    fn home_in(dir: &tempfile::TempDir) -> Home {
        Home {
            root: dir.path().to_path_buf(),
        }
    }

    fn ok_runner(_: &str, _: &[String]) -> anyhow::Result<String> {
        Ok(String::new())
    }

    #[tokio::test]
    async fn setup_writes_every_config_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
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
            Ok(String::new())
        };
        let o = opts(server.clone(), dir.path());
        let checks = setup(&home, &o, &mut run, &mut Vec::new()).await.unwrap();
        setup(&home, &o, &mut run, &mut Vec::new()).await.unwrap();

        let failing: Vec<_> = checks.iter().filter(|c| !c.ok).map(|c| c.name).collect();
        assert!(failing.is_empty(), "doctor ran at the end: {failing:?}");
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
            !calls.iter().flatten().any(|a| a.contains(KEY)),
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
    async fn a_failed_claude_add_loses_nothing_and_names_the_command_to_rerun() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        let server = fake_server().await;
        let (claude_file, codex_file, hooks_file) = (
            home.claude_settings(),
            home.codex_config(),
            home.codex_hooks(),
        );
        let mut first_claude_call = true;
        let mut run = |_: &str, args: &[String]| {
            if std::mem::take(&mut first_claude_call) {
                assert!(
                    claude_file.exists() && codex_file.exists() && hooks_file.exists(),
                    "every file write comes before the first claude command"
                );
            }
            if args[1] == "add" {
                anyhow::bail!("claude mcp add failed: boom")
            }
            Ok(String::new())
        };
        let mut done = Vec::new();
        let err = setup(
            &home,
            &opts(server.clone(), dir.path()),
            &mut run,
            &mut done,
        )
        .await
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            format!(
                "registering the MCP server with Claude Code failed: claude mcp add failed: boom\nEverything else is written. Re-run: claude mcp remove --scope user harness; claude mcp add --scope user --transport http harness {server}/mcp --header 'Authorization: Bearer ${{HARNESS_API_KEY}}'"
            )
        );
        assert!(
            done.iter()
                .any(|d| d == "installed Claude Code SessionStart hook")
        );
        assert!(!err.to_string().contains(KEY));
    }

    #[tokio::test]
    async fn an_existing_registration_at_the_same_url_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        let server = fake_server().await;
        let mut calls: Vec<String> = Vec::new();
        let url = format!("{server}/mcp");
        let mut run = |_: &str, args: &[String]| {
            calls.push(args[1].clone());
            Ok(format!("harness:\n  Type: http\n  URL: {url}\n"))
        };
        let mut done = Vec::new();
        setup(&home, &opts(server, dir.path()), &mut run, &mut done)
            .await
            .unwrap();
        assert!(
            done.contains(&"Claude Code already has MCP server `harness` at this URL".to_string())
        );
        assert!(
            calls.iter().all(|c| c == "get"),
            "no remove or add: {calls:?}"
        );
    }

    #[tokio::test]
    async fn a_registration_at_another_url_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        let server = fake_server().await;
        let mut calls: Vec<String> = Vec::new();
        let mut run = |_: &str, args: &[String]| {
            calls.push(args[1].clone());
            Ok("harness:\n  URL: https://old.example/mcp\n".to_string())
        };
        setup(&home, &opts(server, dir.path()), &mut run, &mut Vec::new())
            .await
            .unwrap();
        assert_eq!(
            calls,
            ["get", "remove", "add", "get"],
            "doctor's get is last"
        );
    }

    #[tokio::test]
    async fn setup_returns_doctors_failures() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        let server = fake_server().await;
        let mut run = |_: &str, args: &[String]| {
            if args[1] == "get" {
                anyhow::bail!("claude mcp get harness timed out after 10s")
            }
            Ok(String::new())
        };
        let checks = setup(&home, &opts(server, dir.path()), &mut run, &mut Vec::new())
            .await
            .unwrap();
        let failing: Vec<_> = checks.iter().filter(|c| !c.ok).map(|c| c.name).collect();
        assert_eq!(failing, ["claude mcp"]);
    }

    #[tokio::test]
    async fn setup_refuses_a_binary_path_with_whitespace_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        let mut o = opts("http://127.0.0.1:9".into(), dir.path());
        o.harness_bin = "/Users/a b/bin/harness".into();
        let err = setup(&home, &o, &mut ok_runner, &mut Vec::new())
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "the harness binary path \"/Users/a b/bin/harness\" contains whitespace, and agents run the hook command unquoted; install harness at a path without spaces and re-run setup"
        );
        assert!(!home.config_file().exists());
    }

    #[tokio::test]
    async fn a_malformed_key_is_rejected_without_echoing_it() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        let mut o = opts("http://127.0.0.1:9".into(), dir.path());
        o.key = "hk_SECRETSHAPE".into();
        let err = setup(&home, &o, &mut ok_runner, &mut Vec::new())
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "that is not a valid harness API key (expected hk_ followed by 64 lowercase hex characters)"
        );
        assert!(!home.config_file().exists());
    }

    #[test]
    fn the_key_is_read_as_one_trimmed_line() {
        let mut input = format!("  {KEY}  \nsecond line\n");
        assert_eq!(read_key(&mut input.as_bytes()).unwrap(), KEY);
        input.clear();
        assert_eq!(read_key(&mut input.as_bytes()).unwrap(), "");
    }

    #[tokio::test]
    async fn a_loose_credentials_file_ends_up_private() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        std::fs::create_dir_all(home.config_dir()).unwrap();
        std::fs::write(home.credentials_file(), "old").unwrap();
        std::fs::set_permissions(
            home.credentials_file(),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let server = fake_server().await;
        setup(
            &home,
            &opts(server, dir.path()),
            &mut ok_runner,
            &mut Vec::new(),
        )
        .await
        .unwrap();
        let mode = std::fs::metadata(home.credentials_file())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(
            std::fs::read_to_string(home.credentials_file()).unwrap(),
            KEY
        );
    }

    #[tokio::test]
    async fn setup_aborts_on_invalid_settings() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        std::fs::create_dir_all(dir.path().join(".claude")).unwrap();
        std::fs::write(home.claude_settings(), "{ not json").unwrap();
        let server = fake_server().await;
        let err = setup(
            &home,
            &opts(server, dir.path()),
            &mut ok_runner,
            &mut Vec::new(),
        )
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
        let home = home_in(&dir);
        std::fs::create_dir_all(dir.path().join(".codex")).unwrap();
        std::fs::write(home.codex_config(), "mcp_servers = 3\n").unwrap();
        let server = fake_server().await;
        let err = setup(
            &home,
            &opts(server, dir.path()),
            &mut ok_runner,
            &mut Vec::new(),
        )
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
        let home = home_in(&dir);
        let err = setup(
            &home,
            &opts("http://127.0.0.1:9".into(), dir.path()),
            &mut ok_runner,
            &mut Vec::new(),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("could not verify"));
        assert!(!home.config_file().exists());
    }

    #[tokio::test]
    async fn a_moved_binary_replaces_the_hook_in_both_agents() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        let server = fake_server().await;
        let mut o = opts(server, dir.path());
        setup(&home, &o, &mut ok_runner, &mut Vec::new())
            .await
            .unwrap();
        o.harness_bin = "/new/place/harness".into();
        setup(&home, &o, &mut ok_runner, &mut Vec::new())
            .await
            .unwrap();
        for path in [home.claude_settings(), home.codex_hooks()] {
            let doc: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            assert_eq!(
                doc["hooks"]["SessionStart"],
                serde_json::json!([{"hooks": [{"type": "command", "command": "/new/place/harness hook session-start", "timeout": 5}]}])
            );
        }
    }

    #[tokio::test]
    async fn a_stale_codex_stdio_entry_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        std::fs::create_dir_all(dir.path().join(".codex")).unwrap();
        std::fs::write(
            home.codex_config(),
            "[mcp_servers.harness]\ncommand = \"old\"\nargs = [\"x\"]\n",
        )
        .unwrap();
        let server = fake_server().await;
        setup(
            &home,
            &opts(server.clone(), dir.path()),
            &mut ok_runner,
            &mut Vec::new(),
        )
        .await
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(home.codex_config()).unwrap(),
            format!(
                "[mcp_servers.harness]\nurl = \"{server}/mcp\"\nbearer_token_env_var = \"HARNESS_API_KEY\"\n"
            )
        );
    }
}

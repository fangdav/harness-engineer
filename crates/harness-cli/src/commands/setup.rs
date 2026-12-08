use crate::{
    client::Client,
    commands::doctor::{self, Check},
    launchd,
    process::Runner,
    settings::{self, Config, Home},
};
use anyhow::{Context, bail};
use harness_core::agent_config::{
    add_codex_mcp_server, add_hook, parse_json_config, upsert_shell_block,
};
use std::{
    io::Write,
    os::unix::fs::OpenOptionsExt,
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
    /// The value of PATH, searched for `claude`. launchd gives the daemon no PATH of its own.
    pub path_var: std::ffi::OsString,
    /// The proxy the shell reaches Claude through, if it sets one. launchd gives the daemon none.
    pub proxy: Option<String>,
    /// Whether this system has launchd to keep the daemon running (macOS).
    pub install_agent: bool,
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

/// Writes a temp file beside the target and renames it over, so a crash or a full disk leaves the
/// old file whole instead of a truncated one. The new file keeps the old one's mode.
fn backup_and_write(path: &Path, contents: &str) -> anyhow::Result<()> {
    // A profile or settings file is often a symlink into a dotfiles repo; a rename onto the link
    // would replace the link, so the file it points at is the target.
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut backup = None;
    if let Ok(old) = std::fs::metadata(&target) {
        let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S");
        let to = format!("{}.harness-backup-{stamp}", path.display());
        std::fs::copy(&target, &to)?;
        backup = Some((to, old.permissions()));
    }
    let tmp = PathBuf::from(format!(
        "{}.harness-tmp-{}",
        target.display(),
        std::process::id()
    ));
    let replace = || -> std::io::Result<()> {
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Private until it has the old file's mode: these files can hold tokens.
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(contents.as_bytes())?;
        if let Some((_, mode)) = &backup {
            file.set_permissions(mode.clone())?;
        }
        std::fs::rename(&tmp, &target)
    };
    replace().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        let kept = backup.as_ref().map_or(String::new(), |(to, _)| {
            format!("; its previous contents are in {to}")
        });
        anyhow::Error::new(e).context(format!("could not write {}{kept}", path.display()))
    })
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
    if opts.install_agent {
        launchd::check_paths(home, &opts.harness_bin)?;
    }
    let server = opts.server.trim_end_matches('/').to_string();
    let me = Client::new(&server, &opts.key, Duration::from_secs(10))?
        .me()
        .await
        .with_context(|| format!("could not verify the key against {server}"))?;

    let hook_cmd = format!("{bin} hook session-start");
    let end_cmd = format!("{bin} hook end");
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
    let mut codex_config = settings::parse_toml(&codex_path, &read_or_empty(&codex_path)?)?;
    let mut claude_changed = Vec::new();
    for (event, command, timeout_secs) in [
        ("SessionStart", &hook_cmd, 5),
        ("Stop", &end_cmd, 2),
        ("SessionEnd", &end_cmd, 2),
    ] {
        if add_hook(&mut claude, event, command, timeout_secs).map_err(at(&claude_path))? {
            claude_changed.push(event);
        }
    }
    // Codex keeps only SessionStart: the fast lane reads Claude Code sessions in v1.
    let codex_hook_changed =
        add_hook(&mut codex_hooks, "SessionStart", &hook_cmd, 5).map_err(at(&hooks_path))?;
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
    if bin.contains("/target/") {
        done.push(format!(
            "warning: {bin} is inside a build folder: the hooks and the LaunchAgent stop working if that folder is removed. Install harness somewhere lasting and re-run setup"
        ));
    }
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
            "unknown shell {}: have its profile set HARNESS_API_KEY to what ~/.config/harness/credentials holds (in sh-like shells: `export HARNESS_API_KEY=$(cat ~/.config/harness/credentials)`)",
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
    if !claude_changed.is_empty() {
        backup_and_write(&claude_path, &serde_json::to_string_pretty(&claude)?)?;
        done.push(format!(
            "installed Claude Code hooks: {}",
            claude_changed.join(", ")
        ));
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
    match settings::find_on_path("claude", &opts.path_var) {
        Some(path) => {
            settings::set_claude_path(home, &path)?;
            done.push(format!("the daemon will use {}", path.display()));
        }
        None => done.push(
            "claude not found on PATH: install Claude Code and re-run setup (until then the daemon uses the path an earlier setup saved, if any)"
                .into(),
        ),
    }
    if let Some(proxy) = &opts.proxy {
        settings::set_proxy(home, proxy)?;
        done.push(format!(
            "the daemon will reach Claude through the proxy at {}",
            settings::proxy_host(proxy)
        ));
    }
    if opts.install_agent {
        // A LaunchAgent that will not load must not stop the rest of setup; doctor reports it below.
        done.push(match launchd::install(home, &opts.harness_bin, run) {
            Ok(()) => "installed the daemon's LaunchAgent".into(),
            Err(e) => format!("could not load the daemon's LaunchAgent: {e}"),
        });
    } else {
        done.push("no LaunchAgent on this system: run `harness daemon` yourself".into());
    }
    done.push(register_claude_mcp(run, &mcp_url)?);

    let env = doctor::Env {
        shell: &opts.shell,
        key_in_env: opts.key_in_env,
        just_set_up: true,
        check_agent: opts.install_agent,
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

    /// `cwd` is the test's temp dir; a stand-in `claude` is put on a PATH inside it.
    fn opts(server: String, cwd: &Path) -> SetupOpts {
        let bin = cwd.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("claude"), "").unwrap();
        SetupOpts {
            server,
            key: KEY.into(),
            shell: "/bin/zsh".into(),
            harness_bin: "/opt/bin/harness".into(),
            cwd: cwd.to_path_buf(),
            key_in_env: false,
            path_var: bin.into_os_string(),
            proxy: None,
            install_agent: false,
        }
    }

    fn harness_hooks(doc: &serde_json::Value, event: &str) -> Vec<String> {
        doc["hooks"][event]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["hooks"].as_array().unwrap())
            .filter_map(|h| h["command"].as_str())
            .filter(|c| c.contains("harness hook"))
            .map(String::from)
            .collect()
    }

    #[tokio::test]
    async fn setup_twice_installs_each_hook_once() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        std::fs::create_dir_all(dir.path().join(".claude")).unwrap();
        std::fs::write(
            home.claude_settings(),
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"reindex"}]}]}}"#,
        )
        .unwrap();
        let server = fake_server().await;
        let mut launchctl: Vec<String> = Vec::new();
        let mut run = |cmd: &str, args: &[String]| {
            if cmd == "launchctl" {
                launchctl.push(args[0].clone());
            }
            Ok(String::new())
        };
        let mut o = opts(server, dir.path());
        o.install_agent = true;
        let mut done = Vec::new();
        let checks = setup(&home, &o, &mut run, &mut done).await.unwrap();
        let failing: Vec<_> = checks.iter().filter(|c| !c.ok).map(|c| c.name).collect();
        assert!(failing.is_empty(), "{failing:?}");
        let claude_bin = dir.path().join("bin/claude");
        for line in [
            "installed Claude Code hooks: SessionStart, Stop, SessionEnd".to_string(),
            format!("the daemon will use {}", claude_bin.display()),
            "installed the daemon's LaunchAgent".to_string(),
        ] {
            assert!(done.contains(&line), "{line}: {done:?}");
        }

        let config = std::fs::read_to_string(home.config_file()).unwrap();
        std::fs::write(
            home.config_file(),
            config.replace("[fast_lane]\n", "[fast_lane]\ndaily_cap = 5\n"),
        )
        .unwrap();
        let mut again = Vec::new();
        setup(&home, &o, &mut run, &mut again).await.unwrap();
        assert!(
            !again.iter().any(|d| d.contains("Claude Code hooks")),
            "nothing to install the second time: {again:?}"
        );

        let claude: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(home.claude_settings()).unwrap())
                .unwrap();
        assert_eq!(
            harness_hooks(&claude, "SessionStart"),
            ["/opt/bin/harness hook session-start"]
        );
        for event in ["Stop", "SessionEnd"] {
            assert_eq!(
                harness_hooks(&claude, event),
                ["/opt/bin/harness hook end"],
                "{event}"
            );
        }
        assert_eq!(claude["hooks"]["Stop"][0]["hooks"][0]["command"], "reindex");
        assert_eq!(
            claude["hooks"]["Stop"][1]["hooks"][0]["timeout"], 2,
            "an end hook gets a short timeout"
        );
        let codex: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(home.codex_hooks()).unwrap()).unwrap();
        assert_eq!(
            codex["hooks"]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            ["SessionStart"],
            "Codex sessions are not queued in v1"
        );
        let lane = settings::load_fast_lane(&home).unwrap();
        assert_eq!((lane.claude_path, lane.daily_cap), (claude_bin, 5));
        assert_eq!(
            launchctl,
            [
                "bootout",
                "bootstrap",
                "print",
                "bootout",
                "bootstrap",
                "print"
            ],
            "each setup reloads the agent, then doctor looks for it"
        );
        assert!(home.launch_agent().exists());
    }

    #[tokio::test]
    async fn setup_records_the_shells_proxy_and_keeps_it_when_a_later_shell_has_none() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        let mut o = opts(fake_server().await, dir.path());
        let mut done = Vec::new();
        setup(&home, &o, &mut ok_runner, &mut done).await.unwrap();
        assert_eq!(settings::load_fast_lane(&home).unwrap().proxy, None);
        assert!(!done.iter().any(|d| d.contains("proxy")), "{done:?}");

        let proxy = "http://alice:s3cret@proxy.example:8080";
        o.proxy = Some(proxy.into());
        let mut done = Vec::new();
        setup(&home, &o, &mut ok_runner, &mut done).await.unwrap();
        assert!(
            done.contains(
                &"the daemon will reach Claude through the proxy at proxy.example:8080".to_string()
            ),
            "{done:?}"
        );
        assert!(
            !done
                .iter()
                .any(|d| d.contains("s3cret") || d.contains("alice:")),
            "{done:?}"
        );
        let recorded = || settings::load_fast_lane(&home).unwrap().proxy;
        assert_eq!(recorded().as_deref(), Some(proxy));

        o.proxy = None;
        setup(&home, &o, &mut ok_runner, &mut Vec::new())
            .await
            .unwrap();
        assert_eq!(recorded().as_deref(), Some(proxy));
    }

    #[tokio::test]
    async fn setup_without_claude_still_finishes() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        let server = fake_server().await;
        let mut o = opts(server, dir.path());
        o.path_var = dir.path().join("empty").into_os_string();
        let mut done = Vec::new();
        let checks = setup(&home, &o, &mut ok_runner, &mut done).await.unwrap();
        for line in [
            "claude not found on PATH: install Claude Code and re-run setup (until then the daemon uses the path an earlier setup saved, if any)",
            "no LaunchAgent on this system: run `harness daemon` yourself",
        ] {
            assert!(done.iter().any(|d| d == line), "{line}: {done:?}");
        }
        let failing: Vec<_> = checks.iter().filter(|c| !c.ok).map(|c| c.name).collect();
        assert_eq!(failing, ["claude path"]);
        assert!(!home.launch_agent().exists());
        assert!(home.claude_settings().exists());
    }

    #[tokio::test]
    async fn a_launch_agent_that_will_not_load_is_reported_and_setup_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        let server = fake_server().await;
        let mut o = opts(server, dir.path());
        o.install_agent = true;
        let mut registered = false;
        let mut run = |cmd: &str, args: &[String]| {
            if cmd == "launchctl" {
                anyhow::bail!("launchctl {} failed: no", args[0])
            }
            registered |= args[1] == "add";
            Ok(String::new())
        };
        let mut done = Vec::new();
        let checks = setup(&home, &o, &mut run, &mut done).await.unwrap();
        assert!(
            done.contains(
                &"could not load the daemon's LaunchAgent: launchctl bootstrap failed: no"
                    .to_string()
            ),
            "{done:?}"
        );
        assert!(registered, "the MCP registration still happened");
        let failing: Vec<_> = checks.iter().filter(|c| !c.ok).map(|c| c.name).collect();
        assert_eq!(failing, ["daemon"]);
    }

    #[tokio::test]
    async fn a_binary_path_the_plist_cannot_hold_is_refused_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        let mut o = opts("http://127.0.0.1:9".into(), dir.path());
        o.install_agent = true;
        o.harness_bin = "/opt/a&b/harness".into();
        let err = setup(&home, &o, &mut ok_runner, &mut Vec::new())
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "/opt/a&b/harness cannot go in a LaunchAgent plist (it contains < or &)"
        );
        assert!(!home.config_file().exists());
    }

    fn backups(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().contains(".harness-backup-"))
            .collect()
    }

    #[test]
    fn a_config_is_replaced_whole_keeping_its_mode_and_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        // A second name for the old file stands for a reader that opened it before the write.
        let old_file = dir.path().join("opened-before");
        std::fs::hard_link(&path, &old_file).unwrap();
        backup_and_write(&path, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(
            std::fs::read_to_string(&old_file).unwrap(),
            "old",
            "the old file was swapped out, never truncated in place"
        );
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let saved = backups(dir.path());
        assert_eq!(saved.len(), 1);
        assert_eq!(std::fs::read_to_string(&saved[0]).unwrap(), "old");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            3,
            "no temp file is left"
        );
    }

    #[test]
    fn a_write_that_fails_names_the_backup_and_leaves_the_file_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "old").unwrap();
        let in_the_way = format!("{}.harness-tmp-{}", path.display(), std::process::id());
        std::fs::create_dir(&in_the_way).unwrap();
        let err = backup_and_write(&path, "new").unwrap_err();
        let saved = backups(dir.path());
        assert_eq!(saved.len(), 1);
        assert_eq!(
            err.to_string(),
            format!(
                "could not write {}; its previous contents are in {}",
                path.display(),
                saved[0].display()
            )
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");

        let fresh = dir.path().join("sub/hooks.json");
        backup_and_write(&fresh, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&fresh).unwrap(), "new");
        assert_eq!(backups(&dir.path().join("sub")).len(), 0);
    }

    #[test]
    fn a_symlinked_config_stays_a_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("dotfiles/zshrc");
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::write(&real, "old").unwrap();
        let link = dir.path().join(".zshrc");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        backup_and_write(&link, "new").unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
        assert_eq!(backups(dir.path()).len(), 1);
    }

    #[tokio::test]
    async fn a_binary_inside_a_build_folder_gets_one_warning_and_setup_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        let mut o = opts(fake_server().await, dir.path());
        let warned = |done: &[String]| done.iter().filter(|d| d.starts_with("warning: ")).count();
        let mut done = Vec::new();
        setup(&home, &o, &mut ok_runner, &mut done).await.unwrap();
        assert_eq!(warned(&done), 0, "{done:?}");

        o.harness_bin = "/work/harness-engineer/target/release/harness".into();
        let mut done = Vec::new();
        setup(&home, &o, &mut ok_runner, &mut done).await.unwrap();
        assert_eq!(
            done.iter()
                .filter(|d| d.starts_with("warning: "))
                .collect::<Vec<_>>(),
            [
                "warning: /work/harness-engineer/target/release/harness is inside a build folder: the hooks and the LaunchAgent stop working if that folder is removed. Install harness somewhere lasting and re-run setup"
            ]
        );
        assert!(
            std::fs::read_to_string(home.claude_settings())
                .unwrap()
                .contains("/work/harness-engineer/target/release/harness hook end"),
            "setup did not refuse"
        );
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
                .any(|d| d == "installed Claude Code hooks: SessionStart, Stop, SessionEnd")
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
    async fn a_plain_http_server_on_another_machine_is_refused_before_the_key_is_sent() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_in(&dir);
        let o = opts("http://h.example".into(), dir.path());
        let err = setup(&home, &o, &mut ok_runner, &mut Vec::new())
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "server_url must start with https:// (plain http works only for localhost, 127.0.0.1 and ::1)"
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

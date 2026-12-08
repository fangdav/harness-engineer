use anyhow::{Context, anyhow, bail};
use harness_core::condenser::{CondenserConfig, Keep};
use std::path::{Path, PathBuf};

/// Every path the CLI touches hangs off `root` (the user's home), so tests can use a temp dir.
pub struct Home {
    pub root: PathBuf,
}

impl Home {
    pub fn from_env() -> anyhow::Result<Self> {
        Ok(Home {
            root: dirs::home_dir().context("could not find your home directory")?,
        })
    }
    pub fn config_dir(&self) -> PathBuf {
        self.root.join(".config/harness")
    }
    pub fn config_file(&self) -> PathBuf {
        self.config_dir().join("config.toml")
    }
    pub fn credentials_file(&self) -> PathBuf {
        self.config_dir().join("credentials")
    }
    fn harness_dir(&self) -> PathBuf {
        self.root.join(".harness")
    }
    pub fn queue_dir(&self) -> PathBuf {
        self.harness_dir().join("queue")
    }
    pub fn signals_dir(&self) -> PathBuf {
        self.harness_dir().join("signals")
    }
    pub fn state_dir(&self) -> PathBuf {
        self.harness_dir().join("state")
    }
    pub fn work_dir(&self) -> PathBuf {
        self.harness_dir().join("work")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.harness_dir().join("logs")
    }
    pub fn launch_agent(&self) -> PathBuf {
        self.root
            .join("Library/LaunchAgents/com.harness-engineer.daemon.plist")
    }
    pub fn claude_settings(&self) -> PathBuf {
        self.root.join(".claude/settings.json")
    }
    pub fn codex_hooks(&self) -> PathBuf {
        self.root.join(".codex/hooks.json")
    }
    pub fn codex_config(&self) -> PathBuf {
        self.root.join(".codex/config.toml")
    }
    pub fn shell_profile(&self, shell: &str) -> Option<PathBuf> {
        match Path::new(shell).file_name()?.to_str()? {
            "zsh" => Some(self.root.join(".zshrc")),
            "bash" => Some(self.root.join(".bashrc")),
            _ => None,
        }
    }
}

pub struct Config {
    pub server_url: String,
}

/// The error gives the line number only. toml_edit's own message quotes the line, and in
/// config.toml that line can be the proxy URL with its password (rule 2).
pub fn parse_toml(path: &Path, text: &str) -> anyhow::Result<toml_edit::DocumentMut> {
    text.parse().map_err(|e: toml_edit::TomlError| {
        let before = e.span().map_or(0, |span| span.start.min(text.len()));
        let line = 1 + text.as_bytes()[..before]
            .iter()
            .filter(|b| **b == b'\n')
            .count();
        anyhow!(
            "{} is not valid TOML (line {line}): fix that line by hand",
            path.display()
        )
    })
}

/// Writes a private temporary file beside `path` and renames it over, so a crash or a reader
/// mid-write never finds half a file, and a looser file that was already there never holds the
/// contents. The mode is tightened before the write in case an old temporary file was left behind.
fn write_private(path: &Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&tmp)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.set_len(0)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)
}

/// Changes config.toml in place, so keys this call does not set (such as `[fast_lane]` overrides)
/// survive. Only a missing file starts from an empty document: one that cannot be read or parsed
/// is an error and is left as it is. The file is private because it can hold a proxy password.
fn edit_config(
    home: &Home,
    change: impl FnOnce(&mut toml_edit::DocumentMut),
) -> anyhow::Result<()> {
    std::fs::create_dir_all(home.config_dir())?;
    let path = home.config_file();
    let mut doc = match std::fs::read_to_string(&path) {
        Ok(text) => parse_toml(&path, &text)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
        Err(e) => return Err(e).with_context(|| format!("could not read {}", path.display())),
    };
    change(&mut doc);
    write_private(&path, &doc.to_string())?;
    Ok(())
}

/// Where the daemon finds `claude`: launchd gives it no shell profile, so it cannot use PATH.
pub fn set_claude_path(home: &Home, path: &Path) -> anyhow::Result<()> {
    let path = path
        .to_str()
        .with_context(|| format!("{} is not valid UTF-8", path.display()))?;
    set_fast_lane(home, "claude_path", path)
}

fn set_fast_lane(home: &Home, key: &str, value: &str) -> anyhow::Result<()> {
    edit_config(home, |doc| {
        if doc.get("fast_lane").is_none() {
            doc["fast_lane"] = toml_edit::table();
        }
        doc["fast_lane"][key] = toml_edit::value(value);
    })
}

/// The proxy the daemon's engine uses: launchd gives it no shell profile, so none of the shell's.
pub fn set_proxy(home: &Home, url: &str) -> anyhow::Result<()> {
    set_fast_lane(home, "proxy", url)
}

/// The `host:port` of a proxy URL, the only part that is shown: the rest can carry a password (rule 2).
pub fn proxy_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    // The login is cut at the last `@` before anything else, so a password holding `/` cannot show.
    let host = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    host.split_once(['/', '?', '#'])
        .map_or(host, |(host, _)| host)
}

/// The first file called `name` in the folders of `path_var` (the value of PATH).
pub fn find_on_path(name: &str, path_var: &std::ffi::OsStr) -> Option<PathBuf> {
    std::env::split_paths(path_var)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

pub fn save(home: &Home, config: &Config, key: &str) -> anyhow::Result<()> {
    edit_config(home, |doc| {
        doc["server_url"] = toml_edit::value(config.server_url.trim_end_matches('/'));
    })?;
    write_private(&home.credentials_file(), key)?;
    Ok(())
}

pub fn load(home: &Home) -> anyhow::Result<(Config, String)> {
    let server_url = server_url(home)?;
    let key = std::fs::read_to_string(home.credentials_file())
        .context("missing credentials: run `harness setup`")?;
    Ok((Config { server_url }, key.trim().to_string()))
}

/// The server and key `harness setup` works with. Without `--server` it repeats an earlier
/// setup from what that one saved; a key given now replaces the saved one.
/// No key in the answer means none is saved either, and the person is asked for it.
pub fn setup_target(
    home: &Home,
    server: Option<String>,
    key: Option<String>,
) -> anyhow::Result<(String, Option<String>)> {
    match (server, key) {
        (Some(server), key) => Ok((server, key)),
        (None, _) if !home.config_file().exists() => {
            bail!("the first setup needs the server: harness setup --server <URL>")
        }
        (None, key) => {
            let saved = std::fs::read_to_string(home.credentials_file()).ok();
            let saved = saved.map(|saved| saved.trim().to_string());
            Ok((server_url(home)?, key.or(saved.filter(|k| !k.is_empty()))))
        }
    }
}

/// The server's address from the config file, checked.
pub fn server_url(home: &Home) -> anyhow::Result<String> {
    let text = std::fs::read_to_string(home.config_file())
        .context("harness is not set up: run `harness setup`")?;
    let doc = parse_toml(&home.config_file(), &text)?;
    let Some(url) = doc.get("server_url").and_then(|v| v.as_str()) else {
        bail!("{} has no server_url", home.config_file().display());
    };
    crate::client::check_server_url(url)
        .map_err(|e| anyhow!("{}: {e}", home.config_file().display()))?;
    Ok(url.to_string())
}

/// Fast-lane settings. Every key is optional under `[fast_lane]` in config.toml; these are the defaults.
#[derive(Debug, Clone, PartialEq)]
pub struct FastLane {
    pub claude_path: PathBuf,
    /// The proxy the engine reaches Claude through. launchd gives the daemon none of the shell's.
    pub proxy: Option<String>,
    pub model: String,
    pub max_turns: u32,
    pub daily_cap: u32,
    pub debounce_secs: i64,
    pub min_prompts: usize,
    /// Failed runs a session gets before its queue item is dropped.
    pub max_attempts: u32,
    pub condenser: CondenserConfig,
}

impl Default for FastLane {
    fn default() -> Self {
        FastLane {
            claude_path: "claude".into(),
            proxy: None,
            model: "sonnet".into(),
            max_turns: 30,
            daily_cap: 20,
            debounce_secs: 600,
            min_prompts: 3,
            max_attempts: 8,
            // Arm A4, picked by the condenser ablation (02 spec, decision 24).
            condenser: CondenserConfig {
                queue: true,
                thinking: Keep::Full,
                ok_output: Keep::Chars(500),
            },
        }
    }
}

/// A missing file or table gives the defaults. A value of the wrong type is an error naming the key.
pub fn load_fast_lane(home: &Home) -> anyhow::Result<FastLane> {
    let mut lane = FastLane::default();
    let Ok(text) = std::fs::read_to_string(home.config_file()) else {
        return Ok(lane);
    };
    let doc = parse_toml(&home.config_file(), &text)?;
    let Some(table) = doc.get("fast_lane") else {
        return Ok(lane);
    };
    let int = |key: &str| -> anyhow::Result<Option<i64>> {
        match table.get(key) {
            None => Ok(None),
            Some(v) => v
                .as_integer()
                .map(Some)
                .with_context(|| format!("fast_lane.{key} must be a whole number")),
        }
    };
    let text_of = |key: &str| -> anyhow::Result<Option<String>> {
        match table.get(key) {
            None => Ok(None),
            Some(v) => v
                .as_str()
                .map(|s| Some(s.to_string()))
                .with_context(|| format!("fast_lane.{key} must be a string")),
        }
    };
    if let Some(p) = text_of("claude_path")? {
        lane.claude_path = p.into();
    }
    lane.proxy = text_of("proxy")?;
    if let Some(m) = text_of("model")? {
        lane.model = m;
    }
    if let Some(n) = int("max_turns")? {
        lane.max_turns = n
            .try_into()
            .context("fast_lane.max_turns is out of range")?;
    }
    if let Some(n) = int("daily_cap")? {
        lane.daily_cap = n
            .try_into()
            .context("fast_lane.daily_cap is out of range")?;
    }
    if let Some(n) = int("debounce_secs")? {
        lane.debounce_secs = n;
    }
    if let Some(n) = int("min_prompts")? {
        lane.min_prompts = n
            .try_into()
            .context("fast_lane.min_prompts is out of range")?;
    }
    if let Some(n) = int("max_attempts")? {
        lane.max_attempts = n
            .try_into()
            .context("fast_lane.max_attempts is out of range")?;
    }
    let keep = |key: &str| -> anyhow::Result<Option<Keep>> {
        let Some(v) = table.get(key) else {
            return Ok(None);
        };
        let text = match (v.as_str(), v.as_integer()) {
            (Some(s), _) => s.to_string(),
            (None, Some(n)) => n.to_string(),
            _ => bail!("fast_lane.{key} must be off, full or a number of characters"),
        };
        text.parse()
            .map(Some)
            .map_err(|e: String| anyhow!("fast_lane.{key}: {e}"))
    };
    if let Some(v) = table.get("queue") {
        lane.condenser.queue = v
            .as_bool()
            .context("fast_lane.queue must be true or false")?;
    }
    if let Some(k) = keep("thinking")? {
        lane.condenser.thinking = k;
    }
    if let Some(k) = keep("ok_output")? {
        lane.condenser.ok_output = k;
    }
    Ok(lane)
}

/// `[slow_lane]` in config.toml.
#[derive(Debug, PartialEq, Eq)]
pub struct SlowLane {
    /// The checkouts whose origin this laptop may open pull requests on.
    pub repos: Vec<PathBuf>,
    /// The local hour after which the daemon may start the day's nightly run.
    pub hour: u32,
}

/// A missing file, table or key means no repos, so the nightly run does nothing, and hour 2.
pub fn load_slow_lane(home: &Home) -> anyhow::Result<SlowLane> {
    let mut lane = SlowLane {
        repos: Vec::new(),
        hour: 2,
    };
    let Ok(text) = std::fs::read_to_string(home.config_file()) else {
        return Ok(lane);
    };
    let doc = parse_toml(&home.config_file(), &text)?;
    let Some(table) = doc.get("slow_lane") else {
        return Ok(lane);
    };
    if let Some(repos) = table.get("repos") {
        lane.repos = repos
            .as_array()
            .and_then(|list| list.iter().map(|v| v.as_str().map(PathBuf::from)).collect())
            .context("slow_lane.repos must be a list of paths")?;
    }
    if let Some(hour) = table.get("hour") {
        lane.hour = hour
            .as_integer()
            .and_then(|hour| u32::try_from(hour).ok())
            .filter(|hour| *hour < 24)
            .context("slow_lane.hour must be a whole number from 0 to 23")?;
    }
    Ok(lane)
}

/// Walks up from `start` to the nearest `.harness/config.toml`. Worktrees contain the committed file.
/// A nearest file that exists but is unreadable or malformed is an error, never a silent fall-through to a parent project.
pub fn find_project(start: &Path) -> anyhow::Result<Option<String>> {
    for dir in start.ancestors() {
        let path = dir.join(".harness/config.toml");
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                continue;
            }
            Err(e) => bail!("{} is unreadable: {e}", path.display()),
        };
        return harness_core::frontmatter::parse_project_config(&text)
            .map(Some)
            .map_err(|e| anyhow::anyhow!("{} is invalid: {e}", path.display()));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn save_then_load_and_credentials_are_private() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        save(
            &home,
            &Config {
                server_url: "https://h.example".into(),
            },
            "hk_test",
        )
        .unwrap();
        let (cfg, key) = load(&home).unwrap();
        assert_eq!(
            (cfg.server_url.as_str(), key.as_str()),
            ("https://h.example", "hk_test")
        );
        let mode = std::fs::metadata(home.credentials_file())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn the_slow_lane_defaults_to_no_repos_at_two_and_refuses_odd_values() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        let none = || SlowLane {
            repos: vec![],
            hour: 2,
        };
        assert_eq!(load_slow_lane(&home).unwrap(), none());
        let (_dir, home) = home_with_config("[fast_lane]\ndaily_cap = 5\n");
        assert_eq!(load_slow_lane(&home).unwrap(), none());
        let (_dir, home) = home_with_config("[slow_lane]\nhour = 0\n");
        assert_eq!(
            load_slow_lane(&home).unwrap(),
            SlowLane { hour: 0, ..none() }
        );
        let (_dir, home) = home_with_config(
            "[slow_lane]\nrepos = [\"/Users/dana/code/acme-shop\", \"/Users/dana/code/acme-docs\"]\nhour = 23\n",
        );
        assert_eq!(
            load_slow_lane(&home).unwrap(),
            SlowLane {
                repos: vec![
                    PathBuf::from("/Users/dana/code/acme-shop"),
                    PathBuf::from("/Users/dana/code/acme-docs")
                ],
                hour: 23
            }
        );
        for (bad, why) in [
            (
                "repos = \"/Users/dana/code/acme-shop\"",
                "slow_lane.repos must be a list of paths",
            ),
            ("repos = [1]", "slow_lane.repos must be a list of paths"),
            (
                "hour = 24",
                "slow_lane.hour must be a whole number from 0 to 23",
            ),
            (
                "hour = -1",
                "slow_lane.hour must be a whole number from 0 to 23",
            ),
            (
                "hour = \"2\"",
                "slow_lane.hour must be a whole number from 0 to 23",
            ),
        ] {
            let (_dir, home) = home_with_config(&format!("[slow_lane]\n{bad}\n"));
            assert_eq!(load_slow_lane(&home).unwrap_err().to_string(), why);
        }
    }

    fn home_with_config(text: &str) -> (tempfile::TempDir, Home) {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        std::fs::create_dir_all(home.config_dir()).unwrap();
        std::fs::write(home.config_file(), text).unwrap();
        (dir, home)
    }

    #[test]
    fn setup_without_a_server_repeats_the_saved_one() {
        let (_dir, home) = home_with_config("server_url = \"https://h.example\"\n");
        let target = |server: Option<&str>, key: Option<&str>| {
            setup_target(&home, server.map(String::from), key.map(String::from))
                .map_err(|e| format!("{e:#}"))
        };
        let saved = ("https://h.example".to_string(), Some("hk_new".to_string()));
        // The credentials file is missing: a key given now is enough.
        assert_eq!(target(None, Some("hk_new")), Ok(saved));
        // With neither, the person is asked for the key.
        assert_eq!(
            target(None, None),
            Ok(("https://h.example".to_string(), None))
        );
        // An empty credentials file is no key.
        std::fs::write(home.credentials_file(), "\n").unwrap();
        assert_eq!(
            target(None, None),
            Ok(("https://h.example".to_string(), None))
        );
        std::fs::write(home.credentials_file(), "hk_saved\n").unwrap();
        assert_eq!(
            target(None, None),
            Ok((
                "https://h.example".to_string(),
                Some("hk_saved".to_string())
            ))
        );
        assert_eq!(
            target(Some("https://other.example"), None),
            Ok(("https://other.example".to_string(), None))
        );

        let empty = tempfile::tempdir().unwrap();
        let fresh = Home {
            root: empty.path().to_path_buf(),
        };
        assert_eq!(
            setup_target(&fresh, None, Some("hk_new".into()))
                .unwrap_err()
                .to_string(),
            "the first setup needs the server: harness setup --server <URL>"
        );
    }

    #[test]
    fn defaults_when_the_file_or_table_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        assert_eq!(load_fast_lane(&home).unwrap(), FastLane::default());
        let (_dir, home) = home_with_config("server_url = \"https://h.example\"\n");
        let lane = load_fast_lane(&home).unwrap();
        assert_eq!(
            (lane.debounce_secs, lane.daily_cap, lane.model.as_str()),
            (600, 20, "sonnet")
        );
    }

    #[test]
    fn overrides_are_read() {
        let (_dir, home) =
            home_with_config("[fast_lane]\ndaily_cap = 5\nmodel = \"haiku\"\nmax_attempts = 3\n");
        assert_eq!(
            load_fast_lane(&home).unwrap(),
            FastLane {
                daily_cap: 5,
                model: "haiku".into(),
                max_attempts: 3,
                ..FastLane::default()
            }
        );
    }

    #[test]
    fn condenser_keys_are_read() {
        let (_dir, home) =
            home_with_config("[fast_lane]\nqueue = true\nthinking = \"full\"\nok_output = 500\n");
        assert_eq!(
            load_fast_lane(&home).unwrap().condenser,
            CondenserConfig {
                queue: true,
                thinking: Keep::Full,
                ok_output: Keep::Chars(500),
            }
        );
        let (_dir, home) = home_with_config("[fast_lane]\nok_output = \"300\"\n");
        assert_eq!(
            load_fast_lane(&home).unwrap().condenser,
            CondenserConfig {
                ok_output: Keep::Chars(300),
                ..FastLane::default().condenser
            }
        );
        let (_dir, home) = home_with_config("[fast_lane]\nthinking = \"lots\"\n");
        assert_eq!(
            load_fast_lane(&home).unwrap_err().to_string(),
            "fast_lane.thinking: expected off, full or a number of characters; got \"lots\""
        );
        let (_dir, home) = home_with_config("[fast_lane]\nqueue = \"yes\"\n");
        assert_eq!(
            load_fast_lane(&home).unwrap_err().to_string(),
            "fast_lane.queue must be true or false"
        );
    }

    #[test]
    fn a_wrong_type_names_the_key() {
        let (_dir, home) = home_with_config("[fast_lane]\ndaily_cap = \"lots\"\n");
        let err = load_fast_lane(&home).unwrap_err().to_string();
        assert_eq!(err, "fast_lane.daily_cap must be a whole number");
        let (_dir, home) = home_with_config("[fast_lane]\nmax_turns = -1\n");
        let err = load_fast_lane(&home).unwrap_err().to_string();
        assert_eq!(err, "fast_lane.max_turns is out of range");
    }

    #[test]
    fn find_project_walks_up_so_worktrees_resolve() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".harness")).unwrap();
        std::fs::write(
            dir.path().join(".harness/config.toml"),
            "project = \"fight-stack\"\n",
        )
        .unwrap();
        let deep = dir.path().join(".claude/worktrees/feature-x/src");
        std::fs::create_dir_all(&deep).unwrap();
        assert_eq!(find_project(&deep).unwrap().as_deref(), Some("fight-stack"));
        assert_eq!(find_project(Path::new("/nonexistent/path")).unwrap(), None);
    }

    #[test]
    fn a_malformed_nearest_config_is_an_error_naming_the_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".harness")).unwrap();
        std::fs::write(
            dir.path().join(".harness/config.toml"),
            "project = \"parent\"\n",
        )
        .unwrap();
        let child = dir.path().join("sub");
        std::fs::create_dir_all(child.join(".harness")).unwrap();
        std::fs::write(child.join(".harness/config.toml"), "project = [oops").unwrap();
        let err = find_project(&child).unwrap_err().to_string();
        assert!(
            err.starts_with(&format!(
                "{} is invalid: bad .harness/config.toml",
                child.join(".harness/config.toml").display()
            )),
            "{err}"
        );
    }

    #[test]
    fn save_keeps_other_keys() {
        let (_dir, home) = home_with_config(
            "server_url = \"https://old.example\"\n\n[fast_lane]\ndaily_cap = 5\n",
        );
        let cfg = Config {
            server_url: "https://new.example/".into(),
        };
        save(&home, &cfg, "hk_test").unwrap();
        set_claude_path(&home, Path::new("/opt/bin/claude")).unwrap();
        save(&home, &cfg, "hk_test").unwrap();
        assert_eq!(load(&home).unwrap().0.server_url, "https://new.example");
        assert_eq!(
            load_fast_lane(&home).unwrap(),
            FastLane {
                daily_cap: 5,
                claude_path: "/opt/bin/claude".into(),
                ..FastLane::default()
            }
        );

        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        set_claude_path(&home, Path::new("/opt/bin/claude")).unwrap();
        assert_eq!(
            std::fs::read_to_string(home.config_file()).unwrap(),
            "[fast_lane]\nclaude_path = \"/opt/bin/claude\"\n"
        );
    }

    const BROKEN: &str = "server_url = \"https://old.example\"\n[fast_lane]\ndaily_cap = 5\nproxy = \"http://alice:s3cret@proxy.example:8080\nmodel = \"haiku\"\n";

    #[test]
    fn a_config_that_does_not_parse_is_an_error_and_is_never_overwritten() {
        let (_dir, home) = home_with_config(BROKEN);
        let cfg = Config {
            server_url: "https://new.example".into(),
        };
        let wanted = format!(
            "{} is not valid TOML (line 4): fix that line by hand",
            home.config_file().display()
        );
        for err in [
            save(&home, &cfg, "hk_test").unwrap_err(),
            set_proxy(&home, "http://127.0.0.1:7890").unwrap_err(),
            set_claude_path(&home, Path::new("/opt/bin/claude")).unwrap_err(),
        ] {
            assert_eq!(format!("{err:#}"), wanted);
        }
        assert_eq!(std::fs::read_to_string(home.config_file()).unwrap(), BROKEN);
        assert!(
            !home.credentials_file().exists(),
            "save stopped before the key"
        );
    }

    #[test]
    fn a_parse_error_gives_the_line_number_and_never_the_line() {
        let (_dir, home) = home_with_config(BROKEN);
        let wanted = format!(
            "{} is not valid TOML (line 4): fix that line by hand",
            home.config_file().display()
        );
        std::fs::write(home.credentials_file(), "hk_test").unwrap();
        for err in [
            load_fast_lane(&home).unwrap_err(),
            load(&home).map(|_| ()).unwrap_err(),
        ] {
            // `{:#}` and `{:?}` are what the daemon log and a failed command print.
            assert_eq!(format!("{err:#}"), wanted);
            assert!(!format!("{err:?}").contains("s3cret"), "{err:?}");
        }
    }

    #[test]
    fn config_toml_is_private_because_it_can_hold_a_proxy_password() {
        let mode = |home: &Home| {
            std::fs::metadata(home.config_file())
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        };
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        set_proxy(&home, "http://alice:s3cret@proxy.example:8080").unwrap();
        assert_eq!(mode(&home), 0o600, "a new file");

        let (_dir, home) = home_with_config("server_url = \"https://old.example\"\n");
        std::fs::set_permissions(home.config_file(), std::fs::Permissions::from_mode(0o644))
            .unwrap();
        set_proxy(&home, "http://alice:s3cret@proxy.example:8080").unwrap();
        assert_eq!(mode(&home), 0o600, "a loose file that was already there");
        assert_eq!(
            std::fs::read_to_string(home.config_file()).unwrap(),
            "server_url = \"https://old.example\"\n\n[fast_lane]\nproxy = \"http://alice:s3cret@proxy.example:8080\"\n"
        );
    }

    #[test]
    fn set_proxy_round_trips_and_keeps_other_keys() {
        let (_dir, home) = home_with_config("[fast_lane]\ndaily_cap = 5\n");
        assert_eq!(load_fast_lane(&home).unwrap().proxy, None);
        set_proxy(&home, "http://127.0.0.1:7890").unwrap();
        set_proxy(&home, "http://proxy.example:8080").unwrap();
        assert_eq!(
            load_fast_lane(&home).unwrap(),
            FastLane {
                daily_cap: 5,
                proxy: Some("http://proxy.example:8080".into()),
                ..FastLane::default()
            }
        );
        assert_eq!(
            std::fs::read_to_string(home.config_file()).unwrap(),
            "[fast_lane]\ndaily_cap = 5\nproxy = \"http://proxy.example:8080\"\n"
        );
        let (_dir, home) = home_with_config("[fast_lane]\nproxy = 7\n");
        assert_eq!(
            load_fast_lane(&home).unwrap_err().to_string(),
            "fast_lane.proxy must be a string"
        );
    }

    #[test]
    fn proxy_host_shows_the_host_and_port_and_never_the_login() {
        for (url, shown) in [
            ("http://127.0.0.1:7890", "127.0.0.1:7890"),
            (
                "http://alice:s3cret@proxy.example:8080/",
                "proxy.example:8080",
            ),
            (
                "socks5h://alice:p@ss/word@proxy.example:1080",
                "proxy.example:1080",
            ),
            ("proxy.example:3128", "proxy.example:3128"),
            ("alice:s3cret@proxy.example:3128", "proxy.example:3128"),
            ("alice:p@ss/word@proxy.example:3128/x", "proxy.example:3128"),
            ("https://proxy.example:8443/path?x=1", "proxy.example:8443"),
        ] {
            assert_eq!(proxy_host(url), shown, "{shown}");
        }
    }

    #[test]
    fn find_on_path_takes_the_first_folder_that_has_the_file() {
        let (empty, first, second) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        std::fs::create_dir(empty.path().join("claude")).unwrap();
        std::fs::write(first.path().join("claude"), "").unwrap();
        std::fs::write(second.path().join("claude"), "").unwrap();
        let path_var = std::env::join_paths([empty.path(), first.path(), second.path()]).unwrap();
        assert_eq!(
            find_on_path("claude", &path_var),
            Some(first.path().join("claude"))
        );
        assert_eq!(find_on_path("codex", &path_var), None);
        assert_eq!(find_on_path("claude", std::ffi::OsStr::new("")), None);
    }

    #[test]
    fn save_tightens_a_loose_credentials_file() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        std::fs::create_dir_all(home.config_dir()).unwrap();
        std::fs::write(home.credentials_file(), "old-longer-key-value").unwrap();
        std::fs::set_permissions(
            home.credentials_file(),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let cfg = Config {
            server_url: "https://h.example".into(),
        };
        save(&home, &cfg, "hk_new").unwrap();
        let meta = std::fs::metadata(home.credentials_file()).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(
            std::fs::read_to_string(home.credentials_file()).unwrap(),
            "hk_new"
        );
    }

    #[test]
    fn save_replaces_a_file_whole_so_an_open_reader_never_sees_half_of_it() {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        std::fs::create_dir_all(home.config_dir()).unwrap();
        std::fs::write(home.credentials_file(), "hk_old").unwrap();
        let mut reader = std::fs::File::open(home.credentials_file()).unwrap();
        let cfg = Config {
            server_url: "https://h.example".into(),
        };
        save(&home, &cfg, "hk_new").unwrap();
        let mut seen = String::new();
        reader.read_to_string(&mut seen).unwrap();
        assert_eq!(seen, "hk_old");
        assert_eq!(
            std::fs::read_to_string(home.credentials_file()).unwrap(),
            "hk_new"
        );
        let mut left: Vec<_> = std::fs::read_dir(home.config_dir())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, ["config.toml", "credentials"]);
    }

    #[test]
    fn load_refuses_a_plain_http_server_that_is_not_this_machine() {
        let (_dir, home) = home_with_config("server_url = \"http://h.example\"\n");
        std::fs::write(home.credentials_file(), "hk_x").unwrap();
        let err = load(&home).err().expect("refused").to_string();
        assert!(
            err.ends_with(
                "server_url must start with https:// (plain http works only for localhost, 127.0.0.1 and ::1)"
            ),
            "{err}"
        );
        let (_dir, home) = home_with_config("server_url = \"http://127.0.0.1:8080\"\n");
        std::fs::write(home.credentials_file(), "hk_x").unwrap();
        assert_eq!(load(&home).unwrap().0.server_url, "http://127.0.0.1:8080");
    }
}

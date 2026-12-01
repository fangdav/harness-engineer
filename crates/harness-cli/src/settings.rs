#![allow(dead_code)] // setup, doctor and import (next commits) use the rest

use anyhow::{Context, bail};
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

pub fn save(home: &Home, config: &Config, key: &str) -> anyhow::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    std::fs::create_dir_all(home.config_dir())?;
    let mut doc = toml_edit::DocumentMut::new();
    doc["server_url"] = toml_edit::value(config.server_url.trim_end_matches('/'));
    std::fs::write(home.config_file(), doc.to_string())?;
    // Created at 0600 so the key is never briefly world-readable; set_permissions covers a pre-existing file.
    let cred = home.credentials_file();
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&cred)?;
    file.write_all(key.as_bytes())?;
    std::fs::set_permissions(&cred, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

pub fn load(home: &Home) -> anyhow::Result<(Config, String)> {
    let text = std::fs::read_to_string(home.config_file())
        .context("harness is not set up: run `harness setup`")?;
    let doc: toml_edit::DocumentMut = text.parse()?;
    let Some(url) = doc.get("server_url").and_then(|v| v.as_str()) else {
        bail!("{} has no server_url", home.config_file().display());
    };
    let key = std::fs::read_to_string(home.credentials_file())
        .context("missing credentials: run `harness setup`")?;
    Ok((
        Config {
            server_url: url.to_string(),
        },
        key.trim().to_string(),
    ))
}

/// Walks up from `start` to the nearest `.harness/config.toml`. Worktrees contain the committed file.
pub fn find_project(start: &Path) -> Option<String> {
    start.ancestors().find_map(|dir| {
        let text = std::fs::read_to_string(dir.join(".harness/config.toml")).ok()?;
        harness_core::frontmatter::parse_project_config(&text).ok()
    })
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
        assert_eq!(find_project(&deep).as_deref(), Some("fight-stack"));
        assert_eq!(find_project(Path::new("/nonexistent/path")), None);
    }
}

use crate::{
    client::Client,
    settings::{self, Home},
};
use anyhow::bail;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub async fn init(home: &Home, repo: &Path, slug: &str) -> anyhow::Result<PathBuf> {
    let (cfg, key) = settings::load(home)?;
    let me = Client::new(&cfg.server_url, &key, Duration::from_secs(10))
        .me()
        .await?;
    if !me.projects.iter().any(|p| p == slug) {
        bail!(
            "you ({}) are not a member of {slug}; ask an admin to run `harness-server admin add-member {slug} {}`",
            me.handle,
            me.handle
        );
    }
    let dir = repo.join(".harness");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("config.toml");
    std::fs::write(&path, format!("project = \"{slug}\"\n"))?;
    Ok(path)
}

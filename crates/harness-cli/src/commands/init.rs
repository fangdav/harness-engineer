use crate::{
    client::Client,
    settings::{self, Home},
};
use anyhow::{Context, bail};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub async fn init(home: &Home, repo: &Path, slug: &str) -> anyhow::Result<PathBuf> {
    let (cfg, key) = settings::load(home)?;
    let me = Client::new(&cfg.server_url, &key, Duration::from_secs(10))?
        .me()
        .await?;
    if !me.projects.iter().any(|p| p == slug) {
        bail!(
            "you ({}) are not a member of {slug}; ask an admin to run `harness-server admin add-member {slug} {}`",
            me.handle,
            me.handle
        );
    }
    write_project(repo, slug)
}

fn write_project(repo: &Path, slug: &str) -> anyhow::Result<PathBuf> {
    let dir = repo.join(".harness");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("config.toml");
    let mut doc = match std::fs::read_to_string(&path) {
        Ok(text) => settings::parse_toml(&path, &text)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
        Err(e) => return Err(e).with_context(|| format!("could not read {}", path.display())),
    };
    match doc.get_mut("project").and_then(|item| item.as_value_mut()) {
        // Assigning a whole new item would drop the comment that follows the old value.
        Some(value) => {
            let decor = value.decor().clone();
            *value = slug.into();
            *value.decor_mut() = decor;
        }
        None => doc["project"] = toml_edit::value(slug),
    }
    std::fs::write(&path, doc.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rewritten(before: Option<&str>, slug: &str) -> String {
        let repo = tempfile::tempdir().unwrap();
        if let Some(text) = before {
            std::fs::create_dir_all(repo.path().join(".harness")).unwrap();
            std::fs::write(repo.path().join(".harness/config.toml"), text).unwrap();
        }
        let path = write_project(repo.path(), slug).unwrap();
        assert_eq!(path, repo.path().join(".harness/config.toml"));
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn a_new_file_holds_only_the_project() {
        assert_eq!(rewritten(None, "acme-shop"), "project = \"acme-shop\"\n");
    }

    #[test]
    fn only_the_project_key_changes() {
        assert_eq!(
            rewritten(Some("project = \"old-shop\"\n"), "acme-shop"),
            "project = \"acme-shop\"\n"
        );
        assert_eq!(
            rewritten(
                Some("project = \"old-shop\"\n\n[slow_lane]\nauto_merge = [\"skill_add\"]\n"),
                "acme-shop"
            ),
            "project = \"acme-shop\"\n\n[slow_lane]\nauto_merge = [\"skill_add\"]\n"
        );
        assert_eq!(
            rewritten(
                Some(
                    "# which team memory this repo uses\nproject = \"old-shop\" # set by harness init\n\n# merged without a person\n[slow_lane]\nauto_merge = []  # none yet\n"
                ),
                "acme-shop"
            ),
            "# which team memory this repo uses\nproject = \"acme-shop\" # set by harness init\n\n# merged without a person\n[slow_lane]\nauto_merge = []  # none yet\n"
        );
    }

    #[test]
    fn a_file_without_a_project_gains_one_and_keeps_the_rest() {
        assert_eq!(
            rewritten(
                Some("[slow_lane]\nauto_merge = [\"skill_add\"]\n"),
                "acme-shop"
            ),
            "project = \"acme-shop\"\n[slow_lane]\nauto_merge = [\"skill_add\"]\n"
        );
    }

    #[test]
    fn a_file_that_is_not_toml_is_left_alone() {
        let repo = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(repo.path().join(".harness")).unwrap();
        let path = repo.path().join(".harness/config.toml");
        std::fs::write(&path, "project = [oops").unwrap();
        let err = write_project(repo.path(), "acme-shop").unwrap_err();
        assert!(err.to_string().contains("is not valid TOML (line 1)"));
        assert_eq!(std::fs::read_to_string(path).unwrap(), "project = [oops");
    }
}

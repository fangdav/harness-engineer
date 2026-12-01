use crate::{
    client::Client,
    settings::{self, Home},
};
use harness_core::agent_config::{has_codex_mcp_server, parse_json_config};
use std::{os::unix::fs::PermissionsExt, path::Path, time::Duration};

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

/// Setup writes an absolute binary path, so match any command ending in `hook session-start`.
fn has_hook(path: &Path) -> bool {
    let Some(doc) = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| parse_json_config(&t).ok())
    else {
        return false;
    };
    doc["hooks"]["SessionStart"]
        .as_array()
        .is_some_and(|groups| {
            groups.iter().any(|g| {
                g["hooks"].as_array().is_some_and(|hs| {
                    hs.iter().any(|h| {
                        h["command"]
                            .as_str()
                            .is_some_and(|c| c.ends_with("hook session-start"))
                    })
                })
            })
        })
}

pub async fn doctor(home: &Home, cwd: &Path, claude_has_server: bool) -> Vec<Check> {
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
    out.push(check(
        "claude mcp",
        claude_has_server,
        if claude_has_server {
            "harness registered"
        } else {
            "not registered: run `harness setup`"
        },
    ));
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
        Some(p) => out.push(check(
            "project",
            projects.contains(&p),
            format!("{} → {p}", cwd.display()),
        )),
        None => out.push(check(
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

    #[tokio::test]
    async fn doctor_fails_cleanly_when_nothing_is_set_up() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        let checks = doctor(&home, dir.path(), false).await;
        assert!(checks.iter().any(|c| c.name == "credentials" && !c.ok));
        assert!(checks.iter().any(|c| c.name == "claude mcp" && !c.ok));
        assert!(
            checks.iter().all(|c| !c.detail.contains("hk_")),
            "never prints the key"
        );
    }
}

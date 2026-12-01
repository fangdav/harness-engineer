use crate::{
    client::Client,
    settings::{self, Home},
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Returns the JSON line to print, or None for silence. Never errors: a hook must not break a session.
pub async fn session_start(
    home: &Home,
    stdin: &str,
    engine: bool,
    fallback_cwd: &Path,
) -> Option<String> {
    if engine {
        return None;
    }
    let input: Value = serde_json::from_str(stdin).unwrap_or(Value::Null);
    let cwd = input
        .get("cwd")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .unwrap_or_else(|| fallback_cwd.to_path_buf());
    let project = settings::find_project(&cwd)?;
    let note = match settings::load(home) {
        Err(_) => "harness: not set up on this machine (run `harness setup`)".to_string(),
        Ok((cfg, key)) => {
            let client = Client::new(&cfg.server_url, &key, Duration::from_secs(3));
            match tokio::time::timeout(Duration::from_secs(3), client.wakeup(&project)).await {
                Ok(Ok(text)) => text,
                _ => "harness: team memory unreachable".to_string(),
            }
        }
    };
    Some(
        json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": note}})
            .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Config, save};
    use axum::{Json, Router, routing::get};

    fn repo_with_project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".harness")).unwrap();
        std::fs::write(
            dir.path().join(".harness/config.toml"),
            "project = \"fight-stack\"\n",
        )
        .unwrap();
        dir
    }

    fn stdin_for(cwd: &std::path::Path) -> String {
        serde_json::json!({"hook_event_name": "SessionStart", "source": "startup", "cwd": cwd})
            .to_string()
    }

    #[tokio::test]
    async fn hook_tolerates_junk_input() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home {
            root: tmp.path().to_path_buf(),
        };
        let no_project = tempfile::tempdir().unwrap();
        assert_eq!(
            session_start(&home, "not json at all", false, no_project.path()).await,
            None
        );
        assert_eq!(
            session_start(
                &home,
                r#"{"cwd": "/nonexistent/path"}"#,
                false,
                no_project.path()
            )
            .await,
            None
        );
        assert_eq!(
            session_start(&home, "", false, no_project.path()).await,
            None
        );
    }

    #[tokio::test]
    async fn missing_cwd_falls_back_to_the_process_directory() {
        let repo = repo_with_project();
        let tmp = tempfile::tempdir().unwrap();
        let home = Home {
            root: tmp.path().to_path_buf(),
        };
        let out = session_start(&home, "{}", false, repo.path())
            .await
            .unwrap();
        assert!(out.contains("run `harness setup`"));
    }

    #[tokio::test]
    async fn engine_runs_are_silent() {
        let repo = repo_with_project();
        let tmp = tempfile::tempdir().unwrap();
        let home = Home {
            root: tmp.path().to_path_buf(),
        };
        assert_eq!(
            session_start(&home, &stdin_for(repo.path()), true, repo.path()).await,
            None
        );
    }

    #[tokio::test]
    async fn not_set_up_and_unreachable_give_one_line_notes() {
        let repo = repo_with_project();
        let tmp = tempfile::tempdir().unwrap();
        let home = Home {
            root: tmp.path().to_path_buf(),
        };
        let out = session_start(&home, &stdin_for(repo.path()), false, repo.path())
            .await
            .unwrap();
        assert!(out.contains("run `harness setup`"));
        save(
            &home,
            &Config {
                server_url: "http://127.0.0.1:9".into(),
            },
            "hk_x",
        )
        .unwrap();
        let started = std::time::Instant::now();
        let out = session_start(&home, &stdin_for(repo.path()), false, repo.path())
            .await
            .unwrap();
        assert!(out.contains("team memory unreachable"));
        assert!(started.elapsed() < std::time::Duration::from_secs(4));
    }

    #[tokio::test]
    async fn injects_the_wakeup_text_as_additional_context() {
        let app = Router::new().route(
            "/v1/wakeup",
            get(|| async { Json(serde_json::json!({"text": "WAKE UP BLOCK"})) }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let repo = repo_with_project();
        let tmp = tempfile::tempdir().unwrap();
        let home = Home {
            root: tmp.path().to_path_buf(),
        };
        save(&home, &Config { server_url: url }, "hk_x").unwrap();
        let out: serde_json::Value = serde_json::from_str(
            &session_start(&home, &stdin_for(repo.path()), false, repo.path())
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(out["hookSpecificOutput"]["hookEventName"], "SessionStart");
        assert_eq!(
            out["hookSpecificOutput"]["additionalContext"],
            "WAKE UP BLOCK"
        );
    }
}

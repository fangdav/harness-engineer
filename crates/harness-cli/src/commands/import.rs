use crate::{
    client::Client,
    settings::{self, Home},
};
use harness_core::{
    frontmatter::{ParsedMemory, parse_memory_file},
    secrets,
    types::{MemoryType, validate_body, validate_description, validate_name},
};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

#[derive(Debug, Default)]
pub struct Summary {
    pub imported: usize,
    pub skipped: usize,
    pub rejected: Vec<(String, String)>,
    pub defaulted_type: Vec<String>,
}

/// The server rejects a whole batch if one item is invalid, so every item is checked here first.
fn check(m: &ParsedMemory) -> Result<(), String> {
    validate_name(&m.name)?;
    validate_description(&m.description)?;
    validate_body(&m.body)?;
    for (field, text) in [("description", &m.description), ("body", &m.body)] {
        let f = secrets::scan(text);
        if !f.is_empty() {
            return Err(secrets::describe(&f, field));
        }
    }
    Ok(())
}

pub fn collect(dir: &Path) -> (Vec<Value>, Summary) {
    let mut summary = Summary::default();
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|e| e == "md")
                && p.file_name().is_some_and(|n| n != "MEMORY.md")
        })
        .collect();
    files.sort();
    let mut items = Vec::new();
    for path in files {
        let file = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| parse_memory_file(&t));
        match parsed.and_then(|m| check(&m).map(|_| m)) {
            Ok(m) => {
                if m.memory_type.is_none() {
                    summary.defaulted_type.push(m.name.clone());
                }
                items.push(json!({
                    "name": m.name, "description": m.description, "body": m.body,
                    "type": m.memory_type.unwrap_or(MemoryType::Project).as_str(),
                    // The server parses RFC 3339; anything else is sent as null, not a batch-breaking 422.
                    "created_at": m.modified.filter(|s| chrono::DateTime::parse_from_rfc3339(s).is_ok()),
                }));
            }
            Err(why) => summary.rejected.push((file, why)),
        }
    }
    (items, summary)
}

pub async fn import(
    home: &Home,
    dir: &Path,
    project: &str,
    dry_run: bool,
) -> anyhow::Result<Summary> {
    anyhow::ensure!(dir.is_dir(), "{} is not a directory", dir.display());
    let (items, mut summary) = collect(dir);
    if dry_run {
        summary.imported = items.len();
        return Ok(summary);
    }
    let (cfg, key) = settings::load(home)?;
    let client = Client::new(&cfg.server_url, &key, Duration::from_secs(60));
    for batch in items.chunks(100) {
        let report = client.import(project, batch).await?;
        summary.imported += report["imported"].as_array().map_or(0, Vec::len);
        summary.skipped += report["skipped"].as_array().map_or(0, Vec::len);
        for r in report["rejected"].as_array().into_iter().flatten() {
            summary.rejected.push((
                r["name"].as_str().unwrap_or("?").into(),
                r["reason"].as_str().unwrap_or("").into(),
            ));
        }
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, routing::post};

    fn write(dir: &Path, name: &str, text: &str) {
        std::fs::write(dir.join(name), text).unwrap();
    }

    #[test]
    fn import_reports_bad_files_and_continues() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        write(d, "MEMORY.md", "# index, skipped");
        write(
            d,
            "good.md",
            "---\nname: good-one\ndescription: fine\nmetadata:\n  type: feedback\n  modified: 2026-07-01T00:00:00Z\n---\nbody [[x]]\n",
        );
        write(
            d,
            "notype.md",
            "---\nname: no-type\ndescription: fine\n---\nbody\n",
        );
        write(
            d,
            "badname.md",
            "---\nname: bad name\ndescription: d\n---\nb\n",
        );
        write(
            d,
            "leak.md",
            "---\nname: leaky\ndescription: d\n---\nghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789\n",
        );
        write(d, "nofront.md", "just text");
        write(
            d,
            "olddate.md",
            "---\nname: old-date\ndescription: d\nmetadata:\n  modified: yesterday\n---\nb\n",
        );
        write(
            d,
            "badtype.md",
            "---\nname: bad-type\ndescription: d\nmetadata:\n  type: bogus\n---\nb\n",
        );
        let (items, summary) = collect(d);
        let names: Vec<_> = items.iter().map(|i| i["name"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            ["good-one", "no-type", "old-date"],
            "files are processed in sorted path order"
        );
        assert_eq!(items[0]["type"], "feedback");
        assert_eq!(items[0]["created_at"], "2026-07-01T00:00:00Z");
        assert_eq!(
            items[1]["type"], "project",
            "missing type defaults to project"
        );
        assert_eq!(
            items[2]["created_at"],
            serde_json::Value::Null,
            "non-RFC-3339 dates are dropped"
        );
        assert_eq!(summary.defaulted_type, ["no-type", "old-date"]);
        let rejected: Vec<_> = summary.rejected.iter().map(|(f, _)| f.as_str()).collect();
        assert_eq!(
            rejected,
            ["badname.md", "badtype.md", "leak.md", "nofront.md"]
        );
        assert!(
            summary
                .rejected
                .iter()
                .all(|(_, why)| !why.contains("ghp_")),
            "never echoes secrets"
        );
    }

    #[tokio::test]
    async fn a_missing_directory_is_an_error_not_an_empty_import() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home {
            root: tmp.path().to_path_buf(),
        };
        let err = import(&home, &tmp.path().join("nope"), "p", true)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not a directory"));
    }

    #[tokio::test]
    async fn only_valid_items_are_sent_and_the_server_report_is_summed() {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let sink = seen.clone();
        let app = Router::new().route(
            "/v1/import",
            post(move |Json(body): Json<Value>| {
                let sink = sink.clone();
                async move {
                    sink.lock().unwrap().push(body);
                    Json(json!({"imported": ["good-one"], "skipped": ["no-type"], "rejected": [{"name": "x", "reason": "nope"}]}))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let tmp = tempfile::tempdir().unwrap();
        let home = Home {
            root: tmp.path().to_path_buf(),
        };
        settings::save(&home, &settings::Config { server_url: url }, "hk_x").unwrap();
        let pool = tempfile::tempdir().unwrap();
        write(
            pool.path(),
            "good.md",
            "---\nname: good-one\ndescription: fine\n---\nb\n",
        );
        write(
            pool.path(),
            "badname.md",
            "---\nname: bad name\ndescription: d\n---\nb\n",
        );

        let s = import(&home, pool.path(), "fight-stack", false)
            .await
            .unwrap();
        assert_eq!((s.imported, s.skipped), (1, 1));
        assert_eq!(
            s.rejected.len(),
            2,
            "one local rejection and one from the server"
        );
        let bodies = seen.lock().unwrap();
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0]["project"], "fight-stack");
        assert_eq!(
            bodies[0]["memories"].as_array().unwrap().len(),
            1,
            "the bad name never leaves the laptop"
        );
    }
}

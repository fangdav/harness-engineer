use crate::{
    client::Client,
    settings::{self, Home},
};
use harness_core::{
    frontmatter::{ParsedMemory, parse_memory_file},
    links::extract_links,
    secrets,
    types::{MemoryType, validate_body, validate_description, validate_name},
};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

/// The server rejects an import body over 8 MiB (`http/v1.rs:28`); stay under it with headroom.
const MAX_BATCH_BYTES: usize = 7 << 20;
const MAX_BATCH_ITEMS: usize = 100;

#[derive(Debug, Default)]
pub struct Summary {
    pub imported: usize,
    pub skipped: usize,
    pub rejected: Vec<(String, String)>,
    pub defaulted_type: Vec<String>,
    pub index_files: usize,
    pub non_md_files: usize,
    pub subdirs: usize,
    /// `[[links]]` that named a file and were rewritten to that file's memory name.
    pub relinked: usize,
    /// Set when a batch failed; the counts above cover the batches before it.
    pub error: Option<String>,
}

impl Summary {
    pub fn report(&self, dry_run: bool) -> String {
        let verb = if dry_run { "would import" } else { "imported" };
        let mut out = format!(
            "{verb} {}  skipped (already existed) {}  rejected {}  type defaulted to project {}\n",
            self.imported,
            self.skipped,
            self.rejected.len(),
            self.defaulted_type.len()
        );
        out += &format!(
            "ignored: {} MEMORY.md index files (skipped by design), {} non-.md files, {} subdirectories\n",
            self.index_files, self.non_md_files, self.subdirs
        );
        for (file, why) in &self.rejected {
            out += &format!("  rejected {file}: {why}\n");
        }
        if self.relinked > 0 {
            out += &format!(
                "  {} [[links]] named a file and now name that file's memory\n",
                self.relinked
            );
        }
        if !self.defaulted_type.is_empty() {
            out += &format!(
                "  type missing, defaulted to project: {}\n",
                self.defaulted_type.join(", ")
            );
        }
        out
    }
}

/// Greedy split by item count and by serialized size, so no request outgrows the server's body limit.
fn batches(items: &[Value]) -> Vec<&[Value]> {
    let mut out = Vec::new();
    let (mut start, mut bytes) = (0, 0);
    for (i, item) in items.iter().enumerate() {
        let size = item.to_string().len() + 1;
        if i > start && (i - start == MAX_BATCH_ITEMS || bytes + size > MAX_BATCH_BYTES) {
            out.push(&items[start..i]);
            (start, bytes) = (i, 0);
        }
        bytes += size;
    }
    if start < items.len() {
        out.push(&items[start..]);
    }
    out
}

/// The server judges each item again. Checking here first lets a dry run report rejections, and
/// keeps a file that holds a secret off the wire.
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
    let mut files = Vec::new();
    for path in std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
    {
        if path.is_dir() {
            summary.subdirs += 1;
        } else if path.file_name().is_some_and(|n| n == "MEMORY.md") {
            summary.index_files += 1;
        } else if path.extension().is_some_and(|e| e == "md") {
            files.push(path);
        } else {
            summary.non_md_files += 1;
        }
    }
    files.sort();
    let mut items = Vec::new();
    // File stem → memory name, for links written as `[[file-stem]]`.
    let mut by_stem = std::collections::HashMap::new();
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
                if let Some(stem) = path.file_stem() {
                    by_stem.insert(stem.to_string_lossy().into_owned(), m.name.clone());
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
    // The server resolves a link by memory name only. A name in this folder wins over a file of
    // the same stem; a memory already on the server under that stem is not known here.
    let names: std::collections::HashSet<&String> = by_stem.values().collect();
    for item in &mut items {
        let old = item["body"].as_str().unwrap_or_default().to_string();
        let mut body = old.clone();
        let mut rewritten = 0;
        for link in extract_links(&old) {
            let stem = link.strip_suffix(".md").unwrap_or(&link);
            if let Some(name) = by_stem.get(stem).filter(|_| !names.contains(&link)) {
                body = body.replace(&format!("[[{link}]]"), &format!("[[{name}]]"));
                rewritten += 1;
            }
        }
        // A longer name repeated often can push the body past the server's limit.
        if rewritten > 0 && validate_body(&body).is_ok() {
            summary.relinked += rewritten;
            item["body"] = json!(body);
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
    let client = Client::new(&cfg.server_url, &key, Duration::from_secs(60))?;
    for batch in batches(&items) {
        let report = match client.import(project, batch).await {
            Ok(report) => report,
            Err(e) => {
                summary.error = Some(e.to_string());
                break;
            }
        };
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
        assert_eq!(
            (summary.index_files, summary.non_md_files, summary.subdirs),
            (1, 0, 0)
        );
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

    #[test]
    fn a_link_written_as_a_file_name_is_rewritten_to_that_files_memory_name() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let file = |name: &str, body: &str| {
            format!("---\nname: {name}\ndescription: d\nmetadata:\n  type: project\n---\n{body}\n")
        };
        write(d, "project_refunds.md", &file("refund-window", "14 days"));
        write(d, "checkout.md", &file("checkout", "its own name"));
        write(
            d,
            "support.md",
            &file(
                "support-script",
                "see [[project_refunds]] and [[project_refunds]], [[checkout]], [[nowhere]], [[project_refunds.md]]",
            ),
        );
        let (items, summary) = collect(d);
        let body = |name: &str| {
            let item = items.iter().find(|i| i["name"] == name).unwrap();
            item["body"].as_str().unwrap().trim().to_string()
        };
        assert_eq!(
            body("support-script"),
            "see [[refund-window]] and [[refund-window]], [[checkout]], [[nowhere]], [[refund-window]]"
        );
        assert_eq!(summary.relinked, 2);
        assert!(summary.report(true).contains("2 [[links]] named a file"));
    }

    #[test]
    fn dry_run_report_says_would_import_and_lists_defaulted_names() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        write(d, "MEMORY.md", "# index");
        write(d, "notes.txt", "x");
        std::fs::create_dir(d.join("old")).unwrap();
        write(d, "a.md", "---\nname: no-type\ndescription: d\n---\nb\n");
        let (items, mut summary) = collect(d);
        summary.imported = items.len();
        assert_eq!(
            summary.report(true),
            "would import 1  skipped (already existed) 0  rejected 0  type defaulted to project 1\n\
             ignored: 1 MEMORY.md index files (skipped by design), 1 non-.md files, 1 subdirectories\n\
             \x20 type missing, defaulted to project: no-type\n"
        );
    }

    #[test]
    fn batches_split_by_count_and_by_serialized_size() {
        let tiny: Vec<Value> = (0..250).map(|i| json!({"name": i})).collect();
        let sizes: Vec<_> = batches(&tiny).iter().map(|b| b.len()).collect();
        assert_eq!(sizes, [100, 100, 50]);

        let big = |n: usize| json!({"body": "x".repeat(n)});
        let items = vec![big(3 << 20), big(3 << 20), big(3 << 20), big(1 << 20)];
        let sizes: Vec<_> = batches(&items).iter().map(|b| b.len()).collect();
        assert_eq!(
            sizes,
            [2, 2],
            "3+3 MB fit under 7 MB, a third 3 MB item does not"
        );
        assert!(batches(&[]).is_empty());
    }

    #[tokio::test]
    async fn a_failing_batch_keeps_the_counts_from_the_ones_before() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = calls.clone();
        let app = Router::new().route(
            "/v1/import",
            post(move || {
                let n = counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async move {
                    if n == 0 {
                        (
                            axum::http::StatusCode::OK,
                            Json(json!({"imported": ["a", "b", "c"], "skipped": ["d"], "rejected": []})),
                        )
                    } else {
                        (
                            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                            Json(json!({"error": "db down"})),
                        )
                    }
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
        for i in 0..101 {
            write(
                pool.path(),
                &format!("m{i:03}.md"),
                &format!("---\nname: mem-{i:03}\ndescription: d\n---\nb\n"),
            );
        }
        let s = import(&home, pool.path(), "p", false).await.unwrap();
        assert_eq!((s.imported, s.skipped), (3, 1));
        assert_eq!(
            s.error.as_deref(),
            Some("500 Internal Server Error: db down")
        );
        assert!(
            s.report(false)
                .starts_with("imported 3  skipped (already existed) 1")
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

        let s = import(&home, pool.path(), "acme-shop", false)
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
        assert_eq!(bodies[0]["project"], "acme-shop");
        assert_eq!(
            bodies[0]["memories"].as_array().unwrap().len(),
            1,
            "the bad name never leaves the laptop"
        );
    }
}

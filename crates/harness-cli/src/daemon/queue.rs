use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

/// One session waiting for the fast lane. The file name is `<session_id>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueItem {
    pub session_id: String,
    pub transcript_path: PathBuf,
    pub cwd: PathBuf,
    pub project: String,
    pub enqueued_at: DateTime<Utc>,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub not_before: Option<DateTime<Utc>>,
}

/// The id becomes a file name, so it must not be able to leave the queue folder.
pub fn valid_session_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn path_for(dir: &Path, session_id: &str) -> PathBuf {
    dir.join(format!("{session_id}.json"))
}

/// Writes to a temp name, then renames, so a reader never sees half a file.
pub fn write(dir: &Path, item: &QueueItem) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.tmp-{}", item.session_id, std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(serde_json::to_string(item)?.as_bytes())?;
    std::fs::rename(&tmp, path_for(dir, &item.session_id))
}

/// Every readable item. Junk files are skipped: the queue must never stop the daemon.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the daemon reads the queue from Task 2")
)]
pub fn read_all(dir: &Path) -> Vec<QueueItem> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items: Vec<QueueItem> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok())
        .collect();
    items.sort_by_key(|i: &QueueItem| i.enqueued_at);
    items
}

/// Deletes the item only if the file still holds exactly `seen`. False means a newer turn re-queued it.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the pass deletes items from Task 5")
)]
pub fn remove_if_unchanged(dir: &Path, seen: &QueueItem) -> std::io::Result<bool> {
    let path = path_for(dir, &seen.session_id);
    let current: Option<QueueItem> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    if current.as_ref() != Some(seen) {
        return Ok(false);
    }
    std::fs::remove_file(path)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, at: &str) -> QueueItem {
        QueueItem {
            session_id: id.into(),
            transcript_path: format!("/tmp/{id}.jsonl").into(),
            cwd: "/tmp/acme-shop".into(),
            project: "acme-shop".into(),
            enqueued_at: at.parse().unwrap(),
            attempts: 0,
            not_before: None,
        }
    }

    #[test]
    fn write_then_read_round_trips_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let a = item("11111111-aaaa", "2026-12-02T10:00:00Z");
        write(dir.path(), &a).unwrap();
        assert_eq!(read_all(dir.path()), vec![a]);
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("11111111-aaaa.json")]);
    }

    #[test]
    fn a_missing_folder_and_junk_files_read_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_all(&dir.path().join("nope")).is_empty());
        std::fs::write(dir.path().join("x.json"), "{ not json").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "hi").unwrap();
        assert!(read_all(dir.path()).is_empty());
    }

    #[test]
    fn remove_if_unchanged_keeps_a_requeued_item() {
        let dir = tempfile::tempdir().unwrap();
        let old = item("11111111-aaaa", "2026-12-02T10:00:00Z");
        write(dir.path(), &old).unwrap();
        let newer = item("11111111-aaaa", "2026-12-02T10:05:00Z");
        write(dir.path(), &newer).unwrap();
        assert!(!remove_if_unchanged(dir.path(), &old).unwrap());
        assert_eq!(read_all(dir.path()), vec![newer.clone()]);
        assert!(remove_if_unchanged(dir.path(), &newer).unwrap());
        assert!(read_all(dir.path()).is_empty());
    }

    #[test]
    fn only_plain_ids_are_valid() {
        assert!(valid_session_id("e3000a1e-24e5-402f-8b4e-39f7cbaac9fa"));
        for bad in ["", "../x", "a/b", "a.b", &"x".repeat(65)] {
            assert!(!valid_session_id(bad), "{bad}");
        }
    }
}

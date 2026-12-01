use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    io::{ErrorKind, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::Duration,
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

fn write_tmp(dir: &Path, item: &QueueItem) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}{TMP}{}", item.session_id, std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(serde_json::to_string(item)?.as_bytes())?;
    Ok(tmp)
}

/// Writes to a temp name, then renames, so a reader never sees half a file.
pub fn write(dir: &Path, item: &QueueItem) -> std::io::Result<()> {
    let tmp = write_tmp(dir, item)?;
    std::fs::rename(&tmp, path_for(dir, &item.session_id))
}

/// Every readable item. Junk files are skipped: the queue must never stop the daemon.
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

const CLAIM: &str = ".claim-";
const TMP: &str = ".tmp-";
const STALE_TMP: Duration = Duration::from_secs(60);

/// Moves `file` to the item's name unless an item is already there: the hook wrote that one
/// later, so it wins. A hard link fails where a rename would overwrite.
fn put_back(dir: &Path, file: &Path, session_id: &str) -> std::io::Result<()> {
    match std::fs::hard_link(file, path_for(dir, session_id)) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    std::fs::remove_file(file)
}

/// Takes the item out of the hook's way by renaming it, then looks at what was taken. Some(path)
/// means the file held exactly `seen` and is now ours alone. Otherwise a newer turn re-queued the
/// session and its item is put back. Nothing here can delete or overwrite an item the hook writes
/// while we work.
fn claim(dir: &Path, seen: &QueueItem) -> std::io::Result<Option<PathBuf>> {
    let claimed = dir.join(format!(".{}{CLAIM}{}", seen.session_id, std::process::id()));
    match std::fs::rename(path_for(dir, &seen.session_id), &claimed) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    }
    let current: Option<QueueItem> = std::fs::read_to_string(&claimed)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    if current.as_ref() == Some(seen) {
        return Ok(Some(claimed));
    }
    put_back(dir, &claimed, &seen.session_id)?;
    Ok(None)
}

/// Deletes the item only if the file still holds exactly `seen`. False means a newer turn re-queued it.
pub fn remove_if_unchanged(dir: &Path, seen: &QueueItem) -> std::io::Result<bool> {
    let Some(claimed) = claim(dir, seen)? else {
        return Ok(false);
    };
    std::fs::remove_file(claimed)?;
    Ok(true)
}

/// Swaps `seen` for `new` (the same session, backed off). False means a newer turn re-queued it,
/// and that item is left as the hook wrote it.
pub fn replace_if_unchanged(
    dir: &Path,
    seen: &QueueItem,
    new: &QueueItem,
) -> std::io::Result<bool> {
    let Some(claimed) = claim(dir, seen)? else {
        return Ok(false);
    };
    // The claim is the only copy of the session until the new item is in place, so it goes last.
    // A crash in between leaves both, and `recover` then drops the claim.
    let placed = write_tmp(dir, new).and_then(|tmp| put_back(dir, &tmp, &new.session_id));
    if let Err(e) = placed {
        put_back(dir, &claimed, &seen.session_id)?;
        return Err(e);
    }
    std::fs::remove_file(claimed)?;
    Ok(true)
}

/// Run once when the daemon starts, under its lock: gives back items a killed daemon had claimed
/// and removes temp files nobody will finish.
pub fn recover(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(hidden) = name.strip_prefix('.') else {
            continue;
        };
        if let Some((session_id, _)) = hidden.split_once(CLAIM) {
            let _ = put_back(dir, &entry.path(), session_id);
        } else if hidden.contains(TMP) {
            // A hook may be between its write and its rename right now; only an old file is abandoned.
            let age = entry
                .metadata()
                .and_then(|m| m.modified())
                .map(|t| t.elapsed());
            if !matches!(age, Ok(Ok(age)) if age < STALE_TMP) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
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

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn replace_if_unchanged_swaps_our_item_and_leaves_a_requeued_one() {
        let dir = tempfile::tempdir().unwrap();
        let old = item("11111111-aaaa", "2026-12-02T10:00:00Z");
        let backed_off = QueueItem {
            attempts: 1,
            ..old.clone()
        };
        write(dir.path(), &old).unwrap();
        assert!(replace_if_unchanged(dir.path(), &old, &backed_off).unwrap());
        assert_eq!(read_all(dir.path()), vec![backed_off.clone()]);

        let newer = item("11111111-aaaa", "2026-12-02T10:05:00Z");
        write(dir.path(), &newer).unwrap();
        assert!(!replace_if_unchanged(dir.path(), &backed_off, &old).unwrap());
        assert_eq!(read_all(dir.path()), vec![newer]);
        assert_eq!(names(dir.path()), ["11111111-aaaa.json"]);

        let gone = item("22222222-bbbb", "2026-12-02T10:00:00Z");
        assert!(!replace_if_unchanged(dir.path(), &gone, &gone).unwrap());
        assert!(!remove_if_unchanged(dir.path(), &gone).unwrap());
    }

    #[test]
    fn a_new_item_that_cannot_be_put_in_place_leaves_the_session_queued() {
        let dir = tempfile::tempdir().unwrap();
        let old = item("11111111-aaaa", "2026-12-02T10:00:00Z");
        write(dir.path(), &old).unwrap();
        // The temp file can be written (`.gone/` exists) but its hard link cannot (`gone/` does not).
        std::fs::create_dir(dir.path().join(".gone")).unwrap();
        let unplaceable = QueueItem {
            session_id: "gone/x".into(),
            ..old.clone()
        };
        assert!(replace_if_unchanged(dir.path(), &old, &unplaceable).is_err());
        assert_eq!(
            read_all(dir.path()),
            vec![old],
            "the claimed item is given back, not lost"
        );
    }

    #[test]
    fn recover_gives_back_claimed_items_but_never_over_a_newer_one() {
        let dir = tempfile::tempdir().unwrap();
        let lost = item("11111111-aaaa", "2026-12-02T10:00:00Z");
        let stale = item("22222222-bbbb", "2026-12-02T10:00:00Z");
        let newer = item("22222222-bbbb", "2026-12-02T10:05:00Z");
        let claimed = |i: &QueueItem| {
            std::fs::write(
                dir.path().join(format!(".{}.claim-4242", i.session_id)),
                serde_json::to_string(i).unwrap(),
            )
            .unwrap()
        };
        claimed(&lost);
        claimed(&stale);
        write(dir.path(), &newer).unwrap();
        let old_tmp = dir.path().join(".33333333-cccc.tmp-4242");
        std::fs::write(&old_tmp, "{").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&old_tmp)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
        std::fs::write(dir.path().join(".44444444-dddd.tmp-4242"), "{").unwrap();

        recover(dir.path());
        recover(dir.path());
        assert_eq!(read_all(dir.path()), vec![lost, newer]);
        assert_eq!(
            names(dir.path()),
            [
                ".44444444-dddd.tmp-4242",
                "11111111-aaaa.json",
                "22222222-bbbb.json"
            ],
            "a temp file a hook may still be writing is left alone"
        );
        recover(&dir.path().join("nope"));
    }

    #[test]
    fn only_plain_ids_are_valid() {
        assert!(valid_session_id("e3000a1e-24e5-402f-8b4e-39f7cbaac9fa"));
        for bad in ["", "../x", "a/b", "a.b", &"x".repeat(65)] {
            assert!(!valid_session_id(bad), "{bad}");
        }
    }
}

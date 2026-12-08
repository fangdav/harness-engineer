use chrono::{DateTime, Duration, Utc};
use harness_core::signals::{self, SessionSignals};
use std::{io::Write, os::unix::fs::OpenOptionsExt, path::Path};

/// Longer than the longest window anything reads: 14 days before a merge plus 45 after.
const KEEP_DAYS: i64 = 90;

/// Writes `<session_id>-<from_offset>.json` through a temp name and a rename, so a reader never
/// sees half a file and writing the same session part again replaces it.
pub fn write(dir: &Path, record: &SessionSignals) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let name = format!("{}-{}.json", record.session_id, record.from_offset);
    let tmp = dir.join(format!(".{name}.tmp-{}", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(serde_json::to_string(record)?.as_bytes())?;
    std::fs::rename(&tmp, dir.join(name))
}

/// Every readable record in `dir`. A missing folder is no records; a file that does not parse
/// is skipped, because one bad record must not stop the nightly run.
pub fn read_all(dir: &Path) -> Vec<SessionSignals> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut records: Vec<SessionSignals> = entries
        .filter_map(|entry| std::fs::read_to_string(entry.ok()?.path()).ok())
        .filter_map(|text| serde_json::from_str(&text).ok())
        .map(|mut record: SessionSignals| {
            record.signals.retain(signals::holds_no_secret);
            record
        })
        .collect();
    records.sort_by(|a, b| (&a.session_id, a.from_offset).cmp(&(&b.session_id, b.from_offset)));
    records
}

/// Deletes the records older than `KEEP_DAYS`. A file that does not parse is left alone.
pub fn prune(dir: &Path, now: DateTime<Utc>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for path in entries.filter_map(|entry| Some(entry.ok()?.path())) {
        let record = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<SessionSignals>(&text).ok());
        if record.is_some_and(|r| now - r.at > Duration::days(KEEP_DAYS)) {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_deletes_only_records_older_than_ninety_days() {
        let dir = tempfile::tempdir().unwrap();
        let now: DateTime<Utc> = "2026-12-02T03:00:00Z".parse().unwrap();
        for (session, age_hours) in [("old", 90 * 24 + 1), ("edge", 90 * 24), ("new", 1)] {
            let record = SessionSignals {
                session_id: session.into(),
                project: "acme-shop".into(),
                from_offset: 0,
                at: now - Duration::hours(age_hours),
                user_prompts: 1,
                signals: vec![],
            };
            write(dir.path(), &record).unwrap();
        }
        std::fs::write(dir.path().join("notes.txt"), "not a record").unwrap();
        prune(dir.path(), now);
        let kept: Vec<String> = read_all(dir.path())
            .into_iter()
            .map(|r| r.session_id)
            .collect();
        assert_eq!(kept, ["edge", "new"]);
        assert!(dir.path().join("notes.txt").exists());
        prune(&dir.path().join("missing"), now);
    }

    use harness_core::signals::{Signal, SignalKind};
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_stored_signal_that_now_looks_like_a_secret_is_left_out_when_read() {
        let dir = tempfile::tempdir().unwrap();
        let signal = |example: String| Signal {
            kind: SignalKind::Revert,
            fingerprint: "use the staging key".into(),
            count: 1,
            example,
        };
        let record = SessionSignals {
            session_id: "3f9a1c2e-0000-4000-8000-000000000001".into(),
            project: "acme-shop".into(),
            from_offset: 0,
            at: "2026-12-02T10:12:00Z".parse().unwrap(),
            user_prompts: 3,
            signals: vec![
                signal(format!("no, use hk_{}", "a".repeat(64))),
                signal("no, use the staging one".into()),
            ],
        };
        write(dir.path(), &record).unwrap();
        let read = read_all(dir.path());
        assert_eq!(read[0].signals.len(), 1);
        assert_eq!(read[0].signals[0].example, "no, use the staging one");
    }

    #[test]
    fn writing_the_same_part_twice_keeps_one_file() {
        let dir = tempfile::tempdir().unwrap();
        let signals = dir.path().join("signals");
        let mut record = SessionSignals {
            session_id: "3f9a1c2e-0000-4000-8000-000000000001".into(),
            project: "acme-shop".into(),
            from_offset: 4096,
            at: "2026-12-02T10:12:00Z".parse().unwrap(),
            user_prompts: 7,
            signals: vec![],
        };
        write(&signals, &record).unwrap();
        record.signals.push(Signal {
            kind: SignalKind::Revert,
            fingerprint: String::new(),
            count: 1,
            example: "git restore".into(),
        });
        write(&signals, &record).unwrap();

        let names: Vec<_> = std::fs::read_dir(&signals)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, ["3f9a1c2e-0000-4000-8000-000000000001-4096.json"]);
        let file = signals.join(&names[0]);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            r#"{"session_id":"3f9a1c2e-0000-4000-8000-000000000001","project":"acme-shop","from_offset":4096,"at":"2026-12-02T10:12:00Z","user_prompts":7,"signals":[{"kind":"revert","fingerprint":"","count":1,"example":"git restore"}]}"#
        );
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        assert_eq!(read_all(&signals), [record.clone()]);
        std::fs::write(signals.join("broken.json"), "{").unwrap();
        record.session_id = "0a000000-0000-4000-8000-000000000002".into();
        write(&signals, &record).unwrap();
        let ids: Vec<String> = read_all(&signals)
            .into_iter()
            .map(|r| r.session_id)
            .collect();
        assert_eq!(
            ids,
            [
                "0a000000-0000-4000-8000-000000000002",
                "3f9a1c2e-0000-4000-8000-000000000001"
            ]
        );
        assert_eq!(read_all(&dir.path().join("missing")), []);
    }
}

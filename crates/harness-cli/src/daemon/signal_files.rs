use harness_core::signals::SessionSignals;
use std::{io::Write, os::unix::fs::OpenOptionsExt, path::Path};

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

#[cfg(test)]
mod tests {
    use super::*;
    use harness_core::signals::{Signal, SignalKind};
    use std::os::unix::fs::PermissionsExt;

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
    }
}

use crate::{adapters::engine::EngineResult, settings::Home};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, TryLockError},
    io::Write,
};

pub fn is_paused(home: &Home) -> bool {
    home.state_dir().join("paused").exists()
}

/// Holds the daemon lock until dropped. None means another daemon has it.
pub fn lock(home: &Home) -> std::io::Result<Option<File>> {
    std::fs::create_dir_all(home.state_dir())?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.state_dir().join("daemon.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// Bytes of the session's transcript already processed.
pub fn offset(home: &Home, session_id: &str) -> u64 {
    std::fs::read_to_string(home.state_dir().join(session_id))
        .ok()
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0)
}

pub fn set_offset(home: &Home, session_id: &str, offset: u64) -> std::io::Result<()> {
    std::fs::create_dir_all(home.state_dir())?;
    std::fs::write(home.state_dir().join(session_id), offset.to_string())
}

/// One line of ~/.harness/logs/runs.jsonl. Sizes, ids and memory names only (rule 2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    pub at: DateTime<Utc>,
    pub project: String,
    pub sessions: Vec<String>,
    pub raw_bytes: u64,
    pub condensed_bytes: u64,
    #[serde(default)]
    pub tripwire: bool,
    #[serde(flatten)]
    pub engine: EngineResult,
}

fn runs_file(home: &Home) -> std::path::PathBuf {
    home.logs_dir().join("runs.jsonl")
}

pub fn append_run(home: &Home, record: &RunRecord) -> std::io::Result<()> {
    std::fs::create_dir_all(home.logs_dir())?;
    let mut file = File::options()
        .create(true)
        .append(true)
        .open(runs_file(home))?;
    let mut line = serde_json::to_string(record)?;
    line.push('\n');
    file.write_all(line.as_bytes())
}

/// Every run on record, oldest first. Unreadable lines are skipped.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "read by the daily cap in Task 6 and `harness status` in Task 8"
    )
)]
pub fn runs(home: &Home) -> Vec<RunRecord> {
    std::fs::read_to_string(runs_file(home))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn temp_home() -> (tempfile::TempDir, Home) {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        (dir, home)
    }

    #[test]
    fn paused_follows_the_marker_file() {
        let (_dir, home) = temp_home();
        assert!(!is_paused(&home));
        std::fs::create_dir_all(home.state_dir()).unwrap();
        std::fs::write(home.state_dir().join("paused"), "").unwrap();
        assert!(is_paused(&home));
        std::fs::remove_file(home.state_dir().join("paused")).unwrap();
        assert!(!is_paused(&home));
    }

    #[test]
    fn a_second_lock_is_refused_until_the_first_is_dropped() {
        let (_dir, home) = temp_home();
        let first = lock(&home).unwrap();
        assert!(first.is_some());
        assert!(lock(&home).unwrap().is_none());
        drop(first);
        // A process another test is spawning at this instant holds a copy of the lock's
        // descriptor until its exec closes it, so the release can lag by a few milliseconds.
        let deadline = Instant::now() + Duration::from_secs(5);
        while lock(&home).unwrap().is_none() {
            assert!(
                Instant::now() < deadline,
                "the lock was never released after the drop"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn offset_defaults_to_zero_and_round_trips() {
        let (_dir, home) = temp_home();
        assert_eq!(offset(&home, "11111111-aaaa"), 0);
        set_offset(&home, "11111111-aaaa", 4096).unwrap();
        assert_eq!(offset(&home, "11111111-aaaa"), 4096);
        assert_eq!(offset(&home, "22222222-bbbb"), 0);
        std::fs::write(home.state_dir().join("22222222-bbbb"), "not a number").unwrap();
        assert_eq!(offset(&home, "22222222-bbbb"), 0);
    }

    #[test]
    fn runs_append_and_read_back_skipping_junk_lines() {
        let (_dir, home) = temp_home();
        assert!(runs(&home).is_empty());
        let record = |session: &str| RunRecord {
            at: "2026-12-02T10:00:00Z".parse().unwrap(),
            project: "acme-shop".into(),
            sessions: vec![session.into()],
            raw_bytes: 9000,
            condensed_bytes: 400,
            tripwire: false,
            engine: EngineResult {
                exit_ok: true,
                is_error: false,
                subtype: "success".into(),
                num_turns: 4,
                total_cost_usd: 0.031,
                duration_ms: 41000,
                result: "filed: orders-tests-need-db-feature".into(),
            },
        };
        append_run(&home, &record("11111111-aaaa")).unwrap();
        let mut file = File::options().append(true).open(runs_file(&home)).unwrap();
        file.write_all(b"{ half a line\n").unwrap();
        append_run(&home, &record("22222222-bbbb")).unwrap();
        assert_eq!(
            runs(&home),
            vec![record("11111111-aaaa"), record("22222222-bbbb")]
        );
        let first_line = std::fs::read_to_string(runs_file(&home)).unwrap();
        let first: serde_json::Value =
            serde_json::from_str(first_line.lines().next().unwrap()).unwrap();
        assert_eq!(
            (first["num_turns"].as_u64(), first["project"].as_str()),
            (Some(4), Some("acme-shop")),
            "the engine fields sit flat beside the sizes"
        );
    }
}

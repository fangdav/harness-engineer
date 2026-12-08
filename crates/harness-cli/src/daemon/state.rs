use crate::{adapters::engine::EngineResult, settings::Home};
use chrono::{DateTime, NaiveDate, NaiveDateTime, Timelike, Utc};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, Permissions, TryLockError},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::PathBuf,
};

pub fn is_paused(home: &Home) -> bool {
    home.state_dir().join("paused").exists()
}

/// Holds the daemon lock until dropped. None means another daemon has it.
pub fn lock(home: &Home) -> std::io::Result<Option<File>> {
    lock_named(home, "daemon.lock")
}

/// Holds `~/.harness/state/<name>` until dropped. None means another process has it.
pub fn lock_named(home: &Home, name: &str) -> std::io::Result<Option<File>> {
    std::fs::create_dir_all(home.state_dir())?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.state_dir().join(name))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// Whether the daily run should start: it is past `hour` on a local day that has had no run.
/// A laptop asleep at `hour` runs when it wakes.
pub fn nightly_due(local_now: NaiveDateTime, last: Option<NaiveDate>, hour: u32) -> bool {
    local_now.hour() >= hour && last != Some(local_now.date())
}

fn nightly_last_file(home: &Home) -> PathBuf {
    home.state_dir().join("nightly-last")
}

/// The local date of the last daily run the daemon started. None if there was none, or the
/// file does not hold a date.
pub fn nightly_last(home: &Home) -> Option<NaiveDate> {
    std::fs::read_to_string(nightly_last_file(home))
        .ok()?
        .trim()
        .parse()
        .ok()
}

pub fn set_nightly_last(home: &Home, day: NaiveDate) -> std::io::Result<()> {
    std::fs::create_dir_all(home.state_dir())?;
    std::fs::write(nightly_last_file(home), day.to_string())
}

fn format_doubt_file(home: &Home) -> PathBuf {
    home.state_dir().join("format-doubt")
}

/// Notes that a session was dropped whose transcript looked unreadable. Such a session reaches
/// no run, so no run record can carry the warning that `harness status` shows.
pub fn mark_format_doubt(home: &Home, now: DateTime<Utc>) -> std::io::Result<()> {
    std::fs::create_dir_all(home.state_dir())?;
    std::fs::write(format_doubt_file(home), now.to_rfc3339())
}

/// True for a day after the last such drop. A time ahead of now is a clock that was wrong when
/// it was written: that marker is deleted, so it cannot come alive when the clock catches up.
pub fn format_doubt(home: &Home, now: DateTime<Utc>) -> bool {
    let file = format_doubt_file(home);
    let Some(at) = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| DateTime::parse_from_rfc3339(t.trim()).ok())
    else {
        return false;
    };
    let age = now.signed_duration_since(at);
    if age < chrono::Duration::zero() {
        let _ = std::fs::remove_file(file);
    }
    (chrono::Duration::zero()..chrono::Duration::days(1)).contains(&age)
}

/// Offsets have their own folder, so no session id can collide with `paused` or `daemon.lock`.
fn offset_file(home: &Home, session_id: &str) -> PathBuf {
    home.state_dir().join("offsets").join(session_id)
}

/// Bytes of the session's transcript already processed.
pub fn offset(home: &Home, session_id: &str) -> u64 {
    std::fs::read_to_string(offset_file(home, session_id))
        .ok()
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0)
}

pub fn set_offset(home: &Home, session_id: &str, offset: u64) -> std::io::Result<()> {
    let path = offset_file(home, session_id);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, offset.to_string())
}

/// For a session whose transcript is gone: nothing will read its offset again.
pub fn clear_offset(home: &Home, session_id: &str) {
    let _ = std::fs::remove_file(offset_file(home, session_id));
}

/// Opens `~/.harness/logs/<name>` for appending. The folder is 0700 and the file 0600, and both
/// are tightened if they already existed with looser modes.
pub fn log_file(home: &Home, name: &str) -> std::io::Result<File> {
    let dir = home.logs_dir();
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    std::fs::set_permissions(&dir, Permissions::from_mode(0o700))?;
    let file = File::options()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(dir.join(name))?;
    file.set_permissions(Permissions::from_mode(0o600))?;
    Ok(file)
}

/// Whether a run folder (`<time>-<pid>`, see `fast_lane::run_batch`) belongs to a process that is
/// still running. This process's own pid means a dead owner: nothing has run in it yet.
fn owner_alive(folder: &std::ffi::OsStr) -> bool {
    let pid = folder
        .to_str()
        .and_then(|name| name.rsplit_once('-')?.1.parse::<u32>().ok());
    pid.is_some_and(|pid| {
        pid != std::process::id()
            && std::process::Command::new("/bin/kill")
                .args(["-0", &pid.to_string()])
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
    })
}

/// Run once when the daemon starts, under its lock. A daemon killed mid-run leaves condensed
/// transcript text in its work folder; that text must not linger (rule 18). `harness engine-run`
/// takes no lock, so a folder whose owner is alive is in use and is left alone.
pub fn clear_work(home: &Home) {
    let Ok(entries) = std::fs::read_dir(home.work_dir()) else {
        return;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        if owner_alive(&entry.file_name()) {
            continue;
        }
        let path = entry.path();
        if std::fs::remove_dir_all(&path).is_err() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// One line of ~/.harness/logs/runs.jsonl. Sizes, ids and memory names only (rule 2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    pub at: DateTime<Utc>,
    pub project: String,
    pub sessions: Vec<String>,
    pub raw_bytes: u64,
    pub condensed_bytes: u64,
    #[serde(flatten)]
    pub engine: EngineResult,
}

impl RunRecord {
    /// Whether this run condensed to almost nothing. Worked out from the sizes each time and
    /// never stored: a record written under an older threshold must not keep a warning that the
    /// rule of today would not raise.
    pub fn tripped(&self) -> bool {
        crate::daemon::pass::tripwire(self.raw_bytes, self.condensed_bytes)
    }
}

const RUNS_FILE: &str = "runs.jsonl";

pub fn append_run(home: &Home, record: &RunRecord) -> std::io::Result<()> {
    let mut file = log_file(home, RUNS_FILE)?;
    let mut line = serde_json::to_string(record)?;
    line.push('\n');
    file.write_all(line.as_bytes())
}

/// Every run on record, oldest first. Unreadable lines are skipped.
pub fn runs(home: &Home) -> Vec<RunRecord> {
    std::fs::read_to_string(home.logs_dir().join(RUNS_FILE))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn local_day(at: DateTime<Utc>) -> chrono::NaiveDate {
    at.with_timezone(&chrono::Local).date_naive()
}

/// Engine runs started on `now`'s local day, failed ones included.
pub fn runs_today(home: &Home, now: DateTime<Utc>) -> Vec<RunRecord> {
    let today = local_day(now);
    let mut runs = runs(home);
    runs.retain(|r| local_day(r.at) == today);
    runs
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

    fn record(session: &str) -> RunRecord {
        RunRecord {
            at: "2026-12-02T10:00:00Z".parse().unwrap(),
            project: "acme-shop".into(),
            sessions: vec![session.into()],
            raw_bytes: 9000,
            condensed_bytes: 400,
            engine: EngineResult {
                exit_ok: true,
                subtype: "success".into(),
                num_turns: 4,
                total_cost_usd: 0.031,
                duration_ms: 41000,
                result: "filed: orders-tests-need-db-feature".into(),
                ..EngineResult::default()
            },
        }
    }

    #[test]
    fn the_nightly_run_is_due_once_a_day_after_its_hour() {
        let local = |now: &str| NaiveDateTime::parse_from_str(now, "%Y-%m-%dT%H:%M:%S").unwrap();
        let date = |day: &str| day.parse::<NaiveDate>().unwrap();
        // (local time now, last run's local date, hour) -> due?
        for (now, last, hour, due) in [
            ("2026-12-03T01:59:59", Some("2026-12-02"), 2, false),
            ("2026-12-03T02:00:00", Some("2026-12-02"), 2, true),
            ("2026-12-03T09:30:00", Some("2026-12-02"), 2, true), // the laptop was asleep at 02:00
            ("2026-12-03T23:00:00", Some("2026-12-03"), 2, false),
            ("2026-12-03T02:00:00", None, 2, true),
            ("2026-12-03T00:00:00", None, 0, true),
            ("2026-12-03T22:59:59", None, 23, false),
        ] {
            assert_eq!(nightly_due(local(now), last.map(date), hour), due, "{now}");
        }
    }

    #[test]
    fn nightly_last_holds_one_date_and_anything_else_is_no_run() {
        let (_dir, home) = temp_home();
        assert_eq!(nightly_last(&home), None);
        let day: NaiveDate = "2026-12-03".parse().unwrap();
        set_nightly_last(&home, day).unwrap();
        assert_eq!(nightly_last(&home), Some(day));
        assert_eq!(
            std::fs::read_to_string(home.state_dir().join("nightly-last")).unwrap(),
            "2026-12-03"
        );
        std::fs::write(home.state_dir().join("nightly-last"), "yesterday").unwrap();
        assert_eq!(nightly_last(&home), None);
    }

    #[test]
    fn runs_today_counts_only_the_local_day_of_now() {
        let (_dir, home) = temp_home();
        let now: DateTime<Utc> = "2026-12-02T20:00:00Z".parse().unwrap();
        for hours_ago in [0, 0, 24, 48] {
            let mut r = record("11111111-aaaa");
            r.at = now - chrono::Duration::hours(hours_ago);
            append_run(&home, &r).unwrap();
        }
        assert_eq!(runs_today(&home, now).len(), 2);
        assert_eq!(
            runs_today(&home, now - chrono::Duration::hours(24)).len(),
            1
        );
        assert_eq!(
            runs_today(&home, now + chrono::Duration::hours(24)).len(),
            0
        );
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
        std::fs::write(offset_file(&home, "22222222-bbbb"), "not a number").unwrap();
        assert_eq!(offset(&home, "22222222-bbbb"), 0);
        clear_offset(&home, "11111111-aaaa");
        clear_offset(&home, "11111111-aaaa");
        assert_eq!(offset(&home, "11111111-aaaa"), 0);
    }

    #[test]
    fn an_offset_for_a_session_called_paused_does_not_pause_the_daemon() {
        let (_dir, home) = temp_home();
        set_offset(&home, "paused", 12).unwrap();
        set_offset(&home, "daemon", 12).unwrap();
        assert!(!is_paused(&home));
        assert_eq!(offset(&home, "paused"), 12);
        assert!(lock(&home).unwrap().is_some());
    }

    #[test]
    fn log_files_are_private_even_if_they_already_existed_loose() {
        let (_dir, home) = temp_home();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        std::fs::create_dir_all(home.logs_dir()).unwrap();
        std::fs::set_permissions(home.logs_dir(), Permissions::from_mode(0o755)).unwrap();
        std::fs::write(home.logs_dir().join("daemon.log"), "old line\n").unwrap();
        std::fs::set_permissions(
            home.logs_dir().join("daemon.log"),
            Permissions::from_mode(0o644),
        )
        .unwrap();
        log_file(&home, "daemon.log")
            .unwrap()
            .write_all(b"new line\n")
            .unwrap();
        append_run(&home, &record("11111111-aaaa")).unwrap();
        assert_eq!(mode(&home.logs_dir()), 0o700);
        assert_eq!(mode(&home.logs_dir().join("daemon.log")), 0o600);
        assert_eq!(mode(&home.logs_dir().join(RUNS_FILE)), 0o600);
        assert_eq!(
            std::fs::read_to_string(home.logs_dir().join("daemon.log")).unwrap(),
            "old line\nnew line\n"
        );
    }

    /// The pid of a process that has already exited.
    fn dead_pid() -> u32 {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        child.wait().unwrap();
        child.id()
    }

    #[test]
    fn clear_work_empties_the_work_folder_and_nothing_else() {
        let (_dir, home) = temp_home();
        clear_work(&home);
        let run = home
            .work_dir()
            .join(format!("20261202T100000Z-{}", dead_pid()));
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("session-1.md"), "[you] left behind\n").unwrap();
        std::fs::write(home.work_dir().join("stray"), "x").unwrap();
        set_offset(&home, "11111111-aaaa", 7).unwrap();
        clear_work(&home);
        assert_eq!(std::fs::read_dir(home.work_dir()).unwrap().count(), 0);
        assert_eq!(offset(&home, "11111111-aaaa"), 7);
    }

    #[test]
    fn clear_work_leaves_the_folder_of_a_run_that_is_still_going() {
        let (_dir, home) = temp_home();
        let mut running = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let live = format!("20261202T100000Z-{}", running.id());
        for name in [live.clone(), format!("20261202T090000Z-{}", dead_pid())] {
            let run = home.work_dir().join(name);
            std::fs::create_dir_all(&run).unwrap();
            std::fs::write(run.join("session-1.md"), "[you] in use\n").unwrap();
        }
        let left = || -> Vec<String> {
            std::fs::read_dir(home.work_dir())
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect()
        };
        clear_work(&home);
        assert_eq!(left(), [live], "an `engine-run` may be reading it");
        running.kill().unwrap();
        running.wait().unwrap();
        clear_work(&home);
        assert_eq!(left(), [""; 0], "once its owner is gone it is removed");
    }

    #[test]
    fn runs_append_and_read_back_skipping_junk_lines() {
        let (_dir, home) = temp_home();
        assert!(runs(&home).is_empty());
        append_run(&home, &record("11111111-aaaa")).unwrap();
        log_file(&home, RUNS_FILE)
            .unwrap()
            .write_all(b"{ half a line\n")
            .unwrap();
        // A line written before the run log named denied tools, MCP status and failed tools.
        log_file(&home, RUNS_FILE)
            .unwrap()
            .write_all(
                br#"{"at":"2026-12-02T10:00:00Z","project":"acme-shop","sessions":["00000000-0000"],"raw_bytes":9000,"condensed_bytes":400,"exit_ok":true,"is_error":false,"subtype":"success","num_turns":4,"total_cost_usd":0.031,"duration_ms":41000,"result":"filed: orders-tests-need-db-feature"}
"#,
            )
            .unwrap();
        append_run(&home, &record("22222222-bbbb")).unwrap();
        assert_eq!(
            runs(&home),
            vec![
                record("11111111-aaaa"),
                record("00000000-0000"),
                record("22222222-bbbb")
            ]
        );
        let first_line = std::fs::read_to_string(home.logs_dir().join(RUNS_FILE)).unwrap();
        let first: serde_json::Value =
            serde_json::from_str(first_line.lines().next().unwrap()).unwrap();
        assert_eq!(
            (first["num_turns"].as_u64(), first["project"].as_str()),
            (Some(4), Some("acme-shop")),
            "the engine fields sit flat beside the sizes"
        );
    }
}

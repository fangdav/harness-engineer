use crate::{
    client::Client,
    daemon::{
        fast_lane::{self, Server},
        pass::{self, PassInput},
        queue, state,
    },
    settings::{self, Home},
};
use chrono::{DateTime, Utc};
use std::time::Duration;

const PASS_EVERY: Duration = Duration::from_secs(30);
const ME_TIMEOUT: Duration = Duration::from_secs(10);

/// What one tick has to say. Notes describe a standing state; the summary is an event.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tick {
    pub notes: Vec<String>,
    pub summary: Option<String>,
}

/// Cleans up after a daemon that was killed mid-run. The caller holds the daemon lock.
pub fn start(home: &Home) {
    state::clear_work(home);
    queue::recover(&home.queue_dir());
    // launchd creates the log with default permissions if it gets there first.
    let _ = state::log_file(home, "daemon.log");
}

async fn try_tick(home: &Home, now: DateTime<Utc>) -> anyhow::Result<Tick> {
    let lane = settings::load_fast_lane(home)?;
    let queued = queue::read_all(&home.queue_dir());
    if state::is_paused(home) || pass::due_batches(queued, now, lane.debounce_secs).is_empty() {
        return Ok(Tick::default());
    }
    let (cfg, key) = settings::load(home)?;
    // The daemon's only network call: who am I, and which projects may I write to.
    let me = Client::new(&cfg.server_url, &key, ME_TIMEOUT)
        .me()
        .await
        .ok();
    let server = Server {
        url: &cfg.server_url,
        key: &key,
    };
    let input = PassInput {
        home,
        lane: &lane,
        now,
        member_of: me.as_ref().map(|m| m.projects.as_slice()),
    };
    let report = pass::run_pass(&input, &mut |project, batch| {
        let sessions: Vec<&str> = batch.iter().map(|p| p.text.as_str()).collect();
        fast_lane::run_batch(home, &lane, &server, project, &sessions, now)
    });
    Ok(Tick {
        summary: (report.runs > 0).then(|| {
            format!(
                "pass: {} engine runs, {} sessions processed",
                report.runs, report.filed_sessions
            )
        }),
        notes: report.notes,
    })
}

/// One pass over the queue. A broken config or missing credentials is a note, not an error: an
/// error would end the process, and launchd would restart it in a loop.
pub async fn tick(home: &Home, now: DateTime<Utc>) -> Tick {
    try_tick(home, now).await.unwrap_or_else(|e| Tick {
        notes: vec![format!("pass skipped: {e:#}")],
        summary: None,
    })
}

/// The notes the previous tick did not already give, so a standing problem is logged once and
/// not every 30 s.
pub fn new_notes(last: &mut Vec<String>, notes: Vec<String>) -> Vec<String> {
    let fresh = notes
        .iter()
        .filter(|n| !last.contains(n))
        .cloned()
        .collect();
    *last = notes;
    fresh
}

pub async fn run(home: &Home, once: bool) -> anyhow::Result<()> {
    let Some(_lock) = state::lock(home)? else {
        println!("another harness daemon is running");
        return Ok(());
    };
    start(home);
    let mut last = Vec::new();
    loop {
        let now = Utc::now();
        let tick = tick(home, now).await;
        let stamp = now.to_rfc3339();
        for line in new_notes(&mut last, tick.notes).iter().chain(&tick.summary) {
            eprintln!("{stamp} {line}");
        }
        if once {
            return Ok(());
        }
        tokio::time::sleep(PASS_EVERY).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::queue::QueueItem;

    const NOW: &str = "2026-12-02T12:00:00Z";

    fn home_with(config: &str, credentials: Option<&str>) -> (tempfile::TempDir, Home) {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        std::fs::create_dir_all(home.config_dir()).unwrap();
        std::fs::write(home.config_file(), config).unwrap();
        if let Some(key) = credentials {
            std::fs::write(home.credentials_file(), key).unwrap();
        }
        (dir, home)
    }

    fn queue_one(home: &Home) -> QueueItem {
        let item = QueueItem {
            session_id: "11111111-aaaa".into(),
            transcript_path: home.root.join("11111111-aaaa.jsonl"),
            cwd: "/tmp/acme-shop".into(),
            project: "acme-shop".into(),
            enqueued_at: "2026-12-02T11:00:00Z".parse().unwrap(),
            attempts: 0,
            not_before: None,
        };
        queue::write(&home.queue_dir(), &item).unwrap();
        item
    }

    #[tokio::test]
    async fn a_malformed_fast_lane_section_skips_the_pass_and_keeps_the_queue() {
        let (_dir, home) = home_with(
            "server_url = \"http://127.0.0.1:9\"\n[fast_lane]\ndaily_cap = \"lots\"\n",
            Some("hk_test"),
        );
        let item = queue_one(&home);
        assert_eq!(
            tick(&home, NOW.parse().unwrap()).await,
            Tick {
                notes: vec!["pass skipped: fast_lane.daily_cap must be a whole number".into()],
                summary: None
            }
        );
        assert_eq!(queue::read_all(&home.queue_dir()), vec![item]);
    }

    #[tokio::test]
    async fn missing_credentials_skip_the_pass_and_keep_the_queue() {
        let (_dir, home) = home_with("server_url = \"http://127.0.0.1:9\"\n", None);
        let item = queue_one(&home);
        let tick = tick(&home, NOW.parse().unwrap()).await;
        assert_eq!(tick.notes.len(), 1);
        assert!(
            tick.notes[0].starts_with("pass skipped: missing credentials: run `harness setup`"),
            "{}",
            tick.notes[0]
        );
        assert_eq!(queue::read_all(&home.queue_dir()), vec![item]);
    }

    #[tokio::test]
    async fn an_unreachable_server_keeps_the_queue_and_an_idle_tick_says_nothing() {
        let (_dir, home) = home_with("server_url = \"http://127.0.0.1:9\"\n", Some("hk_test"));
        assert_eq!(tick(&home, NOW.parse().unwrap()).await, Tick::default());
        let item = queue_one(&home);
        assert_eq!(
            tick(&home, NOW.parse().unwrap()).await,
            Tick {
                notes: vec!["server unreachable: queue kept".into()],
                summary: None
            }
        );
        assert_eq!(queue::read_all(&home.queue_dir()), vec![item]);
    }

    #[test]
    fn a_standing_note_is_logged_once_and_again_after_it_clears() {
        let mut last = Vec::new();
        let unreachable = || vec!["server unreachable: queue kept".to_string()];
        assert_eq!(new_notes(&mut last, unreachable()), unreachable());
        assert!(new_notes(&mut last, unreachable()).is_empty());
        let both = vec![
            unreachable()[0].clone(),
            "transcript gone, dropped a".into(),
        ];
        assert_eq!(
            new_notes(&mut last, both),
            vec!["transcript gone, dropped a".to_string()]
        );
        assert!(new_notes(&mut last, Vec::new()).is_empty());
        assert_eq!(new_notes(&mut last, unreachable()), unreachable());
    }

    #[test]
    fn start_removes_condensed_text_a_killed_daemon_left_and_restores_its_claims() {
        let (_dir, home) = home_with("", None);
        let run = home.work_dir().join("20261202T100000Z-4242");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("session-1.md"), "[you] left behind\n").unwrap();
        let item = queue_one(&home);
        std::fs::rename(
            home.queue_dir().join("11111111-aaaa.json"),
            home.queue_dir().join(".11111111-aaaa.claim-4242"),
        )
        .unwrap();
        start(&home);
        assert_eq!(std::fs::read_dir(home.work_dir()).unwrap().count(), 0);
        assert_eq!(queue::read_all(&home.queue_dir()), vec![item]);
    }
}

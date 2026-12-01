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
const WRITE_FAILED_HOLD_MINUTES: i64 = 15;

/// What one tick has to say. Notes describe a standing state; the summary is an event.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tick {
    pub notes: Vec<String>,
    pub summary: Option<String>,
    /// See `PassReport::write_failed`.
    pub write_failed: bool,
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
        write_failed: report.write_failed,
    })
}

/// One pass over the queue. A broken config or missing credentials is a note, not an error: an
/// error would end the process, and launchd would restart it in a loop.
pub async fn tick(home: &Home, now: DateTime<Utc>) -> Tick {
    try_tick(home, now).await.unwrap_or_else(|e| Tick {
        notes: vec![format!("pass skipped: {e:#}")],
        ..Tick::default()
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

/// What the loop remembers between ticks. It is kept in memory on purpose: the hold exists for a
/// disk that takes no writes.
#[derive(Default)]
pub struct Loop {
    last_notes: Vec<String>,
    held_until: Option<DateTime<Utc>>,
}

/// One turn of the loop; returns the lines to log. After a tick whose state writes failed no
/// pass runs for a fixed time: the daily cap and the back-off are files, so with a full disk
/// nothing else would stop an engine run every 30 s.
pub async fn step(home: &Home, now: DateTime<Utc>, state: &mut Loop) -> Vec<String> {
    if state.held_until.is_some_and(|until| now < until) {
        return Vec::new();
    }
    let tick = tick(home, now).await;
    let mut lines = new_notes(&mut state.last_notes, tick.notes);
    lines.extend(tick.summary);
    if tick.write_failed {
        state.held_until = Some(now + chrono::Duration::minutes(WRITE_FAILED_HOLD_MINUTES));
        lines.push(format!(
            "a state file could not be written: no passes for {WRITE_FAILED_HOLD_MINUTES} minutes"
        ));
    }
    lines
}

pub async fn run(home: &Home, once: bool) -> anyhow::Result<()> {
    let Some(_lock) = state::lock(home)? else {
        println!("another harness daemon is running");
        return Ok(());
    };
    start(home);
    let mut state = Loop::default();
    loop {
        let now = Utc::now();
        let stamp = now.to_rfc3339();
        for line in step(home, now, &mut state).await {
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
                summary: None,
                ..Tick::default()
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
                summary: None,
                ..Tick::default()
            }
        );
        assert_eq!(queue::read_all(&home.queue_dir()), vec![item]);
    }

    async fn server_with_member_of_acme_shop() -> String {
        use axum::{Json, Router, routing::get};
        let app = Router::new().route(
            "/v1/me",
            get(|| async {
                Json(serde_json::json!({"handle": "alice", "projects": ["acme-shop"]}))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    #[tokio::test]
    async fn a_failed_state_write_holds_every_pass_off_for_fifteen_minutes() {
        let url = server_with_member_of_acme_shop().await;
        let (_dir, home) = home_with(&format!("server_url = \"{url}\"\n"), Some("hk_test"));
        let item = queue_one(&home);
        // Nothing in this transcript is for the engine, so the pass only has to store an offset.
        std::fs::write(&item.transcript_path, "{\"type\":\"turn-bookkeeping\"}\n").unwrap();
        std::fs::create_dir_all(home.state_dir()).unwrap();
        let in_the_way = home.state_dir().join("offsets");
        std::fs::write(
            &in_the_way,
            "a full disk, as far as the offset is concerned",
        )
        .unwrap();

        let now: DateTime<Utc> = NOW.parse().unwrap();
        let mut state = Loop::default();
        let lines = step(&home, now, &mut state).await;
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(
            lines[0].starts_with("could not store the offset of 11111111-aaaa: "),
            "{lines:?}"
        );
        assert_eq!(
            lines[1],
            "a state file could not be written: no passes for 15 minutes"
        );

        std::fs::remove_file(&in_the_way).unwrap();
        let almost = now + chrono::Duration::seconds(15 * 60 - 1);
        assert_eq!(step(&home, almost, &mut state).await, [""; 0]);
        assert_eq!(
            queue::read_all(&home.queue_dir()),
            vec![item],
            "the disk is fine again, but no pass ran while held"
        );
        let after = now + chrono::Duration::minutes(15);
        assert_eq!(step(&home, after, &mut state).await, [""; 0]);
        assert!(queue::read_all(&home.queue_dir()).is_empty());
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
        let mut exited = std::process::Command::new("true").spawn().unwrap();
        exited.wait().unwrap();
        let run = home
            .work_dir()
            .join(format!("20261202T100000Z-{}", exited.id()));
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

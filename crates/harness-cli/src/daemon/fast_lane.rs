use crate::{
    adapters::engine::{self, EngineResult, EngineRun},
    daemon::{queue::QueueItem, state},
    settings::{FastLane, Home},
};
use chrono::{DateTime, Utc};
use harness_core::{
    condenser::{self, CondenserConfig},
    secrets,
    signals::{self, Signal},
};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

/// The new part of one session, condensed and ready for the engine.
pub struct Prepared {
    pub item: QueueItem,
    pub text: String,
    pub raw_bytes: u64,
    pub new_offset: u64,
    pub user_prompts: usize,
    /// Tool results arrive in the same kind of entry as prompts, so one that was read shows the
    /// user's side of the transcript is still understood.
    pub tool_results: usize,
    pub signals: Vec<Signal>,
}

/// Reads the transcript from the stored offset. A file shorter than the offset starts again from 0.
/// Ok(None) means the transcript is gone.
pub fn prepare(
    home: &Home,
    item: &QueueItem,
    cfg: &CondenserConfig,
) -> std::io::Result<Option<Prepared>> {
    let bytes = match std::fs::read(&item.transcript_path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let stored = state::offset(home, &item.session_id) as usize;
    let start = if stored <= bytes.len() { stored } else { 0 };
    let parsed = condenser::parse(&bytes[start..]);
    Ok(Some(Prepared {
        item: item.clone(),
        text: condenser::render(&parsed, cfg),
        raw_bytes: parsed.consumed as u64,
        new_offset: (start + parsed.consumed) as u64,
        user_prompts: parsed.user_prompts,
        tool_results: parsed
            .entries
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    condenser::Entry::Tool {
                        result: Some(_),
                        ..
                    }
                )
            })
            .count(),
        signals: signals::detect(&parsed.entries),
    }))
}

pub struct Server<'a> {
    pub url: &'a str,
    pub key: &'a str,
}

/// Writes one condensed file per session into a fresh work folder, runs the engine there, and
/// deletes the folder whatever happened.
pub fn run_batch(
    home: &Home,
    lane: &FastLane,
    server: &Server,
    project: &str,
    sessions: &[&str],
    now: DateTime<Utc>,
) -> anyhow::Result<EngineResult> {
    let work = home.work_dir().join(format!(
        "{}-{}",
        now.format("%Y%m%dT%H%M%SZ"),
        std::process::id()
    ));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&work)?;
    let result = (|| {
        let mut names = Vec::new();
        for (i, text) in sessions.iter().enumerate() {
            let name = format!("session-{}.md", i + 1);
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(work.join(&name))?;
            // Every engine run of this lane passes here: a key that a tool printed in the
            // session must not ride along.
            std::io::Write::write_all(&mut file, secrets::redact(text).as_bytes())?;
            names.push(name);
        }
        let prompt = format!(
            "{}\nProject slug: {project}\nFiles in the current folder: {}\n",
            engine::PROMPT,
            names.join(", ")
        );
        let stderr = state::log_file(home, "daemon.log")?;
        engine::run(&EngineRun {
            claude_path: &lane.claude_path,
            proxy: lane.proxy.as_deref(),
            model: &lane.model,
            max_turns: lane.max_turns,
            server_url: server.url,
            key: server.key,
            project,
            work_dir: &work,
            prompt: &prompt,
            timeout: engine::TIMEOUT,
            stderr: &stderr,
        })
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::engine::fake::fake_claude;
    use std::os::unix::fs::PermissionsExt;

    const SERVER: Server = Server {
        url: "https://h.example",
        key: "hk_test",
    };
    const FILED: &str = r#"{"type":"result","subtype":"success","is_error":false,"num_turns":3,"total_cost_usd":0.02,"duration_ms":900,"result":"filed: orders-tests-need-db-feature"}"#;

    fn temp_home() -> (tempfile::TempDir, Home) {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        (dir, home)
    }

    fn user(text: &str) -> String {
        serde_json::json!({"type": "user", "message": {"content": text}}).to_string() + "\n"
    }

    fn item_for(transcript: &std::path::Path) -> QueueItem {
        QueueItem {
            session_id: "11111111-aaaa".into(),
            transcript_path: transcript.into(),
            cwd: "/tmp/acme-shop".into(),
            project: "acme-shop".into(),
            enqueued_at: "2026-12-02T10:00:00Z".parse().unwrap(),
            attempts: 0,
            not_before: None,
        }
    }

    #[test]
    fn prepare_reads_only_past_the_offset_and_restarts_when_the_file_shrank() {
        let (dir, home) = temp_home();
        let transcript = dir.path().join("11111111-aaaa.jsonl");
        let first = user("orders need the db feature");
        let second = user("and the fixture port is 5433");
        std::fs::write(&transcript, format!("{first}{second}")).unwrap();
        let item = item_for(&transcript);
        let cfg = CondenserConfig::default();

        let whole = prepare(&home, &item, &cfg).unwrap().unwrap();
        assert_eq!(
            whole.text,
            "[you] orders need the db feature\n[you] and the fixture port is 5433\n"
        );
        let len = (first.len() + second.len()) as u64;
        assert_eq!(
            (whole.raw_bytes, whole.new_offset, whole.user_prompts),
            (len, len, 2)
        );

        state::set_offset(&home, &item.session_id, first.len() as u64).unwrap();
        let rest = prepare(&home, &item, &cfg).unwrap().unwrap();
        assert_eq!(rest.text, "[you] and the fixture port is 5433\n");
        assert_eq!(
            (rest.raw_bytes, rest.new_offset),
            (second.len() as u64, len)
        );

        state::set_offset(&home, &item.session_id, len + 500).unwrap();
        let restarted = prepare(&home, &item, &cfg).unwrap().unwrap();
        assert_eq!((restarted.new_offset, restarted.user_prompts), (len, 2));
    }

    #[test]
    fn prepare_returns_none_for_a_missing_transcript() {
        let (dir, home) = temp_home();
        let item = item_for(&dir.path().join("gone.jsonl"));
        assert!(
            prepare(&home, &item, &CondenserConfig::default())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn the_engine_is_never_handed_a_line_that_looks_like_a_secret() {
        let (_dir, home) = temp_home();
        let fake_dir = tempfile::tempdir().unwrap();
        let lane = FastLane {
            claude_path: fake_claude(fake_dir.path(), FILED, 0),
            ..FastLane::default()
        };
        let key = format!("hk_{}", "a".repeat(64));
        let session = format!("[you] the port is 5433\n[you] my key is {key}\n");
        let now = "2026-12-02T10:00:00Z".parse().unwrap();
        run_batch(&home, &lane, &SERVER, "acme-shop", &[&session], now).unwrap();
        assert_eq!(
            std::fs::read_to_string(fake_dir.path().join("session-1.md")).unwrap(),
            "[you] the port is 5433\n[line removed: it looked like a harness API key]\n"
        );
    }

    #[test]
    fn run_batch_leaves_no_work_folder_behind() {
        let (_dir, home) = temp_home();
        let fake_dir = tempfile::tempdir().unwrap();
        let now = "2026-12-02T10:00:00Z".parse().unwrap();
        let condensed = [
            "[you] orders need the db feature\n",
            "[you] second session\n",
        ];
        for (exit, ok) in [(0, true), (1, false)] {
            let lane = FastLane {
                claude_path: fake_claude(fake_dir.path(), FILED, exit),
                ..FastLane::default()
            };
            let out = run_batch(&home, &lane, &SERVER, "acme-shop", &condensed, now).unwrap();
            assert_eq!(out.ok(), ok);
            let left: Vec<_> = std::fs::read_dir(home.work_dir()).unwrap().collect();
            assert!(left.is_empty(), "exit {exit} left {left:?}");
        }
        let seen = fake_dir.path().join("session-1.md");
        assert_eq!(std::fs::read_to_string(&seen).unwrap(), condensed[0]);
        let mode = std::fs::metadata(&seen).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(
            std::fs::read_to_string(fake_dir.path().join("session-2.md")).unwrap(),
            condensed[1]
        );
        let args = std::fs::read_to_string(fake_dir.path().join("args")).unwrap();
        assert!(
            args.contains(
                "\nProject slug: acme-shop\nFiles in the current folder: session-1.md, session-2.md\n"
            ),
            "the prompt names the project and the files"
        );
        assert!(home.logs_dir().join("daemon.log").exists());
    }

    #[test]
    fn the_lanes_proxy_reaches_the_engine() {
        let (_dir, home) = temp_home();
        let fake_dir = tempfile::tempdir().unwrap();
        let proxy = "http://proxy.example:8080";
        let lane = FastLane {
            claude_path: fake_claude(fake_dir.path(), FILED, 0),
            proxy: Some(proxy.into()),
            ..FastLane::default()
        };
        let now = "2026-12-02T10:00:00Z".parse().unwrap();
        run_batch(&home, &lane, &SERVER, "acme-shop", &["[you] hi\n"], now).unwrap();
        assert_eq!(
            std::fs::read_to_string(fake_dir.path().join("proxy")).unwrap(),
            format!("{proxy}|{proxy}|{proxy}")
        );
    }

    #[test]
    fn a_claude_that_cannot_start_still_leaves_no_work_folder() {
        let (_dir, home) = temp_home();
        let lane = FastLane {
            claude_path: "/nonexistent/claude".into(),
            ..FastLane::default()
        };
        let now = "2026-12-02T10:00:00Z".parse().unwrap();
        let err = run_batch(&home, &lane, &SERVER, "acme-shop", &["[you] hi\n"], now).unwrap_err();
        assert_eq!(err.to_string(), "could not start /nonexistent/claude");
        assert_eq!(std::fs::read_dir(home.work_dir()).unwrap().count(), 0);
    }
}

use crate::{
    adapters::engine::EngineResult,
    daemon::fast_lane::{self, Server},
    settings::{FastLane, Home},
};
use anyhow::Context;
use chrono::{DateTime, Utc};
use harness_core::condenser::condense;
use serde::Serialize;
use std::path::PathBuf;

/// What `harness engine-run` prints: sizes and the engine's record, never transcript text (rule 2).
#[derive(Debug, Serialize)]
pub struct Report {
    pub project: String,
    pub raw_bytes: u64,
    pub condensed_bytes: u64,
    pub user_prompts: usize,
    #[serde(flatten)]
    pub engine: EngineResult,
}

/// Condenses each whole transcript and runs the engine once, now. No queue, no offsets, no caps,
/// no run log: the ablation and acceptance drive the same engine path as a daemon pass.
pub fn engine_run(
    home: &Home,
    lane: &FastLane,
    server: &Server,
    project: &str,
    transcripts: &[PathBuf],
    now: DateTime<Utc>,
) -> anyhow::Result<Report> {
    let mut texts = Vec::new();
    let (mut raw_bytes, mut user_prompts) = (0, 0);
    for path in transcripts {
        let raw =
            std::fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
        let out = condense(&raw, &lane.condenser);
        raw_bytes += out.consumed as u64;
        user_prompts += out.user_prompts;
        texts.push(out.text);
    }
    let sessions: Vec<&str> = texts.iter().map(String::as_str).collect();
    let engine = fast_lane::run_batch(home, lane, server, project, &sessions, now)?;
    Ok(Report {
        project: project.to_string(),
        raw_bytes,
        condensed_bytes: texts.iter().map(|t| t.len() as u64).sum(),
        user_prompts,
        engine,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::engine::fake::fake_claude;
    use harness_core::condenser::CondenserConfig;

    const SMOKE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/smoke-session.jsonl"
    );

    #[test]
    fn the_smoke_fixture_condenses_to_three_prompts_and_one_error() {
        let raw = std::fs::read(SMOKE).unwrap();
        let out = condense(&raw, &CondenserConfig::default());
        assert_eq!((out.user_prompts, out.consumed), (3, raw.len()));
        assert_eq!(out.text.matches("→ ERROR: ").count(), 1);
        assert!(out.text.contains(
            "[tool] Bash {\"command\":\"cargo test -p orders --features postgres\",\"description\":\"Run the order tests\"} → ERROR: error: none of the selected packages contains this feature: postgres\n"
        ));
        assert!(out.text.contains(
            "[you] No. The order tests only pass with `cargo test -p orders --features db`."
        ));
        assert_eq!(out.text.matches("→ ok\n").count(), 3);
        for dropped in ["turn-bookkeeping", "local-command-caveat", "c3ludGhldGlj"] {
            assert!(!out.text.contains(dropped), "{dropped}");
        }
    }

    #[test]
    fn engine_run_prints_sizes_and_the_result_and_writes_no_state() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().join("home"),
        };
        let fake_dir = tempfile::tempdir().unwrap();
        let canned = r#"[{"type":"system","subtype":"init","mcp_servers":[{"name":"harness","status":"connected"}]},{"type":"result","subtype":"success","is_error":false,"num_turns":5,"total_cost_usd":0.04,"duration_ms":1200,"result":"Filed one lesson about the order tests.\nfiled: orders-tests-need-db-feature"}]"#;
        let lane = FastLane {
            claude_path: fake_claude(fake_dir.path(), canned, 0),
            ..FastLane::default()
        };
        let server = Server {
            url: "https://h.example",
            key: "hk_test",
        };
        let now = "2026-12-02T10:00:00Z".parse().unwrap();
        let transcripts = [PathBuf::from(SMOKE), PathBuf::from(SMOKE)];
        let report = engine_run(&home, &lane, &server, "acme-shop", &transcripts, now).unwrap();
        assert!(report.engine.ok());

        let raw_len = std::fs::metadata(SMOKE).unwrap().len();
        let condensed_len = std::fs::metadata(fake_dir.path().join("session-1.md"))
            .unwrap()
            .len();
        let printed: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&report).unwrap()).unwrap();
        assert_eq!(
            printed,
            serde_json::json!({
                "project": "acme-shop",
                "raw_bytes": raw_len * 2,
                "condensed_bytes": condensed_len * 2,
                "user_prompts": 6,
                "exit_ok": true,
                "is_error": false,
                "subtype": "success",
                "num_turns": 5,
                "total_cost_usd": 0.04,
                "duration_ms": 1200,
                "result": "filed: orders-tests-need-db-feature",
                "permission_denials": [],
                "mcp_servers": ["harness: connected"],
                "tool_errors": []
            })
        );
        assert!(fake_dir.path().join("session-2.md").exists());

        assert!(!home.state_dir().exists());
        assert!(!home.queue_dir().exists());
        assert!(!home.logs_dir().join("runs.jsonl").exists());
        assert_eq!(std::fs::read_dir(home.work_dir()).unwrap().count(), 0);
    }

    #[test]
    fn a_transcript_that_cannot_be_read_is_an_error_naming_it() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        let server = Server {
            url: "https://h.example",
            key: "hk_test",
        };
        let now = "2026-12-02T10:00:00Z".parse().unwrap();
        let missing = [dir.path().join("gone.jsonl")];
        let err = engine_run(
            &home,
            &FastLane::default(),
            &server,
            "acme-shop",
            &missing,
            now,
        )
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("could not read {}", missing[0].display())
        );
        assert!(!home.work_dir().exists(), "no engine run was started");
    }
}

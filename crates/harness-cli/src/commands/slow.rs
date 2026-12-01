//! Hidden developer commands for the slow lane.

use anyhow::Context;
use chrono::{DateTime, Utc};
use harness_core::{
    condenser,
    signals::{self, SessionSignals, SignalKind},
};
use serde::Serialize;
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Debug, Serialize)]
struct KindCounts {
    signals: u32,
    sessions: usize,
    with_fingerprint: u32,
}

/// What `harness signals` prints: counts only, never a fingerprint or an example (rule 2).
#[derive(Debug, Serialize)]
pub struct SignalCounts {
    sessions: usize,
    candidates: usize,
    by_kind: BTreeMap<SignalKind, KindCounts>,
}

/// Reads each whole transcript as one session of one project, seen at `now`.
pub fn signal_counts(transcripts: &[PathBuf], now: DateTime<Utc>) -> anyhow::Result<SignalCounts> {
    let mut records = Vec::new();
    for (i, path) in transcripts.iter().enumerate() {
        let raw =
            std::fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
        let parsed = condenser::parse(&raw);
        records.push(SessionSignals {
            session_id: format!("{i:08}"),
            project: String::new(),
            from_offset: 0,
            at: now,
            user_prompts: parsed.user_prompts,
            signals: signals::detect(&parsed.entries),
        });
    }
    let by_kind = SignalKind::ALL
        .into_iter()
        .map(|kind| {
            let times = |with_fingerprint: bool| -> u32 {
                records
                    .iter()
                    .flat_map(|r| &r.signals)
                    .filter(|s| s.kind == kind && !(with_fingerprint && s.fingerprint.is_empty()))
                    .map(|s| s.count)
                    .sum()
            };
            let counts = KindCounts {
                signals: times(false),
                sessions: records
                    .iter()
                    .filter(|r| r.signals.iter().any(|s| s.kind == kind))
                    .count(),
                with_fingerprint: times(true),
            };
            (kind, counts)
        })
        .collect();
    Ok(SignalCounts {
        sessions: records.len(),
        candidates: signals::candidates(&records, "", now).len(),
        by_kind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMOKE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/smoke-session.jsonl"
    );

    fn printed(transcripts: &[PathBuf]) -> String {
        let now = "2026-12-02T12:00:00Z".parse().unwrap();
        serde_json::to_string(&signal_counts(transcripts, now).unwrap()).unwrap()
    }

    #[test]
    fn signals_command_prints_counts_and_no_text() {
        assert_eq!(
            printed(&[SMOKE.into()]),
            r#"{"sessions":1,"candidates":0,"by_kind":{"rediscovered_fact":{"signals":1,"sessions":1,"with_fingerprint":1},"user_correction":{"signals":1,"sessions":1,"with_fingerprint":1},"repeated_tool_failure":{"signals":0,"sessions":0,"with_fingerprint":0},"revert":{"signals":0,"sessions":0,"with_fingerprint":0}}}"#
        );
    }

    #[test]
    fn the_same_friction_in_two_transcripts_is_a_candidate() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("second-session.jsonl");
        std::fs::copy(SMOKE, &copy).unwrap();
        let out: serde_json::Value = serde_json::from_str(&printed(&[SMOKE.into(), copy])).unwrap();
        assert_eq!(
            (&out["sessions"], &out["candidates"]),
            (&2.into(), &2.into())
        );
    }

    #[test]
    fn a_transcript_that_cannot_be_read_is_an_error_naming_it() {
        let now = "2026-12-02T12:00:00Z".parse().unwrap();
        let err = signal_counts(&["/nonexistent/session.jsonl".into()], now).unwrap_err();
        assert_eq!(err.to_string(), "could not read /nonexistent/session.jsonl");
    }
}

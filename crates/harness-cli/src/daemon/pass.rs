use crate::{
    adapters::engine::EngineResult,
    daemon::{
        fast_lane::{self, Prepared},
        queue::{self, QueueItem},
        signal_files,
        state::{self, RunRecord},
    },
    settings::{FastLane, Home},
};
use chrono::{DateTime, Duration, Utc};
use harness_core::signals::SessionSignals;
use std::path::Path;

/// Due items for one project, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    pub project: String,
    pub items: Vec<QueueItem>,
}

/// Pure: which items are due at `now`, grouped by project. Projects are ordered by their oldest item.
pub fn due_batches(
    mut items: Vec<QueueItem>,
    now: DateTime<Utc>,
    debounce_secs: i64,
) -> Vec<Batch> {
    items.retain(|i| {
        i.enqueued_at + Duration::seconds(debounce_secs) <= now
            && i.not_before.is_none_or(|t| t <= now)
    });
    items.sort_by_key(|i| i.enqueued_at);
    let mut batches: Vec<Batch> = Vec::new();
    for item in items {
        match batches.iter_mut().find(|b| b.project == item.project) {
            Some(batch) => batch.items.push(item),
            None => batches.push(Batch {
                project: item.project.clone(),
                items: vec![item],
            }),
        }
    }
    batches
}

/// How long a session waits after its `attempts`-th failed run: 10 minutes, doubling, at most 6 hours.
pub fn backoff(attempts: u32) -> Duration {
    Duration::minutes(10 * 2i64.saturating_pow(attempts.min(10))).min(Duration::hours(6))
}

pub const BATCH_BUDGET_BYTES: usize = 600_000;
const TRIPWIRE_MIN_RAW: u64 = 100_000;
const TRIPWIRE_RATIO: f64 = 0.0005;

/// How many of the sessions, in order, go into this run. Always at least one.
pub fn plan_batch(sizes: &[usize], budget: usize) -> usize {
    let mut total = 0;
    for (i, size) in sizes.iter().enumerate() {
        total += size;
        if total > budget {
            return i.max(1);
        }
    }
    sizes.len()
}

/// True when a large slice condensed to almost nothing: the transcript format probably changed.
pub fn tripwire(raw_bytes: u64, condensed_bytes: u64) -> bool {
    raw_bytes >= TRIPWIRE_MIN_RAW && (condensed_bytes as f64) < raw_bytes as f64 * TRIPWIRE_RATIO
}

/// A run the API refused for the login, the network path or a rate limit says nothing about the
/// session, so it must not use up one of the session's attempts.
fn access_failure(result: &EngineResult) -> bool {
    matches!(result.api_error_status, Some(401 | 403 | 429))
}

/// After a failed run the session waits longer each time. After `max_attempts` failures that
/// count (`counts`) its item is dropped, so a session that can never succeed does not retry for ever.
fn hold(
    queue_dir: &Path,
    item: &QueueItem,
    now: DateTime<Utc>,
    counts: bool,
    max_attempts: u32,
    report: &mut PassReport,
) {
    let attempts = item.attempts + u32::from(counts);
    let written = if counts && attempts >= max_attempts {
        queue::remove_if_unchanged(queue_dir, item).map(|removed| {
            if removed {
                report.notes.push(format!(
                    "gave up on {} after {attempts} failed runs",
                    item.session_id
                ));
            }
        })
    } else {
        let retry = QueueItem {
            attempts,
            not_before: Some(now + backoff(item.attempts)),
            ..item.clone()
        };
        // A newer turn that re-queued the session meanwhile starts clean and is left alone.
        queue::replace_if_unchanged(queue_dir, item, &retry).map(|_| ())
    };
    if let Err(e) = written {
        report.failed_write(format!("could not back off {}: {e}", item.session_id));
    }
}

pub struct PassInput<'a> {
    pub home: &'a Home,
    pub lane: &'a FastLane,
    pub now: DateTime<Utc>,
    /// Projects the key can write to, from `GET /v1/me`. None means the server could not be reached.
    pub member_of: Option<&'a [String]>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PassReport {
    pub runs: usize,
    pub filed_sessions: usize,
    pub notes: Vec<String>,
    /// A run record, an offset or a back-off could not be written. The daily cap and the back-off
    /// live in those files, so the caller must not start more runs for a while.
    pub write_failed: bool,
}

impl PassReport {
    fn failed_write(&mut self, note: String) {
        self.notes.push(note);
        self.write_failed = true;
    }
}

/// One pass over the queue. The clock, the server's answer and the engine are all passed in.
pub fn run_pass(
    input: &PassInput,
    engine: &mut dyn FnMut(&str, &[Prepared]) -> anyhow::Result<EngineResult>,
) -> PassReport {
    let PassInput {
        home,
        lane,
        now,
        member_of,
    } = *input;
    let mut report = PassReport::default();
    let queue_dir = home.queue_dir();
    for batch in due_batches(queue::read_all(&queue_dir), now, lane.debounce_secs) {
        // Asked before each run, so a pause during one run stops the next from starting.
        if state::is_paused(home) {
            return report;
        }
        let Some(projects) = member_of else {
            report.notes.push("server unreachable: queue kept".into());
            return report;
        };
        if !projects.contains(&batch.project) {
            report.notes.push(format!(
                "not a member of {}: its sessions stay queued",
                batch.project
            ));
            continue;
        }
        let mut ready = Vec::new();
        for item in &batch.items {
            let prepared = fast_lane::prepare(home, item, &lane.condenser);
            // Before the engine, so a failed or capped run still leaves the signals on disk.
            if let Ok(Some(p)) = &prepared {
                let record = SessionSignals {
                    session_id: item.session_id.clone(),
                    project: item.project.clone(),
                    from_offset: p.new_offset - p.raw_bytes,
                    at: now,
                    user_prompts: p.user_prompts,
                    signals: p.signals.clone(),
                };
                if let Err(e) = signal_files::write(&home.signals_dir(), &record) {
                    report.notes.push(format!(
                        "could not write the signals of {}: {e}",
                        item.session_id
                    ));
                }
            }
            // Such a session never reaches a run, so no run record would carry the warning.
            let unreadable = match &prepared {
                Ok(Some(p))
                    if p.user_prompts < lane.min_prompts
                        && (tripwire(p.raw_bytes, p.text.len() as u64)
                            || (p.user_prompts == 0
                                && p.tool_results == 0
                                && p.raw_bytes >= TRIPWIRE_MIN_RAW)) =>
                {
                    Some((p.raw_bytes, p.user_prompts))
                }
                _ => None,
            };
            let dropped = match prepared {
                // Nothing new to read, as after a crash between the offset write and the delete.
                Ok(Some(p)) if p.text.is_empty() => {
                    match state::set_offset(home, &item.session_id, p.new_offset) {
                        // Its bytes are behind the offset now, so it is gone whether or not the
                        // queue file could be removed: the next pass finds nothing new in it.
                        Ok(()) => {
                            let _ = queue::remove_if_unchanged(&queue_dir, item);
                            true
                        }
                        Err(e) => {
                            report.failed_write(format!(
                                "could not store the offset of {}: {e}",
                                item.session_id
                            ));
                            false
                        }
                    }
                }
                // Too little to be worth a run. The offset stays, so a later turn reconsiders the whole part.
                Ok(Some(p)) if p.user_prompts < lane.min_prompts => {
                    queue::remove_if_unchanged(&queue_dir, item).unwrap_or(false)
                }
                Ok(Some(p)) => {
                    ready.push(p);
                    false
                }
                Ok(None) => {
                    let _ = queue::remove_if_unchanged(&queue_dir, item);
                    state::clear_offset(home, &item.session_id);
                    report
                        .notes
                        .push(format!("transcript gone, dropped {}", item.session_id));
                    false
                }
                Err(e) => {
                    report.notes.push(format!(
                        "could not read the transcript of {}: {e}",
                        item.session_id
                    ));
                    false
                }
            };
            // Only once it has left the queue: a session that stays is looked at again next pass.
            if let Some((raw_bytes, prompts)) = unreadable
                && dropped
            {
                report.notes.push(format!(
                    "{}: {raw_bytes} bytes of transcript held {prompts} prompts: has the transcript format changed?",
                    item.session_id
                ));
                if let Err(e) = state::mark_format_doubt(home, now) {
                    report.failed_write(format!("could not note that for `harness status`: {e}"));
                }
            }
        }
        if ready.is_empty() {
            continue;
        }
        // A session that already failed runs alone, so one bad session cannot keep failing the
        // sessions batched with it.
        if ready[0].item.attempts > 0 {
            ready.truncate(1);
        } else {
            ready.retain(|p| p.item.attempts == 0);
            let sizes: Vec<usize> = ready.iter().map(|p| p.text.len()).collect();
            ready.truncate(plan_batch(&sizes, BATCH_BUDGET_BYTES));
        }
        if state::runs_today(home, now).len() >= lane.daily_cap as usize {
            report
                .notes
                .push(format!("daily cap reached ({})", lane.daily_cap));
            return report;
        }
        // Again, because reading the batch's transcripts can take a while.
        if state::is_paused(home) {
            return report;
        }
        let result = engine(&batch.project, &ready).unwrap_or_else(|e| {
            report.notes.push(format!("engine did not start: {e}"));
            EngineResult::failed("spawn_failed")
        });
        report.runs += 1;
        let raw_bytes = ready.iter().map(|p| p.raw_bytes).sum();
        let condensed_bytes = ready.iter().map(|p| p.text.len() as u64).sum();
        let record = RunRecord {
            at: now,
            project: batch.project.clone(),
            sessions: ready.iter().map(|p| p.item.session_id.clone()).collect(),
            raw_bytes,
            condensed_bytes,
            engine: result.clone(),
        };
        // The daily cap counts these records, so a run that is not logged is not capped.
        if let Err(e) = state::append_run(home, &record) {
            report.failed_write(format!("could not log the run: {e}"));
        }
        if let Some(why) = result.failure() {
            for p in &ready {
                hold(
                    &queue_dir,
                    &p.item,
                    now,
                    !access_failure(&result),
                    lane.max_attempts,
                    &mut report,
                );
            }
            report.notes.push(format!("run failed ({why}): will retry"));
            return report;
        }
        let mut stored = 0;
        for p in &ready {
            let id = &p.item.session_id;
            // Offset first, then the delete: a crash between them leaves an item with nothing new in it.
            match state::set_offset(home, id, p.new_offset) {
                Ok(()) => {
                    stored += 1;
                    if let Err(e) = queue::remove_if_unchanged(&queue_dir, &p.item) {
                        report
                            .notes
                            .push(format!("could not remove the queue item of {id}: {e}"));
                    }
                }
                // Without the offset the next pass would run the engine on the same text again,
                // every 30 s while the disk stays full. Back off as after a failed run.
                Err(e) => {
                    report.failed_write(format!("could not store the offset of {id}: {e}"));
                    hold(
                        &queue_dir,
                        &p.item,
                        now,
                        true,
                        lane.max_attempts,
                        &mut report,
                    );
                }
            }
        }
        report.filed_sessions += stored;
        if report.write_failed {
            return report;
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn item(id: &str, project: &str, enqueued_at: &str) -> QueueItem {
        QueueItem {
            session_id: id.into(),
            transcript_path: format!("/tmp/{id}.jsonl").into(),
            cwd: "/tmp/acme-shop".into(),
            project: project.into(),
            enqueued_at: at(enqueued_at),
            attempts: 0,
            not_before: None,
        }
    }

    #[test]
    fn an_item_is_due_ten_quiet_minutes_after_its_last_turn() {
        let items = vec![item("a", "acme-shop", "2026-12-02T10:00:00Z")];
        assert!(due_batches(items.clone(), at("2026-12-02T10:09:59Z"), 600).is_empty());
        assert_eq!(due_batches(items, at("2026-12-02T10:10:00Z"), 600).len(), 1);
    }

    #[test]
    fn due_items_are_grouped_by_project_oldest_first() {
        let items = vec![
            item("c", "acme-shop", "2026-12-02T09:30:00Z"),
            item("b", "other-repo", "2026-12-02T09:00:00Z"),
            item("a", "acme-shop", "2026-12-02T09:10:00Z"),
        ];
        let got = due_batches(items, at("2026-12-02T12:00:00Z"), 600);
        let shape: Vec<(&str, Vec<&str>)> = got
            .iter()
            .map(|b| {
                (
                    b.project.as_str(),
                    b.items.iter().map(|i| i.session_id.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            shape,
            vec![("other-repo", vec!["b"]), ("acme-shop", vec!["a", "c"])]
        );
    }

    #[test]
    fn a_backed_off_item_waits_for_not_before() {
        let mut it = item("a", "acme-shop", "2026-12-02T09:00:00Z");
        it.not_before = Some(at("2026-12-02T13:00:00Z"));
        assert!(due_batches(vec![it.clone()], at("2026-12-02T12:59:59Z"), 600).is_empty());
        assert_eq!(
            due_batches(vec![it], at("2026-12-02T13:00:00Z"), 600).len(),
            1
        );
    }

    const NOW: &str = "2026-12-02T12:00:00Z";

    struct World {
        dir: tempfile::TempDir,
        home: Home,
        lane: FastLane,
    }

    fn world() -> World {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().join("home"),
        };
        World {
            dir,
            home,
            lane: FastLane::default(),
        }
    }

    impl World {
        /// Writes a synthetic transcript of `prompts` typed prompts and queues it `minutes_ago`.
        fn session(&self, id: &str, project: &str, prompts: usize, minutes_ago: i64) -> QueueItem {
            let transcript = self.dir.path().join(format!("{id}.jsonl"));
            let lines: String = (1..=prompts)
                .map(|n| {
                    serde_json::json!({"type": "user", "message": {"content": format!("prompt {n} of {id}")}})
                        .to_string()
                        + "\n"
                })
                .collect();
            std::fs::write(&transcript, lines).unwrap();
            let item = QueueItem {
                session_id: id.into(),
                transcript_path: transcript,
                cwd: "/tmp/acme-shop".into(),
                project: project.into(),
                enqueued_at: at(NOW) - Duration::minutes(minutes_ago),
                attempts: 0,
                not_before: None,
            };
            queue::write(&self.home.queue_dir(), &item).unwrap();
            item
        }

        fn transcript_len(&self, id: &str) -> u64 {
            std::fs::metadata(self.dir.path().join(format!("{id}.jsonl")))
                .unwrap()
                .len()
        }

        fn pass(
            &self,
            member_of: Option<&[&str]>,
            engine: &mut dyn FnMut(&str, &[Prepared]) -> anyhow::Result<EngineResult>,
        ) -> PassReport {
            self.pass_at(at(NOW), member_of, engine)
        }

        fn pass_at(
            &self,
            now: DateTime<Utc>,
            member_of: Option<&[&str]>,
            engine: &mut dyn FnMut(&str, &[Prepared]) -> anyhow::Result<EngineResult>,
        ) -> PassReport {
            let projects: Option<Vec<String>> =
                member_of.map(|p| p.iter().map(|s| s.to_string()).collect());
            run_pass(
                &PassInput {
                    home: &self.home,
                    lane: &self.lane,
                    now,
                    member_of: projects.as_deref(),
                },
                engine,
            )
        }

        fn append(&self, id: &str, line: serde_json::Value) {
            use std::io::Write;
            let mut file = std::fs::File::options()
                .append(true)
                .open(self.dir.path().join(format!("{id}.jsonl")))
                .unwrap();
            writeln!(file, "{line}").unwrap();
        }

        fn queued(&self) -> Vec<QueueItem> {
            queue::read_all(&self.home.queue_dir())
        }
    }

    const MEMBER: Option<&[&str]> = Some(&["acme-shop", "other-repo"]);

    fn reply(text: &str) -> anyhow::Result<EngineResult> {
        Ok(EngineResult {
            exit_ok: true,
            subtype: "success".into(),
            num_turns: 3,
            total_cost_usd: 0.02,
            duration_ms: 900,
            result: text.into(),
            ..EngineResult::default()
        })
    }

    #[test]
    fn a_successful_run_advances_the_offset_logs_the_run_and_clears_the_item() {
        let w = world();
        w.session("11111111-aaaa", "acme-shop", 3, 60);
        let mut seen = Vec::new();
        let report = w.pass(MEMBER, &mut |project, batch| {
            seen.push((project.to_string(), batch[0].text.clone()));
            reply("filed: orders-tests-need-db-feature")
        });
        assert_eq!(
            report,
            PassReport {
                runs: 1,
                filed_sessions: 1,
                notes: vec![],
                ..PassReport::default()
            }
        );
        assert_eq!(
            seen,
            vec![(
                "acme-shop".to_string(),
                "[you] prompt 1 of 11111111-aaaa\n[you] prompt 2 of 11111111-aaaa\n[you] prompt 3 of 11111111-aaaa\n"
                    .to_string()
            )]
        );
        assert!(w.queued().is_empty());
        let len = w.transcript_len("11111111-aaaa");
        assert_eq!(state::offset(&w.home, "11111111-aaaa"), len);
        let runs = state::runs(&w.home);
        assert_eq!(runs.len(), 1);
        assert_eq!(
            (
                runs[0].project.as_str(),
                runs[0].sessions.as_slice(),
                runs[0].raw_bytes,
                runs[0].condensed_bytes,
                runs[0].engine.result.as_str(),
                runs[0].at,
            ),
            (
                "acme-shop",
                ["11111111-aaaa".to_string()].as_slice(),
                len,
                96,
                "filed: orders-tests-need-db-feature",
                at(NOW),
            )
        );
    }

    #[test]
    fn a_failed_run_keeps_the_item_backs_it_off_and_ends_the_pass() {
        let w = world();
        let first = w.session("11111111-aaaa", "acme-shop", 3, 90);
        let second = w.session("22222222-bbbb", "other-repo", 3, 60);
        let mut calls = 0;
        let report = w.pass(MEMBER, &mut |_, _| {
            calls += 1;
            Ok(EngineResult::failed("error_max_turns"))
        });
        assert_eq!(calls, 1, "one failure ends the pass");
        assert_eq!(
            report,
            PassReport {
                runs: 1,
                filed_sessions: 0,
                notes: vec!["run failed (error_max_turns): will retry".into()],
                ..PassReport::default()
            }
        );
        let backed_off = QueueItem {
            attempts: 1,
            not_before: Some(at(NOW) + Duration::minutes(10)),
            ..first
        };
        assert_eq!(w.queued(), vec![backed_off, second]);
        assert_eq!(state::offset(&w.home, "11111111-aaaa"), 0);
        assert_eq!(state::runs(&w.home).len(), 1);
    }

    #[test]
    fn a_reply_outside_the_protocol_counts_as_a_failed_run() {
        let w = world();
        w.session("11111111-aaaa", "acme-shop", 3, 60);
        let report = w.pass(MEMBER, &mut |_, _| reply("memory unavailable"));
        assert_eq!((report.runs, report.filed_sessions), (1, 0));
        assert_eq!(
            report.notes,
            vec!["run failed (memory unavailable): will retry".to_string()]
        );
        assert_eq!(w.queued()[0].attempts, 1);
        assert_eq!(state::offset(&w.home, "11111111-aaaa"), 0);
    }

    #[test]
    fn an_engine_that_cannot_start_is_a_failed_run_with_a_note() {
        let w = world();
        w.session("11111111-aaaa", "acme-shop", 3, 60);
        let report = w.pass(MEMBER, &mut |_, _| {
            anyhow::bail!("could not start /nonexistent/claude")
        });
        assert_eq!(
            report.notes,
            vec![
                "engine did not start: could not start /nonexistent/claude".to_string(),
                "run failed (spawn_failed): will retry".to_string()
            ]
        );
        assert_eq!(w.queued()[0].attempts, 1);
    }

    #[test]
    fn backoff_doubles_and_stops_at_six_hours() {
        assert_eq!(backoff(0), Duration::minutes(10));
        assert_eq!(backoff(1), Duration::minutes(20));
        assert_eq!(backoff(5), Duration::minutes(320));
        assert_eq!(backoff(6), Duration::hours(6));
        assert_eq!(backoff(40), Duration::hours(6));
    }

    #[test]
    fn a_second_failure_waits_twice_as_long() {
        let w = world();
        let mut item = w.session("11111111-aaaa", "acme-shop", 3, 60);
        item.attempts = 1;
        item.not_before = Some(at(NOW) - Duration::minutes(1));
        queue::write(&w.home.queue_dir(), &item).unwrap();
        w.pass(MEMBER, &mut |_, _| Ok(EngineResult::failed("timeout")));
        let queued = w.queued();
        assert_eq!(
            (queued[0].attempts, queued[0].not_before),
            (2, Some(at(NOW) + Duration::minutes(20)))
        );
    }

    #[test]
    fn an_item_requeued_during_the_run_survives() {
        let w = world();
        let seen = w.session("11111111-aaaa", "acme-shop", 3, 60);
        let later = QueueItem {
            enqueued_at: at(NOW) + Duration::seconds(5),
            ..seen.clone()
        };
        for (result, offset_moved) in [
            (reply("filed: orders-tests-need-db-feature"), true),
            (Ok(EngineResult::failed("timeout")), false),
        ] {
            queue::write(&w.home.queue_dir(), &seen).unwrap();
            state::set_offset(&w.home, "11111111-aaaa", 0).unwrap();
            let mut result = Some(result);
            w.pass(MEMBER, &mut |_, _| {
                queue::write(&w.home.queue_dir(), &later).unwrap();
                result.take().unwrap()
            });
            assert_eq!(
                w.queued(),
                vec![later.clone()],
                "the newer turn is kept clean"
            );
            assert_eq!(
                state::offset(&w.home, "11111111-aaaa") == w.transcript_len("11111111-aaaa"),
                offset_moved
            );
        }
    }

    #[test]
    fn an_unreachable_server_spends_no_run() {
        let w = world();
        let item = w.session("11111111-aaaa", "acme-shop", 3, 60);
        let mut calls = 0;
        let report = w.pass(None, &mut |_, _| {
            calls += 1;
            reply("nothing to file")
        });
        assert_eq!(calls, 0);
        assert_eq!(
            report,
            PassReport {
                runs: 0,
                filed_sessions: 0,
                notes: vec!["server unreachable: queue kept".into()],
                ..PassReport::default()
            }
        );
        assert_eq!(w.queued(), vec![item]);
        assert!(state::runs(&w.home).is_empty());
    }

    #[test]
    fn a_project_the_key_cannot_write_to_is_skipped_with_a_note() {
        let w = world();
        let stranger = w.session("11111111-aaaa", "acme-shop", 3, 90);
        w.session("22222222-bbbb", "other-repo", 3, 60);
        let mut projects = Vec::new();
        let report = w.pass(Some(&["other-repo"]), &mut |project, _| {
            projects.push(project.to_string());
            reply("nothing to file")
        });
        assert_eq!(
            projects,
            vec!["other-repo"],
            "the pass goes on to the next project"
        );
        assert_eq!(
            report.notes,
            vec!["not a member of acme-shop: its sessions stay queued".to_string()]
        );
        assert_eq!(w.queued(), vec![stranger]);
    }

    #[test]
    fn a_missing_transcript_drops_the_item() {
        let w = world();
        let item = w.session("11111111-aaaa", "acme-shop", 3, 60);
        std::fs::remove_file(&item.transcript_path).unwrap();
        state::set_offset(&w.home, "11111111-aaaa", 40).unwrap();
        let mut calls = 0;
        let report = w.pass(MEMBER, &mut |_, _| {
            calls += 1;
            reply("nothing to file")
        });
        assert_eq!(calls, 0);
        assert_eq!(
            report.notes,
            vec!["transcript gone, dropped 11111111-aaaa".to_string()]
        );
        assert!(w.queued().is_empty());
        assert_eq!(
            state::offset(&w.home, "11111111-aaaa"),
            0,
            "its offset goes with it"
        );
    }

    #[test]
    fn a_session_with_fewer_than_three_prompts_is_dropped_without_moving_its_offset() {
        let w = world();
        let item = w.session("11111111-aaaa", "acme-shop", 2, 60);
        let mut seen = Vec::new();
        let mut engine = |_: &str, batch: &[Prepared]| {
            seen.push(batch[0].user_prompts);
            reply("nothing to file")
        };
        assert_eq!(w.pass(MEMBER, &mut engine), PassReport::default());
        assert!(w.queued().is_empty());
        assert_eq!(state::offset(&w.home, "11111111-aaaa"), 0);

        w.append(
            "11111111-aaaa",
            serde_json::json!({"type": "user", "message": {"content": "prompt 3 of 11111111-aaaa"}}),
        );
        queue::write(&w.home.queue_dir(), &item).unwrap();
        w.pass(MEMBER, &mut engine);
        assert_eq!(seen, [3], "the later turn reconsiders the whole part");
        assert_eq!(
            state::offset(&w.home, "11111111-aaaa"),
            w.transcript_len("11111111-aaaa")
        );
    }

    #[test]
    fn a_large_transcript_with_no_prompt_in_it_is_dropped_with_a_note() {
        let w = world();
        let item = w.session("22222222-bbbb", "acme-shop", 0, 60);
        let line = serde_json::json!({"kind": "turn", "payload": "x".repeat(1000)}).to_string();
        std::fs::write(&item.transcript_path, format!("{line}\n").repeat(120)).unwrap();
        let mut engine = |_: &str, _: &[Prepared]| panic!("nothing to run");
        let report = w.pass(MEMBER, &mut engine);
        assert_eq!(report.runs, 0);
        assert_eq!(
            report.notes,
            [format!(
                "22222222-bbbb: {} bytes of transcript held 0 prompts: has the transcript format changed?",
                w.transcript_len("22222222-bbbb")
            )]
        );
        assert!(w.queued().is_empty());
        assert!(state::format_doubt(&w.home, at(NOW)));
        assert!(!state::format_doubt(&w.home, at(NOW) + Duration::hours(25)));
        assert!(!state::format_doubt(&w.home, at(NOW) - Duration::hours(1)));
        assert!(
            !state::format_doubt(&w.home, at(NOW)),
            "a marker found ahead of the clock is deleted, so it cannot come alive later"
        );
    }

    /// An agent left to work alone types no prompt, and its transcript is still read correctly.
    #[test]
    fn a_long_stretch_of_work_with_no_typed_prompt_raises_no_warning() {
        let w = world();
        let item = w.session("22222222-bbbb", "acme-shop", 0, 60);
        let lines: String = (0..120)
            .map(|n| {
                let call = serde_json::json!({"type": "assistant", "message": {"content": [
                    {"type": "tool_use", "id": format!("t{n}"), "name": "Bash", "input": {"command": "cargo test"}}
                ]}});
                let result = serde_json::json!({"type": "user", "message": {"content": [
                    {"type": "tool_result", "tool_use_id": format!("t{n}"), "content": "x".repeat(1000)}
                ]}});
                format!("{call}\n{result}\n")
            })
            .collect();
        std::fs::write(&item.transcript_path, lines).unwrap();
        let mut engine = |_: &str, _: &[Prepared]| panic!("nothing to run");
        let report = w.pass(MEMBER, &mut engine);
        assert_eq!(report.notes, Vec::<String>::new());
        assert!(w.queued().is_empty());
        assert!(!state::format_doubt(&w.home, at(NOW)));
    }

    /// With text to keep, the offset stays and a later pass reads the same part again, so the
    /// warning waits until the session has really left the queue.
    #[test]
    fn a_session_that_could_not_leave_the_queue_raises_no_warning() {
        use std::os::unix::fs::PermissionsExt;
        let w = world();
        let item = w.session("22222222-bbbb", "acme-shop", 1, 60);
        for _ in 0..120 {
            w.append(
                "22222222-bbbb",
                serde_json::json!({"kind": "turn", "payload": "x".repeat(1000)}),
            );
        }
        let queue = w.home.queue_dir();
        std::fs::set_permissions(&queue, std::fs::Permissions::from_mode(0o555)).unwrap();
        let mut engine = |_: &str, _: &[Prepared]| panic!("nothing to run");
        let report = w.pass(MEMBER, &mut engine);
        std::fs::set_permissions(&queue, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(w.queued().len(), 1, "still queued");
        assert!(report.notes.iter().all(|n| !n.contains("format changed")));
        assert!(!state::format_doubt(&w.home, at(NOW)));

        let report = w.pass(MEMBER, &mut engine);
        assert!(w.queued().is_empty());
        assert!(report.notes.iter().any(|n| n.contains("held 1 prompts")));
        assert!(state::format_doubt(&w.home, at(NOW)));
        let _ = item;
    }

    /// With nothing to keep, the offset moves past the part at once, so the warning cannot wait
    /// for the queue file: the next pass would find nothing new and say nothing.
    #[test]
    fn an_unreadable_part_warns_even_when_its_queue_file_stays() {
        use std::os::unix::fs::PermissionsExt;
        let w = world();
        let item = w.session("22222222-bbbb", "acme-shop", 0, 60);
        let line = serde_json::json!({"kind": "turn", "payload": "x".repeat(1000)}).to_string();
        std::fs::write(&item.transcript_path, format!("{line}\n").repeat(120)).unwrap();
        let queue = w.home.queue_dir();
        std::fs::set_permissions(&queue, std::fs::Permissions::from_mode(0o555)).unwrap();
        let mut engine = |_: &str, _: &[Prepared]| panic!("nothing to run");
        let report = w.pass(MEMBER, &mut engine);
        std::fs::set_permissions(&queue, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(report.notes.iter().any(|n| n.contains("held 0 prompts")));
        assert!(state::format_doubt(&w.home, at(NOW)));
    }

    fn run_at(when: DateTime<Utc>) -> RunRecord {
        RunRecord {
            at: when,
            project: "acme-shop".into(),
            sessions: vec!["00000000-0000".into()],
            raw_bytes: 9000,
            condensed_bytes: 400,
            engine: EngineResult::failed("timeout"),
        }
    }

    #[test]
    fn the_daily_cap_stops_new_runs_and_keeps_the_queue() {
        let mut w = world();
        w.lane.daily_cap = 2;
        let item = w.session("11111111-aaaa", "acme-shop", 3, 60);
        state::append_run(&w.home, &run_at(at(NOW) - Duration::hours(24))).unwrap();
        state::append_run(&w.home, &run_at(at(NOW))).unwrap();
        let mut calls = 0;
        let mut engine = |_: &str, _: &[Prepared]| {
            calls += 1;
            Ok(EngineResult::failed("timeout"))
        };
        let first = w.pass(MEMBER, &mut engine);
        assert_eq!(
            first.runs, 1,
            "yesterday's run does not count, so one is left today"
        );
        let second = w.session("22222222-bbbb", "acme-shop", 3, 30);
        let capped = w.pass(MEMBER, &mut engine);
        assert_eq!(calls, 1, "a failed run counts toward the cap");
        assert_eq!(
            capped,
            PassReport {
                runs: 0,
                filed_sessions: 0,
                notes: vec!["daily cap reached (2)".into()],
                ..PassReport::default()
            }
        );
        assert_eq!(
            w.queued(),
            vec![
                QueueItem {
                    attempts: 1,
                    not_before: Some(at(NOW) + Duration::minutes(10)),
                    ..item
                },
                second
            ],
            "the capped pass changed nothing"
        );
    }

    #[test]
    fn a_batch_stops_at_the_byte_budget_and_the_rest_wait() {
        assert_eq!(plan_batch(&[250_000, 250_000, 250_000], 600_000), 2);
        assert_eq!(plan_batch(&[700_000, 10], 600_000), 1);
        assert_eq!(plan_batch(&[10], 600_000), 1);
        assert_eq!(plan_batch(&[300_000, 300_000], 600_000), 2);

        let w = world();
        for (id, minutes_ago) in [
            ("11111111-aaaa", 90),
            ("22222222-bbbb", 80),
            ("33333333-cccc", 70),
        ] {
            w.session(id, "acme-shop", 3, minutes_ago);
            w.append(
                id,
                serde_json::json!({"type": "user", "message": {"content": "x".repeat(250_000)}}),
            );
        }
        let mut batches: Vec<Vec<String>> = Vec::new();
        for _ in 0..2 {
            w.pass(MEMBER, &mut |_, batch| {
                batches.push(batch.iter().map(|p| p.item.session_id.clone()).collect());
                reply("nothing to file")
            });
        }
        assert_eq!(
            batches,
            [
                vec!["11111111-aaaa", "22222222-bbbb"],
                vec!["33333333-cccc"]
            ]
        );
    }

    #[test]
    fn a_tiny_condensed_share_of_a_large_slice_trips_the_wire() {
        assert!(tripwire(200_000, 90));
        assert!(!tripwire(200_000, 4_000));
        assert!(!tripwire(50_000, 10));
        // A healthy three-prompt session as measured on 2026-12-02: most of its bytes are bookkeeping.
        assert!(!tripwire(586_903, 1_056));
        assert!(tripwire(30_000_000, 10_000));

        let w = world();
        w.session("11111111-aaaa", "acme-shop", 3, 60);
        w.append(
            "11111111-aaaa",
            serde_json::json!({"type": "new-bookkeeping", "blob": "x".repeat(2_000_000)}),
        );
        w.pass(MEMBER, &mut |_, _| reply("nothing to file"));
        let runs = state::runs(&w.home);
        assert!(
            runs[0].tripped(),
            "{} of {}",
            runs[0].condensed_bytes,
            runs[0].raw_bytes
        );
    }

    #[test]
    fn a_session_with_nothing_new_stores_its_offset_and_spends_no_run() {
        let w = world();
        w.session("11111111-aaaa", "acme-shop", 3, 60);
        let read = w.transcript_len("11111111-aaaa");
        state::set_offset(&w.home, "11111111-aaaa", read).unwrap();
        w.append(
            "11111111-aaaa",
            serde_json::json!({"type": "turn-bookkeeping", "durationMs": 12}),
        );
        let mut calls = 0;
        let report = w.pass(MEMBER, &mut |_, _| {
            calls += 1;
            reply("nothing to file")
        });
        assert_eq!((calls, report), (0, PassReport::default()));
        assert!(w.queued().is_empty());
        assert!(w.transcript_len("11111111-aaaa") > read);
        assert_eq!(
            state::offset(&w.home, "11111111-aaaa"),
            w.transcript_len("11111111-aaaa")
        );
        assert!(state::runs(&w.home).is_empty());
    }

    #[test]
    fn a_session_that_keeps_failing_is_dropped_after_max_attempts() {
        let mut w = world();
        w.lane.max_attempts = 2;
        w.session("11111111-aaaa", "acme-shop", 3, 60);
        let mut now = at(NOW);
        let mut notes = Vec::new();
        for _ in 0..2 {
            notes = w
                .pass_at(now, MEMBER, &mut |_, _| {
                    Ok(EngineResult::failed("error_max_turns"))
                })
                .notes;
            now += Duration::hours(1);
        }
        assert_eq!(
            notes,
            vec![
                "gave up on 11111111-aaaa after 2 failed runs".to_string(),
                "run failed (error_max_turns): will retry".to_string()
            ]
        );
        assert!(w.queued().is_empty());
        assert_eq!(state::runs(&w.home).len(), 2);
    }

    #[test]
    fn a_run_refused_for_access_backs_off_without_using_up_an_attempt() {
        let mut w = world();
        w.lane.max_attempts = 2;
        let item = w.session("11111111-aaaa", "acme-shop", 3, 60);
        let refused = |status| {
            Ok(EngineResult {
                api_error_status: Some(status),
                ..EngineResult::failed("success")
            })
        };
        let mut now = at(NOW);
        for status in [401, 403, 429] {
            let report = w.pass_at(now, MEMBER, &mut |_, _| refused(status));
            assert_eq!(report.notes, ["run failed (success): will retry"]);
            assert_eq!(
                w.queued(),
                vec![QueueItem {
                    attempts: 0,
                    not_before: Some(now + Duration::minutes(10)),
                    ..item.clone()
                }],
                "HTTP {status} is an outage or a login, not a bad session"
            );
            now += Duration::hours(1);
        }
        w.pass_at(now, MEMBER, &mut |_, _| refused(500));
        assert_eq!(w.queued()[0].attempts, 1, "any other failure still counts");
    }

    #[test]
    fn sessions_of_a_failed_batch_retry_one_at_a_time() {
        let w = world();
        w.session("11111111-aaaa", "acme-shop", 3, 90);
        w.session("22222222-bbbb", "acme-shop", 3, 60);
        let mut batches: Vec<Vec<String>> = Vec::new();
        let mut now = at(NOW);
        for outcome in ["fail", "fail", "ok", "ok"] {
            w.pass_at(now, MEMBER, &mut |_, batch| {
                batches.push(batch.iter().map(|p| p.item.session_id.clone()).collect());
                if outcome == "ok" {
                    reply("nothing to file")
                } else {
                    Ok(EngineResult::failed("timeout"))
                }
            });
            now += Duration::minutes(15);
        }
        assert_eq!(
            batches,
            [
                vec!["11111111-aaaa", "22222222-bbbb"],
                vec!["11111111-aaaa"],
                vec!["22222222-bbbb"],
                vec!["11111111-aaaa"],
            ],
            "after the shared failure each session runs alone, and one failing again does not hold the other"
        );
        assert!(w.queued().is_empty());
    }

    #[test]
    fn an_offset_that_cannot_be_stored_backs_the_session_off() {
        let w = world();
        let item = w.session("11111111-aaaa", "acme-shop", 3, 60);
        std::fs::create_dir_all(w.home.state_dir()).unwrap();
        std::fs::write(w.home.state_dir().join("offsets"), "in the way").unwrap();
        let report = w.pass(MEMBER, &mut |_, _| reply("filed: a"));
        assert_eq!((report.runs, report.filed_sessions), (1, 0));
        assert!(report.write_failed);
        assert_eq!(report.notes.len(), 1);
        assert!(
            report.notes[0].starts_with("could not store the offset of 11111111-aaaa: "),
            "{}",
            report.notes[0]
        );
        assert_eq!(
            w.queued(),
            vec![QueueItem {
                attempts: 1,
                not_before: Some(at(NOW) + Duration::minutes(10)),
                ..item
            }],
            "no engine run every 30 s while the disk is full"
        );
    }

    fn read_only(dir: &Path, yes: bool) {
        use std::os::unix::fs::PermissionsExt;
        let mode = if yes { 0o500 } else { 0o700 };
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_disk_that_takes_no_writes_is_reported_and_ends_the_pass() {
        let w = world();
        let first = w.session("11111111-aaaa", "acme-shop", 3, 90);
        let second = w.session("22222222-bbbb", "other-repo", 3, 60);
        // The run log cannot be opened and the queue folder cannot be changed: a full disk.
        std::fs::write(w.home.root.join(".harness/logs"), "in the way").unwrap();
        read_only(&w.home.queue_dir(), true);
        let mut calls = 0;
        let report = w.pass(MEMBER, &mut |_, _| {
            calls += 1;
            Ok(EngineResult::failed("timeout"))
        });
        read_only(&w.home.queue_dir(), false);
        assert_eq!(calls, 1, "the second project gets no run in this pass");
        assert!(report.write_failed);
        let starts: Vec<&str> = report
            .notes
            .iter()
            .map(|n| n.split(": ").next().unwrap())
            .collect();
        assert_eq!(
            starts,
            [
                "could not log the run",
                "could not back off 11111111-aaaa",
                "run failed (timeout)"
            ]
        );
        assert_eq!(
            w.queued(),
            vec![first, second],
            "nothing was counted, so only the caller can stop the next run"
        );
        assert!(state::runs_today(&w.home, at(NOW)).is_empty());
    }

    #[test]
    fn a_run_log_that_cannot_be_written_is_reported_even_when_the_run_worked() {
        let w = world();
        w.session("11111111-aaaa", "acme-shop", 3, 90);
        w.session("22222222-bbbb", "other-repo", 3, 60);
        std::fs::write(w.home.root.join(".harness/logs"), "in the way").unwrap();
        let mut calls = 0;
        let report = w.pass(MEMBER, &mut |_, _| {
            calls += 1;
            reply("nothing to file")
        });
        assert_eq!((calls, report.filed_sessions), (1, 1));
        assert!(report.write_failed, "the daily cap did not count this run");
        assert_eq!(report.notes.len(), 1);
        assert!(
            report.notes[0].starts_with("could not log the run: "),
            "{:?}",
            report.notes
        );
        assert_eq!(w.queued().len(), 1, "the other project waits");
    }

    #[test]
    fn a_paused_daemon_does_nothing() {
        let w = world();
        let item = w.session("11111111-aaaa", "acme-shop", 3, 60);
        std::fs::create_dir_all(w.home.state_dir()).unwrap();
        std::fs::write(w.home.state_dir().join("paused"), "").unwrap();
        let mut calls = 0;
        let report = w.pass(MEMBER, &mut |_, _| {
            calls += 1;
            reply("nothing to file")
        });
        assert_eq!((calls, report), (0, PassReport::default()));
        assert_eq!(w.queued(), vec![item]);
    }

    #[test]
    fn a_pause_during_a_run_stops_the_next_one_from_starting() {
        let w = world();
        w.session("11111111-aaaa", "acme-shop", 3, 90);
        let later = w.session("22222222-bbbb", "acme-docs", 3, 60);
        let paused = w.home.state_dir().join("paused");
        let mut calls = 0;
        let report = w.pass(Some(&["acme-shop", "acme-docs"]), &mut |_, _| {
            calls += 1;
            std::fs::create_dir_all(paused.parent().unwrap()).unwrap();
            std::fs::write(&paused, "").unwrap();
            reply("nothing to file")
        });
        assert_eq!((calls, report.runs), (1, 1));
        assert_eq!(w.queued(), vec![later]);
    }

    #[test]
    fn an_item_that_is_not_due_yet_is_left_alone() {
        let w = world();
        let item = w.session("11111111-aaaa", "acme-shop", 3, 9);
        let mut calls = 0;
        let report = w.pass(None, &mut |_, _| {
            calls += 1;
            reply("nothing to file")
        });
        assert_eq!((calls, report), (0, PassReport::default()));
        assert_eq!(w.queued(), vec![item]);
    }

    #[test]
    fn sessions_of_one_project_share_one_run() {
        let w = world();
        w.session("22222222-bbbb", "acme-shop", 3, 60);
        w.session("11111111-aaaa", "acme-shop", 4, 90);
        let mut batches = Vec::new();
        let report = w.pass(MEMBER, &mut |_, batch| {
            batches.push(
                batch
                    .iter()
                    .map(|p| (p.item.session_id.clone(), p.user_prompts))
                    .collect::<Vec<_>>(),
            );
            reply("filed: a\nfiled: b")
        });
        assert_eq!(
            batches,
            vec![vec![
                ("11111111-aaaa".to_string(), 4),
                ("22222222-bbbb".to_string(), 3)
            ]],
            "one run, oldest session first"
        );
        assert_eq!((report.runs, report.filed_sessions), (1, 2));
        for id in ["11111111-aaaa", "22222222-bbbb"] {
            assert_eq!(state::offset(&w.home, id), w.transcript_len(id));
        }
        assert_eq!(state::runs(&w.home)[0].sessions.len(), 2);
    }

    fn signal_records(w: &World) -> Vec<(String, SessionSignals)> {
        let mut found: Vec<(String, SessionSignals)> = std::fs::read_dir(w.home.signals_dir())
            .unwrap()
            .map(|e| e.unwrap())
            .map(|e| {
                let text = std::fs::read_to_string(e.path()).unwrap();
                (
                    e.file_name().into_string().unwrap(),
                    serde_json::from_str(&text).unwrap(),
                )
            })
            .collect();
        found.sort_by_key(|(_, record)| record.from_offset);
        found
    }

    #[test]
    fn a_prepared_session_leaves_a_signal_record_even_when_the_engine_fails() {
        use harness_core::signals::{Signal, SignalKind};
        let w = world();
        w.session("11111111-aaaa", "acme-shop", 3, 60);
        for (id, command, error) in [
            (
                "t1",
                "cargo test -p orders --features postgres",
                Some("Exit code 101\nerror: no such feature: postgres"),
            ),
            ("t2", "cargo test -p orders --features db", None),
        ] {
            w.append(
                "11111111-aaaa",
                serde_json::json!({"type": "assistant", "message": {"content": [
                    {"type": "tool_use", "id": id, "name": "Bash", "input": {"command": command}}
                ]}}),
            );
            w.append(
                "11111111-aaaa",
                serde_json::json!({"type": "user", "message": {"content": [
                    {"type": "tool_result", "tool_use_id": id, "content": error.unwrap_or("14 passed"), "is_error": error.is_some()}
                ]}}),
            );
        }
        let report = w.pass(MEMBER, &mut |_, _| Ok(EngineResult::failed("timeout")));
        assert_eq!((report.runs, report.filed_sessions), (1, 0));
        assert_eq!(
            signal_records(&w),
            vec![(
                "11111111-aaaa-0.json".to_string(),
                SessionSignals {
                    session_id: "11111111-aaaa".into(),
                    project: "acme-shop".into(),
                    from_offset: 0,
                    at: at(NOW),
                    user_prompts: 3,
                    signals: vec![Signal {
                        kind: SignalKind::RediscoveredFact,
                        fingerprint: "bash:cargo test:error: no such feature: postgres".into(),
                        count: 1,
                        example: "cargo test -p orders --features postgres ⇒ cargo test -p orders --features db".into(),
                    }],
                }
            )]
        );
    }

    #[test]
    fn a_session_with_no_signals_still_leaves_a_record_and_so_does_each_later_part() {
        let w = world();
        let item = w.session("11111111-aaaa", "acme-shop", 3, 60);
        w.pass(MEMBER, &mut |_, _| reply("nothing to file"));
        let first_part = w.transcript_len("11111111-aaaa");
        w.append(
            "11111111-aaaa",
            serde_json::json!({"type": "user", "message": {"content": "one more thing"}}),
        );
        queue::write(&w.home.queue_dir(), &item).unwrap();
        let later = at(NOW) + Duration::hours(1);
        w.pass_at(later, MEMBER, &mut |_, _| reply("nothing to file"));

        let part = |from_offset, at, user_prompts| SessionSignals {
            session_id: "11111111-aaaa".into(),
            project: "acme-shop".into(),
            from_offset,
            at,
            user_prompts,
            signals: vec![],
        };
        assert_eq!(
            signal_records(&w),
            vec![
                ("11111111-aaaa-0.json".to_string(), part(0, at(NOW), 3)),
                (
                    format!("11111111-aaaa-{first_part}.json"),
                    part(first_part, later, 1)
                ),
            ]
        );
    }

    #[test]
    fn signals_that_cannot_be_written_are_a_note_and_the_run_goes_on() {
        let w = world();
        w.session("11111111-aaaa", "acme-shop", 3, 60);
        std::fs::create_dir_all(w.home.root.join(".harness")).unwrap();
        std::fs::write(w.home.signals_dir(), "a file where the folder should be").unwrap();
        let report = w.pass(MEMBER, &mut |_, _| reply("nothing to file"));
        assert_eq!((report.runs, report.filed_sessions), (1, 1));
        assert_eq!(report.notes.len(), 1);
        assert!(
            report.notes[0].starts_with("could not write the signals of 11111111-aaaa: "),
            "{:?}",
            report.notes
        );
    }
}

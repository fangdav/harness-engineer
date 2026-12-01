use crate::{
    adapters::engine::EngineResult,
    daemon::{
        fast_lane::{self, Prepared},
        queue::{self, QueueItem},
        state::{self, RunRecord},
    },
    settings::{FastLane, Home},
};
use chrono::{DateTime, Duration, Utc};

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
    if state::is_paused(home) {
        return report;
    }
    let queue_dir = home.queue_dir();
    for batch in due_batches(queue::read_all(&queue_dir), now, lane.debounce_secs) {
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
            match fast_lane::prepare(home, item, &lane.condenser) {
                Ok(Some(p)) => ready.push(p),
                Ok(None) => {
                    let _ = queue::remove_if_unchanged(&queue_dir, item);
                    report
                        .notes
                        .push(format!("transcript gone, dropped {}", item.session_id));
                }
                Err(e) => report.notes.push(format!(
                    "could not read the transcript of {}: {e}",
                    item.session_id
                )),
            }
        }
        if ready.is_empty() {
            continue;
        }
        let result = engine(&batch.project, &ready).unwrap_or_else(|e| {
            report.notes.push(format!("engine did not start: {e}"));
            EngineResult::failed("spawn_failed")
        });
        report.runs += 1;
        let _ = state::append_run(
            home,
            &RunRecord {
                at: now,
                project: batch.project.clone(),
                sessions: ready.iter().map(|p| p.item.session_id.clone()).collect(),
                raw_bytes: ready.iter().map(|p| p.raw_bytes).sum(),
                condensed_bytes: ready.iter().map(|p| p.text.len() as u64).sum(),
                tripwire: false,
                engine: result.clone(),
            },
        );
        if result.ok() {
            for p in &ready {
                // Offset first, then the delete: a crash between them leaves an item with nothing new in it.
                if state::set_offset(home, &p.item.session_id, p.new_offset).is_ok() {
                    let _ = queue::remove_if_unchanged(&queue_dir, &p.item);
                }
            }
            report.filed_sessions += ready.len();
        } else {
            for p in &ready {
                let mut retry = p.item.clone();
                retry.attempts += 1;
                retry.not_before = Some(now + backoff(p.item.attempts));
                // Only if the hook has not re-queued it meanwhile; a fresh item starts clean.
                if queue::remove_if_unchanged(&queue_dir, &p.item).unwrap_or(false) {
                    let _ = queue::write(&queue_dir, &retry);
                }
            }
            report
                .notes
                .push(format!("run failed ({}): will retry", result.subtype));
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
            let projects: Option<Vec<String>> =
                member_of.map(|p| p.iter().map(|s| s.to_string()).collect());
            run_pass(
                &PassInput {
                    home: &self.home,
                    lane: &self.lane,
                    now: at(NOW),
                    member_of: projects.as_deref(),
                },
                engine,
            )
        }

        fn queued(&self) -> Vec<QueueItem> {
            queue::read_all(&self.home.queue_dir())
        }
    }

    const MEMBER: Option<&[&str]> = Some(&["acme-shop", "other-repo"]);

    fn reply(text: &str) -> anyhow::Result<EngineResult> {
        Ok(EngineResult {
            exit_ok: true,
            is_error: false,
            subtype: "success".into(),
            num_turns: 3,
            total_cost_usd: 0.02,
            duration_ms: 900,
            result: text.into(),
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
                notes: vec![]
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
                notes: vec!["run failed (error_max_turns): will retry".into()]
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
                notes: vec!["server unreachable: queue kept".into()]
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
}

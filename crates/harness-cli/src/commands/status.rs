use crate::{
    commands::slow,
    daemon::{pass, queue, state},
    launchd,
    process::Runner,
    settings::{self, Home},
};
use chrono::{DateTime, NaiveDate, Utc};
use harness_core::text::cut;

const TRIPWIRE_WINDOW: usize = 10;
/// How many bookkeeping lines of the last nightly run are shown after the ones that matter.
const NIGHTLY_ACTIONS: usize = 5;
/// A model's reply and a nightly log line are as long as their writer made them.
const LINE_CHARS: usize = 200;
const TRIPWIRE_WARNING: &str = "condensed output is far smaller than usual; run `harness doctor`";
const UNREADABLE_WARNING: &str =
    "a large transcript held too few readable prompts; run `harness doctor`";

fn warnings(s: &Status) -> Vec<&'static str> {
    [
        s.tripwire.then_some(TRIPWIRE_WARNING),
        s.unreadable.then_some(UNREADABLE_WARNING),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// What `harness status` shows. Counts, costs and memory names only (rule 2).
#[derive(Debug, PartialEq)]
pub struct Status {
    pub paused: bool,
    pub daemon_loaded: bool,
    pub waiting: usize,
    pub due: usize,
    pub retrying: usize,
    pub runs_today: usize,
    pub daily_cap: u32,
    pub cost_today_usd: f64,
    /// When, project, whether it succeeded, and what it filed or why it failed.
    pub last_run: Option<(DateTime<Utc>, String, bool, String)>,
    pub tripwire: bool,
    /// A session was dropped in the last day because its large transcript held no prompts.
    pub unreadable: bool,
    /// The local date of the last nightly run the daemon started.
    pub nightly_last: Option<NaiveDate>,
    /// What the last nightly run did, the most important first.
    pub nightly_actions: Vec<slow::Recent>,
}

pub fn gather(home: &Home, now: DateTime<Utc>, run: &mut Runner<'_>) -> anyhow::Result<Status> {
    let lane = settings::load_fast_lane(home)?;
    let queued = queue::read_all(&home.queue_dir());
    let today = state::runs_today(home, now);
    let runs = state::runs(home);
    Ok(Status {
        paused: state::is_paused(home),
        daemon_loaded: launchd::domain(home).is_ok_and(|domain| {
            run(
                "launchctl",
                &["print".into(), format!("{domain}/{}", launchd::LABEL)],
            )
            .is_ok()
        }),
        waiting: queued.len(),
        retrying: queued.iter().filter(|i| i.attempts > 0).count(),
        due: pass::due_batches(queued, now, lane.debounce_secs)
            .iter()
            .map(|b| b.items.len())
            .sum(),
        runs_today: today.len(),
        daily_cap: lane.daily_cap,
        // Not `sum()`: an empty f64 sum is -0.0, which prints as "$-0.00".
        cost_today_usd: today
            .iter()
            .fold(0.0, |total, r| total + r.engine.total_cost_usd),
        last_run: runs.last().map(|r| {
            let said = match (r.engine.failure(), r.engine.api_error_status) {
                (Some(_), Some(status)) => format!("HTTP {status}"),
                (Some(why), None) => why.to_string(),
                (None, _) => r.engine.result.replace('\n', "; "),
            };
            (
                r.at,
                r.project.clone(),
                r.engine.ok(),
                cut(&said, LINE_CHARS),
            )
        }),
        tripwire: runs
            .iter()
            .rev()
            .take(TRIPWIRE_WINDOW)
            .any(state::RunRecord::tripped),
        unreadable: state::format_doubt(home, now),
        nightly_last: state::nightly_last(home),
        nightly_actions: slow::recent_actions(home, NIGHTLY_ACTIONS)
            .into_iter()
            .map(|action| slow::Recent {
                project: cut(&action.project, LINE_CHARS),
                what: cut(&action.what, LINE_CHARS),
                detail: cut(&action.detail, LINE_CHARS),
            })
            .collect(),
    })
}

pub fn render(s: &Status) -> String {
    let daemon = if !s.daemon_loaded {
        "not running (run `harness setup`)"
    } else if s.paused {
        "paused (run `harness resume`)"
    } else {
        "running"
    };
    let mut out = format!("daemon     {daemon}\nqueue      {} waiting", s.waiting);
    if s.waiting > 0 {
        out.push_str(&format!(
            " ({} due now, {} retrying after a failure)",
            s.due, s.retrying
        ));
    }
    out.push_str(&format!(
        "\ntoday      {} of {} runs, reported cost ${:.2}\n",
        s.runs_today, s.daily_cap, s.cost_today_usd
    ));
    if let Some((at, project, ok, said)) = &s.last_run {
        out.push_str(&format!(
            "last run   {} UTC  {project}  {}  {said}\n",
            at.format("%Y-%m-%d %H:%M"),
            if *ok { "ok" } else { "failed" }
        ));
    }
    for warning in warnings(s) {
        out.push_str(&format!("warning    {warning}\n"));
    }
    if s.nightly_last.is_some() || !s.nightly_actions.is_empty() {
        out.push_str(&match s.nightly_last {
            Some(day) => format!("nightly    last started by the daemon on {day}\n"),
            None => "nightly    not started by the daemon yet\n".to_string(),
        });
        for action in &s.nightly_actions {
            out.push_str(&format!("           {}\n", action.line()));
        }
    }
    out
}

/// What `harness status --json` prints, for the menu-bar app (04 spec §4). The same facts as
/// `render`, so the terminal and the app agree.
pub fn json(s: &Status) -> serde_json::Value {
    let daemon = if !s.daemon_loaded {
        "not_running"
    } else if s.paused {
        "paused"
    } else {
        "running"
    };
    let warnings = warnings(s);
    serde_json::json!({
        "daemon": daemon,
        "paused": s.paused,
        "waiting": s.waiting,
        "due": s.due,
        "retrying": s.retrying,
        "runs_today": s.runs_today,
        "daily_cap": s.daily_cap,
        "cost_today_usd": s.cost_today_usd,
        // Whole seconds: the app's date reader is only known to read that form (04 spec §4).
        "last_run": s.last_run.as_ref().map(|(at, project, ok, said)| serde_json::json!({
            "at": at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            "project": project,
            "ok": ok,
            "said": said,
        })),
        "warnings": warnings,
        "nightly_last": s.nightly_last.map(|day| day.to_string()),
        "nightly_actions": s.nightly_actions.iter().map(|a| serde_json::json!({
            "project": a.project, "what": a.what, "detail": a.detail, "level": a.level(),
        })).collect::<Vec<_>>(),
    })
}

/// Stops the daemon from starting engine runs. Hooks keep queuing, so nothing is lost.
pub fn pause(home: &Home) -> std::io::Result<()> {
    std::fs::create_dir_all(home.state_dir())?;
    std::fs::write(home.state_dir().join("paused"), "")
}

pub fn resume(home: &Home) -> std::io::Result<()> {
    match std::fs::remove_file(home.state_dir().join("paused")) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{adapters::engine::EngineResult, daemon::queue::QueueItem};
    use chrono::Duration;

    fn status() -> Status {
        Status {
            paused: false,
            daemon_loaded: true,
            waiting: 2,
            due: 1,
            retrying: 1,
            runs_today: 3,
            daily_cap: 20,
            cost_today_usd: 0.42,
            last_run: Some((
                "2026-12-02T10:14:00Z".parse().unwrap(),
                "acme-shop".into(),
                true,
                "filed: orders-tests-need-db-feature".into(),
            )),
            tripwire: false,
            unreadable: false,
            nightly_last: Some("2026-12-02".parse().unwrap()),
            nightly_actions: vec![
                action(
                    "effect",
                    "#14: helped (failed in 3 of 5 sessions before the merge, 0 of 10 after)",
                ),
                action("skipped", "in PR #12 (closed)"),
            ],
        }
    }

    fn action(what: &str, detail: &str) -> slow::Recent {
        slow::Recent {
            project: "acme-shop".into(),
            what: what.into(),
            detail: detail.into(),
        }
    }

    #[test]
    fn json_is_exactly_what_the_menu_bar_app_decodes() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../menubar/Tests/HarnessMenuBarTests/Fixtures/status.json"
        ))
        .unwrap();
        assert_eq!(json(&status()), fixture);
    }

    #[test]
    fn json_says_not_running_before_paused_and_keeps_whole_seconds() {
        let paused = json(&Status {
            paused: true,
            ..status()
        });
        assert_eq!(paused["daemon"], "paused");
        assert_eq!(paused["paused"], true);
        let got = json(&Status {
            paused: true,
            daemon_loaded: false,
            tripwire: true,
            unreadable: false,
            last_run: Some((
                "2026-12-02T10:14:00.039188Z".parse().unwrap(),
                "acme-shop".into(),
                false,
                "HTTP 403".into(),
            )),
            nightly_last: None,
            nightly_actions: vec![],
            ..status()
        });
        assert_eq!(
            got,
            serde_json::json!({
                "daemon": "not_running",
                "paused": true,
                "waiting": 2,
                "due": 1,
                "retrying": 1,
                "runs_today": 3,
                "daily_cap": 20,
                "cost_today_usd": 0.42,
                "last_run": {"at": "2026-12-02T10:14:00Z", "project": "acme-shop", "ok": false, "said": "HTTP 403"},
                "warnings": ["condensed output is far smaller than usual; run `harness doctor`"],
                "nightly_last": null,
                "nightly_actions": [],
            })
        );
        let never = json(&Status {
            last_run: None,
            ..status()
        });
        assert_eq!(never["last_run"], serde_json::Value::Null);
    }

    #[test]
    fn the_nightly_run_gets_a_line_and_its_last_actions() {
        let with = render(&Status {
            nightly_last: Some("2026-12-02".parse().unwrap()),
            nightly_actions: vec![
                action("skipped", "in PR #12 (closed)"),
                action("opened", "https://github.com/acme/shop/pull/15"),
            ],
            ..status()
        });
        assert!(
            with.ends_with(
                "nightly    last started by the daemon on 2026-12-02\n           \
                 acme-shop skipped: in PR #12 (closed)\n           \
                 acme-shop opened: https://github.com/acme/shop/pull/15\n"
            ),
            "{with}"
        );
        let by_hand = render(&Status {
            nightly_last: None,
            nightly_actions: vec![action("skipped", "no eligible kind")],
            ..status()
        });
        assert!(
            by_hand.ends_with(
                "nightly    not started by the daemon yet\n           acme-shop skipped: no eligible kind\n"
            ),
            "{by_hand}"
        );
    }

    #[test]
    fn status_reads_like_this() {
        assert_eq!(
            render(&status()),
            "daemon     running\n\
             queue      2 waiting (1 due now, 1 retrying after a failure)\n\
             today      3 of 20 runs, reported cost $0.42\n\
             last run   2026-12-02 10:14 UTC  acme-shop  ok  filed: orders-tests-need-db-feature\n\
             nightly    last started by the daemon on 2026-12-02\n           \
             acme-shop effect: #14: helped (failed in 3 of 5 sessions before the merge, 0 of 10 after)\n           \
             acme-shop skipped: in PR #12 (closed)\n"
        );
    }

    #[test]
    fn paused_not_loaded_and_tripwire_each_get_a_plain_line() {
        let paused = render(&Status {
            paused: true,
            ..status()
        });
        assert!(
            paused.starts_with("daemon     paused (run `harness resume`)\n"),
            "{paused}"
        );
        let fresh = render(&Status {
            paused: true,
            daemon_loaded: false,
            waiting: 0,
            due: 0,
            retrying: 0,
            runs_today: 0,
            cost_today_usd: 0.0,
            last_run: None,
            nightly_last: None,
            nightly_actions: vec![],
            ..status()
        });
        assert_eq!(
            fresh,
            "daemon     not running (run `harness setup`)\n\
             queue      0 waiting\n\
             today      0 of 20 runs, reported cost $0.00\n"
        );
        let tripped = render(&Status {
            tripwire: true,
            unreadable: false,
            nightly_last: None,
            nightly_actions: vec![],
            last_run: Some((
                "2026-12-02T10:14:00Z".parse().unwrap(),
                "acme-shop".into(),
                false,
                "memory unavailable".into(),
            )),
            ..status()
        });
        assert!(
            tripped.ends_with(
                "last run   2026-12-02 10:14 UTC  acme-shop  failed  memory unavailable\n\
                 warning    condensed output is far smaller than usual; run `harness doctor`\n"
            ),
            "{tripped}"
        );
    }

    fn temp_home() -> (tempfile::TempDir, Home) {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        (dir, home)
    }

    #[test]
    fn pause_then_resume_creates_and_removes_the_marker_and_both_are_safe_to_repeat() {
        let (_dir, home) = temp_home();
        resume(&home).unwrap();
        assert!(!state::is_paused(&home));
        pause(&home).unwrap();
        pause(&home).unwrap();
        assert!(state::is_paused(&home));
        resume(&home).unwrap();
        resume(&home).unwrap();
        assert!(!state::is_paused(&home));
    }

    #[test]
    fn gather_reads_the_queue_the_run_log_and_launchd() {
        let (_dir, home) = temp_home();
        let now: DateTime<Utc> = "2026-12-02T20:00:00Z".parse().unwrap();
        let mut not_loaded = |_: &str, _: &[String]| -> anyhow::Result<String> {
            anyhow::bail!("launchctl print failed: Could not find service")
        };
        assert_eq!(
            render(&gather(&home, now, &mut not_loaded).unwrap()),
            "daemon     not running (run `harness setup`)\n\
             queue      0 waiting\n\
             today      0 of 20 runs, reported cost $0.00\n"
        );

        let item = |id: &str, minutes_ago: i64, attempts: u32| QueueItem {
            session_id: id.into(),
            transcript_path: format!("/tmp/{id}.jsonl").into(),
            cwd: "/tmp/acme-shop".into(),
            project: "acme-shop".into(),
            enqueued_at: now - Duration::minutes(minutes_ago),
            attempts,
            not_before: (attempts > 0).then(|| now + Duration::minutes(5)),
        };
        for i in [
            item("11111111-aaaa", 60, 0),
            item("22222222-bbbb", 2, 0),
            item("33333333-cccc", 90, 1),
        ] {
            queue::write(&home.queue_dir(), &i).unwrap();
        }
        let run_at = |hours_ago: i64, cost: f64, tripwire: bool, engine: EngineResult| {
            state::append_run(
                &home,
                &state::RunRecord {
                    at: now - Duration::hours(hours_ago),
                    project: "acme-shop".into(),
                    sessions: vec!["00000000-0000".into()],
                    raw_bytes: 200_000,
                    condensed_bytes: if tripwire { 50 } else { 300 },
                    engine: EngineResult {
                        total_cost_usd: cost,
                        ..engine
                    },
                },
            )
            .unwrap()
        };
        let filed = |text: &str| EngineResult {
            exit_ok: true,
            subtype: "success".into(),
            result: text.into(),
            ..EngineResult::default()
        };
        run_at(24, 9.0, true, filed("nothing to file"));
        run_at(1, 0.25, false, EngineResult::failed("error_max_turns"));
        let last = render(&gather(&home, now, &mut not_loaded).unwrap());
        assert!(
            last.contains("  acme-shop  failed  error_max_turns\n"),
            "{last}"
        );
        let blocked = EngineResult {
            is_error: true,
            api_error_status: Some(403),
            ..filed("")
        };
        run_at(1, 0.0, false, blocked);
        let last = render(&gather(&home, now, &mut not_loaded).unwrap());
        assert!(last.contains("  acme-shop  failed  HTTP 403\n"), "{last}");
        run_at(0, 0.5, false, filed("filed: a\nsuperseded: b -> c"));
        pause(&home).unwrap();
        state::set_nightly_last(&home, "2026-12-01".parse().unwrap()).unwrap();
        std::fs::write(
            home.logs_dir().join("nightly.jsonl"),
            "{\"at\":\"2026-12-01T03:00:00Z\",\"project\":\"acme-shop\",\"what\":\"skipped\",\"detail\":\"no eligible kind\"}\n\
             {\"project\":\"acme-shop\",\"what\":\"counts\",\"detail\":\"a line with no time\"}\n",
        )
        .unwrap();
        let mut asked = Vec::new();
        let mut loaded = |cmd: &str, args: &[String]| {
            asked.push(format!("{cmd} {}", args[0]));
            Ok(String::new())
        };
        let got = gather(&home, now, &mut loaded).unwrap();
        assert_eq!(asked, ["launchctl print"]);
        assert_eq!(
            got,
            Status {
                paused: true,
                daemon_loaded: true,
                waiting: 3,
                due: 1,
                retrying: 1,
                runs_today: 3,
                daily_cap: 20,
                cost_today_usd: 0.75,
                last_run: Some((
                    now,
                    "acme-shop".into(),
                    true,
                    "filed: a; superseded: b -> c".into()
                )),
                tripwire: true,
                unreadable: false,
                nightly_last: Some("2026-12-01".parse().unwrap()),
                nightly_actions: vec![action("skipped", "no eligible kind")],
            }
        );
    }

    #[test]
    fn a_warning_stored_under_an_older_threshold_is_not_shown() {
        let (_dir, home) = temp_home();
        std::fs::create_dir_all(home.logs_dir()).unwrap();
        // The sizes of the real run of 2026-12-02: 0.18% of the raw size, flagged when the limit
        // was 0.2%, and written with the flag that records carried then.
        let mut line = serde_json::to_value(state::RunRecord {
            at: "2026-12-02T06:38:00Z".parse().unwrap(),
            project: "acme-shop".into(),
            sessions: vec!["00000000-0000".into()],
            raw_bytes: 586_903,
            condensed_bytes: 1_056,
            engine: EngineResult {
                exit_ok: true,
                subtype: "success".into(),
                result: "nothing to file".into(),
                ..EngineResult::default()
            },
        })
        .unwrap();
        line["tripwire"] = true.into();
        std::fs::write(home.logs_dir().join("runs.jsonl"), format!("{line}\n")).unwrap();
        let mut loaded = |_: &str, _: &[String]| Ok(String::new());
        let got = gather(&home, "2026-12-07T20:00:00Z".parse().unwrap(), &mut loaded).unwrap();
        assert_eq!(got.last_run.unwrap().3, "nothing to file");
        assert!(!got.tripwire);
    }

    #[test]
    fn a_session_dropped_as_unreadable_warns_for_a_day() {
        let (_dir, home) = temp_home();
        let now: DateTime<Utc> = "2026-12-02T20:00:00Z".parse().unwrap();
        let mut loaded = |_: &str, _: &[String]| Ok(String::new());
        assert!(!gather(&home, now, &mut loaded).unwrap().unreadable);
        state::mark_format_doubt(&home, now).unwrap();
        let soon = gather(&home, now + Duration::hours(23), &mut loaded).unwrap();
        assert!(soon.unreadable && !soon.tripwire);
        assert!(render(&soon).ends_with(&format!("warning    {UNREADABLE_WARNING}\n")));
        assert_eq!(
            json(&soon)["warnings"],
            serde_json::json!([UNREADABLE_WARNING])
        );
        let later = gather(&home, now + Duration::hours(25), &mut loaded).unwrap();
        assert!(!later.unreadable);
    }

    #[test]
    fn a_long_reply_or_nightly_line_is_cut_and_loses_its_control_characters() {
        let (_dir, home) = temp_home();
        let now: DateTime<Utc> = "2026-12-02T20:00:00Z".parse().unwrap();
        state::append_run(
            &home,
            &state::RunRecord {
                at: now,
                project: "acme-shop".into(),
                sessions: vec!["00000000-0000".into()],
                raw_bytes: 200_000,
                condensed_bytes: 300,
                engine: EngineResult {
                    exit_ok: true,
                    subtype: "success".into(),
                    result: format!("filed: \u{1b}[31ma{}", "x".repeat(5000)),
                    ..EngineResult::default()
                },
            },
        )
        .unwrap();
        let line = serde_json::json!({"at": "2026-12-02T03:00:00Z", "project": "acme-shop", "what": "skipped",
            "detail": format!("\u{1b}]0;title\u{7}{}", "y".repeat(5000))});
        std::fs::write(home.logs_dir().join("nightly.jsonl"), format!("{line}\n")).unwrap();
        let mut loaded = |_: &str, _: &[String]| Ok(String::new());
        let got = gather(&home, now, &mut loaded).unwrap();
        let said = got.last_run.unwrap().3;
        assert_eq!(said, format!("filed:  [31ma{}", "x".repeat(187)));
        assert_eq!(
            got.nightly_actions,
            [action("skipped", &format!(" ]0;title {}", "y".repeat(190)))]
        );
    }
}

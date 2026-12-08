//! Finds friction in one parsed session, and decides which friction has come back often enough
//! to propose a change for. Pure: no clock, no files, no model.

use crate::{condenser::Entry, hash::sha256_hex, secrets};
use chrono::{DateTime, Duration, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

const EXAMPLE_CHARS: usize = 300;
const CLASS_CHARS: usize = 80;
const FINGERPRINT_CHARS: usize = 200;
const CANDIDATE_EXAMPLES: usize = 3;

/// Declared strongest evidence first: a candidate lists its kinds and examples in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalKind {
    RediscoveredFact,
    UserCorrection,
    RepeatedToolFailure,
    Revert,
}

impl SignalKind {
    pub const ALL: [SignalKind; 4] = [
        SignalKind::RediscoveredFact,
        SignalKind::UserCorrection,
        SignalKind::RepeatedToolFailure,
        SignalKind::Revert,
    ];

    /// Only these hold a working form to write down, so only these can start a proposal.
    fn starts_proposals(self) -> bool {
        matches!(
            self,
            SignalKind::RediscoveredFact | SignalKind::UserCorrection
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signal {
    pub kind: SignalKind,
    /// The same friction gives the same string on any laptop. Empty means counted, never a candidate.
    pub fingerprint: String,
    pub count: u32,
    pub example: String,
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("pattern literal is a valid regex")
}
static CORRECTION: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^(no|nope|don'?t|do not|stop|wrong|that'?s wrong|actually|i said|i told you|undo|revert that)\b",
    )
});
static REVERT: LazyLock<Regex> =
    LazyLock::new(|| re(r"\bgit\s+(revert|reset\s+--hard|restore|checkout\s+--)(?:\s|$)"));
static EXIT_CODE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^exit code \d+$"));
static ABS_PATH: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(^|[\s'"`(=:])(?:~|/)[\w.@-]*(?:/[\w.@-]+)+"#));
static DIGITS: LazyLock<Regex> = LazyLock::new(|| re(r"\d+"));
static HOME: LazyLock<Regex> = LazyLock::new(|| re(r"/(?:Users|home)/[^/\s]+/"));
static BACKTICKED: LazyLock<Regex> = LazyLock::new(|| re(r"`([^`]+)`"));

/// `cd api && SHOP_ENV=test cargo test -p orders` -> `cargo test`.
fn command_key(command: &str) -> Option<String> {
    let segment = command
        .split("&&")
        .map(str::trim)
        .find(|s| !s.is_empty() && !s.starts_with("cd "))?;
    let mut words = segment
        .split_whitespace()
        .skip_while(|w| w.contains('=') && !w.starts_with('-'));
    let program = words.next()?.rsplit('/').next()?;
    if !program.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        return None;
    }
    let sub = words
        .next()
        .filter(|w| w.starts_with(|c: char| c.is_ascii_alphabetic()));
    Some(match sub {
        Some(sub) => format!("{program} {sub}"),
        None => program.to_string(),
    })
}

/// A fingerprint goes into a branch name's hash, a state file and a pull request body, so it has
/// a top length. A longer one keeps its start and ends in a hash of the whole, so two long
/// commands that start alike stay two fingerprints.
fn capped(fingerprint: String) -> String {
    if fingerprint.chars().count() <= FINGERPRINT_CHARS {
        return fingerprint;
    }
    let start: String = fingerprint.chars().take(FINGERPRINT_CHARS - 9).collect();
    format!("{start}:{}", &sha256_hex(&fingerprint)[..8])
}

fn error_class(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !EXIT_CODE.is_match(l))
        .unwrap_or_default()
        .to_lowercase();
    let line = ABS_PATH.replace_all(&line, "${1}<path>");
    DIGITS
        .replace_all(&line, "N")
        .chars()
        .take(CLASS_CHARS)
        .collect()
}

fn redact(example: &str) -> String {
    HOME.replace_all(example, "~/")
        .chars()
        .take(EXAMPLE_CHARS)
        .collect()
}

pub fn detect(entries: &[Entry]) -> Vec<Signal> {
    let mut found: Vec<Signal> = Vec::new();
    let mut add = |kind: SignalKind, fingerprint: String, example: &str| match found
        .iter_mut()
        .find(|s| s.kind == kind && s.fingerprint == fingerprint)
    {
        Some(s) => s.count += 1,
        None => found.push(Signal {
            kind,
            fingerprint,
            count: 1,
            example: redact(example),
        }),
    };
    // Failed calls still waiting for a working form: (command key, fingerprint, command).
    let mut open: Vec<(String, String, String)> = Vec::new();
    let mut failures: Vec<(String, String)> = Vec::new();
    let mut agent_acted = false;
    for entry in entries {
        match entry {
            Entry::Tool {
                name,
                input,
                result,
            } => {
                agent_acted = true;
                let (Some(command), Some(result)) =
                    (input["command"].as_str().filter(|_| name == "Bash"), result)
                else {
                    continue;
                };
                if let Some(m) = REVERT.captures(command) {
                    let verb = m[1].split_whitespace().next().unwrap_or_default();
                    add(SignalKind::Revert, String::new(), &format!("git {verb}"));
                }
                let Some(key) = command_key(command) else {
                    continue;
                };
                if result.is_error {
                    let fingerprint = capped(format!("bash:{key}:{}", error_class(&result.text)));
                    failures.push((fingerprint.clone(), command.to_string()));
                    open.push((key, fingerprint, command.to_string()));
                } else if let Some(i) = open
                    .iter()
                    .position(|(k, _, failed)| *k == key && failed != command)
                {
                    let (_, fingerprint, failed) = open.remove(i);
                    add(
                        SignalKind::RediscoveredFact,
                        fingerprint,
                        &format!("{failed} ⇒ {command}"),
                    );
                }
            }
            Entry::Claude(_) => agent_acted = true,
            Entry::You(text) if agent_acted && CORRECTION.is_match(text.trim_start()) => {
                let fingerprint = BACKTICKED
                    .captures_iter(text)
                    .find_map(|c| command_key(&c[1]))
                    .map(|key| capped(format!("correction:{key}")))
                    .unwrap_or_default();
                add(SignalKind::UserCorrection, fingerprint, text.trim());
            }
            _ => {}
        }
    }
    for (i, (fingerprint, command)) in failures.iter().enumerate() {
        if failures[..i].iter().any(|(f, _)| f == fingerprint) {
            continue;
        }
        let times = failures.iter().filter(|(f, _)| f == fingerprint).count() as u32;
        if times >= 2 {
            found.push(Signal {
                kind: SignalKind::RepeatedToolFailure,
                fingerprint: fingerprint.clone(),
                count: times,
                example: redact(command),
            });
        }
    }
    found.retain(holds_no_secret);
    found
}

/// Asked again when a stored record is read: the scanner learns patterns after records are written.
pub fn holds_no_secret(s: &Signal) -> bool {
    secrets::scan(&s.fingerprint).is_empty() && secrets::scan(&s.example).is_empty()
}

/// One session part's signals: the local record, and the row a server table would hold later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSignals {
    pub session_id: String,
    pub project: String,
    pub from_offset: u64,
    pub at: DateTime<Utc>,
    pub user_prompts: usize,
    pub signals: Vec<Signal>,
}

/// Friction that passed the evidence bar: what one proposal run is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Candidate {
    pub fingerprint: String,
    pub kinds: Vec<SignalKind>,
    /// First 8 characters of each session id, sorted.
    pub sessions: Vec<String>,
    pub count: u32,
    pub examples: Vec<String>,
    pub last_seen: DateTime<Utc>,
}

pub const BAR_SESSIONS: usize = 2;
pub const BAR_DAYS: i64 = 14;

/// The project's fingerprints seen in at least `BAR_SESSIONS` sessions in the `BAR_DAYS` days
/// before `now`, most sessions first, then most recent.
pub fn candidates(records: &[SessionSignals], project: &str, now: DateTime<Utc>) -> Vec<Candidate> {
    let since = now - Duration::days(BAR_DAYS);
    let mut by_fingerprint: BTreeMap<&str, Vec<(&SessionSignals, &Signal)>> = BTreeMap::new();
    for record in records
        .iter()
        .filter(|r| r.project == project && r.at >= since)
    {
        for signal in record.signals.iter().filter(|s| !s.fingerprint.is_empty()) {
            by_fingerprint
                .entry(&signal.fingerprint)
                .or_default()
                .push((record, signal));
        }
    }
    let mut found: Vec<Candidate> = by_fingerprint
        .into_iter()
        .filter_map(|(fingerprint, mut seen)| {
            let sessions: BTreeSet<&str> = seen.iter().map(|(r, _)| &*r.session_id).collect();
            let last_seen = seen.iter().map(|(r, _)| r.at).max()?;
            if sessions.len() < BAR_SESSIONS || !seen.iter().any(|(_, s)| s.kind.starts_proposals())
            {
                return None;
            }
            seen.sort_by_key(|(_, s)| s.kind);
            let mut kinds: Vec<SignalKind> = seen.iter().map(|(_, s)| s.kind).collect();
            kinds.dedup();
            let mut examples: Vec<String> = Vec::new();
            for (_, signal) in &seen {
                if examples.len() < CANDIDATE_EXAMPLES && !examples.contains(&signal.example) {
                    examples.push(signal.example.clone());
                }
            }
            Some(Candidate {
                fingerprint: fingerprint.to_string(),
                kinds,
                sessions: sessions
                    .iter()
                    .map(|id| id.chars().take(8).collect())
                    .collect(),
                count: seen.iter().map(|(_, s)| s.count).sum(),
                examples,
                last_seen,
            })
        })
        .collect();
    found.sort_by_key(|c| std::cmp::Reverse((c.sessions.len(), c.last_seen)));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::condenser::ToolResult;
    use serde_json::json;

    fn bash(command: &str, error: Option<&str>) -> Entry {
        Entry::Tool {
            name: "Bash".into(),
            input: json!({"command": command}),
            result: Some(ToolResult {
                is_error: error.is_some(),
                text: error.unwrap_or("ok").into(),
            }),
        }
    }
    const NO_FEATURE: &str =
        "Exit code 101\nerror: none of the selected packages contains this feature: postgres";
    const FINGERPRINT: &str =
        "bash:cargo test:error: none of the selected packages contains this feature: postgres";
    const FOUND_DB: &str =
        "cargo test -p orders --features postgres ⇒ cargo test -p orders --features db";

    #[test]
    fn a_failure_then_a_different_working_command_is_a_rediscovered_fact() {
        let got = detect(&[
            Entry::You("run the order tests".into()),
            bash("cargo test -p orders --features postgres", Some(NO_FEATURE)),
            bash("cargo test -p orders --features db", None),
        ]);
        assert_eq!(
            got,
            vec![Signal {
                kind: SignalKind::RediscoveredFact,
                fingerprint: FINGERPRINT.into(),
                count: 1,
                example: FOUND_DB.into(),
            }]
        );
    }

    #[test]
    fn the_same_command_passing_later_is_not_a_rediscovery() {
        let cmd = "cargo test -p orders";
        let got = detect(&[
            bash(cmd, Some("Exit code 101\ntest result: FAILED")),
            bash(cmd, None),
        ]);
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn the_same_failure_twice_is_a_repeated_tool_failure() {
        let failing = bash("cargo test -p orders --features postgres", Some(NO_FEATURE));
        let got = detect(&[failing.clone(), failing]);
        assert_eq!(
            (
                got.len(),
                got[0].kind,
                got[0].count,
                got[0].fingerprint.as_str()
            ),
            (1, SignalKind::RepeatedToolFailure, 2, FINGERPRINT)
        );
    }

    #[test]
    fn a_tool_that_is_not_bash_or_has_no_result_yet_gives_no_signal() {
        let got = detect(&[
            Entry::Tool {
                name: "Read".into(),
                input: json!({"command": "git restore src/orders/mod.rs"}),
                result: Some(ToolResult {
                    is_error: true,
                    text: "no such file".into(),
                }),
            },
            Entry::Tool {
                name: "Bash".into(),
                input: json!({"command": "git restore src/orders/mod.rs"}),
                result: None,
            },
        ]);
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn a_correction_takes_its_fingerprint_from_the_backticked_command() {
        let got = detect(&[
            Entry::You("add an order test".into()),
            Entry::Claude("Running the tests.".into()),
            Entry::You(
                "No. The order tests only pass with `cargo test -p orders --features db`.".into(),
            ),
            Entry::You("don't touch the fixtures".into()),
        ]);
        let shape: Vec<_> = got
            .iter()
            .map(|s| (s.kind, s.fingerprint.as_str()))
            .collect();
        assert_eq!(
            shape,
            vec![
                (SignalKind::UserCorrection, "correction:cargo test"),
                (SignalKind::UserCorrection, ""),
            ]
        );
    }

    #[test]
    fn a_first_prompt_that_starts_with_no_is_not_a_correction() {
        assert!(detect(&[Entry::You("No tests exist for orders yet; add one.".into())]).is_empty());
    }

    #[test]
    fn git_undo_commands_are_counted_with_no_fingerprint_and_no_paths() {
        let got = detect(&[
            bash("git restore src/orders/mod.rs", None),
            bash("git reset --hard HEAD~1", None),
        ]);
        let shape: Vec<_> = got
            .iter()
            .map(|s| (s.kind, s.fingerprint.as_str(), s.count))
            .collect();
        assert_eq!(shape, vec![(SignalKind::Revert, "", 2)]);
        assert_eq!(got[0].example, "git restore");
    }

    #[test]
    fn command_keys_and_error_classes() {
        for (command, key) in [
            ("cargo test -p orders", Some("cargo test")),
            ("cd api && SHOP_ENV=test cargo test", Some("cargo test")),
            ("/usr/local/bin/just migrate-new", Some("just migrate-new")),
            ("./tools/check.sh --profile ci", Some("check.sh")),
            ("--features db", None),
            ("", None),
        ] {
            assert_eq!(command_key(command).as_deref(), key, "{command:?}");
        }
        assert_eq!(
            error_class(
                "Exit code 1\n\n  Error: port 5433 in use by /Users/dana/code/shop/db.sock"
            ),
            "error: port N in use by <path>"
        );
        assert_eq!(
            error_class(&format!("error: {}", "é".repeat(200)))
                .chars()
                .count(),
            80
        );
    }

    #[test]
    fn a_long_fingerprint_is_cut_to_two_hundred_characters_and_stays_distinct() {
        let failed_twice = |program: &str| {
            let failing = bash(&format!("{program} --check"), Some(NO_FEATURE));
            detect(&[failing.clone(), failing])[0].fingerprint.clone()
        };
        let (one, other) = (
            failed_twice(&format!("{}a", "tool-".repeat(80))),
            failed_twice(&format!("{}b", "tool-".repeat(80))),
        );
        // The last 8 characters: SHA-256 of the whole key, `bash:<tool- 80 times>a:error: none
        // of the selected packages contains this feature: postgres`.
        assert_eq!(one, format!("bash:{}t:b083c7a1", "tool-".repeat(37)));
        assert_eq!((one.chars().count(), other.chars().count()), (200, 200));
        assert_ne!(one, other);
        let correction = detect(&[
            Entry::Claude("Done.".into()),
            Entry::You(format!("No. Use `{} now`.", "tool-".repeat(80))),
        ]);
        assert_eq!(correction[0].fingerprint.chars().count(), 200);
    }

    #[test]
    fn a_signal_that_looks_like_it_holds_a_secret_is_dropped_and_home_folders_are_removed() {
        let leaky = "curl -H 'Authorization: Bearer sk-ant-api03-ABCDEFGHIJKLMNOPQRSTUVWX' https://api.example";
        assert!(
            detect(&[
                bash(leaky, Some("Exit code 22\nerror: 403")),
                bash(leaky, Some("Exit code 22\nerror: 403"))
            ])
            .is_empty()
        );
        let got = detect(&[
            bash(
                "just seed /Users/dana/code/shop/a.sql",
                Some("Exit code 1\nerror: no such table"),
            ),
            bash("just seed /Users/dana/code/shop/b.sql", None),
        ]);
        assert_eq!(
            got[0].example,
            "just seed ~/code/shop/a.sql ⇒ just seed ~/code/shop/b.sql"
        );
    }

    #[test]
    fn an_example_is_cut_at_three_hundred_characters() {
        let got = detect(&[
            Entry::Claude("Done.".into()),
            Entry::You(format!("No. {}", "é".repeat(400))),
        ]);
        assert_eq!(got[0].example.chars().count(), 300);
    }

    const NOW: &str = "2026-12-02T12:00:00Z";
    const A: &str = "3f9a1c2e-0000-4000-8000-000000000001";
    const B: &str = "b71d0a44-0000-4000-8000-000000000002";

    fn signal(kind: SignalKind, fingerprint: &str, count: u32, example: &str) -> Signal {
        Signal {
            kind,
            fingerprint: fingerprint.into(),
            count,
            example: example.into(),
        }
    }
    fn found_db(count: u32) -> Signal {
        signal(SignalKind::RediscoveredFact, FINGERPRINT, count, FOUND_DB)
    }
    fn record(session: &str, days_ago: i64, signals: Vec<Signal>) -> SessionSignals {
        SessionSignals {
            session_id: session.into(),
            project: "acme-shop".into(),
            from_offset: 0,
            at: now() - Duration::days(days_ago),
            user_prompts: 4,
            signals,
        }
    }
    fn now() -> DateTime<Utc> {
        NOW.parse().unwrap()
    }
    fn found(records: &[SessionSignals]) -> Vec<Candidate> {
        candidates(records, "acme-shop", now())
    }

    #[test]
    fn one_session_is_below_the_bar() {
        assert_eq!(found(&[record(A, 1, vec![found_db(2)])]), vec![]);
    }

    #[test]
    fn two_sessions_in_fourteen_days_make_a_candidate() {
        let failed_twice = signal(
            SignalKind::RepeatedToolFailure,
            FINGERPRINT,
            2,
            "cargo test -p orders --features postgres",
        );
        let got = found(&[
            record(B, 1, vec![failed_twice]),
            record(A, 14, vec![found_db(1)]),
        ]);
        assert_eq!(
            got,
            vec![Candidate {
                fingerprint: FINGERPRINT.into(),
                kinds: vec![
                    SignalKind::RediscoveredFact,
                    SignalKind::RepeatedToolFailure
                ],
                sessions: vec!["3f9a1c2e".into(), "b71d0a44".into()],
                count: 3,
                examples: vec![
                    FOUND_DB.into(),
                    "cargo test -p orders --features postgres".into()
                ],
                last_seen: now() - Duration::days(1),
            }]
        );
    }

    #[test]
    fn a_session_fifteen_days_ago_does_not_count() {
        let got = found(&[
            record(A, 15, vec![found_db(1)]),
            record(B, 1, vec![found_db(1)]),
        ]);
        assert_eq!(got, vec![]);
    }

    #[test]
    fn repeated_failures_alone_never_make_a_candidate() {
        let failed = || {
            signal(
                SignalKind::RepeatedToolFailure,
                FINGERPRINT,
                2,
                "cargo test",
            )
        };
        let got = found(&[record(A, 2, vec![failed()]), record(B, 1, vec![failed()])]);
        assert_eq!(got, vec![]);
    }

    #[test]
    fn an_empty_fingerprint_never_makes_a_candidate() {
        let vague = || {
            signal(
                SignalKind::UserCorrection,
                "",
                1,
                "don't touch the fixtures",
            )
        };
        let got = found(&[record(A, 2, vec![vague()]), record(B, 1, vec![vague()])]);
        assert_eq!(got, vec![]);
    }

    #[test]
    fn another_projects_sessions_are_ignored() {
        let mut elsewhere = record(B, 1, vec![found_db(1)]);
        elsewhere.project = "other-repo".into();
        assert_eq!(found(&[record(A, 2, vec![found_db(1)]), elsewhere]), vec![]);
    }

    #[test]
    fn two_parts_of_one_session_count_once() {
        let mut later_part = record(A, 1, vec![found_db(1)]);
        later_part.from_offset = 4096;
        assert_eq!(
            found(&[record(A, 2, vec![found_db(1)]), later_part]),
            vec![]
        );
    }

    #[test]
    fn most_sessions_first_then_most_recent() {
        let other = |fingerprint: &str| {
            signal(
                SignalKind::UserCorrection,
                fingerprint,
                1,
                "No. Use `just seed`.",
            )
        };
        let got = found(&[
            record(A, 9, vec![other("correction:just seed"), found_db(1)]),
            record(B, 8, vec![other("correction:just seed"), found_db(1)]),
            record(
                "c0000000-0000-4000-8000-000000000003",
                3,
                vec![other("correction:just migrate"), found_db(1)],
            ),
            record(
                "d0000000-0000-4000-8000-000000000004",
                2,
                vec![other("correction:just migrate")],
            ),
        ]);
        let order: Vec<_> = got
            .iter()
            .map(|c| (c.fingerprint.as_str(), c.sessions.len()))
            .collect();
        assert_eq!(
            order,
            vec![
                (FINGERPRINT, 3),
                ("correction:just migrate", 2),
                ("correction:just seed", 2),
            ]
        );
    }
}

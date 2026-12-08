//! Whether a merged harness change helped, and whether a merge was undone (05 spec §4, §5).
//! Pure: the caller reads the signal records and asks git for the revert commits.

use crate::signals::SessionSignals;
use chrono::{DateTime, Duration, Utc};
use std::collections::BTreeSet;

pub const BEFORE_DAYS: i64 = 14;
pub const AFTER_MIN_DAYS: i64 = 14;
pub const AFTER_MAX_DAYS: i64 = 45;
pub const MIN_SESSIONS: u32 = 10;

/// The sessions recorded in a span of days, and how many of them hit the friction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub sessions: u32,
    pub hits: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    TooEarly,
    NotEnoughData,
    Helped,
    Unclear,
    DidNotHelp,
}

impl Verdict {
    /// The words a person reads in `harness status` and the menu-bar app.
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::TooEarly => "too early to say",
            Verdict::NotEnoughData => "not enough sessions to say",
            Verdict::Helped => "helped",
            Verdict::Unclear => "unclear",
            Verdict::DidNotHelp => "did not help",
        }
    }
}

pub fn verdict(before: Window, after: Window, since_merge: Duration) -> Verdict {
    let few = after.sessions < MIN_SESSIONS;
    if since_merge < Duration::days(AFTER_MIN_DAYS)
        || (few && since_merge <= Duration::days(AFTER_MAX_DAYS))
    {
        return Verdict::TooEarly;
    }
    if few {
        return Verdict::NotEnoughData;
    }
    // Cross-multiplied so no rate is divided by a zero session count.
    let (a, b) = (after.hits * before.sessions, before.hits * after.sessions);
    // The order matters: with no hits after the merge the first test holds, whatever came before.
    if 2 * a <= b {
        Verdict::Helped
    } else if a >= b {
        Verdict::DidNotHelp
    } else {
        Verdict::Unclear
    }
}

/// The before and after windows of a change merged at `merged_at`, from this laptop's records.
/// Before is the 14 days before the merge day; after runs from the day after it until `now`, at
/// most 45 days. A session on the merge day is in neither. Days are UTC days. A session counts
/// once per window however many parts it has, and is a hit when any signal of any kind in that
/// window carries one of `fingerprints`.
pub fn windows(
    records: &[SessionSignals],
    project: &str,
    fingerprints: &[String],
    merged_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> (Window, Window) {
    let merge_day = merged_at.date_naive();
    let last_day = now
        .date_naive()
        .min(merge_day + Duration::days(AFTER_MAX_DAYS));
    let window = |from, to| {
        let mut sessions = BTreeSet::new();
        let mut hits = BTreeSet::new();
        for record in records.iter().filter(|r| r.project == project) {
            let day = record.at.date_naive();
            if day < from || day > to {
                continue;
            }
            sessions.insert(&record.session_id);
            if record
                .signals
                .iter()
                .any(|s| fingerprints.contains(&s.fingerprint))
            {
                hits.insert(&record.session_id);
            }
        }
        Window {
            sessions: sessions.len() as u32,
            hits: hits.len() as u32,
        }
    };
    (
        window(
            merge_day - Duration::days(BEFORE_DAYS),
            merge_day - Duration::days(1),
        ),
        window(merge_day + Duration::days(1), last_day),
    )
}

/// The commit that undid `merge_sha`, if one of `reverts` did. `reverts` holds each revert
/// commit on the default branch as (its hash, its message); `git revert` writes the line this
/// looks for.
pub fn undone<'a>(merge_sha: &str, reverts: &'a [(String, String)]) -> Option<&'a str> {
    let line = format!("This reverts commit {merge_sha}");
    reverts
        .iter()
        .find(|(_, message)| !merge_sha.is_empty() && message.contains(&line))
        .map(|(hash, _)| hash.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signals::{Signal, SignalKind};

    fn w(sessions: u32, hits: u32) -> Window {
        Window { sessions, hits }
    }
    const DAY: i64 = 24;

    #[test]
    fn each_verdict_has_its_boundary() {
        for (before, after, hours_since_merge, want) in [
            (w(12, 6), w(20, 2), 14 * DAY - 1, Verdict::TooEarly),
            (w(12, 6), w(20, 2), 14 * DAY, Verdict::Helped),
            // few_sessions_after_the_merge_is_too_early
            (w(12, 6), w(9, 9), 20 * DAY, Verdict::TooEarly),
            (w(12, 6), w(9, 9), 45 * DAY, Verdict::TooEarly),
            (w(12, 6), w(9, 9), 45 * DAY + 1, Verdict::NotEnoughData),
            (w(12, 6), w(10, 5), 20 * DAY, Verdict::DidNotHelp),
            (w(12, 6), w(20, 5), 20 * DAY, Verdict::Helped), // 0.25 <= half of 0.5
            (w(12, 6), w(20, 6), 20 * DAY, Verdict::Unclear), // 0.30
            (w(12, 6), w(20, 9), 20 * DAY, Verdict::Unclear), // 0.45
            (w(12, 6), w(20, 10), 20 * DAY, Verdict::DidNotHelp), // 0.50 >= 0.50
            (w(12, 6), w(20, 0), 20 * DAY, Verdict::Helped),
            // Records pruned from the before window: any later hit counts against the change.
            (w(12, 0), w(20, 1), 20 * DAY, Verdict::DidNotHelp),
            (w(0, 0), w(20, 0), 20 * DAY, Verdict::Helped),
        ] {
            assert_eq!(
                verdict(before, after, Duration::hours(hours_since_merge)),
                want,
                "{before:?} {after:?} {hours_since_merge}"
            );
        }
    }

    fn record(session: &str, part: u64, at: &str, fingerprint: &str) -> SessionSignals {
        SessionSignals {
            session_id: session.into(),
            project: "acme-shop".into(),
            from_offset: part,
            at: at.parse().unwrap(),
            user_prompts: 3,
            signals: vec![Signal {
                kind: SignalKind::RepeatedToolFailure,
                fingerprint: fingerprint.into(),
                count: 2,
                example: "cargo test".into(),
            }],
        }
    }

    #[test]
    fn windows_count_sessions_once_and_leave_out_the_merge_day() {
        let hit = "bash:cargo test:x";
        let mut other_project = record("z", 0, "2026-11-05T10:00:00Z", hit);
        other_project.project = "other".into();
        let records = [
            record("too-old", 0, "2026-10-26T23:59:59Z", hit),
            record("first-day", 0, "2026-10-27T00:00:00Z", "bash:other:y"),
            // Two parts of one session: one session, and a hit because one part has it.
            record("two-parts", 0, "2026-11-05T10:00:00Z", "bash:other:y"),
            record("two-parts", 4096, "2026-11-05T11:00:00Z", hit),
            record("day-before", 0, "2026-11-09T23:59:59Z", hit),
            other_project,
            record("merge-day-early", 0, "2026-11-10T00:00:00Z", hit),
            record("merge-day-late", 0, "2026-11-10T23:59:59Z", hit),
            record("day-after", 0, "2026-11-11T00:00:00Z", hit),
            record("later", 0, "2026-11-20T10:00:00Z", "bash:other:y"),
            record("last-day", 0, "2026-12-25T23:00:00Z", hit),
            record("past-45", 0, "2026-12-26T00:00:00Z", hit),
        ];
        let merged_at = "2026-11-10T08:30:00Z".parse().unwrap();
        let windows_at = |now: &str| {
            windows(
                &records,
                "acme-shop",
                &[hit.to_string(), "bash:unseen:z".to_string()],
                merged_at,
                now.parse().unwrap(),
            )
        };
        assert_eq!(windows_at("2027-02-01T00:00:00Z"), (w(3, 2), w(3, 2)));
        assert_eq!(windows_at("2026-11-20T09:00:00Z"), (w(3, 2), w(2, 1)));
        assert_eq!(windows_at("2026-11-10T09:00:00Z"), (w(3, 2), w(0, 0)));
    }

    #[test]
    fn a_merge_is_undone_by_a_commit_that_says_it_reverts_it() {
        let reverts = [
            (
                "aaaa111".to_string(),
                "Revert \"Add a rule\"\n\nThis reverts commit 4c1d9e0f55.\n".to_string(),
            ),
            (
                "bbbb222".to_string(),
                "Revert \"Remove a stale rule\"\n\nThis reverts commit 9e8d7c6b5a.".to_string(),
            ),
        ];
        assert_eq!(undone("9e8d7c6b5a", &reverts), Some("bbbb222"));
        assert_eq!(undone("4c1d9e0f55", &reverts), Some("aaaa111"));
        assert_eq!(undone("0000000000", &reverts), None);
        assert_eq!(undone("", &reverts), None);
    }
}

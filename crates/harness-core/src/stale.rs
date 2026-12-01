//! Instructions that point at a path the repo no longer has (05 spec §3). Pure: the caller asks
//! the file system which paths are missing and git which commit removed them.

use crate::{change::StaleTarget, hash::sha256_hex};
use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

/// How old a removing commit must be before its dead references are acted on: its author may be
/// about to fix the docs in a follow-up.
pub const REMOVAL_AGE_DAYS: i64 = 7;

static BACKTICKED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"`([^`]+)`").expect("pattern literal is a valid regex"));

#[derive(Debug, PartialEq, Eq)]
pub struct PathRef {
    /// Counted from 1.
    pub line: usize,
    pub path: String,
}

fn is_repo_path(span: &str) -> bool {
    span.contains('/')
        && !span.contains(char::is_whitespace)
        && !["/", "~", "$", "<", "http"]
            .iter()
            .any(|start| span.starts_with(start))
        && !span.contains(['*', '{', '…'])
        && !span.split('/').any(|part| part == "..")
}

/// Backticked spans that look like a path inside the repo.
pub fn path_refs(text: &str) -> Vec<PathRef> {
    let mut refs = Vec::new();
    for (i, line) in text.lines().enumerate() {
        for span in BACKTICKED.captures_iter(line) {
            if is_repo_path(&span[1]) {
                refs.push(PathRef {
                    line: i + 1,
                    path: span[1].to_string(),
                });
            }
        }
    }
    refs
}

const PROHIBITIONS: [&str; 7] = [
    "never",
    "do not",
    "don't",
    "don’t",
    "avoid",
    "must not",
    "no longer",
];

/// True for a line that tells agents not to do something. Deleting one because its path is gone
/// can turn "never use X" into silence, so a person decides (03 spec §10).
pub fn is_prohibition(line: &str) -> bool {
    let line = line.to_lowercase();
    PROHIBITIONS.iter().any(|phrase| line.contains(phrase))
}

/// The commit that deleted or renamed a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub commit: String,
    pub date: DateTime<Utc>,
    pub subject: String,
}

impl Removal {
    pub fn short(&self) -> &str {
        self.commit.get(..7).unwrap_or(&self.commit)
    }
}

/// One instruction that names a path git says was removed: what a staleness run is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadRef {
    pub target: StaleTarget,
    pub line: usize,
    /// The whole line the reference is on.
    pub text: String,
    pub removed_by: Removal,
}

impl DeadRef {
    /// Goes through the same skip rules as a signal's fingerprint, so a closed staleness PR is
    /// not opened again. It ends in a hash of the line's text and not its number: a second line
    /// naming the same path is its own candidate, and a line that only moved is the same one.
    pub fn fingerprint(&self) -> String {
        let line = &sha256_hex(self.text.trim())[..8];
        format!("{}:{line}", self.fingerprint_without_line())
    }

    /// What `fingerprint` was before 2026-12-02. Pull requests opened then still carry it.
    pub fn fingerprint_without_line(&self) -> String {
        format!("stale:{}:{}", self.target.file, self.target.reference)
    }

    /// `stale.json`, the input the `find-stale` skill reads. Its eval cases have this shape.
    pub fn input(&self) -> Value {
        json!({
            "file": self.target.file,
            "line": self.line,
            "reference": self.target.reference,
            "removed_by": {
                "commit": self.removed_by.short(),
                "date": self.removed_by.date.format("%Y-%m-%d").to_string(),
                "subject": self.removed_by.subject,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_backticked_repo_paths_and_nothing_else() {
        let text = "\
1. Load fixtures with `scripts/seed.sh` first.
2. Config lives in `~/.config/shop/config.toml` and `/etc/shop.conf`.
3. Run `cargo test --features db` and see `crates/*/tests`.
4. Docs: `https://example.com/a/b`, `$HOME/x/y`, `<repo>/x/y`, `src/{a,b}/mod.rs`, `docs/…/spec.md`.
5. Edit `crates/orders/src/lib.rs` or scripts/unquoted.sh, never `../other-repo/x.rs` or `Makefile`.
";
        assert_eq!(
            path_refs(text),
            vec![
                PathRef {
                    line: 1,
                    path: "scripts/seed.sh".into()
                },
                PathRef {
                    line: 5,
                    path: "crates/orders/src/lib.rs".into()
                },
            ]
        );
    }

    #[test]
    fn two_references_on_one_line_are_both_found() {
        let found = path_refs("\n\nSee `a/b.md` and `services/soap-bridge/stubs/`.\n");
        let paths: Vec<(usize, &str)> = found.iter().map(|r| (r.line, &*r.path)).collect();
        assert_eq!(paths, [(3, "a/b.md"), (3, "services/soap-bridge/stubs/")]);
    }

    #[test]
    fn a_line_that_forbids_something_is_a_prohibition() {
        for line in [
            "4. **NEVER run `scripts/seed.sh` against production.**",
            "Do not edit `gen/api.rs` by hand.",
            "Don't call `tools/snap.py`; don’t trust its output.",
            "Avoid `scripts/old.sh`.",
            "You MUST NOT import `legacy/db.py`.",
            "`scripts/seed.sh` is no longer needed.",
        ] {
            assert!(is_prohibition(line), "{line}");
        }
        for line in [
            "2. **ALWAYS load fixtures with `scripts/seed.sh`.**",
            "Run `scripts/lint.sh` before a commit.",
        ] {
            assert!(!is_prohibition(line), "{line}");
        }
    }

    #[test]
    fn a_dead_reference_writes_the_input_the_skill_reads() {
        let dead = DeadRef {
            target: StaleTarget {
                file: "AGENTS.md".into(),
                reference: "scripts/seed.sh".into(),
            },
            line: 14,
            text: "1. Seed with `scripts/seed.sh`.".into(),
            removed_by: Removal {
                commit: "b9571ab0c1d2e3f405162738495a6b7c8d9e0f12".into(),
                date: "2026-11-20T23:30:00Z".parse().unwrap(),
                subject: "drop seed".into(),
            },
        };
        // printf '%s' '1. Seed with `scripts/seed.sh`.' | shasum -a 256
        assert_eq!(
            dead.fingerprint(),
            "stale:AGENTS.md:scripts/seed.sh:ff710cb5"
        );
        let moved = DeadRef {
            line: 20,
            text: "  1. Seed with `scripts/seed.sh`.  ".into(),
            ..dead.clone()
        };
        assert_eq!(moved.fingerprint(), dead.fingerprint());
        let second = DeadRef {
            text: "4. Seed again with `scripts/seed.sh` after a reset.".into(),
            ..dead.clone()
        };
        assert_eq!(
            second.fingerprint(),
            "stale:AGENTS.md:scripts/seed.sh:22905d62"
        );
        assert_eq!(
            second.fingerprint_without_line(),
            "stale:AGENTS.md:scripts/seed.sh"
        );
        assert_eq!(
            dead.input(),
            json!({"file": "AGENTS.md", "line": 14, "reference": "scripts/seed.sh",
                   "removed_by": {"commit": "b9571ab", "date": "2026-11-20", "subject": "drop seed"}})
        );
    }
}

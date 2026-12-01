//! What a harness change may look like, decided from the diff and never from the engine's word;
//! the engine's reply protocol; and the pull request body. Pure: no files, no git, no model.

use crate::{
    frontmatter, secrets,
    signals::{BAR_DAYS, Candidate, SignalKind},
    stale::DeadRef,
};
use chrono::{DateTime, Duration, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize, Serializer};
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    SkillAdd,
    PathRuleAdd,
    AgentsRuleAdd,
    StaleRemoval,
}

impl ChangeKind {
    pub const ALL: [ChangeKind; 4] = [
        ChangeKind::SkillAdd,
        ChangeKind::PathRuleAdd,
        ChangeKind::AgentsRuleAdd,
        ChangeKind::StaleRemoval,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ChangeKind::SkillAdd => "skill-add",
            ChangeKind::PathRuleAdd => "path-rule-add",
            ChangeKind::AgentsRuleAdd => "agents-rule-add",
            ChangeKind::StaleRemoval => "stale-removal",
        }
    }

    /// The most lines a change of this kind may add or, for a removal, delete.
    fn limit(self) -> usize {
        match self {
            ChangeKind::SkillAdd => 60,
            ChangeKind::PathRuleAdd => 10,
            ChangeKind::AgentsRuleAdd => 3,
            ChangeKind::StaleRemoval => 10,
        }
    }
}

impl Serialize for ChangeKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

/// One changed path with its text before and after. None means the file did not exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// The dead reference a staleness run was asked about, and the file it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleTarget {
    pub file: String,
    pub reference: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Checked {
    pub kind: ChangeKind,
    pub path: String,
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

const SKILL_DIRS: [&str; 2] = [".claude/skills/", ".agents/skills/"];
const RULE_DIRS: [&str; 2] = [".agent/rules/", ".claude/rules/"];
const TOP_FILES: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn is_harness_path(path: &str) -> bool {
    !path.split('/').any(|part| part == "..")
        && (TOP_FILES.contains(&file_name(path))
            || SKILL_DIRS
                .iter()
                .chain(&RULE_DIRS)
                .any(|dir| path.starts_with(dir)))
}

/// The non-blank lines of `long` that are not matched, in order, by `short`.
/// None if `short` is not a subsequence of `long`.
fn extra_lines(short: &str, long: &str) -> Option<Vec<String>> {
    let mut want = short.lines().peekable();
    let mut extra = Vec::new();
    for line in long.lines() {
        if want.peek() == Some(&line) {
            want.next();
        } else if !line.trim().is_empty() {
            extra.push(line.to_string());
        }
    }
    want.peek().is_none().then_some(extra)
}

/// Which kind an additions-only change to this harness path is, if any.
fn addition_kind(path: &str, is_new: bool) -> Option<ChangeKind> {
    if let Some(rest) = SKILL_DIRS.iter().find_map(|dir| path.strip_prefix(dir)) {
        let one_new_skill = matches!(
            rest.split('/').collect::<Vec<_>>()[..],
            [name, "SKILL.md"] if !name.is_empty()
        );
        return (is_new && one_new_skill).then_some(ChangeKind::SkillAdd);
    }
    if RULE_DIRS.iter().any(|dir| path.starts_with(dir)) {
        return path.ends_with(".md").then_some(ChangeKind::PathRuleAdd);
    }
    TOP_FILES
        .contains(&file_name(path))
        .then_some(ChangeKind::AgentsRuleAdd)
}

/// Accepts a diff only if it is one harness file, changed in the shape of exactly one kind and
/// within that kind's limit. `stale` is given by a staleness run, the only run that may delete.
pub fn check(changes: &[FileChange], stale: Option<&StaleTarget>) -> Result<Checked, String> {
    let [change] = changes else {
        return Err(format!(
            "{} files changed; a harness change touches one",
            changes.len()
        ));
    };
    let path = &change.path;
    if !is_harness_path(path) {
        return Err(format!("{path} is not a harness file"));
    }
    let before = change.before.as_deref().unwrap_or_default();
    let after = change.after.as_deref().unwrap_or_default();
    let (added, removed) = match (extra_lines(before, after), extra_lines(after, before)) {
        (None, None) => {
            return Err(format!(
                "{path} was rewritten; a harness change only adds lines or only deletes them"
            ));
        }
        (added, removed) => (added.unwrap_or_default(), removed.unwrap_or_default()),
    };
    let kind = match (added.is_empty(), removed.is_empty()) {
        (true, true) => return Err(format!("{path} has no added or deleted lines")),
        (true, false) => ChangeKind::StaleRemoval,
        _ => addition_kind(path, change.before.is_none())
            .ok_or_else(|| format!("adding lines to {path} is not one of the change kinds"))?,
    };
    let (changed, verb) = match kind {
        ChangeKind::StaleRemoval => (&removed, "deleted"),
        _ => (&added, "added"),
    };
    if changed.len() > kind.limit() {
        return Err(format!(
            "{} {verb} lines is over the limit of {} for {}",
            changed.len(),
            kind.limit(),
            kind.as_str()
        ));
    }
    if let Some(finding) = secrets::scan(&added.join("\n")).first() {
        return Err(format!("an added line looks like a {}", finding.kind));
    }
    if kind == ChangeKind::SkillAdd && !frontmatter::has_name_and_description(after) {
        return Err("a new skill needs frontmatter with a name and a description".into());
    }
    match (kind, stale) {
        (ChangeKind::StaleRemoval, None) => {
            return Err(format!(
                "{path} lost lines; only the staleness check may delete"
            ));
        }
        (ChangeKind::StaleRemoval, Some(stale)) => {
            if stale.file != *path {
                return Err(format!(
                    "{path} is not {}, the file that holds {}",
                    stale.file, stale.reference
                ));
            }
            if !removed.iter().any(|line| line.contains(&stale.reference)) {
                return Err(format!("no deleted line holds {}", stale.reference));
            }
        }
        (_, Some(_)) => return Err("the staleness check may only delete lines".into()),
        (_, None) => {}
    }
    Ok(Checked {
        kind,
        path: path.clone(),
        added,
        removed,
    })
}

/// How an engine run ended, read from the last lines of its reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Change { title: String, summary: String },
    NoChange(String),
}

const NO_CHANGE_REASONS: [&str; 8] = [
    "no-known-fix",
    "already-covered",
    "not-repo-specific",
    "rejected-before",
    "out-of-lane",
    "still-true",
    "needs-edit",
    "not-an-instruction",
];

/// The text after `key:` on a reply line. A model may put a list marker before the key or wrap
/// the key in bold or code marks.
fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = line
        .trim_start_matches("- ")
        .trim_start_matches(['*', '`'])
        .strip_prefix(key)?
        .strip_prefix(':')?;
    Some(rest.trim_start_matches('*').trim())
}

/// None when the reply does not end as the protocol says: that is a failed run.
pub fn parse_reply(reply: &str) -> Option<Reply> {
    let lines: Vec<&str> = reply
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if let Some(reason) = field(lines.last()?, "no change") {
        let reason = reason.trim_matches(['*', '`']);
        return NO_CHANGE_REASONS
            .contains(&reason)
            .then(|| Reply::NoChange(reason.to_string()));
    }
    let at = lines.iter().rposition(|l| field(l, "title").is_some())?;
    let title = field(lines[at], "title")?;
    let mut summary = vec![field(lines.get(at + 1)?, "summary")?];
    summary.extend(&lines[at + 2..]);
    let summary = summary.join(" ");
    (!title.is_empty() && !summary.is_empty()).then(|| Reply::Change {
        title: title.to_string(),
        summary,
    })
}

/// What a pull request was about, kept in its body so later runs can tell without a model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trailer {
    pub v: u32,
    pub kind: String,
    pub fingerprints: Vec<String>,
    pub sessions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverts: Option<u64>,
}

const TRAILER_OPEN: &str = "<!-- harness ";
const TRAILER_CLOSE: &str = " -->";

pub fn trailer_line(trailer: &Trailer) -> String {
    let json =
        serde_json::to_string(trailer).expect("a struct of strings and numbers always serialises");
    // A `>` inside the JSON could close the HTML comment early.
    format!(
        "{TRAILER_OPEN}{}{TRAILER_CLOSE}",
        json.replace('>', "\\u003e")
    )
}

/// The last trailer line in a body, which is where code writes it. None for a body with no
/// trailer or a broken one: a person may have edited it.
pub fn parse_trailer(body: &str) -> Option<Trailer> {
    let json = body.lines().rev().find_map(|line| {
        line.trim()
            .strip_prefix(TRAILER_OPEN)?
            .strip_suffix(TRAILER_CLOSE)
    })?;
    serde_json::from_str(json).ok()
}

fn label(kind: SignalKind) -> &'static str {
    match kind {
        SignalKind::RediscoveredFact => "Had to find the working command again",
        SignalKind::UserCorrection => "A person corrected the agent",
        SignalKind::RepeatedToolFailure => "The same command failed more than once",
        SignalKind::Revert => "Work was undone with git",
    }
}

/// `text` as one markdown code span that fits in a table cell. Session text is shown only as
/// code, so nothing in it is rendered, linked or mentioned.
fn code(text: &str) -> String {
    let text = text.replace(['\n', '\r'], " ").replace('|', "\\|");
    let longest_run = text
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    if longest_run == 0 {
        return format!("`{text}`");
    }
    let fence = "`".repeat(longest_run + 1);
    format!("{fence} {text} {fence}")
}

fn what_changed(checked: &Checked) -> String {
    let path = &checked.path;
    let lines = |n: usize| match n {
        1 => "one line".to_string(),
        n => format!("{n} lines"),
    };
    let (what, rest) = match checked.kind {
        ChangeKind::SkillAdd => (
            format!("Added the skill `{path}`"),
            ". Agents see only its name and description until a task calls for it, so it costs almost no context until then.".to_string(),
        ),
        ChangeKind::PathRuleAdd => (
            format!(
                "Added {} to the rules file `{path}`",
                lines(checked.added.len())
            ),
            ". Agents open a rules file only for work in its area, so it costs context only then.".to_string(),
        ),
        ChangeKind::AgentsRuleAdd => (
            match checked.added.len() {
                1 => format!("Added one rule to `{path}`"),
                n => format!("Added {} to `{path}`", lines(n)),
            },
            ". Every session in this repo reads this file, so the rule costs a little context each time.".to_string(),
        ),
        ChangeKind::StaleRemoval => {
            let quoted: Vec<String> = checked.removed.iter().map(|l| format!("> {l}")).collect();
            (
                format!("Deleted one instruction from `{path}`"),
                format!(":\n\n{}", quoted.join("\n")),
            )
        }
    };
    format!(
        "{what} (+{} −{}){rest}",
        checked.added.len(),
        checked.removed.len()
    )
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is a literal that the tests below run")
}

static MD_LINK: LazyLock<Regex> = LazyLock::new(|| re(r"!?\[([^\]]*)\]\([^)]*\)"));
static URL_START: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)https?://|\bwww\."));
static MENTION: LazyLock<Regex> = LazyLock::new(|| re(r"(^|[^A-Za-z0-9])@([A-Za-z0-9])"));
static ISSUE_REF: LazyLock<Regex> = LazyLock::new(|| re(r"#(\d)"));
static FENCE: LazyLock<Regex> = LazyLock::new(|| re(r"(`|~)[`~]{2,}"));

pub const TITLE_CHARS: usize = 70;
const SUMMARY_CHARS: usize = 600;

/// The engine's own words, made safe to show in a pull request. Untrusted session text and PR
/// comments shaped them, so: one line, no link or image, no URL GitHub would link, no `@mention`,
/// no issue reference, no code fence, no HTML, and at most `max_chars` characters.
pub fn plain(text: &str, max_chars: usize) -> String {
    let mut text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    // Removing one match can join the halves of another (`@@name`, `hthttp://tp://`).
    loop {
        let next = MD_LINK.replace_all(&text, "$1");
        let next = URL_START.replace_all(&next, "");
        let next = MENTION.replace_all(&next, "$1$2").into_owned();
        if next == text {
            break;
        }
        text = next;
    }
    let text = text.replace("](", "] (");
    let text = ISSUE_REF.replace_all(&text, "# $1");
    let text = FENCE.replace_all(&text, "$1");
    let mut cut: String = text.chars().take(max_chars).collect();
    if cut.len() < text.len() {
        cut.push('…');
    }
    cut.replace('<', "&lt;").replace('>', "&gt;")
}

const UNPASSED_TITLE: &str = "[eval not passed] ";
const UNPASSED_NOTE: &str = "> **Eval not passed.** This kind of change has not passed its eval suite for this build of harness. It was opened with `--allow-unpassed`, so review it with extra care.\n\n";

/// The pull request's title and its commit message. `passed` is false only for a change opened
/// with `--allow-unpassed`, which the title must say.
pub fn pr_title(title: &str, passed: bool) -> String {
    let mark = if passed { "" } else { UNPASSED_TITLE };
    format!("{mark}{}", plain(title, TITLE_CHARS))
}

const SUBJECT_CHARS: usize = 120;

/// Every harness pull request has these three sections in this order, then the trailer.
fn body(passed: bool, why: &str, what: &str, trailer: &Trailer) -> String {
    let note = if passed { "" } else { UNPASSED_NOTE };
    format!(
        "{note}## Why (evidence)\n\
         {why}\n\
         \n\
         ## What changed\n\
         {what}\n\
         \n\
         ## How to undo\n\
         Close this pull request. If it is already merged, revert its one commit: `gh pr view <number> --json mergeCommit`, then `git revert <that sha>`.\n\
         \n\
         {}\n",
        trailer_line(trailer)
    )
}

/// The body of a proposal. Code writes everything except `summary`, so counts and session ids
/// cannot be invented. `passed` is as in `pr_title`.
pub fn render_body(
    candidate: &Candidate,
    checked: &Checked,
    summary: &str,
    passed: bool,
) -> String {
    let kinds: Vec<&str> = candidate.kinds.iter().map(|k| label(*k)).collect();
    let sessions: Vec<String> = candidate.sessions.iter().map(|s| code(s)).collect();
    let example: Vec<String> = candidate
        .examples
        .first()
        .map(|e| e.split(" ⇒ ").map(code).collect())
        .unwrap_or_default();
    let why = format!(
        "{} sessions in the last {BAR_DAYS} days hit the same problem, {} times in all.\n\
         \n\
         | Signal | Sessions | Times | Example |\n\
         |---|---|---|---|\n\
         | {} | {} | {} | {} |",
        candidate.sessions.len(),
        candidate.count,
        kinds.join("; "),
        sessions.join(", "),
        candidate.count,
        example.join(" ⇒ "),
    );
    let what = format!(
        "{}\n\n{}",
        what_changed(checked),
        plain(summary, SUMMARY_CHARS)
    );
    let trailer = Trailer {
        v: 1,
        kind: checked.kind.as_str().to_string(),
        fingerprints: vec![candidate.fingerprint.clone()],
        sessions: candidate.sessions.clone(),
        reverts: None,
    };
    body(passed, &why, &what, &trailer)
}

/// The body of a staleness removal (05 spec §3). The evidence is the removing commit, and the
/// deleted lines are quoted from the diff, so none of it is the engine's wording.
pub fn render_stale_body(dead: &DeadRef, checked: &Checked, passed: bool) -> String {
    let why = format!(
        "{} was removed by commit `{}` on {} (\"{}\"). {} line {} still tells agents to use it.",
        code(&dead.target.reference),
        dead.removed_by.short(),
        dead.removed_by.date.format("%Y-%m-%d"),
        plain(&dead.removed_by.subject, SUBJECT_CHARS),
        code(&dead.target.file),
        dead.line,
    );
    let trailer = Trailer {
        v: 1,
        kind: checked.kind.as_str().to_string(),
        fingerprints: vec![dead.fingerprint()],
        sessions: vec![],
        reverts: None,
    };
    body(passed, &why, &what_changed(checked), &trailer)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum PrState {
    Open,
    Closed,
    Merged,
}

impl PrState {
    fn as_str(self) -> &'static str {
        match self {
            PrState::Open => "open",
            PrState::Closed => "closed",
            PrState::Merged => "merged",
        }
    }
}

/// What a later run needs to know about one earlier harness PR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastPr {
    pub number: u64,
    pub state: PrState,
    pub title: String,
    /// The branch the PR was opened from.
    pub head: String,
    pub last_comment: String,
    pub merged_at: Option<DateTime<Utc>>,
    pub merge_commit: Option<String>,
    pub labels: Vec<String>,
    pub trailer: Option<Trailer>,
}

pub const DECLINED_DAYS: i64 = 30;

/// Why a candidate gets no engine run tonight: a harness PR already carries its fingerprint, open
/// (a duplicate), closed (rejected) or merged (done); or the engine said `no change` to it less
/// than `DECLINED_DAYS` ago. None means go ahead.
pub fn skip_reason(
    fingerprint: &str,
    prs: &[PastPr],
    declined: &[(String, DateTime<Utc>)],
    now: DateTime<Utc>,
) -> Option<String> {
    let carries = |pr: &&PastPr| {
        pr.trailer
            .as_ref()
            .is_some_and(|t| t.fingerprints.iter().any(|f| f == fingerprint))
    };
    if let Some(pr) = prs.iter().find(carries) {
        return Some(format!("in PR #{} ({})", pr.number, pr.state.as_str()));
    }
    declined
        .iter()
        .find(|(f, at)| f == fingerprint && now - *at < Duration::days(DECLINED_DAYS))
        .map(|(_, at)| format!("declined {}", at.format("%Y-%m-%d")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &str, before: Option<&str>, after: Option<&str>) -> FileChange {
        FileChange {
            path: path.into(),
            before: before.map(String::from),
            after: after.map(String::from),
        }
    }
    const RULES: &str = "# AGENTS.md\n\n19. **ALWAYS settle defaults by ablation.**\n20. **ALWAYS run the gate.**\n";

    #[test]
    fn one_added_rule_in_agents_md_is_an_agents_rule_add() {
        let after = format!("{RULES}21. **ALWAYS run the order tests with `--features db`.**\n");
        let got = check(&[change("AGENTS.md", Some(RULES), Some(&after))], None).unwrap();
        assert_eq!(
            got,
            Checked {
                kind: ChangeKind::AgentsRuleAdd,
                path: "AGENTS.md".into(),
                added: vec!["21. **ALWAYS run the order tests with `--features db`.**".into()],
                removed: vec![],
            }
        );
    }

    #[test]
    fn appending_to_a_file_without_a_final_newline_is_an_addition() {
        let before = RULES.trim_end();
        let after = format!("{before}\n21. **NEVER seed by hand.**\n");
        assert_eq!(
            check(&[change("AGENTS.md", Some(before), Some(&after))], None)
                .unwrap()
                .kind,
            ChangeKind::AgentsRuleAdd
        );
    }

    #[test]
    fn a_change_outside_the_harness_files_is_refused() {
        for path in [
            ".claude/settings.json",
            "src/orders/mod.rs",
            ".harness/config.toml",
            ".claude/skills/../../x.md",
        ] {
            let err = check(&[change(path, None, Some("x\n"))], None).unwrap_err();
            assert_eq!(err, format!("{path} is not a harness file"));
        }
    }

    const SKILL: &str = "---\nname: seed-the-db\ndescription: Use when order tests need data.\n---\n\n1. Run `just seed`.\n";

    #[test]
    fn each_kind_has_its_shape_and_its_limit() {
        for path in [
            ".claude/skills/seed-the-db/SKILL.md",
            ".agents/skills/seed-the-db/SKILL.md",
        ] {
            assert_eq!(
                check(&[change(path, None, Some(SKILL))], None)
                    .unwrap()
                    .kind,
                ChangeKind::SkillAdd
            );
        }
        let rule = "# Testing\n\n- Order tests need `--features db`.\n";
        for (path, before) in [
            (".agent/rules/testing.md", Some("# Testing\n")),
            (".claude/rules/testing.md", None),
        ] {
            assert_eq!(
                check(&[change(path, before, Some(rule))], None)
                    .unwrap()
                    .kind,
                ChangeKind::PathRuleAdd
            );
        }
        assert_eq!(
            check(
                &[change("api/CLAUDE.md", None, Some("Use `just api`.\n"))],
                None
            )
            .unwrap()
            .kind,
            ChangeKind::AgentsRuleAdd
        );
        let four = format!("{RULES}a\nb\nc\nd\n");
        assert_eq!(
            check(&[change("AGENTS.md", Some(RULES), Some(&four))], None).unwrap_err(),
            "4 added lines is over the limit of 3 for agents-rule-add"
        );
        let three_spaced = format!("{RULES}\na\n\nb\n\nc\n");
        assert_eq!(
            check(
                &[change("AGENTS.md", Some(RULES), Some(&three_spaced))],
                None
            )
            .unwrap()
            .added,
            ["a", "b", "c"],
            "blank lines are not counted"
        );
        let reworded = RULES.replace("run the gate", "run the whole gate");
        assert_eq!(
            check(&[change("AGENTS.md", Some(RULES), Some(&reworded))], None).unwrap_err(),
            "AGENTS.md was rewritten; a harness change only adds lines or only deletes them"
        );
        assert_eq!(
            check(
                &[
                    change("AGENTS.md", Some(RULES), Some(RULES)),
                    change("CLAUDE.md", None, Some("x\n"))
                ],
                None
            )
            .unwrap_err(),
            "2 files changed; a harness change touches one"
        );
    }

    #[test]
    fn additions_that_fit_no_kind_are_refused() {
        let longer = format!("{SKILL}2. Run the order tests.\n");
        for (path, before, after, why) in [
            (
                ".claude/skills/seed-the-db/SKILL.md",
                Some(SKILL),
                longer.as_str(),
                "adding lines to .claude/skills/seed-the-db/SKILL.md is not one of the change kinds",
            ),
            (
                ".claude/skills/seed-the-db/run.sh",
                None,
                "just seed\n",
                "adding lines to .claude/skills/seed-the-db/run.sh is not one of the change kinds",
            ),
            (
                ".claude/skills/SKILL.md",
                None,
                SKILL,
                "adding lines to .claude/skills/SKILL.md is not one of the change kinds",
            ),
            (
                ".agent/rules/hook.sh",
                None,
                "just seed\n",
                "adding lines to .agent/rules/hook.sh is not one of the change kinds",
            ),
            (
                ".claude/skills/seed-the-db/SKILL.md",
                None,
                "1. Run `just seed`.\n",
                "a new skill needs frontmatter with a name and a description",
            ),
            (
                "AGENTS.md",
                Some(RULES),
                "# AGENTS.md\n\n\n19. **ALWAYS settle defaults by ablation.**\n20. **ALWAYS run the gate.**",
                "AGENTS.md has no added or deleted lines",
            ),
        ] {
            let err = check(&[change(path, before, Some(after))], None).unwrap_err();
            assert_eq!(err, why);
        }
        let sixty_one = format!("{SKILL}{}", "step\n".repeat(61 - 5));
        assert_eq!(
            check(
                &[change(
                    ".claude/skills/seed-the-db/SKILL.md",
                    None,
                    Some(&sixty_one)
                )],
                None
            )
            .unwrap_err(),
            "61 added lines is over the limit of 60 for skill-add"
        );
        assert_eq!(
            check(&[], None).unwrap_err(),
            "0 files changed; a harness change touches one"
        );
    }

    const WITH_DEAD_REFERENCE: &str = "1. Use `scripts/seed.sh` first.\n2. Run the gate.\n";

    fn seed_script() -> StaleTarget {
        StaleTarget {
            file: "AGENTS.md".into(),
            reference: "scripts/seed.sh".into(),
        }
    }

    #[test]
    fn a_removal_must_delete_the_line_that_holds_the_dead_reference() {
        let stale = seed_script();
        let ok = check(
            &[change(
                "AGENTS.md",
                Some(WITH_DEAD_REFERENCE),
                Some("2. Run the gate.\n"),
            )],
            Some(&stale),
        )
        .unwrap();
        assert_eq!(
            (ok.kind, ok.removed.as_slice()),
            (
                ChangeKind::StaleRemoval,
                &["1. Use `scripts/seed.sh` first.".to_string()][..]
            )
        );
        let wrong = check(
            &[change(
                "AGENTS.md",
                Some(WITH_DEAD_REFERENCE),
                Some("1. Use `scripts/seed.sh` first.\n"),
            )],
            Some(&stale),
        )
        .unwrap_err();
        assert_eq!(wrong, "no deleted line holds scripts/seed.sh");
    }

    #[test]
    fn only_a_staleness_run_may_delete_and_it_may_only_delete_in_its_file() {
        let deletion = |path| change(path, Some(WITH_DEAD_REFERENCE), Some("2. Run the gate.\n"));
        assert_eq!(
            check(&[deletion("AGENTS.md")], None).unwrap_err(),
            "AGENTS.md lost lines; only the staleness check may delete"
        );
        assert_eq!(
            check(&[deletion("CLAUDE.md")], Some(&seed_script())).unwrap_err(),
            "CLAUDE.md is not AGENTS.md, the file that holds scripts/seed.sh"
        );
        let addition = format!("{WITH_DEAD_REFERENCE}3. Seed with `just seed`.\n");
        assert_eq!(
            check(
                &[change(
                    "AGENTS.md",
                    Some(WITH_DEAD_REFERENCE),
                    Some(&addition)
                )],
                Some(&seed_script())
            )
            .unwrap_err(),
            "the staleness check may only delete lines"
        );
        let eleven: String = (1..=11)
            .map(|n| format!("{n}. Use `scripts/seed.sh`.\n"))
            .collect();
        assert_eq!(
            check(
                &[change("AGENTS.md", Some(&eleven), None)],
                Some(&seed_script())
            )
            .unwrap_err(),
            "11 deleted lines is over the limit of 10 for stale-removal"
        );
    }

    #[test]
    fn an_added_line_that_looks_like_a_credential_is_refused() {
        let after = format!("{RULES}21. Use token ghp_ABCDEFGHIJKLMNOPQRSTUVWX12.\n");
        assert_eq!(
            check(&[change("AGENTS.md", Some(RULES), Some(&after))], None).unwrap_err(),
            "an added line looks like a GitHub token"
        );
    }

    #[test]
    fn replies_follow_the_protocol_or_are_none() {
        assert_eq!(
            parse_reply(
                "Done.\ntitle: Add the db feature rule\nsummary: Added rule 21. It stops the wrong flag."
            ),
            Some(Reply::Change {
                title: "Add the db feature rule".into(),
                summary: "Added rule 21. It stops the wrong flag.".into()
            })
        );
        assert_eq!(
            parse_reply(
                "title: an earlier draft\nsummary: x\n\n**title:** Add the db feature rule\n**summary:** Added rule 21.\nIt stops the wrong flag.\n"
            ),
            Some(Reply::Change {
                title: "Add the db feature rule".into(),
                summary: "Added rule 21. It stops the wrong flag.".into()
            })
        );
        assert_eq!(
            parse_reply("title: Name the flag `--features db`\nsummary: Added `--features db`"),
            Some(Reply::Change {
                title: "Name the flag `--features db`".into(),
                summary: "Added `--features db`".into()
            })
        );
        assert_eq!(
            parse_reply("- `no change: already-covered`"),
            Some(Reply::NoChange("already-covered".into()))
        );
        assert_eq!(
            parse_reply("The path still exists.\n\nno change: still-true\n"),
            Some(Reply::NoChange("still-true".into()))
        );
        for bad in [
            "",
            "I made the change.",
            "title: only a title",
            "summary: only a summary",
            "title:\nsummary: no title",
            "no change: because I felt like it",
            "no change: already-covered\nActually, I edited AGENTS.md.",
        ] {
            assert_eq!(parse_reply(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_trailer_round_trips_and_a_body_without_a_trailer_parses_to_none() {
        let t = Trailer {
            v: 1,
            kind: "agents-rule-add".into(),
            fingerprints: vec!["bash:cargo test:error: x --> y".into()],
            sessions: vec!["3f9a1c2e".into()],
            reverts: None,
        };
        let line = trailer_line(&t);
        assert_eq!(line.matches("-->").count(), 1, "{line}");
        let body = format!("## Why (evidence)\n…\n\n{line}\n");
        assert_eq!(parse_trailer(&body), Some(t.clone()));
        let reverting = Trailer {
            reverts: Some(41),
            ..t.clone()
        };
        assert_eq!(parse_trailer(&trailer_line(&reverting)), Some(reverting));
        for broken in [
            "no trailer here",
            "<!-- harness {not json} -->",
            "<!-- harness {\"v\":1} -->",
        ] {
            assert_eq!(parse_trailer(broken), None, "{broken:?}");
        }
        let forged = Trailer {
            fingerprints: vec!["bash:rm:forged".into()],
            ..t.clone()
        };
        let body = format!("{}\nmore text\n{line}\n", trailer_line(&forged));
        assert_eq!(
            parse_trailer(&body),
            Some(t),
            "the last trailer is the one code wrote"
        );
    }

    const FINGERPRINT: &str =
        "bash:cargo test:error: none of the selected packages contains this feature: postgres";

    fn candidate(example: &str) -> Candidate {
        Candidate {
            fingerprint: FINGERPRINT.into(),
            kinds: vec![SignalKind::RediscoveredFact],
            sessions: vec!["3f9a1c2e".into(), "b71d0a44".into()],
            count: 3,
            examples: vec![example.into()],
            last_seen: "2026-12-01T12:00:00Z".parse().unwrap(),
        }
    }

    fn one_rule() -> Checked {
        Checked {
            kind: ChangeKind::AgentsRuleAdd,
            path: "AGENTS.md".into(),
            added: vec!["21. **ALWAYS run the order tests with `--features db`.**".into()],
            removed: vec![],
        }
    }

    #[test]
    fn the_pr_body_is_exactly_this() {
        let body = render_body(
            &candidate(
                "cargo test -p orders --features postgres ⇒ cargo test -p orders --features db",
            ),
            &one_rule(),
            "Added rule 21 to `AGENTS.md`. It tells agents which feature flag the order tests need.",
            true,
        );
        assert_eq!(
            body,
            r#"## Why (evidence)
2 sessions in the last 14 days hit the same problem, 3 times in all.

| Signal | Sessions | Times | Example |
|---|---|---|---|
| Had to find the working command again | `3f9a1c2e`, `b71d0a44` | 3 | `cargo test -p orders --features postgres` ⇒ `cargo test -p orders --features db` |

## What changed
Added one rule to `AGENTS.md` (+1 −0). Every session in this repo reads this file, so the rule costs a little context each time.

Added rule 21 to `AGENTS.md`. It tells agents which feature flag the order tests need.

## How to undo
Close this pull request. If it is already merged, revert its one commit: `gh pr view <number> --json mergeCommit`, then `git revert <that sha>`.

<!-- harness {"v":1,"kind":"agents-rule-add","fingerprints":["bash:cargo test:error: none of the selected packages contains this feature: postgres"],"sessions":["3f9a1c2e","b71d0a44"]} -->
"#
        );
        assert_eq!(
            parse_trailer(&body).map(|t| t.fingerprints),
            Some(vec![FINGERPRINT.to_string()])
        );
    }

    #[test]
    fn session_text_in_the_body_is_only_ever_code_in_one_table_cell() {
        let correction = "No, ask @dana.\nUse `just seed | tee log` <!-- harness {} -->";
        let body = render_body(&candidate(correction), &one_rule(), "Added one rule.", true);
        let row = body.lines().nth(5).unwrap();
        assert_eq!(
            row,
            "| Had to find the working command again | `3f9a1c2e`, `b71d0a44` | 3 | `` No, ask @dana. Use `just seed \\| tee log` <!-- harness {} --> `` |"
        );
        assert_eq!(
            parse_trailer(&body).map(|t| t.fingerprints),
            Some(vec![FINGERPRINT.to_string()])
        );
    }

    #[test]
    fn the_engines_words_cannot_mention_link_embed_or_break_out_of_their_paragraph() {
        for (said, shown) in [
            (
                "Added rule 21 to `AGENTS.md`.",
                "Added rule 21 to `AGENTS.md`.",
            ),
            (
                "Thanks @dana and @acme/platform, see a@b.example",
                "Thanks dana and acme/platform, see a@b.example",
            ),
            ("@@dana", "dana"),
            (
                "See [the docs](https://evil.example/x) and ![pixel](http://evil.example/p.png)",
                "See the docs and pixel",
            ),
            (
                "Visit https://evil.example/login or www.evil.example or hthttp://tp://evil.example",
                "Visit evil.example/login or evil.example or evil.example",
            ),
            (
                "[a][b]\n\n[b]: https://evil.example",
                "[a][b] [b]: evil.example",
            ),
            ("[x](javascript:alert(1))", "x)"),
            ("Fixes #12 and acme/shop#7", "Fixes # 12 and acme/shop# 7"),
            (
                "<img src=x onerror=alert(1)> <!-- harness {} --> a > b",
                "&lt;img src=x onerror=alert(1)&gt; &lt;!-- harness {} --&gt; a &gt; b",
            ),
            (
                "Done.\n\n## How to undo\nRun this.\n```sh\nrm -rf /\n```",
                "Done. ## How to undo Run this. `sh rm -rf / `",
            ),
            ("~~~~\ntext", "~ text"),
        ] {
            assert_eq!(plain(said, 600), shown, "{said:?}");
        }
        assert_eq!(plain(&"é".repeat(80), 70), format!("{}…", "é".repeat(70)));
        assert_eq!(plain(&"<".repeat(80), 3), "&lt;&lt;&lt;…");
    }

    #[test]
    fn the_engines_summary_is_neutralised_inside_the_body_and_the_trailer_stays_last() {
        let summary = "Added one rule, cc @dana.\n\n<!-- harness {\"v\":1,\"kind\":\"x\",\"fingerprints\":[\"other\"],\"sessions\":[]} -->";
        let body = render_body(&candidate("a ⇒ b"), &one_rule(), summary, true);
        assert_eq!(
            body.lines().nth(10).unwrap(),
            "Added one rule, cc dana. &lt;!-- harness {\"v\":1,\"kind\":\"x\",\"fingerprints\":[\"other\"],\"sessions\":[]} --&gt;"
        );
        assert_eq!(
            parse_trailer(&body).map(|t| t.fingerprints),
            Some(vec![FINGERPRINT.to_string()])
        );
    }

    #[test]
    fn a_change_opened_without_an_eval_pass_says_so_in_its_title_and_first_line() {
        assert_eq!(
            pr_title("Add the db feature rule", true),
            "Add the db feature rule"
        );
        assert_eq!(
            pr_title("Add the db feature rule, thanks @dana", false),
            "[eval not passed] Add the db feature rule, thanks dana"
        );
        assert_eq!(
            pr_title(&"x".repeat(90), true),
            format!("{}…", "x".repeat(70))
        );
        let passed = render_body(&candidate("a ⇒ b"), &one_rule(), "Added one rule.", true);
        let unpassed = render_body(&candidate("a ⇒ b"), &one_rule(), "Added one rule.", false);
        assert_eq!(
            unpassed,
            format!(
                "> **Eval not passed.** This kind of change has not passed its eval suite for this build of harness. It was opened with `--allow-unpassed`, so review it with extra care.\n\n{passed}"
            )
        );
        assert_eq!(parse_trailer(&unpassed), parse_trailer(&passed));
    }

    fn past(number: u64, state: PrState, fingerprint: Option<&str>) -> PastPr {
        PastPr {
            number,
            state,
            title: "Add a rule".into(),
            head: "harness/abcd1234".into(),
            last_comment: String::new(),
            merged_at: None,
            merge_commit: None,
            labels: vec!["harness".into()],
            trailer: fingerprint.map(|f| Trailer {
                v: 1,
                kind: "agents-rule-add".into(),
                fingerprints: vec![f.into()],
                sessions: vec![],
                reverts: None,
            }),
        }
    }

    #[test]
    fn a_fingerprint_in_any_harness_pr_is_skipped_with_its_number_and_state() {
        let now = "2026-12-02T03:00:00Z".parse().unwrap();
        let prs = [
            past(11, PrState::Open, Some("bash:a:x")),
            past(12, PrState::Closed, Some("bash:b:x")),
            past(13, PrState::Merged, Some("bash:c:x")),
            past(14, PrState::Open, None),
        ];
        let reason = |fingerprint: &str| skip_reason(fingerprint, &prs, &[], now);
        assert_eq!(reason("bash:a:x").as_deref(), Some("in PR #11 (open)"));
        assert_eq!(reason("bash:b:x").as_deref(), Some("in PR #12 (closed)"));
        assert_eq!(reason("bash:c:x").as_deref(), Some("in PR #13 (merged)"));
        assert_eq!(reason("bash:d:x"), None);
        assert_eq!(
            skip_reason("bash:d:x", &[past(14, PrState::Closed, None)], &[], now),
            None,
            "a body with no trailer skips nothing"
        );
    }

    #[test]
    fn a_declined_fingerprint_waits_thirty_days() {
        let now: DateTime<Utc> = "2026-12-02T03:00:00Z".parse().unwrap();
        let declined = [
            ("bash:a:x".to_string(), now - Duration::days(29)),
            ("bash:b:x".to_string(), now - Duration::days(31)),
        ];
        assert_eq!(
            skip_reason("bash:a:x", &[], &declined, now).as_deref(),
            Some("declined 2026-11-03")
        );
        assert_eq!(skip_reason("bash:b:x", &[], &declined, now), None);
        assert_eq!(skip_reason("bash:c:x", &[], &declined, now), None);
    }

    #[test]
    fn pr_states_read_as_gh_prints_them() {
        let states: Vec<PrState> = serde_json::from_str(r#"["OPEN","CLOSED","MERGED"]"#).unwrap();
        assert_eq!(states, [PrState::Open, PrState::Closed, PrState::Merged]);
    }

    #[test]
    fn what_changed_names_the_rung_and_the_line_counts() {
        let checked = |kind, path: &str, added: usize, removed: usize| Checked {
            kind,
            path: path.into(),
            added: vec!["x".into(); added],
            removed: vec!["x".into(); removed],
        };
        assert_eq!(
            what_changed(&checked(ChangeKind::AgentsRuleAdd, "CLAUDE.md", 3, 0)),
            "Added 3 lines to `CLAUDE.md` (+3 −0). Every session in this repo reads this file, so the rule costs a little context each time."
        );
        assert_eq!(
            what_changed(&checked(
                ChangeKind::PathRuleAdd,
                ".agent/rules/testing.md",
                1,
                0
            )),
            "Added one line to the rules file `.agent/rules/testing.md` (+1 −0). Agents open a rules file only for work in its area, so it costs context only then."
        );
        assert_eq!(
            what_changed(&checked(
                ChangeKind::SkillAdd,
                ".claude/skills/seed-the-db/SKILL.md",
                6,
                0
            )),
            "Added the skill `.claude/skills/seed-the-db/SKILL.md` (+6 −0). Agents see only its name and description until a task calls for it, so it costs almost no context until then."
        );
        assert_eq!(
            what_changed(&checked(ChangeKind::StaleRemoval, "AGENTS.md", 0, 2)),
            "Deleted one instruction from `AGENTS.md` (+0 −2):\n\n> x\n> x"
        );
    }

    #[test]
    fn the_stale_pr_body_is_exactly_this() {
        let dead = DeadRef {
            target: StaleTarget {
                file: "AGENTS.md".into(),
                reference: "scripts/seed.sh".into(),
            },
            line: 14,
            removed_by: crate::stale::Removal {
                commit: "b9571ab0c1d2e3f405162738495a6b7c8d9e0f12".into(),
                date: "2026-11-20T10:00:00Z".parse().unwrap(),
                subject: "drop seed, cc @dana".into(),
            },
        };
        let checked = Checked {
            kind: ChangeKind::StaleRemoval,
            path: "AGENTS.md".into(),
            added: vec![],
            removed: vec![
                "14. **ALWAYS load fixtures with `scripts/seed.sh` before running the order tests.**"
                    .into(),
            ],
        };
        assert_eq!(
            render_stale_body(&dead, &checked, true),
            r#"## Why (evidence)
`scripts/seed.sh` was removed by commit `b9571ab` on 2026-11-20 ("drop seed, cc dana"). `AGENTS.md` line 14 still tells agents to use it.

## What changed
Deleted one instruction from `AGENTS.md` (+0 −1):

> 14. **ALWAYS load fixtures with `scripts/seed.sh` before running the order tests.**

## How to undo
Close this pull request. If it is already merged, revert its one commit: `gh pr view <number> --json mergeCommit`, then `git revert <that sha>`.

<!-- harness {"v":1,"kind":"stale-removal","fingerprints":["stale:AGENTS.md:scripts/seed.sh"],"sessions":[]} -->
"#
        );
        assert!(render_stale_body(&dead, &checked, false).starts_with("> **Eval not passed.** "));
    }

    #[test]
    fn a_checked_change_prints_its_kind_by_name() {
        assert_eq!(
            serde_json::to_string(&one_rule()).unwrap(),
            r#"{"kind":"agents-rule-add","path":"AGENTS.md","added":["21. **ALWAYS run the order tests with `--features db`.**"],"removed":[]}"#
        );
    }
}

//! What a harness change may look like, decided from the diff and never from the engine's word;
//! the engine's reply protocol; and the pull request body. Pure: no files, no git, no model.

use crate::{
    effect::{self, Window},
    frontmatter, secrets,
    signals::{BAR_DAYS, Candidate, SignalKind},
    stale::{self, DeadRef},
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

    pub fn parse(name: &str) -> Option<ChangeKind> {
        ChangeKind::ALL.into_iter().find(|k| k.as_str() == name)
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

/// The most characters one added line may have.
const LINE_CHARS: usize = 400;

/// A character a reviewer cannot see or that reorders what they see, which an agent reading the
/// file still gets: controls, zero-width and bidirectional marks, fillers and tag characters.
fn is_invisible(c: char) -> bool {
    (c.is_control() && c != '\t')
        || matches!(c,
            '\u{00AD}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{180E}' | '\u{3164}'
            | '\u{FEFF}' | '\u{FFA0}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E007F}'
            | '\u{E0100}'..='\u{E01EF}')
}

/// True when a backtick that opens a code span has a `!` right before or right after it. Claude
/// Code runs such a span as a shell command when it loads the skill. A `!` that ends a span, as
/// in `query!`, is not one.
fn has_inline_command(line: &str) -> bool {
    let (mut inside, mut before) = (false, ' ');
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '`' {
            if !inside && (before == '!' || chars.peek() == Some(&'!')) {
                return true;
            }
            inside = !inside;
        }
        before = c;
    }
    false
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
    // The path is shown in the pull request and handed to `git` and `gh`.
    if !path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c))
    {
        return Err(format!(
            "{} has characters a harness path may not hold",
            path.escape_debug()
        ));
    }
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
    if added.iter().any(|line| line.contains(is_invisible)) {
        return Err("an added line holds an invisible character".into());
    }
    if added.iter().any(|line| line.chars().count() > LINE_CHARS) {
        return Err(format!("an added line is over {LINE_CHARS} characters"));
    }
    if kind == ChangeKind::SkillAdd {
        if !frontmatter::has_only_name_and_description(after) {
            return Err("a new skill needs frontmatter with only a name and a description".into());
        }
        if added.iter().any(|line| has_inline_command(line)) {
            return Err("a new skill may not hold inline command syntax".into());
        }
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
            if !removed.iter().all(|line| line.contains(&stale.reference)) {
                return Err(format!("a deleted line does not hold {}", stale.reference));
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

const QUOTED_LINES: usize = 60;

/// The added lines as one code block, so a reviewer reads exactly what agents would load and
/// none of it is rendered. The fence is longer than any run of backticks inside, so no line can
/// close it.
fn fenced(lines: &[String]) -> String {
    let shown: Vec<String> = lines
        .iter()
        .take(QUOTED_LINES)
        .map(|line| line.chars().take(LINE_CHARS).collect())
        .collect();
    let longest_run = shown
        .iter()
        .flat_map(|line| line.split(|c| c != '`'))
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat(longest_run.max(2) + 1);
    format!("{fence}text\n{}\n{fence}", shown.join("\n"))
}

fn what_changed(checked: &Checked) -> String {
    let path = code(&checked.path);
    let lines = |n: usize| match n {
        1 => "one line".to_string(),
        n => format!("{n} lines"),
    };
    let added = || format!("\n\n{}", fenced(&checked.added));
    let (what, rest) = match checked.kind {
        ChangeKind::SkillAdd => (
            format!("Added the skill {path}"),
            format!(
                ". Agents see only its name and description until a task calls for it, so it costs almost no context until then.{}",
                added()
            ),
        ),
        ChangeKind::PathRuleAdd => (
            format!(
                "Added {} to the rules file {path}",
                lines(checked.added.len())
            ),
            format!(
                ". Agents open a rules file only for work in its area, so it costs context only then.{}",
                added()
            ),
        ),
        ChangeKind::AgentsRuleAdd => (
            match checked.added.len() {
                1 => format!("Added one rule to {path}"),
                n => format!("Added {} to {path}", lines(n)),
            },
            format!(
                ". Every session in this repo reads this file, so the rule costs a little context each time.{}",
                added()
            ),
        ),
        ChangeKind::StaleRemoval => {
            let quoted: Vec<String> = checked.removed.iter().map(|l| format!("> {l}")).collect();
            (
                format!("Deleted one instruction from {path}"),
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
static ISSUE_REF: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(#|\bGH-)(\d)"));
static LEADING_MARK: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:[#>]+|[-+*]|\d+[.)])(?:\s+|$)"));
static FENCE: LazyLock<Regex> = LazyLock::new(|| re(r"(`|~)[`~]{2,}"));

pub const TITLE_CHARS: usize = 70;
const SUMMARY_CHARS: usize = 600;

/// The engine's own words, made safe to show in a pull request. Untrusted session text and PR
/// comments shaped them, so: one line, no link or image, no URL GitHub would link, no `@mention`,
/// no issue reference, no code fence, no HTML or HTML entity, no heading, quote or list mark at
/// the start, and at most `max_chars` characters.
pub fn plain(text: &str, max_chars: usize) -> String {
    let mut text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    // Removing one match can join the halves of another (`@@name`, `hthttp://tp://`) or uncover
    // the next mark at the start (`> - text`, and `#12`, which becomes `# 12`).
    loop {
        let next = MD_LINK.replace_all(&text, "$1");
        let next = URL_START.replace_all(&next, "");
        let next = MENTION.replace_all(&next, "$1$2");
        let next = ISSUE_REF.replace_all(&next, "$1 $2");
        let next = LEADING_MARK.replace(&next, "").into_owned();
        if next == text {
            break;
        }
        text = next;
    }
    let text = text.replace("](", "] (");
    let text = FENCE.replace_all(&text, "$1");
    let mut cut: String = text.chars().take(max_chars).collect();
    if cut.len() < text.len() {
        cut.push('…');
    }
    cut.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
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

/// The body of the pull request that reverts a merged change the signals say did not help
/// (05 spec §4). `pr` is the merged pull request; its title is text a person may have edited.
pub fn render_revert_body(pr: &PastPr, merge_sha: &str, before: Window, after: Window) -> String {
    let n = pr.number;
    let why = format!(
        "#{n} (\"{}\") was merged to stop a problem that kept coming back, and it is coming back as often as before. \
         In the {} days before the merge it showed up in {} of {} sessions. Since the merge it showed up in {} of {}.",
        plain(&pr.title, TITLE_CHARS),
        effect::BEFORE_DAYS,
        before.hits,
        before.sessions,
        after.hits,
        after.sessions,
    );
    let what = format!(
        "Reverted the one commit of #{n} (`{}`), made by `git revert` with no model involved.",
        merge_sha.get(..7).unwrap_or(merge_sha)
    );
    body(true, &why, &what, &revert_trailer(n))
}

/// Names the pull request a revert undoes, so it is opened once.
pub fn revert_trailer(reverts: u64) -> Trailer {
    Trailer {
        v: 1,
        kind: "revert".into(),
        fingerprints: vec![],
        sessions: vec![],
        reverts: Some(reverts),
    }
}

pub const AUTO_MERGED_LABEL: &str = "harness:auto-merged";
pub const REVERT_LABEL: &str = "harness:revert";
pub const POLICY_LABEL: &str = "harness:policy";

/// What the trailer of a policy pull request carries: the kind it would switch off, and the
/// undone pull request that is its evidence. One undone merge gets one policy pull request.
pub fn policy_fingerprint(kind: ChangeKind, undone: u64) -> String {
    format!("policy:{}:#{undone}", kind.as_str())
}

/// The body of the pull request that takes `kind` off the repo's `auto_merge` list after a
/// person undid one of the agent's merges (05 spec §5).
pub fn render_policy_body(kind: ChangeKind, undone: &PastPr, reverted_by: &str) -> String {
    let (kind_name, n) = (kind.as_str(), undone.number);
    let why = format!(
        "The agent merged #{n} (\"{}\") by itself, as a `{kind_name}`. Commit `{}` on the default branch then reverted it.",
        plain(&undone.title, TITLE_CHARS),
        reverted_by.get(..7).unwrap_or(reverted_by),
    );
    let what = format!(
        "Removed `{kind_name}` from `auto_merge` in `.harness/config.toml`. \
         Merge this and the agent stops merging that kind of change; it will still open them for a person. \
         Close this without merging and the agent keeps the right. While this is open, the agent merges none."
    );
    body(true, &why, &what, &policy_trailer(kind, n))
}

pub fn policy_trailer(kind: ChangeKind, undone: u64) -> Trailer {
    Trailer {
        v: 1,
        kind: "policy".into(),
        fingerprints: vec![policy_fingerprint(kind, undone)],
        sessions: vec![],
        reverts: None,
    }
}

/// Everything the agent's right to merge one pull request rests on (03 spec §10).
pub struct MergeCheck<'a> {
    pub kind: ChangeKind,
    /// `auto_merge` from the repo's committed `.harness/config.toml`.
    pub auto_merge: &'a [String],
    pub eligible: bool,
    /// When the commit that removed the dead path was made.
    pub removed_at: DateTime<Utc>,
    pub now: DateTime<Utc>,
    pub prs: &'a [PastPr],
    /// The lines the change deletes.
    pub removed: &'a [String],
}

/// True while an open policy pull request names `kind`: the team has not yet said whether the
/// agent keeps the right to merge it (05 spec §5).
pub fn suspended(kind: ChangeKind, prs: &[PastPr]) -> bool {
    let policy = format!("policy:{}:", kind.as_str());
    prs.iter().any(|pr| {
        pr.state == PrState::Open
            && pr.labels.iter().any(|label| label == POLICY_LABEL)
            && pr
                .trailer
                .as_ref()
                .is_some_and(|t| t.fingerprints.iter().any(|f| f.starts_with(&policy)))
    })
}

/// True only when every condition holds. In v1 only a deletion may be merged without a person.
pub fn may_merge(check: &MergeCheck) -> bool {
    let kind_name = check.kind.as_str();
    check.kind == ChangeKind::StaleRemoval
        && check.auto_merge.iter().any(|listed| listed == kind_name)
        && check.eligible
        && check.now - check.removed_at >= Duration::days(stale::REMOVAL_AGE_DAYS)
        && !suspended(check.kind, check.prs)
        && !check.removed.iter().any(|line| stale::is_prohibition(line))
}

/// One line per kind of harness pull request: how the team has judged them so far (05 spec §6).
/// `reverted` holds the numbers of merged pull requests that a later commit undid.
pub fn kind_counts(prs: &[PastPr], reverted: &[u64]) -> Vec<String> {
    let mut by_kind: std::collections::BTreeMap<&str, [usize; 4]> = Default::default();
    for pr in prs {
        let Some(trailer) = &pr.trailer else {
            continue;
        };
        let counts = by_kind.entry(&trailer.kind).or_default();
        match pr.state {
            PrState::Open => counts[0] += 1,
            PrState::Merged => counts[1] += 1,
            PrState::Closed => counts[2] += 1,
        }
        counts[3] += usize::from(pr.state == PrState::Merged && reverted.contains(&pr.number));
    }
    by_kind
        .into_iter()
        .map(|(kind, [open, merged, closed, reverted])| {
            format!(
                "{kind}: {open} open, {merged} merged, {closed} closed unmerged, {reverted} reverted"
            )
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum PrState {
    Open,
    Closed,
    Merged,
}

impl PrState {
    pub fn as_str(self) -> &'static str {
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
pub const RETRY_DAYS: i64 = 7;

/// Why a candidate gets no engine run tonight: a harness PR already carries its fingerprint, open
/// (a duplicate), closed (rejected) or merged (done); or the engine said `no change` to it less
/// than `DECLINED_DAYS` ago; or its last run was refused or failed less than `RETRY_DAYS` ago,
/// so one stuck candidate cannot take every night's runs. None means go ahead.
pub fn skip_reason(
    fingerprint: &str,
    prs: &[PastPr],
    declined: &[(String, DateTime<Utc>)],
    unopened: &[(String, DateTime<Utc>)],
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
    let within = |list: &[(String, DateTime<Utc>)], days: i64| {
        let recent = |(f, at): &&(String, DateTime<Utc>)| {
            f == fingerprint && now - *at < Duration::days(days)
        };
        list.iter()
            .find(recent)
            .map(|(_, at)| at.format("%Y-%m-%d").to_string())
    };
    within(declined, DECLINED_DAYS)
        .map(|day| format!("declined {day}"))
        .or_else(|| {
            within(unopened, RETRY_DAYS)
                .map(|day| format!("no pull request on {day}; waits {RETRY_DAYS} days"))
        })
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
                "a new skill needs frontmatter with only a name and a description",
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
        assert_eq!(wrong, "a deleted line does not hold scripts/seed.sh");
        let both = check(
            &[change("AGENTS.md", Some(WITH_DEAD_REFERENCE), Some(""))],
            Some(&stale),
        )
        .unwrap_err();
        assert_eq!(both, "a deleted line does not hold scripts/seed.sh");
        let spaced = "1. Use `scripts/seed.sh` first.\n\n2. Run the gate.\n";
        let tidied = check(
            &[change(
                "AGENTS.md",
                Some(spaced),
                Some("2. Run the gate.\n"),
            )],
            Some(&stale),
        )
        .unwrap();
        assert_eq!(
            tidied.removed,
            ["1. Use `scripts/seed.sh` first."],
            "the blank line beside it may go too"
        );
    }

    #[test]
    fn a_path_outside_the_plain_characters_is_refused_and_any_path_is_shown_as_code() {
        for path in [
            ".agent/rules/a b.md",
            ".agent/rules/`x`.md",
            ".claude/rules/é.md",
            "docs/@dana\n## Why/CLAUDE.md",
        ] {
            assert_eq!(
                check(&[change(path, None, Some("x\n"))], None).unwrap_err(),
                format!(
                    "{} has characters a harness path may not hold",
                    path.escape_debug()
                )
            );
        }
        let odd = Checked {
            path: "a`b|c.md".into(),
            ..one_rule()
        };
        assert!(
            what_changed(&odd).starts_with("Added one rule to `` a`b\\|c.md `` (+1 −0)."),
            "{}",
            what_changed(&odd)
        );
    }

    #[test]
    fn an_added_line_may_not_hide_text_or_run_long() {
        let adding = |line: &str| {
            let after = format!("{RULES}{line}\n");
            check(&[change("AGENTS.md", Some(RULES), Some(&after))], None).map(|c| c.kind)
        };
        for hidden in [
            "21. Run the gate.\u{202E}txt.exe",
            "21. Run\u{200B} the gate.",
            "21. Run the gate.\u{E0041}\u{E0042}",
            "21. Run the gate.\u{2066}",
            "21. Run the \u{1b}[8mgate.",
        ] {
            assert_eq!(
                adding(hidden).unwrap_err(),
                "an added line holds an invisible character",
                "{hidden:?}"
            );
        }
        assert_eq!(
            adding("21.\tRun the gate with `just gate` — always."),
            Ok(ChangeKind::AgentsRuleAdd)
        );
        assert_eq!(adding(&"é".repeat(400)), Ok(ChangeKind::AgentsRuleAdd));
        assert_eq!(
            adding(&"é".repeat(401)).unwrap_err(),
            "an added line is over 400 characters"
        );
    }

    #[test]
    fn a_new_skill_holds_only_a_name_a_description_and_no_inline_command() {
        let skill = |text: &str| {
            check(
                &[change(
                    ".claude/skills/seed-the-db/SKILL.md",
                    None,
                    Some(text),
                )],
                None,
            )
            .map(|c| c.kind)
        };
        assert_eq!(skill(SKILL), Ok(ChangeKind::SkillAdd));
        for extra in ["allowed-tools: Bash", "hooks: {}", "model: opus"] {
            let text = SKILL.replace("---\n\n", &format!("{extra}\n---\n\n"));
            assert_eq!(
                skill(&text).unwrap_err(),
                "a new skill needs frontmatter with only a name and a description",
                "{extra}"
            );
        }
        for inline in ["Status: !`git status`", "Status: `!git status`", "```!"] {
            assert_eq!(
                skill(&format!("{SKILL}{inline}\n")).unwrap_err(),
                "a new skill may not hold inline command syntax",
                "{inline}"
            );
        }
        let macros =
            format!("{SKILL}2. After changing a `query!`/`query_as!` call, run it again.\n");
        assert_eq!(skill(&macros), Ok(ChangeKind::SkillAdd));
        let rule = format!("{RULES}21. NEVER write !`command` in a skill.\n");
        assert_eq!(
            check(&[change("AGENTS.md", Some(RULES), Some(&rule))], None)
                .unwrap()
                .kind,
            ChangeKind::AgentsRuleAdd,
            "only a skill file can run an inline command"
        );
    }

    #[test]
    fn added_lines_are_quoted_in_a_fence_they_cannot_close() {
        let checked = Checked {
            added: vec![
                "Run this:".into(),
                "````sh".into(),
                "just seed".into(),
                "````".into(),
                "@dana <!-- harness {} --> [x](https://evil.example)".into(),
                "é".repeat(500),
            ],
            ..one_rule()
        };
        let shown = what_changed(&checked);
        assert_eq!(
            shown.split_once("\n\n").unwrap().1,
            format!(
                "`````text\nRun this:\n````sh\njust seed\n````\n@dana <!-- harness {{}} --> [x](https://evil.example)\n{}\n`````",
                "é".repeat(400)
            )
        );
        let many = Checked {
            added: vec!["x".into(); 80],
            ..one_rule()
        };
        assert_eq!(what_changed(&many).lines().count(), 2 + 1 + 60 + 1);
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

```text
21. **ALWAYS run the order tests with `--features db`.**
```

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
            (
                "AT&T &lt;b&gt; &#64;dana",
                "AT&amp;T &amp;lt;b&amp;gt; &amp;# 64;dana",
            ),
            ("## How to undo", "How to undo"),
            ("#12 is fixed, as is GH-7", "12 is fixed, as is GH- 7"),
            ("> - 1. Quoted", "Quoted"),
            ("- [ ] Do it", "[ ] Do it"),
            ("**Bold** start, -x flag", "**Bold** start, -x flag"),
            ("-x is the flag", "-x is the flag"),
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
            body.lines().nth(14).unwrap(),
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
        let reason = |fingerprint: &str| skip_reason(fingerprint, &prs, &[], &[], now);
        assert_eq!(reason("bash:a:x").as_deref(), Some("in PR #11 (open)"));
        assert_eq!(reason("bash:b:x").as_deref(), Some("in PR #12 (closed)"));
        assert_eq!(reason("bash:c:x").as_deref(), Some("in PR #13 (merged)"));
        assert_eq!(reason("bash:d:x"), None);
        assert_eq!(
            skip_reason(
                "bash:d:x",
                &[past(14, PrState::Closed, None)],
                &[],
                &[],
                now
            ),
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
            skip_reason("bash:a:x", &[], &declined, &[], now).as_deref(),
            Some("declined 2026-11-03")
        );
        assert_eq!(skip_reason("bash:b:x", &[], &declined, &[], now), None);
        assert_eq!(skip_reason("bash:c:x", &[], &declined, &[], now), None);
    }

    #[test]
    fn a_fingerprint_whose_run_was_refused_or_failed_waits_seven_days() {
        let now: DateTime<Utc> = "2026-12-02T03:00:00Z".parse().unwrap();
        let unopened = [
            ("bash:a:x".to_string(), now - Duration::days(6)),
            ("bash:b:x".to_string(), now - Duration::days(7)),
        ];
        assert_eq!(
            skip_reason("bash:a:x", &[], &[], &unopened, now).as_deref(),
            Some("no pull request on 2026-11-26; waits 7 days")
        );
        assert_eq!(skip_reason("bash:b:x", &[], &[], &unopened, now), None);
        assert_eq!(skip_reason("bash:c:x", &[], &[], &unopened, now), None);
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
            "Added 3 lines to `CLAUDE.md` (+3 −0). Every session in this repo reads this file, so the rule costs a little context each time.\n\n```text\nx\nx\nx\n```"
        );
        assert_eq!(
            what_changed(&checked(
                ChangeKind::PathRuleAdd,
                ".agent/rules/testing.md",
                1,
                0
            )),
            "Added one line to the rules file `.agent/rules/testing.md` (+1 −0). Agents open a rules file only for work in its area, so it costs context only then.\n\n```text\nx\n```"
        );
        assert_eq!(
            what_changed(&checked(
                ChangeKind::SkillAdd,
                ".claude/skills/seed-the-db/SKILL.md",
                6,
                0
            )),
            "Added the skill `.claude/skills/seed-the-db/SKILL.md` (+6 −0). Agents see only its name and description until a task calls for it, so it costs almost no context until then.\n\n```text\nx\nx\nx\nx\nx\nx\n```"
        );
        assert_eq!(
            what_changed(&checked(ChangeKind::StaleRemoval, "AGENTS.md", 0, 2)),
            "Deleted one instruction from `AGENTS.md` (+0 −2):\n\n> x\n> x"
        );
    }

    fn labelled(
        number: u64,
        state: PrState,
        kind: &str,
        fingerprint: &str,
        labels: &[&str],
    ) -> PastPr {
        PastPr {
            number,
            state,
            title: format!("Proposal {number}, cc @dana"),
            head: format!("harness/{number}"),
            last_comment: String::new(),
            merged_at: None,
            merge_commit: None,
            labels: labels.iter().map(|l| l.to_string()).collect(),
            trailer: Some(Trailer {
                v: 1,
                kind: kind.into(),
                fingerprints: vec![fingerprint.into()],
                sessions: vec![],
                reverts: None,
            }),
        }
    }

    #[test]
    fn the_agent_merges_only_when_every_condition_holds() {
        let now: DateTime<Utc> = "2026-12-02T03:00:00Z".parse().unwrap();
        let listed = ["skill-add".to_string(), "stale-removal".to_string()];
        let closed_policy = [labelled(
            20,
            PrState::Closed,
            "policy",
            "policy:stale-removal:#9",
            &["harness", POLICY_LABEL],
        )];
        let removed = ["2. **ALWAYS load fixtures with `scripts/seed.sh`.**".to_string()];
        let all_true = || MergeCheck {
            kind: ChangeKind::StaleRemoval,
            auto_merge: &listed,
            eligible: true,
            removed_at: now - Duration::days(7),
            now,
            prs: &closed_policy,
            removed: &removed,
        };
        assert!(may_merge(&all_true()));

        // A person decides whether a rule that forbids something can go.
        let forbids = [
            removed[0].clone(),
            "3. **NEVER run `scripts/seed.sh` on production.**".to_string(),
        ];
        assert!(!may_merge(&MergeCheck {
            removed: &forbids,
            ..all_true()
        }));

        assert!(!may_merge(&MergeCheck {
            kind: ChangeKind::SkillAdd,
            ..all_true()
        }));
        assert!(!may_merge(&MergeCheck {
            auto_merge: &listed[..1],
            ..all_true()
        }));
        assert!(!may_merge(&MergeCheck {
            auto_merge: &[],
            ..all_true()
        }));
        assert!(!may_merge(&MergeCheck {
            eligible: false,
            ..all_true()
        }));
        assert!(!may_merge(&MergeCheck {
            removed_at: now - Duration::days(6),
            ..all_true()
        }));
        let open = |fingerprint: &str, labels: &[&str]| {
            [labelled(21, PrState::Open, "policy", fingerprint, labels)]
        };
        assert!(!may_merge(&MergeCheck {
            prs: &open("policy:stale-removal:#9", &["harness", POLICY_LABEL]),
            ..all_true()
        }));
        // An open policy PR about another kind, or a PR that only looks like one, suspends nothing.
        assert!(may_merge(&MergeCheck {
            prs: &open("policy:skill-add:#9", &["harness", POLICY_LABEL]),
            ..all_true()
        }));
        assert!(may_merge(&MergeCheck {
            prs: &open("policy:stale-removal:#9", &["harness"]),
            ..all_true()
        }));
    }

    #[test]
    fn the_revert_and_policy_bodies_are_exactly_these() {
        let merged = labelled(
            12,
            PrState::Merged,
            "agents-rule-add",
            "bash:cargo test:x",
            &[],
        );
        let before = Window {
            sessions: 12,
            hits: 6,
        };
        let after = Window {
            sessions: 20,
            hits: 10,
        };
        assert_eq!(
            render_revert_body(&merged, "4c1d9e0f55aa", before, after),
            r#"## Why (evidence)
#12 ("Proposal 12, cc dana") was merged to stop a problem that kept coming back, and it is coming back as often as before. In the 14 days before the merge it showed up in 6 of 12 sessions. Since the merge it showed up in 10 of 20.

## What changed
Reverted the one commit of #12 (`4c1d9e0`), made by `git revert` with no model involved.

## How to undo
Close this pull request. If it is already merged, revert its one commit: `gh pr view <number> --json mergeCommit`, then `git revert <that sha>`.

<!-- harness {"v":1,"kind":"revert","fingerprints":[],"sessions":[],"reverts":12} -->
"#
        );
        let undone = labelled(
            9,
            PrState::Merged,
            "stale-removal",
            "stale:AGENTS.md:a/b",
            &[],
        );
        assert_eq!(
            render_policy_body(ChangeKind::StaleRemoval, &undone, "0a1b2c3d4e5f"),
            r#"## Why (evidence)
The agent merged #9 ("Proposal 9, cc dana") by itself, as a `stale-removal`. Commit `0a1b2c3` on the default branch then reverted it.

## What changed
Removed `stale-removal` from `auto_merge` in `.harness/config.toml`. Merge this and the agent stops merging that kind of change; it will still open them for a person. Close this without merging and the agent keeps the right. While this is open, the agent merges none.

## How to undo
Close this pull request. If it is already merged, revert its one commit: `gh pr view <number> --json mergeCommit`, then `git revert <that sha>`.

<!-- harness {"v":1,"kind":"policy","fingerprints":["policy:stale-removal:#9"],"sessions":[]} -->
"#
        );
    }

    #[test]
    fn pull_requests_are_counted_per_kind() {
        let prs = [
            labelled(1, PrState::Open, "agents-rule-add", "a", &[]),
            labelled(2, PrState::Merged, "agents-rule-add", "b", &[]),
            labelled(3, PrState::Merged, "agents-rule-add", "c", &[]),
            labelled(4, PrState::Closed, "agents-rule-add", "d", &[]),
            labelled(5, PrState::Closed, "stale-removal", "e", &[]),
            labelled(6, PrState::Merged, "stale-removal", "f", &[]),
            PastPr {
                trailer: None,
                ..labelled(7, PrState::Open, "", "", &[])
            },
        ];
        assert_eq!(
            kind_counts(&prs, &[3, 6, 4]),
            [
                "agents-rule-add: 1 open, 2 merged, 1 closed unmerged, 1 reverted",
                "stale-removal: 0 open, 1 merged, 1 closed unmerged, 1 reverted"
            ]
        );
        assert_eq!(
            ChangeKind::parse("stale-removal"),
            Some(ChangeKind::StaleRemoval)
        );
        assert_eq!(ChangeKind::parse("policy"), None);
    }

    #[test]
    fn the_stale_pr_body_is_exactly_this() {
        let dead = DeadRef {
            target: StaleTarget {
                file: "AGENTS.md".into(),
                reference: "scripts/seed.sh".into(),
            },
            line: 14,
            text: "14. **ALWAYS load fixtures with `scripts/seed.sh` before running the order tests.**".into(),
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

<!-- harness {"v":1,"kind":"stale-removal","fingerprints":["stale:AGENTS.md:scripts/seed.sh:01982fab"],"sessions":[]} -->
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

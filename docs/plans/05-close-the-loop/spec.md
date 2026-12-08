# 05 — Close the loop

**Status:** Approved 2026-12-02 (owner pre-approved finished specs on 2026-12-01; decisions in §9) · **Date:** 2026-09-30, finished 2026-12-02 · **Depends on:** 03, and built with it in v1 (decided 2026-10-21; `../00-architecture/spec.md` §8) · **Architecture:** `../00-architecture/spec.md` · **Plan:** [`../03-slow-lane-signals/plan.md`](../03-slow-lane-signals/plan.md) (one plan covers 03 and 05)

Claims are marked ✅ (verified in-session, with a `path:line`, a URL or a probe), 📄 (cited by research) or ❓ (unverified, listed in §10), per rule 6. Line numbers are as of commit `8709792`. "03 §n" means [`../03-slow-lane-signals/spec.md`](../03-slow-lane-signals/spec.md).

## 1. Goal

Find out whether the harness engineer's changes **actually help**, and keep the harness from rotting:

- **Staleness.** Find instructions that merged code made stale, and open PRs that delete them. 📄 No surveyed tool does this on merge (research §4, gap 6).
- **Effect of merged changes.** For each merged change that came from a signal, compare how often that signal shows up before and after the merge.
- **Keeping the right to merge.** A kind the agent merges keeps that right only while its merges stick.
- **Judgment quality.** The merged-versus-rejected count, per change kind.

All four run inside 03's nightly run (03 §8, steps 4, 5 and 7). 05 adds no command, no table and no server call.

## 2. Why this matters (📄 research §0, item 7)

Studies found always-loaded context files often add cost without raising success, while targeted, measured changes do help. Without these checks the engineer cannot tell the two apart, and it risks becoming "a background agent that tweaks prompts".

## 3. Staleness check

**An instruction is stale when it points at a path the repo used to have and no longer has.** v1 checks paths only (decision 4).

### Finding dead references (plain code, no model)

1. In the fresh clone, read every harness file (the same path set as 03 §5).
2. Take each backticked span that looks like a repo path: no spaces, has a `/`, and does not start with `/`, `~`, `$`, `<` or `http`, and holds none of `*`, `{`, `…`.
3. Keep those that do not exist in the clone, tried from the repo root and from the harness file's own folder.
4. Ask git who removed it: `git --literal-pathspecs log --diff-filter=D --format=%H%x09%cI%x09%s -1 -- <path>`. ✅ This returns the commit for a deleted path and for the old name of a renamed one, and nothing for a path that never existed (03 §15, git probe).
5. A reference is a **stale candidate** when that commit exists and is at least 7 days old.

Step 4 is what ties the check to merged code. An example path, a planned path or a path in another repo never existed here, so it is never a candidate.

### Deciding and deleting (the `find-stale` skill)

- At most one candidate a night goes to the engine, as `stale.json`: the file, the line, the reference, and the removing commit's short hash, date and subject.
- The skill deletes exactly that instruction, or replies `no change: still-true | needs-edit | not-an-instruction`. An instruction that only needs its path updated is `needs-edit`: v1 deletes or leaves alone, and never rewrites (03 decision 8).
- Code then checks the diff: deletions only, at most 10 lines, in the named file, and every deleted line that is not blank holds the dead reference (03 §5).

### The PR

Same three fields as every harness PR (03 §9). The evidence is the commit, not sessions:

```markdown
## Why (evidence)
`scripts/seed.sh` was removed by commit `b9571ab` on 2026-11-20 ("drop seed"). `AGENTS.md` line 14 still tells agents to use it.

## What changed
Deleted one instruction from `AGENTS.md` (+0 −1):

> 14. **ALWAYS load fixtures with `scripts/seed.sh` before running the order tests.**

## How to undo
Close this pull request. If it is already merged, revert its one commit: `gh pr view <number> --json mergeCommit`, then `git revert <that sha>`.

<!-- harness {"v":1,"kind":"stale-removal","fingerprints":["stale:AGENTS.md:scripts/seed.sh:93b084fd"],"sessions":[]} -->
```

The fingerprint `stale:<file>:<path>:<hash of the line>` (decision 10) goes through the same skip rules as any candidate (03 §9), so a closed staleness PR is not opened again.

## 4. Effect of merged changes

For every merged `harness` PR whose trailer holds signal fingerprints (so not `stale-removal`), using this laptop's signal records (03 §3):

| Term | Meaning |
|---|---|
| **Before** | The 14 days before the merge |
| **After** | From the day after the merge until now, at most 45 days |
| **Rate** | Sessions in the window with any of the PR's fingerprints ÷ all sessions recorded for the project in the window |

| Verdict | When |
|---|---|
| `too-early` | Fewer than 14 days after the merge, or fewer than 10 sessions in the after window |
| `not-enough-data` | 45 days passed with fewer than 10 sessions. Final. |
| `helped` | After rate ≤ half the before rate |
| `did-not-help` | After rate ≥ the before rate |
| `unclear` | Anything between |

- `repeated_tool_failure` signals count here even though they cannot start a proposal: a rule that works should make the failure itself rarer.
- **On `did-not-help`:** the daemon opens one **revert PR** for that change, made by `git revert` with no engine run, labelled `harness` and `harness:revert`, with both rates in its evidence section. It always waits for a person. Its trailer names the PR it reverts, so it is opened once.
- **How a verdict reads (changed 2026-12-08, rule 8).** The names in the table are this spec's names. The nightly log, `harness status` and the menu-bar app say them in plain words: "too early to say", "not enough sessions to say", "helped", "unclear", "did not help", followed by the counts, e.g. "#6: too early to say (failed in 0 of 5 sessions before the merge, 0 of 10 after)". Reason: the line is read by a person in the panel, and `.agent/rules/design.md` principle 3 asks for plain language over slugs. Nothing reads the words back (✅ `crates/harness-core/src/effect.rs`, `Verdict::as_str`; the revert acts on the enum, not the text). Lines written before this date keep the old wording.
- Every verdict is written to the nightly log. Nothing else happens on `helped`, `unclear`, `too-early` or `not-enough-data`.

**Why this is safe to run on small numbers.** The only verdict that acts is `did-not-help`, and it needs the friction to be seen at least as often as before, in at least 10 later sessions. A quiet fortnight in which nobody touched that part of the repo gives `helped` or `unclear`, and both do nothing. So the known trap, comparing a busy week with a quiet one, can cause a missed revert but not a wrong one. Rates per session, not raw counts, take out the plain effect of there being more or fewer sessions.

## 5. Keeping the right to merge

In v1 the agent can merge one kind, `stale-removal`, and only where the repo opted in (03 §10). A deletion has no signal to watch, so its after-merge check is whether the merge **stuck**:

- An agent-merged PR (label `harness:auto-merged`) counts as **undone** when the default branch has a commit whose message holds `This reverts commit <its merge sha>`. That is the line `git revert` writes.
- When one is undone, the daemon opens a **policy PR**: it removes the kind from `auto_merge` in the repo's `.harness/config.toml`, is labelled `harness` and `harness:policy`, and names the undone PR as its evidence. It waits for a person.
- While that policy PR is open, the kind is not merged by the agent (03 §10). Merging it takes the kind off the list for good, until someone edits the file back. Closing it unmerged is the team saying the kind keeps its right.

All of this is read from GitHub and git each night. There is no local flag to drift.

Before any after-merge history exists, a kind's right to merge rests on its eval suite alone (decided 2026-10-21).

## 6. Judgment quality

`harness nightly` prints, and logs, one line per kind from the same PR list it already fetched: open, merged, closed unmerged, and reverted. This is 03's online metric (`.agent/rules/agent-evals.md`). Nothing is stored; GitHub holds the history.

## 7. Rules fixed before any result is read (rule 19)

These numbers are set here, before the first merged PR exists: the 14-day before window, the 14-day minimum and 45-day maximum after window, the 10-session minimum, the half-rate line for `helped`, the equal-rate line for `did-not-help`, the 7-day age for a removing commit, and "one undone merge opens a policy PR". Changing any of them needs a dated line in §9 with the reason.

## 8. Testing

- Unit tests in `harness-core` for the reference scanner (each exclusion in §3 step 2), the verdict function (each row of §4's table and each boundary), and the undone-merge check.
- Temp-repo tests for the git evidence step, with a real `git` and a local bare repo.
- The `stale-removal` eval suite (03 §6): 3 truly stale cases and 3 still-true traps, with no wrong deletion allowed.
- Live acceptance C5, C6 and C8 in the plan: a staleness PR on the scratch repo for a planted stale instruction, an agent merge, and a policy PR after that merge is reverted.

## 9. Decision log

Made on 2026-12-02 under the owner's standing instruction of 2026-12-01. "(was Qn)" points at open question n of the 2026-09-30 outline.

| # | Question | Decision | Reason |
|---|---|---|---|
| 1 | Attribution method (was Q1) | **Before and after windows on the change's own fingerprints. No holdout.** | A holdout means serving two versions of a repo's harness to different sessions, which is new machinery and halves an already small sample. Fingerprints make the comparison specific to the change. The verdict that acts can only err towards doing nothing (§4). |
| 2 | Minimum sample before an effect is reported (was Q2) | **14 days and 10 sessions after the merge.** | ✅ One repo saw 19 sessions in 7 days when measured (02 spec §6), so 10 is about half a week of real use and still means something for a rate. Below that the verdict is `too-early`, which is logged and does nothing. |
| 3 | When a kind loses the right to merge; what "didn't help" means (was Q3) | **One agent-merged change undone by a revert opens a policy PR that takes the kind off the list. For signal-driven changes, "didn't help" is an after rate at or above the before rate, and it opens a revert PR for that one change.** | Only `stale-removal` can be agent-merged (03 decision 7), and a deletion has no signal, so "a person reverted it" is the one honest measure. One is enough: the kind is supposed to be safe by construction, so a single miss is news. Both outcomes are PRs, so a person decides and can undo. |
| 4 | What counts as stale | **A backticked repo path that git says was deleted or renamed.** Commands, flags, function names and prose claims are not checked in v1. | It can be proven from the repo with one `git log` call, and it gives the PR a commit to cite. Every other kind of staleness needs a model to guess, and a guess is not grounds for a deletion that may be merged without a person. |
| 5 | Where the suspended state lives | **On GitHub: an open `harness:policy` PR.** No local file. | Every laptop sees the same answer, and the way to overrule it is the way teams already overrule things: close the PR. |
| 6 | A 7-day wait before a removing commit counts | **Yes.** | The person who deleted the file may be about to fix the docs in their own follow-up. Racing them makes noise. |
| 7 | Is the effect computed from one laptop's sessions or the team's? | **This laptop's**, because signals are local in v1 (03 decision 3). | Two laptops may reach different verdicts; the revert PR's trailer means at most one is opened. Team-wide rates arrive with the server table, when it is needed. |
| 8 | 2026-12-02: how many policy PRs, and how a later run knows one was opened | **One per undone agent merge: the trailer fingerprint is `policy:<kind>:#<undone PR>`.** No new one is opened for a kind while one is open. | A policy PR closed unmerged means the team kept the right after seeing that one revert. A fingerprint of the kind alone would then hide every later revert of the same kind for good. Tested by `an_undone_agent_merge_opens_a_policy_pr` and `a_closed_policy_pr_restores_the_right` (`crates/harness-cli/src/slow_lane/nightly.rs`). |
| 9 | 2026-12-02: a merged signal-driven change that someone already reverted | **No verdict and no revert PR.** | The change is no longer in the repo, so its after window measures nothing, and a second revert would re-apply nothing useful. |
| 10 | 2026-12-02 (review): which line a staleness candidate is, and what may be deleted for it | **The fingerprint is `stale:<file>:<path>:<first 8 hex characters of SHA-256 of the line's text>`. A pull request with the earlier form `stale:<file>:<path>` still suppresses the candidate. The diff may delete only lines that hold the dead reference. A deleted line that forbids something is never merged by the agent. The path goes to `git log` as a literal pathspec. A revert PR for a merge commit uses `git revert -m 1`.** | With one fingerprint per file and path, a closed pull request about one line hid every other line naming the same dead path for good. The other four are in 03 decisions 23, 26 and 27. |
| 11 | 2026-12-08: what happens to the `harness:auto-merged` label when GitHub refuses the merge | **The label is taken back off, and the run logs the refusal as `failed`.** If the label cannot be removed either, the log line says so. Extended the same day after review: a merge that reports an error first asks GitHub what it holds (`merge_took`); a merge GitHub took stands, and with no answer the label stays, because an uncounted agent merge is the worse mistake. A held request counts only when it is for the head the agent checked (`headRefOid`): one for another head is somebody else's. Known and accepted: when GitHub gives no answer the label stays and nothing asks again later, so a person's later merge of that one pull request would count as the agent's. | The label goes on before the merge so that no agent merge is uncounted (§5). Left on after a refusal, it would count a person's later merge as the agent's, and a revert of that merge would open a policy PR against a merge the agent never made. Found by reading the code for the open row in the 03 spec about repos that do not allow auto-merge; ✅ `merge` in `crates/harness-cli/src/slow_lane/nightly.rs`, test `a_merge_github_refuses_takes_the_label_back_off`. ❓ What `gh` really prints on such a repo was not seen; the test's error text is a stand-in. |

## 10. Not verified

| Claim | Why not | Where it gets checked |
|---|---|---|
| ~~GitHub's squash merge commit is what `git revert` names in "This reverts commit …"~~ | Settled 2026-12-08 on the scratch repo: pull request #4's merge commit is `9d4cf6f`, and the commit that reverted it, `264818c`, says "This reverts commit 9d4cf6f…", the line the verdict looks for (`crates/harness-core/src/effect.rs:115`) | Done |
| The path pattern in §3 step 2 finds most real references and few false ones | Needs real harness files; this repo's own are a first test | ✅ First test, 2026-12-02 (plan Task 7): the scanner (`scan` in `crates/harness-cli/src/slow_lane/nightly.rs`) run on a clone of this repo at `bb556e1` plus Task 7 found **113** path references, **41** missing, **0** removed by git. So no false stale candidate here; every missing path is one git never had (planned paths, `path:line` citations, paths in other repos). The count includes the `AGENTS.md` files inside the eval cases' invented repos under `evals/slow-lane/cases/`, because a harness file is matched by name at any depth. ❓ Recall on a repo with real removed paths is still unmeasured; acceptance C5 plants one. Second test, 2026-12-08: `harness nightly --dry-run` on this repo at `b60f2bb` printed "path references: 123, missing: 37, removed by git: 0" and proposed nothing. The day before, a fact-check by a reader had found 13 stale statements in this repo's own instruction files (change log of 2026-12-08, round 47). None of the 13 was a path that a commit removed: they were a test name that never existed, a wrong key format, missing flags, a future-tense sentence and the like. So the check found 0 of 13, by design: it looks only for paths that git says were deleted. The missing paths were then listed by a script that copies the pattern (it found 38 in `AGENTS.md`, `.agent/rules/` and `skills/`; the product counted 37 over its own file list): about 16 are the engine's work-folder paths in the two skills (`repo/…`), about 12 are placeholders (`NN-feature`, `<topic>`, `YYYY-MM-DD`), 6 are short module names (`adapters/db`, `domain/`), 2 belong to other projects, 1 is a file that is never committed (`deploy/.env`) and 1 is a location a sentence itself calls superseded. None is a stale instruction, so proposing nothing was right: the pattern alone would give about 37 false alarms here, and the "a commit removed it" test is what stops them. |
| 10 sessions is enough for a stable rate | No merged change exists yet | The first real verdicts; §7 says how the number may change |
| Topic seasonality is harmless | Argued in §4, not measured | Same |

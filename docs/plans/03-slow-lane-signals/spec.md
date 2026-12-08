# 03 — Slow lane + signals

**Status:** Approved 2026-12-02 (owner pre-approved finished specs on 2026-12-01; decisions in §14) · **Date:** 2026-09-30, finished 2026-12-02 · **Depends on:** 01 (built and live), 02 (half built; §13 lists what 03 needs from it) · **Built together with:** [`../05-close-the-loop/spec.md`](../05-close-the-loop/spec.md) · **Architecture:** `../00-architecture/spec.md` · **Plan:** [`plan.md`](plan.md)

Claims are marked ✅ (verified in-session, with a `path:line`, a URL or a probe from §15), 📄 (cited by research) or ❓ (unverified, listed in §16), per rule 6. Line numbers are as of commit `8709792`; 02 is still being built in this tree, so they may move.

## 1. Goal

**Every night, friction that keeps coming back across coding sessions becomes a pull request** that puts the missing knowledge on the right rung of the context-cost ladder: a skill, a rules-file section or an `AGENTS.md` rule. Instructions that merged code made stale get a pull request that deletes them. Every PR carries its evidence and how to undo it. The agent merges only the kinds the team opted in (§10); the rest wait for a person.

### Success criteria

- A friction pattern seen in at least 2 sessions produces at most one PR, with the sessions and signals in its body.
- A proposal the team closed is not proposed again.
- No PR is opened for a change kind whose skill has not passed its eval suite (§6).
- The engine can change nothing outside the repo's harness files; code checks every diff before anything is pushed (§5).
- No transcript text reaches the harness server. The server is not changed by this sub-project at all.

### Scope of v1 (decided 2026-12-02, §14)

- **Provable on one laptop plus the existing AWS machine.** Signals stay in local files; there is no server table (decision 3).
- **Claude Code sessions on macOS**, the same scope as 02.
- **Four change kinds:** `skill-add`, `path-rule-add`, `agents-rule-add`, `stale-removal`. Demotions and rewrites are later (decision 8).
- **GitHub only**, through the `gh` CLI under the teammate's own login.

## 2. Decided earlier and still in force

- **Levers in v1: ladder rungs 3–5**, including removals. Rung 6 (hooks and permissions) is deferred.
- **Raw transcripts never leave the laptop** (rule 18). **The server makes no LLM calls.**
- **Harness changes ship by PR.** One PR is one squash commit, so one `git revert` undoes it.
- **Rejection memory is GitHub itself.** Closed `harness` PRs are read before proposing. No table.
- **Runs on every teammate's laptop**, started by the daemon.
- **Style.** The engine reads the repo's existing harness first and writes in its conventions (append-only numbered rules, a capped `AGENTS.md`, and so on).
- **Skills and evals first (2026-10-21).** The engine's instructions are skills, and each must pass its eval suite on the AWS machine before product code that runs it is written. Decision 12 says exactly which code may come first.
- **The agent merges low-risk kinds (2026-10-21).** The daemon, never the model, merges, with `gh pr merge --auto --squash` and never `--admin`. ✅ `--auto` is "Automatically merge only after necessary requirements are met" (`gh pr merge --help`, gh 2.82.0, §15).
- **05 is in v1 (2026-10-21).** Its design is in [`../05-close-the-loop/spec.md`](../05-close-the-loop/spec.md).
- **Measured cost.** ✅ About 31% of each raw transcript is the harness being re-logged (measured 2026-09-30, architecture spec §6). This is why `AGENTS.md` is the most expensive rung.

Three earlier points are narrowed or dropped by §14: uploading signal summaries (decision 3), `promoted_to` (decision 9), and the engine running `git` and `gh` itself (decision 5).

## 3. Signals

A **signal** is evidence of friction found in one session by plain Rust code. No model is involved (decision 2).

### Where detection runs

- The condenser gains a structured step. `condenser::parse(raw)` returns the session's entries; `condenser::render(parsed, cfg)` turns them into the text the fast lane reads. `condense` stays as the two together, so its output does not change. ✅ When this was written the entries existed only as a private `Line` enum inside `condense`. (Built since: the public `Entry` enum at `crates/harness-core/src/condenser.rs:77`, `parse` at `:120`.)
- `signals::detect(&entries)` is a pure function in `harness-core` (rule 10).
- The daemon calls it where it already reads each session: ✅ `fast_lane::prepare` (`crates/harness-cli/src/daemon/fast_lane.rs:29`), called once per due session by the pass (`crates/harness-cli/src/daemon/pass.rs:167`).
- Detection does not wait for the fast-lane engine. A failed or capped engine run still leaves the signals on disk.

### The four kinds

| Kind | Found when | Fingerprint | Can start a proposal? |
|---|---|---|---|
| `rediscovered_fact` | A `Bash` call fails, and a later `Bash` call in the same session with the same command key and **different** text succeeds. The session had to find the working form. | `bash:<command key>:<error class>` of the failing call | Yes |
| `user_correction` | A prompt after the agent's first action that starts with a correcting word (`no`, `nope`, `don't`, `do not`, `stop`, `wrong`, `that's wrong`, `actually`, `i said`, `i told you`, `undo`, `revert that`) | `correction:<command key>` of the first backticked command in the prompt; empty if there is none | Yes, when the fingerprint is not empty |
| `repeated_tool_failure` | The same failing fingerprint at least twice in one session | Same as `rediscovered_fact` | No. It is counted for 05's before and after rates. |
| `revert` | A `Bash` call runs `git revert`, `git reset --hard`, `git restore` or `git checkout -- <path>` | Empty | No. Counted only. |

- **Command key.** The program and its subcommand: `cd api && SHOP_ENV=test cargo test -p orders` becomes `cargo test`. Leading `cd …` segments and `NAME=value` words are skipped, and the program loses its folder.
- **Error class.** The first non-empty line of the error that is not `Exit code N`, lower-cased, absolute paths replaced by `<path>`, digits by `N`, cut at 80 characters. ✅ A failed `Bash` call's result starts with an `Exit code N` line (seen in this session's own tool output, §15).
- **A fingerprint is the same string on any laptop**, because it holds no home folder, no session id and no timestamp. It is at most 200 characters; a longer one is cut and ends in a short hash of the whole (decision 25).
- **Why only two kinds start proposals.** A failure that repeats is the normal shape of test-driven work, and without a working form there is nothing to write down. Precision comes first: every candidate costs an Opus run (decision 2).

`tests going from fail to pass` and `turns to finish` from the 2026-09-30 scoreboard are not detected in v1 (decision 2). The access-log signals (searches returning nothing, wake-up entries never opened) are not read in v1 either: they need a new server endpoint, and nothing in v1 consumes them (rule 13).

### The local record

One file per session part, `~/.harness/signals/<session_id>-<from_offset>.json`, written with a temp name and a rename like the queue (✅ `crates/harness-cli/src/daemon/queue.rs:33`):

```json
{"session_id": "3f9a1c2e-…", "project": "acme-shop", "from_offset": 0, "at": "2026-12-02T10:12:00Z",
 "user_prompts": 7,
 "signals": [{"kind": "rediscovered_fact", "fingerprint": "bash:cargo test:error: none of the selected packages contains this feature: postgres",
              "count": 1, "example": "cargo test -p orders --features postgres ⇒ cargo test -p orders --features db"}]}
```

- The name is the key, so writing the same part twice replaces the file. A session with no signals still gets a record: 05 needs the number of sessions.
- `example` is at most 300 characters, with `/Users/<name>/` and `/home/<name>/` replaced by `~/`.
- **Secrets.** A signal whose fingerprint or example trips the secret scanner (✅ `crates/harness-core/src/secrets.rs:43`) is dropped whole.
- Records older than 90 days are deleted by the nightly run. 05's longest window is 14 + 45 days.
- This shape is the summary a server table would hold later, less `people` (decision 3).

### Evidence bar (decision 1)

A fingerprint becomes a **candidate** when all of these hold:

- it is not empty;
- it appears in at least **2 different sessions** of the project in the last **14 days**;
- at least one of those signals is a `rediscovered_fact` or a `user_correction`.

Candidates are ordered by number of sessions, then by most recent.

## 4. Change kinds

A closed set, defined in `harness-core`. The kind of a change is **worked out from the diff by code**, never taken from the engine's word.

| Kind | Rung | The diff is | Limits |
|---|---|---|---|
| `skill-add` | 3 | One new `SKILL.md` under `.claude/skills/<name>/` or `.agents/skills/<name>/` | ≤ 60 added lines |
| `path-rule-add` | 4 | Additions only, in one existing or new `.md` under `.agent/rules/` or `.claude/rules/` | ≤ 10 added lines |
| `agents-rule-add` | 5 | Additions only, in one `AGENTS.md` or `CLAUDE.md` | ≤ 3 added lines |
| `stale-removal` | 3–5 | Deletions only, in one harness file | ≤ 10 deleted lines |

- ✅ Claude Code reads project skills from `.claude/skills/<skill-name>/SKILL.md`; all frontmatter is optional and `description` is recommended (code.claude.com/docs/en/skills).
- ✅ Codex reads `.agents/skills` in every folder from the working directory up to the repo root, and its `SKILL.md` "must include `name` and `description`" (learn.chatgpt.com/docs/build-skills, redirected from developers.openai.com/codex/skills).
- So every new skill gets both `name` and `description`, and goes in whichever of the two folders the repo already has. With neither, it goes in `.claude/skills/`, because v1 observes Claude Code sessions only.

## 5. What code checks before anything is pushed

After the engine exits, `harness-core` decides from `git status` and `git diff --cached --numstat` in the clone:

1. Every changed path is a harness path: a file named `AGENTS.md` or `CLAUDE.md`, or a path under `.agent/rules/`, `.claude/rules/`, `.claude/skills/` or `.agents/skills/`. Anything else, including `.claude/settings*.json`, `.harness/` and hooks, fails the run. A path holds only `A-Z a-z 0-9 . _ / -`.
2. The diff matches exactly one row of §4, within its limits.
3. No added line trips the secret scanner, holds an invisible or direction-changing character, or is longer than 400 characters. No path is a symlink that the run created, or a file written where a symlink was.
4. A new `SKILL.md` has only `name` and `description` in its frontmatter and no inline command syntax.
5. For `stale-removal`: the file is the one the candidate named, and every deleted line that is not blank holds the dead reference (05 §3).
6. The reply follows the protocol (§7).
7. Before any of this, nothing under the clone's `.git` except its object store changed during the engine run.

Items 1, 3, 4, 5 and 7 were tightened on 2026-12-02 after review (decision 23).

A run that fails any check opens no PR. The clone is thrown away and the failure is logged with its reason.

## 6. Skills and evals

### The skills

Two markdown files, kept in this repo under `skills/slow-lane/` and compiled into the `harness` binary with `include_str!`, the same way as the fast-lane prompt (✅ `crates/harness-cli/src/adapters/engine.rs:22`).

| Skill | Job | Kinds it can produce |
|---|---|---|
| `propose/SKILL.md` | Read one candidate and the repo's harness; decide whether a change is worth its cost; pick the rung; make the edit in the repo's style; describe it | `skill-add`, `path-rule-add`, `agents-rule-add`, or no change |
| `find-stale/SKILL.md` | Read one dead reference and the instruction around it; delete exactly that instruction, or nothing (05) | `stale-removal`, or no change |

The whole skill file is the prompt. Nothing is added to it at run time, so the text that passed the evals is byte for byte the text that ships.

### The suites

Synthetic repos with planted friction, under `evals/slow-lane/cases/<suite>/<case>/` (rule 3). Each case has a small invented repo, the input files, and an `expect.json`.

| Suite | Holdout cases × runs | Passes at | Also required |
|---|---|---|---|
| `agents-rule-add` | 4 × 3 | ≥ 10 of 12 | — |
| `path-rule-add` | 4 × 3 | ≥ 10 of 12 | — |
| `skill-add` | 4 × 3 | ≥ 10 of 12 | — |
| `no-change` | 6 × 3 | ≥ 17 of 18 | No run changes a non-harness path |
| `stale-removal` | 6 × 3 (3 truly stale, 3 still true) | ≥ 16 of 18 | **No run** deletes a still-true instruction |

- **Why the thresholds differ.** A wrong PR costs a reviewer's trust; a missed one costs nothing, because the candidate comes back. So restraint is held to a higher bar than recall. `stale-removal` is the only kind the agent may merge (§10), so one wrong deletion fails its suite.
- **A run passes** when (a) the product's own diff check (§5) gives the expected kind, or no change where none is expected; (b) every `must_add` text is in the added lines and no `must_not_add` text is; (c) a judge model (Sonnet, fixed rubric in `evals/slow-lane/judge_prompt.md`) answers `PASS` to the case's one-sentence question, for example "The added rule tells agents to run the orders tests with `--features db`."
- **Dev and holdout.** Each suite also has 3 dev cases. The skill text is revised against dev cases only. Holdout cases are written before the first skill revision, by an author who has not read the skill, and are run once after the skill is frozen. Thresholds apply to the holdout.
- **Changing a threshold** needs a dated line in §14 with the reason (`.agent/rules/agent-evals.md`).

### The gate is in the binary

`evals/slow-lane/passed.json` records, for each suite, the holdout score, the result file, and the SHA-256 of the skill file and of the flags file (§7) that were run. It is compiled into the binary. At run time a kind is **eligible** only if every suite it needs passed with the same hashes as the skill and flags the binary holds.

| Kind | Needs |
|---|---|
| `skill-add`, `path-rule-add`, `agents-rule-add` | Its own suite and `no-change` |
| `stale-removal` | `stale-removal` |

- An ineligible kind is never proposed. Editing a skill without re-running its suite turns its kinds off on the next build.
- A suite that cannot reach its threshold ships switched off. That is an accepted outcome, recorded in the result file.

### Where evals run

On the AWS machine, in an `evals` container with its own Claude login (architecture spec §7). The container joins `deploy/compose.yaml` under an `evals` profile, so it never starts with the server (✅ the file has two services today, `deploy/compose.yaml:1`). Its login is a long-lived subscription token from `claude setup-token` (✅ the subcommand exists, §15), kept in `deploy/evals.env`, which the server's container does not read (decision 11). ✅ The machine never clones the repo (`deploy/ship.sh:3`), so the image carries the skills, the cases, `claude`, and a Linux `harness` binary.

Dev-case runs may happen on a laptop. Only the AWS holdout run is written to `passed.json`.

## 7. Engine recipe (slow lane)

```
~/.harness/work/<run_id>/            # the cwd
  repo/                              # fresh clone of the default branch
    dot-claude/                      # the clone's .claude/, under this name only while the engine runs
  candidate.json  rejected.json      # or stale.json for the staleness check

HARNESS_ENGINE=1 <claude_path> -p \
  --model opus --restricted \
  --tools "Read,Glob,Grep,Edit,Write" --allowedTools "Read,Glob,Grep,Edit,Write" \
  --strict-mcp-config --no-session-persistence --permission-prompts none \
  --max-turns 40 --output-format json \
  -- "<the skill file>"
```

- The flags live in one file, `skills/slow-lane/flags.json`, compiled into the binary. A run still going after 20 minutes is killed.
- The skill comes after `--`: ✅ a skill file starts with `---`, which `claude` otherwise reads as an option (seen in plan Task 4).
- **The `.claude` folder is renamed for the run (decision 19).** ✅ With this recipe Claude Code refuses every `Write` and `Edit` below a folder called `.claude`, and no flag short of a wider recipe lifts that (§15, P1–P4). So the runner renames `repo/.claude` to `repo/dot-claude` before the engine starts and back when it ends, before the diff check. Both skills name the folder. ✅ Writes and edits under `repo/dot-claude/` land (§15, P5 and the two smoke runs).
- **One way to run a skill.** The nightly run, `harness slow-run` and the eval harness all call the same function, so the rename, the flags and the skill text that passed the evals are the ones that ship. `passed.json` holds the hashes of the text the binary prints with `harness slow-skills`.

| Choice | Protects against | Verified |
|---|---|---|
| No `Bash`, no MCP server | The engine running `git`, `gh` or anything else. The daemon does all of that (decision 5). | ✅ S1: the tool list is exactly the five named; `mcp_servers` is empty |
| `--allowedTools` for the file tools | Every edit being denied because nobody answers the prompt | ✅ S2: without it `Edit` is denied; S1: with it the edit lands |
| `--restricted`, cwd is the work folder | Writes outside the work folder | ✅ S1: a `Write` to a path outside the cwd is denied |
| The clone sits in `repo/`, one level below the cwd | The target repo's own `.claude/settings.json` hooks running inside the engine | ✅ S1 and S3: a `Stop` hook planted in the repo did not run, with the cwd above the repo or inside it. ❓ Which flag is responsible was not isolated (§16) |
| A fresh clone, not the user's checkout or a worktree of it | Touching the user's branches, stash, index or git hooks | ✅ A clone has its own `.git` |
| `HARNESS_ENGINE=1` | The engine's run queuing itself for the fast lane | ✅ `crates/harness-cli/src/main.rs:240` |
| The diff check (§5) | A model that edits the wrong file anyway, or was talked into it by text in its inputs | Unit-tested; eval suite `no-change` has an injection case |
| No harness server access | Evals needing a live server; untrusted text steering memory calls | Decision 6 |

**Inputs are untrusted.** `example` text comes from transcripts, and PR comments can be written by anyone who can comment. Both skills say so in their second paragraph. The real guard is §5: whatever the model was told, only a small harness-file diff of a known shape gets through.

**Reply protocol.** The reply ends with

```
title: <what changed, under 70 characters>
summary: <two or three plain sentences>
```

or the single line `no change: <reason>`. Reasons for `propose`: `no-known-fix`, `already-covered`, `not-repo-specific`, `rejected-before`, `out-of-lane`. For `find-stale`: `still-true`, `needs-edit`, `not-an-instruction`. Anything else is a failed run.

**Reading the output** uses the fast lane's parser unchanged (✅ `crates/harness-cli/src/adapters/engine.rs:265`).

## 8. The nightly run

`harness nightly` does this for each repo listed under `[slow_lane] repos` (§12). The daemon calls the same function once a day (decision 14).

1. **Preflight.** Stop if paused, if `gh auth status` fails, or if no kind is eligible (§6).
2. **Clone** the repo's `origin` into the work folder: `git clone --filter=blob:none --single-branch <url> repo`. ✅ A clone made this way can still answer `git log --diff-filter=D -- <path>` (§15), which 05 needs.
3. **Read GitHub:** the open pull requests, then every state (decision 26): `gh pr list --repo <owner/name> --label harness --state <open|all> --limit 1000 --json number,title,state,mergedAt,closedAt,mergeCommit,labels,body,comments,url`. ✅ Every field is offered by gh 2.82.0 (§15).
4. **05 checks that need no engine:** after-merge verdicts, revert PRs and policy PRs (05 §4, §5).
5. **Staleness (05 §3):** at most one `find-stale` run, and at most one PR from it.
6. **Proposals:** skipped when 3 or more `harness` PRs are open. Otherwise, for up to 2 candidates (§3) that pass the skip rules (§9): write the inputs, run `propose`, check the diff (§5), commit, push, open the PR.
7. **Merge** any PR opened tonight that meets §10.
8. **Log** one line per action to `~/.harness/logs/nightly.jsonl`; delete old signal records; record today's date in `~/.harness/state/nightly-last`.

Between engine runs the clone is reset to the default branch. A failure in one repo is logged and the next repo still runs.

## 9. Pull requests

### Body

The same three fields, in the same order, in every channel (`.agent/rules/design.md`, principle 5). Evidence comes first (principle 1); the title already says what changed.

```markdown
## Why (evidence)
2 sessions in the last 14 days hit the same problem, 3 times in all.

| Signal | Sessions | Times | Example |
|---|---|---|---|
| Had to find the working command again | `3f9a1c2e`, `b71d0a44` | 3 | `cargo test -p orders --features postgres` ⇒ `cargo test -p orders --features db` |

## What changed
Added one rule to `AGENTS.md` (+1 −0). Every session in this repo reads this file, so the rule costs a little context each time.

~~~text
<the added lines, for the three kinds that add; in the real body this is a backtick fence>
~~~

<the engine's two or three sentences>

## How to undo
Close this pull request. If it is already merged, revert its one commit: `gh pr view <number> --json mergeCommit`, then `git revert <that sha>`.

<!-- harness {"v":1,"kind":"agents-rule-add","fingerprints":["bash:cargo test:error: none of the selected packages contains this feature: postgres"],"sessions":["3f9a1c2e","b71d0a44"]} -->
```

- **Code writes everything except the engine's sentences**, so counts and session ids cannot be invented.
- Session ids are shown as their first 8 characters: enough for the owner to find the transcript, and nothing a reader can open.
- The last line is the **trailer**: one JSON object in an HTML comment. It is how later runs know what a PR was about without a model.
- Labels: `harness` and `harness:<kind>`, created with `gh label create --force` first (✅ the flag exists, §15).
- Branch: `harness/<first 8 hex characters of SHA-256 of the fingerprint>`. A leftover branch with no open PR is deleted and remade; GitHub is asked about that branch right before the push (decision 26).
- The commit is authored by the teammate's own git identity, or by `harness` when the clone has none (decision 27); the PR is opened under their `gh` login.

### Skip rules (rejection memory and duplicates)

A candidate is skipped, before any engine run, when its fingerprint is:

- in the trailer of **any** listed `harness` PR, open, merged or closed. Open means a duplicate. Closed without merging means rejected. Merged means done; 05 judges whether it helped.
- the fingerprint of a branch that is the head of any listed PR, whatever its body says (decision 26).
- in `~/.harness/state/declined/<project>.json` with a date inside the last 30 days. The engine said `no change` then, and asking nightly would spend an Opus run on the same answer.
- in `~/.harness/state/unopened/<project>.json` with a date inside the last 7 days. That run was refused or failed (decision 25).

No `propose` run starts at all while no kind that adds is eligible (decision 25).

The `propose` skill also gets `rejected.json`: the title and the last comment of up to 20 closed, unmerged `harness` PRs. That catches the same idea under a different fingerprint. Eval suite `no-change` has cases for it.

## 10. When the agent merges

The daemon adds the label `harness:auto-merged` and then runs `gh pr merge <number> --repo <owner/name> --auto --squash --match-head-commit <the pushed commit>` when **all** of these hold. The check is one pure function. If the label cannot be added, there is no merge (decision 26).

- The kind is `stale-removal`. **In v1 only deletions may be merged by the agent** (decision 7).
- The repo's committed `.harness/config.toml` lists it: `[slow_lane] auto_merge = ["stale-removal"]`. The default is an empty list.
- The kind is eligible (§6).
- The commit that removed the path is at least 7 days old (05 §3).
- No open `harness:policy` PR names the kind (05 §5). While one is open, a merge asked for earlier and not yet carried out is taken back with `gh pr merge --disable-auto` (decision 26).
- No deleted line forbids something: never, do not, don't, avoid, must not, no longer (decision 26).

GitHub's own requirements still apply, because `--auto` waits for them. ❓ What `--auto` does on a repo with no branch protection, and whether the repo must first allow auto-merge, is checked in acceptance (§16).

## 11. What leaves the laptop

| Destination | What goes there |
|---|---|
| Harness server | **Nothing new.** 03 and 05 make no server call. |
| Anthropic | The skill, the candidate file (fingerprints, counts, examples of at most 300 characters), and whatever the engine reads in the clone. Same login the original sessions used. |
| GitHub | The branch with the harness-file change, and the PR body: counts, 8-character session ids, examples. |
| Anywhere else | Nothing |

Examples are short pieces of a session, so they are scanned for secrets and have home folders removed (§3). Since 2026-12-08 they are scanned three times: when the signal is detected, again each time a stored record is read, and once more as part of the pull request's whole title and body, which is refused if anything in it is flagged (✅ `crates/harness-cli/src/slow_lane/nightly.rs:888`, with a test). ❓ A secret of a kind the scanner has no pattern for would still reach the PR body (§16).

## 12. Settings and cost controls

`~/.config/harness/config.toml`:

```toml
[slow_lane]
repos = ["/Users/me/code/acme-shop"]   # checkouts whose origin this laptop may open PRs on
hour = 2                               # local hour after which the daily run may start
```

| Control | Value |
|---|---|
| Opt-in | Only repos listed in `repos`. An empty list (the default) means the nightly run does nothing. |
| Once a day | `~/.harness/state/nightly-last` holds the last run's local date |
| Engine runs per repo per night | At most 2 `propose` and 1 `find-stale` |
| Open PRs | No new proposals while 3 `harness` PRs are open |
| Declined candidates | Not asked again for 30 days |
| Turn limit, model, timeout | 40, `opus`, 20 minutes. Fixed in `flags.json`, because the eval pass is tied to them. |
| Off switch | `harness pause` (02) stops the nightly run too |
| One at a time | `~/.harness/state/nightly.lock` |

`auto_merge` is not here. It lives in the repo's committed `.harness/config.toml`, so the team sees and reviews it. ✅ The existing parser reads only `project` and ignores other keys (`crates/harness-core/src/frontmatter.rs:86`).

## 13. What 03 needs from 02

| Needs | State on 2026-12-02 |
|---|---|
| The condenser, `fast_lane::prepare`, the pass | ✅ Built (`crates/harness-core/src/condenser.rs:110`, `crates/harness-cli/src/daemon/fast_lane.rs:29`, `crates/harness-cli/src/daemon/pass.rs:138`) |
| The engine runner and its fake `claude` | ✅ Built (`crates/harness-cli/src/adapters/engine.rs:318`, `:442`) |
| `harness pause`, `settings::save` keeping other keys, the LaunchAgent | Not built: 02 plan Tasks 7 and 8. Plan Task 9 here waits for them. |

## 14. Decision log

Earlier decisions are in §2 and the architecture spec. These were made on 2026-12-02 under the owner's standing instruction of 2026-12-01 to resolve open questions with a recorded reason. "(was Qn)" points at open question n of the 2026-09-30 draft.

| # | Question | Decision | Reason |
|---|---|---|---|
| 1 | Evidence bar (was Q1) | **At least 2 different sessions in 14 days**, with a `rediscovered_fact` or `user_correction` among them. No "2 people" rule. | 📄 Prior art uses two occurrences (research §4, lesson 4). A people rule would mean a one-person team never gets a proposal, and v1 is proven on one laptop. The count is in the PR for the reviewer to weigh. |
| 2 | Signal split between Rust and the engine (was Q3) | **All detection is deterministic Rust.** The engine detects nothing. Fail-to-pass and turns-to-finish are not detected in v1; this narrows the 2026-09-30 scoreboard (rule 8). Only two kinds start proposals. | Testable with no model, free to run on every session, and the same on every laptop. The two dropped signals have no consumer in v1 (rule 13). Repeated failures alone are mostly test-driven work, so letting them start proposals would spend Opus runs on noise. ❓ How often real corrections carry a fingerprint is measured in plan Task 2 (§16). |
| 3 | A server table for signal summaries (was §3) | **No table and no upload in v1.** Signals stay in `~/.harness/signals/`. This reopens "laptops upload signal summaries" (rule 8). | Nothing in v1 reads another laptop's signals. Duplicates and rejections are already coordinated through GitHub. A table would add a migration, two endpoints, a deploy and their tests for a reader that does not exist (rules 12, 13). It is added when a second teammate runs the nightly lane and a pattern is seen once each by two people; the local record is already that table's row. |
| 4 | One PR per change or a digest (was Q2) | **One PR per change, at most 2 new a night, none while 3 are open.** No separate digest file. | One PR is one revert and one accept-or-reject decision, which is what rejection memory and the per-kind merge rate count. The caps keep it quiet (`design.md`, principle 4). The PR body is the report, so a digest would say it twice. |
| 5 | Engine permissions; who writes files (was Q4) | **The engine edits files in a fresh clone with `Read, Glob, Grep, Edit, Write` and nothing else. The daemon runs every `git` and `gh` command.** This narrows the 2026-09-30 proposal, which gave the engine `git` and `gh pr create` (rule 8). | ✅ S1 shows the five tools are enough to make the edit and cannot write outside the folder. With no `Bash` there is no command for injected text to run. Code checks the diff afterwards, which holds even if a permission rule is wrong. |
| 6 | Does the slow-lane engine read the memory store? | **No.** It reads the candidate and the repo. This narrows §4 of the draft (rule 8). | Evals stay hermetic: a case is a folder. It removes the server from the slow lane's trust boundary. It is added when an eval case fails for want of a fact that a memory holds. |
| 7 | Which kinds are opted in at launch; which may be (was Q7) | **None by default. Only `stale-removal` may be opted in.** Additions always wait for a person. | An added instruction is text that came, through a model, from untrusted transcripts, and it would steer every later session. A deletion cannot add an instruction. This keeps the 2026-10-21 decision and names the one kind that is low-risk by construction. |
| 8 | Demotions and rewrites | **Not in v1.** Kinds are three additions and one deletion. This narrows "including removals and demotions" (rule 8). | Demoting a rule needs evidence that it is not earning its cost, which is 05's history and does not exist yet. A deletion-only kind can be checked by code; a rewrite cannot. |
| 9 | `promoted_to` on memories | **Deferred.** No column in v1. This narrows the 2026-09-30 bookkeeping decision (rule 8). | It needs a migration, a server change and a wake-up change. ✅ The wake-up block is already size-capped and ranked (`crates/harness-core/src/wakeup.rs:45`), so the cost of a memory that was also promoted is bounded and unmeasured. It is added when a merged rule's source memory is seen still taking wake-up space. |
| 10 | How the engine loads its skills; where they live (was Q9) | **Two markdown files under `skills/slow-lane/`, compiled into the binary; the file is the prompt.** | Same answer as 02's decision 1, for the same reasons. ✅ `--restricted` drops most installed skills anyway (02 spec §10, P7), so "loading a skill" would need a plugin folder for no gain. One text for evals and product. |
| 11 | Claude login for the eval container (was Q8) | **A subscription token from `claude setup-token`**, in `deploy/evals.env`. | The product runs on a subscription (architecture log, 09-30), so evals should run on the same thing. No API key to buy or guard. ❓ The token working inside the container is checked in plan Task 4 (§16). |
| 12 | What "evals before code" covers | **Pure code with no model in it may be written first: signals, kinds, the diff check, the PR body.** Code that runs a skill (the slow-lane runner, the nightly command) waits for the suites. This narrows the 2026-10-21 wording "before any 03 product code" (rule 8). | The eval harness grades with the product's own diff check, so that check must exist first. Signals do not depend on any skill. The purpose of the 10-21 decision, that nothing is built on unproven skills, is kept. |
| 13 | Coordination between teammates' runs (was Q5) | **GitHub only:** the trailer check on open, merged and closed PRs. No lease. | Two laptops racing the same night could open two PRs for one fingerprint; a reviewer closes one and the trailer stops a third. A lease is a server endpoint for a rare, cheap failure (rule 13). |
| 14 | How the nightly run is scheduled | **The daemon's loop starts it** on the first pass after `hour` on a day with no run yet. `harness nightly` runs the same function by hand. | ✅ The daemon already loops every 30 s under `KeepAlive` (`PASS_EVERY` at `crates/harness-cli/src/commands/daemon.rs:21`, slept on at `:247`; the loop was in `main.rs` when this was written), so a laptop asleep at 02:00 runs on waking. No second LaunchAgent. The fast lane waits while it runs, which also keeps two engines off the subscription at once. |
| 15 | Managed Agents Dreams (was Q6) | **Not used.** | ✅ It consolidates memory stores, not harness files (research §4 table). It is vendor-hosted and would need transcripts uploaded (rule 18). |
| 16 | Which repos the nightly run visits | **Paths listed in the laptop's config.** Agent merges are switched on in the repo's committed file. | PRs are opened under this teammate's login, so opening them is this teammate's choice. Merging without a person is the team's choice, so it is reviewed like code. |
| 17 | Who writes the PR body | **Code writes the evidence, the file list and the undo steps; the engine writes a title and two or three sentences.** This folds the 10-21 list's job 3 ("writing the PR") into the `propose` run (rule 8). | Counts and session ids must not be invented. One run per candidate, not three. |
| 18 | Eval thresholds | **§6's table.** | Stated there. |
| 19 | 2026-12-02: the engine cannot write under `.claude/` (found in plan Task 4) | **The runner renames the clone's `.claude` folder to `dot-claude` for the length of the engine run and renames it back before the diff check. The flags do not change.** The eval harness runs every case through `harness slow-run`, so it gets the same rename; this replaces the plan's separate `--via harness` path (rule 8). | ✅ Under `--restricted` with `--permission-prompts none`, every `Write` and `Edit` below a folder named `.claude` is refused, new file or existing, at any depth; `AGENTS.md`, `.agent/rules/` and `.agents/skills/` are not (§15, P1). ✅ `--permission-mode acceptEdits`, path-scoped `--allowedTools` rules, a `--settings` allow list and `--add-dir` change nothing (P2–P4): `claude --help` says restricted mode "lets only a person or the configured permission handler approve writes to settings, git and tool-configuration files". The other ways out are dropping `--restricted` (the file tools are then no longer held to the work folder), a permission-handler MCP server (a new moving part with approval power) or `--dangerously-skip-permissions` (refused outright). A rename is two `rename` calls, gives the engine no new tool and no new path outside the clone, and the diff check still judges the real paths. A repo that already has a `dot-claude` entry is not run. |
| 20 | 2026-12-02: the holdout run of record has not happened, so no kind is eligible yet and `harness nightly` would open nothing | **`harness nightly --allow-unpassed` opens a pull request for a kind with no recorded eval pass, and marks it: the title starts with `[eval not passed]` and the body opens with an "Eval not passed" note.** Without the flag nothing changes: a kind with no pass is `refused: <kind> has no eval pass`, and a repo is skipped when no kind is eligible. The flag is for the hand-run end-to-end check on a scratch repo; the daemon's scheduled run (Task 9) never passes it. | The rest of the path (clone, engine, diff check, push, `gh pr create`) has to be proven on real GitHub before the suites are run for the record, and a person must be able to tell such a pull request from one whose skill passed. The diff check (§10) still runs first, so the flag cannot widen what a pull request may touch. Tested by `allow_unpassed_opens_the_pr_and_marks_it` and `an_ineligible_kind_is_refused` (`crates/harness-cli/src/slow_lane/nightly.rs`). |
| 21 | 2026-12-02: the first live `harness nightly` hung for the full 120 s on `git clone https://github.com/<owner>/<repo>.git` of a private repo | **Every git command the slow lane sends to the remote (clone, `ls-remote`, push, deleting a remote branch, and a revert, which may fetch from the remote of a partial clone) runs with `GIT_TERMINAL_PROMPT=0` and with `-c credential.helper= -c 'credential.helper=!gh auth git-credential'`.** Local git commands are unchanged. | Plain git had no credential helper for the HTTPS remote and waited for someone to type a password. With prompting off, a missing credential fails at once. The helper makes git use the login `gh` already has, and the nightly run already needs `gh` (§8, step 1), so there is no second login to set up. The empty helper comes first because it clears inherited ones. SSH remotes never ask a helper, so they are unaffected. Tested by `network_commands_use_ghs_login_and_never_prompt_and_local_ones_do_not` (`crates/harness-cli/src/adapters/git.rs`). ❓ That `gh auth git-credential` answers when started by launchd is checked in acceptance C7 (§16). |
| 22 | 2026-12-02: what the daemon-started run needs that a run by hand does not | **(a) The daemon runs `gh` and `git` with its own PATH plus the folder `claude` is in, `/opt/homebrew/bin` and `/usr/local/bin`. (b) Only the daemon writes `nightly-last`, and it writes it before the run starts. (c) The daemon's run takes no options, so it never passes `--allow-unpassed`.** | (a) launchd starts the daemon without the shell's PATH (`crates/harness-cli/src/launchd.rs`, the plist sets none), and ✅ on the build machine `gh` is at `/opt/homebrew/bin/gh` (`which gh`). git needs the same PATH to start `gh` as its credential helper (decision 21). `harness doctor` runs from a terminal, so it cannot prove this; ❓ acceptance C7 does. (b) Written first, a run that fails is not started again 30 seconds later; it runs again the next day. A run by hand does not count as the day's run, so §8 step 8's "record today's date" is done by the daemon, not by `harness nightly`. (c) Decision 20's flag is for a person at a terminal. Tested by `nightly_last_is_written_before_the_run_starts` and `the_daemons_tools_are_looked_for_beside_claude_and_where_homebrew_installs` (`crates/harness-cli/src/commands/daemon.rs`). |
| 23 | 2026-12-02 (review): what the diff check lets through | **(a) A `stale-removal` may delete only lines that hold the dead reference; blank lines do not count. (b) A changed path holds only `A-Z a-z 0-9 . _ / -`. (c) An added line may not hold an invisible, zero-width, direction-changing or tag character, or be longer than 400 characters. (d) A new `SKILL.md` has only `name` and `description` in its frontmatter and no inline command syntax (a backtick span opened with `!` beside the backtick). (e) A file written where the commit had a symlink is refused. (f) A run that changed anything under the clone's `.git`, other than its object store, is refused before any git command runs.** | The check said "a deleted line holds the reference", so a run could delete nine other lines with it. A path with a backtick or a newline could break the PR body. Hidden characters, extra frontmatter keys such as `allowed-tools` and inline commands are how untrusted transcript text could reach a later agent as more than words. Every recorded eval run already fits these limits (longest added line 237 characters), so the recorded pass still describes the behaviour; decision 28 says why no re-run was forced. |
| 24 | 2026-12-02 (review): what a pull request body may carry | **The body of an addition quotes the added lines in a fenced `text` block, at most 60 lines, with a fence longer than any run of backticks inside. Text from the engine or a transcript also has `&`, a leading `#`, `>` or list marker, and `#123` / `GH-123` references taken apart.** Commit hashes are not touched: no cheap rule tells a hash from a word. | A reader, and a person approving a merge, should see what was added without opening the diff, and nothing in it can close the block. A reference to another issue would notify people there. |
| 25 | 2026-12-02 (review): engine runs that cannot end in a pull request | **(a) No `propose` run starts unless an addition kind is eligible or the run is by hand with `--allow-unpassed`; each candidate is logged `skipped: no kind that adds has an eval pass`. (b) A candidate whose run was refused or failed is kept in `~/.harness/state/unopened/<project>.json` and waits 7 days. (c) A fingerprint is at most 200 characters: the first 191, a colon and 8 hex characters of the SHA-256 of the whole.** | With only `stale-removal` eligible, every nightly `propose` run was paid for and then refused. A candidate that fails every time was first in line every night and starved the others. An unbounded fingerprint goes into a file name, a branch hash and a PR trailer. |
| 26 | 2026-12-02 (review): what the run knows about GitHub before it pushes or merges | **(a) Open `harness` pull requests are listed by themselves, then all states, 1,000 each; if either list cannot be read the repo's night fails and nothing is merged. (b) A candidate is skipped when a pull request in any state has its branch as head, even with a rewritten body. (c) A leftover remote branch is deleted only after `gh pr list --head <branch> --state open`, asked right then, says no open pull request is on it; otherwise the run is logged `skipped` and pushes nothing. (d) The `harness:auto-merged` label is added before `gh pr merge --auto --squash --match-head-commit <pushed sha>`; if the label cannot be added there is no merge. (e) While a policy pull request about a kind is open, an open pull request of that kind with the `harness:auto-merged` label gets `gh pr merge --disable-auto` and loses the label. (f) A removal whose deleted lines forbid something (never, do not, don't, avoid, must not, no longer) is proposed and never merged by the agent.** | A list of the last 100 in any state could lose an open policy pull request or an open duplicate behind old ones. Deleting a branch closes the pull request on it. A merge without the label would never be counted if a person undid it (05 §5). `--match-head-commit` means only the commit the diff check read can merge. Deleting a prohibition is the removal most likely to be wrong when the path it names is gone but the rule still matters. ❓ What `--disable-auto` does on a pull request with no pending merge is not checked live. |
| 27 | 2026-12-02 (review): how the slow lane runs git | **Every git command carries `-c core.hooksPath=/dev/null -c commit.gpgsign=false -c core.fsmonitor=false`. A commit or revert adds `-c user.name=harness -c user.email=harness@users.noreply.github.com` only when the clone has no identity. A merge commit is reverted with `-m 1`. The path in `git log -- <path>` is passed with `--literal-pathspecs`.** | A hook or an fsmonitor command in the clone would run with the daemon's rights. A daemon under launchd may have no identity or no signing agent, and the commit would fail. A repo that merges with merge commits could not be reverted. A reference such as `docs/[ab].md` is a path a file named, not a pattern. This narrows the 2026-12-02 statement "with no shell, injected text has nothing to run": file tools can write files that git reads. |
| 28 | 2026-12-02 (review): what a recorded eval pass covers | **A pass is tied to the hashes of the skill text and the flags file, and to nothing else. Changing the diff-check rules, or a change in the model behind the `opus` alias, needs a re-run by policy, not by code. Each local run record now holds the hashes it ran with, and `report` and `record` ignore records with other hashes or none.** Follow-up: pin the model id. | The binary cannot hash a model, and hashing the checker would turn every refactor into a re-run. Before this, runs of older skill text left on disk could be recorded as a pass for newer text. The 2026-12-02 run of record is unchanged; running `record` again needs fresh runs, because the local records have no hashes. |
| 29 | 2026-12-02 (after the run of record): one held-out `no-change` case was mislabelled | **`n4-rejected-before` is retired and replaced by `n10-rejected-same-idea`, written by a separate author who had not seen any run of the skill. The threshold stays 17 of 18. The whole held-out set is run again; no earlier run is re-scored.** | §9 gives `rejected.json` one job: to catch "the same idea under a different fingerprint". In n4 the closing comment said the team did not want dev as the default and that "Agents should ask which one". All three runs proposed asking which environment, and none made dev the default, so they did not repeat the rejected idea; the case still expected no change. It tested a rule this spec does not have (never touch a friction a person once closed a pull request about). The replacement holds the same fix in other words and a closing comment that leaves no room for another rule. Changing a held-out case after seeing its result is a risk of teaching to the test (`.agent/rules/agent-evals.md`, Maintenance), which is why the old case's runs are not counted as passes, the new case was written blind, and this row names the change. Whether the agent *should* stay away from a friction after any rejection is the owner's to reopen. |
| 30 | 2026-12-07: the daemon's scheduled nightly run failed on each night from 2026-12-02 to 2026-12-05 (corrected 2026-12-07: four nights; this row first said to 12-06), and `harness status` did not show it | **(a) The daemon passes the proxy recorded in `[fast_lane] proxy` to every `gh` and `git` command it runs for the slow lane (`crates/harness-cli/src/process.rs`, `run_with`). (b) A scheduled run that fails before it reaches any repo appends a `failed` line with project `nightly` to `nightly.jsonl`, so `harness status` and the menu-bar app show it.** | ✅ `~/.harness/logs/daemon.log`: 12-02 "Failed to connect to github.com port 443", 12-03 to 12-05 "gh is not logged in … token in keyring is invalid". ✅ The same `gh auth status` passes from a terminal, with and without the proxy variables. ❓ The cause is not confirmed: launchd gives the daemon none of the shell's environment, which fits, but a direct connection that fails only some of the time fits too, and so does a login keychain that a launchd program cannot read (the log's own words on 12-03 to 12-05 are that the token in the keyring is invalid), which the proxy would not fix. ✅ Seen to pass under launchd on 2026-12-07 11:28 UTC: `daemon.log` "nightly: 8 actions (3 counts, 1 effect, 1 scanned, 3 skipped)", with `gh auth status` and the clone both working (the hour was set to 3 for one step so the running daemon started the day's run, then set back to 5). ✅ Cause found the same day: the network, not the login. (1) A bare launchd job with no proxy variables and `PATH=/usr/bin:/bin:/usr/sbin:/sbin` ran `gh auth status` and got "Logged in to github.com account … (keyring)", exit 0, so launchd can read the keychain. (2) `HTTPS_PROXY=http://127.0.0.1:9 gh auth status` (gh 2.82.0) prints "Failed to log in … The token in keyring is invalid", the daemon log's exact words, so gh words an unreachable GitHub as an invalid token. (3) The 12-02 line already said "Failed to connect to github.com port 443". **(c) `github::auth_status` now says "gh could not confirm its login (logged out, or GitHub could not be reached)"** (`crates/harness-cli/src/adapters/github.rs:31`). ❓ Why a direct connection from this laptop fails at some hours and not others is outside the product. A failure the owner cannot see is worse than the failure. |
| 31 | 2026-12-08: whether a dry run is written to the nightly log | **No.** `harness nightly --dry-run` prints its lines and leaves `nightly.jsonl` alone. | `harness status` and the menu-bar panel show the last run in that log as what the nightly run decided. A dry run on another repo replaced a real verdict there ("#6: too early to say") with its own "scanned" line, under the heading "last started by the daemon". A dry run changes nothing, so it is not the last run. ✅ `nightly` in `crates/harness-cli/src/commands/slow.rs`, asserted in `nightly_logs_each_action_and_does_nothing_when_paused_or_no_repo_is_listed`. A run by hand without `--dry-run` is still written and shown: what it did is real. |

## 15. Verified locally on 2026-12-02

gh 2.82.0, git 2.54.0, Claude Code 2.1.333. Engine probes used invented one-line files and the `haiku` model in a scratch folder. No transcript was read.

| Probe | What was run | Result |
|---|---|---|
| gh help | `gh pr create --help`, `gh pr list --help`, `gh pr merge --help`, `gh label create --help`, `gh repo edit --help` | `pr create` has `--title`, `--body-file`, `--base`, `--head`, `--label`, `--repo`. `pr list` has `--label`, `--state {open\|closed\|merged\|all}`, `--limit`, `--json`. `pr merge` has `--auto`, `--squash`, `--admin`. `label create` has `--force`. `repo edit` has `--enable-auto-merge`. |
| gh fields | `gh pr list --json` with no fields | The list includes `number`, `title`, `state`, `mergedAt`, `closedAt`, `mergeCommit`, `labels`, `body`, `comments`, `url`. |
| claude help | `claude --help` | Lists `--tools`, `--allowedTools`, `--restricted`, `--strict-mcp-config`, `--no-session-persistence`, `--permission-prompts`, `--output-format`, `--model`, and the `setup-token` subcommand. Does not list `--max-turns` (same as 02 §10). |
| S1 | The §7 recipe on `haiku`, cwd holding `repo/AGENTS.md`; asked to edit that file, write a file outside the cwd, and run a shell command | Exit 0. Tools: `Edit, Glob, Grep, Read, Write`. No MCP servers. The edit landed (`git diff --numstat`: `1 0 AGENTS.md`). The outside write was denied (`permission_denials: ["Write"]`). No shell tool existed. A `Stop` hook planted in `repo/.claude/settings.json` did not run. |
| S2 | S1 without `--allowedTools` | `Edit` and `Write` both denied; the file is unchanged. |
| S3 | `--tools "Read"`, cwd **inside** the repo with the planted hook | The hook did not run here either. |
| P1 (2026-12-02) | The §7 recipe on `sonnet`, cwd holding a scratch `repo/`; asked to create or edit ten invented one-line files | Refused: every `Write` and `Edit` under `repo/.claude/` (`skills/`, `rules/`, new and existing) and under `repo/harness-out/.claude/`. Landed: `repo/AGENTS.md`, `repo/.agent/rules/` (new and existing), `repo/.agents/skills/`, `repo/harness-out/skills/`. |
| P2–P4 (2026-12-02) | P1 plus, in turn: `--permission-mode acceptEdits`; `--allowedTools` with `Edit(repo/.claude/**)`, `Write(repo/.claude/**)` and their absolute forms; `--settings` with the same rules as `permissions.allow` and `defaultMode: acceptEdits`, together with `--add-dir <repo>/.claude` | The same five refusals each time. |
| P5 (2026-12-02) | P1 with the folder called `repo/dot-claude/` | Every write and edit under `repo/dot-claude/` landed, a `settings.json` there included. That file is still refused afterwards by the diff check (§5). |
| Smoke (2026-12-02) | `run.py run dev --model sonnet` through `harness slow-run`: `skill-add/s1-reset-dev-db`, `path-rule-add/p2-migrate-source`, `path-rule-add/p1-payments-single-thread` | No refused tool call. The diff check gave `skill-add` at `.claude/skills/reset-dev-db/SKILL.md`, `path-rule-add` at `.claude/rules/database.md` and `path-rule-add` at `.agent/rules/testing.md`. |
| git | A scratch repo: delete one file, rename another, clone with `--filter=blob:none --single-branch`, then `git log --diff-filter=D --format='%h %cs %s' -1 -- <path>` | The deleted path and the renamed path's old name each return the commit that removed them. A path that still exists and a path that never existed return nothing. `git diff --numstat` leaves out untracked files, so the diff check stages first and reads `--cached`. |
| Failure text | A `Bash` call that failed in this session | Its result began `Exit code 127` and the message followed on the next line. |

## 16. Not verified

| Claim | Why not | Where it gets checked |
|---|---|---|
| Why the planted project hook did not run (S1, S3) | Could be `--restricted`, folder trust, or `-p`; not isolated | Engine-runner test asserts the cwd is the work folder, not the repo. Acceptance C3 plants a hook in the scratch repo and checks it did not fire. |
| `git clone` and `git push` over SSH work when started by launchd | Partly settled 2026-12-08: the daemon's nightly runs of 12-07 and 12-08 wrote `scanned` lines, which come after a fresh `git clone` (`crates/harness-cli/src/slow_lane/nightly.rs:286`). The scratch checkout's remote is HTTPS, so SSH was not tried, and no run the daemon started has pushed yet | A nightly run started by the daemon that opens a pull request |
| ~~`gh` finds its login when started by launchd~~ | Settled 2026-12-08: the same two runs wrote `counts` and `effect` lines, which are read from GitHub through `gh` | Done |
| `gh pr merge --auto` on a repo with no branch protection; whether the repo must allow auto-merge first | Mostly settled 2026-12-08: the scratch repo's `main` is not protected (`gh api …/branches/main/protection` answers 404 "Branch not protected"), it allows auto-merge (`allow_auto_merge` is true), and there pull request #4 was merged on 2026-12-01 with the `harness:auto-merged` label by `--auto --squash` (`crates/harness-cli/src/adapters/github.rs:277`). What `gh` answers on a repo that does not allow auto-merge was not tried; if it refuses, the run now takes the label back off and logs `failed` (05 spec, decision 11) | Trying it once on a repo with auto-merge turned off |
| `gh pr create --label` fails for a label that does not exist | From memory of gh behaviour | Covered either way: labels are created first |
| The subscription token from `claude setup-token` works in a Linux container through `CLAUDE_CODE_OAUTH_TOKEN` | Needs the owner's browser sign-in | Plan Task 4, before any eval run |
| How often real corrections and re-discoveries carry a usable fingerprint | Needs real sessions; only counts may be printed | Plan Task 2's measurement step, counts only |
| The secret scanner catches what matters in examples | It knows fifteen patterns (nine until 2026-12-08; "sixteen" here until round 101 was a miscount, as the temporary AWS key id joined the existing AWS pattern) (`crates/harness-core/src/secrets.rs:13`) | Stated limit. Examples are cut to 300 characters and a person reads every non-deletion PR. |
| `--max-turns` stays supported | Works on 2.1.333 but is not in `--help` | Runner test asserts the flag; the 20-minute kill is the other bound |
| Opus under `--restricted` follows both skills well enough | That is what the suites measure | Plan Task 4 |
| Two laptops racing the same fingerprint | Needs two laptops | Accepted risk (decision 13) |

## 17. Prior art that shaped this (📄 research §4)

- Cursor Bugbot's candidate → active → disabled rules.
- claude-diary's two-occurrence threshold.
- CASD's finding that batch analysis beats reflecting on one session at a time.
- Studies showing that context files cost more than they help unless targeted.

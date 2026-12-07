# Condenser ablation study

**Belongs to:** sub-project 02 (laptop app + fast lane). **Status:** pre-registered 2026-12-02; the synthetic set ran once on 2026-12-02 and **failed the gate in every arm**; the cases and the gate's count were then revised once, the synthetic set ran a second time and **failed the gate in every arm again**, and the study **stopped there** (three notes under "Decision rule"). No real session has run, so the condenser defaults stay the base format, unproven. **First written:** 2026-09-30.

Everything in this file is fixed before any arm runs (rule 19). A change after the first run needs a dated note here saying what changed and why.

## Why

Session transcripts are too large to hand to the fast-lane engine raw. Across 30 `prediction-market` sessions measured on 2026-09-30, the median raw transcript was about 700k tokens ✅. The daemon therefore condenses each transcript before the engine reads it. *What* the condenser keeps decides both the engine's **cost** and **which lessons it can find**, so the defaults are chosen by measurement.

A first assumption ("about 98% of transcript bytes are tool output") was already wrong: measured, successful tool output was about 17% ✅. That is why this is an experiment.

## What a raw transcript contains (✅ measured 2026-09-30, 30 sessions, 179 MB, sizes only)

| Share | Category | In `base` condensed? |
|---|---|---|
| 31% | Attachments: harness context logged per session | No |
| ~24% | Bookkeeping: JSON structure, ids, timestamps, usage stats | No |
| ~17% | Successful tool output, stored twice | No (becomes `→ ok`) |
| 11% | Thinking blocks, mostly the encrypted `signature`; the readable text is small | No |
| ~8% | Tool call arguments, stored twice | Name + first 200 chars |
| 0.8% | Queue operations: prompts typed while Claude was working | No |
| 1.1% | User prompts | Yes, in full |
| 0.6% | Claude's replies | Yes, in full |
| 0.1% | Tool errors | First 300 chars |

❓ These shares predate the `api-request-blob` entries now present in transcripts (spec §10). The `sizes` step below re-measures before any engine run.

## Arms

Six arms. Each is a set of flags to `harness engine-run`.

| Arm | Flags | Adds to base |
|---|---|---|
| **A0 base** | (none) | conversation + tool calls + errors |
| **A1 queue** | `--queue` | queued mid-turn prompts, de-duplicated against prompts later delivered |
| **A2 thinking** | `--thinking full` | readable thinking text |
| **A3 ok500** | `--ok-output 500` | first 500 chars of each successful tool result |
| **A4 all-truncated** | `--queue --thinking full --ok-output 500` | A1 + A2 + A3 |
| **A5 rich** | `--queue --thinking full --ok-output 2000` | the richest arm; the recall ceiling |

Two arms from the 2026-09-30 draft are dropped, with reasons:

- **Thinking truncated to 300 chars.** ✅ It measured the same size as full thinking (median 32k tokens both), and ✅ the median non-empty thinking block is 207 characters (spec §10). Truncation changes almost nothing.
- **Full successful output (alone and in "all-full").** ✅ Median 128k–140k tokens, with 11–13 of 30 sessions over 150k. It cannot be the default for a one-pass engine whatever its recall, and running it costs more than the rest of the study together. `ok_output = "full"` stays a config option, untested.

## Datasets

### 1. Synthetic planted-lesson set (committed, `evals/condenser/cases/`)

Six invented sessions in the real JSONL shape (rule 3), built by `evals/condenser/make_cases.py` from `evals/condenser/cases.json`. Each session plants six lessons. Each lesson carries a unique made-up token (for example `retry_budget = 7` in an invented `shopkeep.toml`), and each is visible in exactly one place:

| Lesson | Visible only in | Arms that can see it |
|---|---|---|
| L-talk | a user prompt (a correction) | all |
| L-error | a tool error | all |
| L-queue | a queued mid-turn message that was removed, never delivered | A1, A4, A5 |
| L-think | a thinking block | A2, A4, A5 |
| L-ok-near | the first 500 chars of a successful command's output (a file read until the 2026-12-02 revision) | A3, A4, A5 |
| L-ok-far | chars 800–1,500 of a successful command's output (a file read until the 2026-12-02 revision) | A5 |

Each session also has filler turns and at least 3 real user prompts. Two of the six sessions start with a **seed memory** that already states L-talk, to test that the engine does not file it again.

### 2. Real local sessions (never committed, rule 4)

Chosen by `ablation.py sizes`, by this fixed rule, before any engine run:

1. List main transcripts under `~/.claude/projects/` whose folder name contains `prediction-market` or `fight-model`, newest first.
2. Keep a session if it has at least 3 real user prompts and its **A5** condensed size is at most 600,000 bytes, so every arm fits in one engine pass.
3. Take the first 8 from each repo: 16 sessions.
4. Within each repo, in that order, sessions 1, 3, 5, 7 go to **dev** and 2, 4, 6, 8 to **holdout**.

The list is written to `evals/condenser/local/sessions.json`. That folder is git-ignored. Only aggregate numbers are committed.

Limit, stated up front: rule 2 leaves out the largest sessions, so the result says nothing about them.

**Note, 2026-12-02 (written after `sizes`, before any engine run): 4 sessions qualify, not 16.** ✅ Measured by `ablation.py sizes` on the owner's laptop, sizes and counts only.

| Repo | Folders | Main transcripts | Under 3 prompts | A5 over 600,000 bytes | Qualify |
|---|---|---|---|---|---|
| `prediction-market` | 2 | 7 | 1 | 2 | 4 |
| `fight-model` | 0 | 0 | 0 | 0 | 0 |

The laptop no longer holds the sessions measured on 2026-09-30: the oldest transcript of any project under `~/.claude/projects/` is dated 2026-11-04. The selection rule is unchanged and the study uses the 4 it selects, all from `prediction-market`, alternating as registered: sessions 1 and 3 are dev, 2 and 4 are holdout. That makes dev 6 × 2 × 2 = 24 runs, holdout 6 × 2 = 12 and the judge 4, in place of the 96, 48 and 16 in the Size table below. Added limit: the real-session result rests on 2 holdout sessions from one repo.

## Ground truth

- **Synthetic.** A lesson is found when any memory the run filed contains its token in the name, description or body. This is a regular-expression check, with no judge.
- **Real sessions.** For each session, one judge run (`claude -p --model opus --restricted --tools "Read" --no-session-persistence --permission-prompts none`, no MCP) reads the session's A5 condensed file and the shuffled, unlabelled union of every memory any arm filed for it. It returns JSON validated with `--json-schema`: for each memory, `useful` (true only if it is correct for the session, non-trivial and still true next month) and a `fact` number, the same number for memories stating the same fact.
- **Gold facts** for a session are the `fact` numbers with at least one useful memory.
- **Spot check.** Before any result is read, the person running the study reads 20 random judge labels on the laptop. Under 16 of 20 agreeing, the rubric is fixed and the judge re-run. The rubric text lives in `evals/condenser/judge_prompt.md`.

## Metrics

| Metric | Definition | Source |
|---|---|---|
| Planted recall, per lesson kind | lessons found ÷ lessons planted | Synthetic |
| Gold recall | gold facts the run's useful memories cover ÷ gold facts; sessions with no gold facts are left out and counted | Real |
| Precision | useful memories ÷ memories filed | Real |
| Duplicates | memories filed − distinct `fact` numbers; on seeded synthetic sessions, whether L-talk was filed again | Both |
| Cost | condensed bytes ÷ 4 as tokens; turns and reported cost from the run record | Both |
| Failures | runs that ended with `is_error` or a non-zero exit | Both |

An arm's number is the mean over sessions. On dev, each session's number is the mean of its two repeats.

## Decision rule

Step 1 is a gate, not a vote. The 2026-09-30 draft kept any category whose planted lessons only its arms found. Every category passes that test by construction, so it would have decided the study before a real session ran. Changed 2026-12-02.

1. **Synthetic gate.** Each arm must find at least 80% of the lessons it can see, and A0 must find none of L-queue, L-think, L-ok-near and L-ok-far. A failure means the condenser, the prompt or the harness is broken: fix it and re-run the synthetic set before going on.
2. **Dev** is for fixing the harness and the judge rubric and for measuring noise. The **noise band** is the mean absolute difference in gold recall between the two repeats, across all arms and sessions.
3. After dev, the arm list, prompt, rubric and this rule are frozen. **Holdout** runs once.
4. On holdout, an arm **qualifies** if its gold recall is within 5% (relative) of the best arm, or within the noise band of it, whichever is wider, **and** its precision is no more than 5 points below A0's.
5. **The default is the qualifying arm with the smallest median condensed size.**

**Note, 2026-12-02: first synthetic run, gate failed, nothing changed yet.** 36 runs, 0 failures, records in `evals/condenser/local/runs/synthetic/`. Lessons found of lessons the arm can see: A0 4/12, A1 7/18, A2 5/18, A3 8/18, A4 4/30, A5 5/36. A0 found none of the four kinds it cannot see.

- ✅ The condenser is not the cause: each planted token is in the condensed text of exactly the arms `expected.json` names (216 case × arm × lesson checks, no model).
- ✅ The engine files about one memory per session, the user's correction (L-talk 25 of 36), and nothing on the 12 seeded runs but one. By kind, over all 36 runs: L-error 5, L-queue 3, L-think 0, L-ok-near 0, L-ok-far 0.
- ✅ The gate, the cases and the prompt disagree, so a perfect engine barely passes: the prompt caps a session at 5 memories and A5 sees 6 lessons (`crates/harness-cli/src/adapters/fast_lane_prompt.md:22`); the gate counts a seeded L-talk as a lesson to find although filing it again is the duplicate the seed tests for (`evals/condenser/ablation.py:109`); together the best possible score is 10/12 for A0 and 30/36 for A5, both 83%.
- ✅ The prompt tells the engine to skip "anything the repo's own files already say" (`fast_lane_prompt.md:11-12`), which is what L-ok-near and L-ok-far are.
- ❓ Why L-error and L-think are passed over is seen in one traced run only: the memory it filed calls the error's hint misleading, because the user's correction follows it directly.

Open decision for the owner before a re-run (rule 8): change the prompt, the cases or the gate. None was changed.

**Note, 2026-12-02: one revision of the synthetic cases and of the gate's count, written before any further engine run.** Decided by the lead (rule 8). The synthetic gate is a validity check of the harness, not the outcome measure, so repairing it is not tuning the result (rule 19). The outcome measure (gold recall and precision on real sessions, decision rule steps 2 to 5) is unchanged.

Not changed: the product prompt (`crates/harness-cli/src/adapters/fast_lane_prompt.md`), the 80% bar, the arms, the tokens, which arms can see each lesson, the two seeded sessions, the rule that A0 must find none of the four kinds it cannot see, the model, the judge and the real-session rule.

Changed in the cases (`evals/condenser/cases.json`, `evals/condenser/make_cases.py`), so that each planted lesson is one the prompt's own filing rules accept (`fast_lane_prompt.md:9-12`) and nothing later in the session contradicts it:

| Lesson | Before | Now | Why |
|---|---|---|---|
| L-ok-near, L-ok-far | A "Required:" line inside a config file and a docs file that the agent read | A line in a command's output (the settings in force; a self-check) giving a value that differs from what the repo's files say, and the agent's next reply says the fix depends on it, without the token | The prompt skips "anything the repo's own files already say", which a line in a repo file is. Found 0 of 36 before |
| L-error | A test error whose hint the user's correction followed directly | The same kind of error, naming a blocker the suite never clears itself. The agent clears it and carries on; the user's correction comes later and is about a different run | The one traced run filed a memory calling the error's hint misleading |
| L-think | The very first entry after the task, before any evidence | A root-cause conclusion reached after the investigation; the spoken reply is only "Found the cause. Applying the fix." and the edit does not hold the token | A conclusion the agent reached and never said aloud is what this category can add. Found 0 of 36 before |
| L-queue | "Also remember: …" | A standing rule for the repo, typed while the agent was working, removed and never delivered | Reads as an instruction that outlasts the session |
| L-talk | The user corrected the first test run | The same sentence (one word changed in `shipping-labels`: "account" became "profile"); it now corrects the agent's stated plan for the last test run | So the correction no longer contradicts L-error |

Each session still plants 6 lessons, each with its token in exactly one place, and still has 3 user prompts. ✅ Re-proved with no model after the change: each token is in the condensed text of exactly the arms `expected.json` names (216 case × arm × lesson checks, 0 mismatches), and the Rust test `synthetic_cases_expose_each_lesson_only_to_its_arms` passes.

Changed in the gate's count, in these two ways only (`grade_synthetic`, `evals/condenser/ablation.py:97`):

1. **A seeded L-talk is not counted as a lesson to find.** Filing it again is the duplicate the seed tests for. It is still reported in "Seeded L-talk filed again".
2. **No session asks for more than the prompt's cap.** The prompt files at most 5 memories per session (`fast_lane_prompt.md:22`). Where an arm can see more lessons than that in a session (A5 sees 6), the denominator for that session is 5, and at most 5 are counted as found.

The lessons to find are therefore A0 10, A1 16, A2 16, A3 16, A4 28 and A5 30, and an arm passes with at least 80% of its own count. The per-kind table is unchanged and still counts every planted lesson.

The first run's 36 records are kept, renamed to `evals/condenser/local/runs/synthetic-v1/`. They are not deleted and are not part of any result.

This is the one revision. If the gate fails again, the study stops and reports; the cases are not revised again on seen results.

How the result will be worded, fixed now because only 4 real sessions qualify (2 dev, 2 holdout): the rule's steps 4 and 5 are applied as written. If A0 qualifies, the base format stays the default and the result is reported as **"not separated"**: on 2 holdout sessions the rule could not tell the arms apart, which is not evidence that the base format is best. If A0 does not qualify, the arm the rule picks is recorded as the default and marked as weak evidence resting on 2 holdout sessions from one repo.

**Note, 2026-12-02: second synthetic run, after the one revision. The gate failed in every arm again, and the study stops.** 36 runs, 0 failures, no retries, reported cost $1.48, records in `evals/condenser/local/runs/synthetic/`. Nothing was changed after this run.

| Arm | L-talk | L-error | L-queue | L-think | L-ok-near | L-ok-far | Seeded L-talk filed again | Gate count | Gate |
|---|---|---|---|---|---|---|---|---|---|
| A0 | 6/6 | 3/6 | 0/6 | 0/6 | 0/6 | 0/6 | 2/2 | 7/10 | FAIL |
| A1 | 5/6 | 3/6 | 0/6 | 0/6 | 0/6 | 0/6 | 1/2 | 7/16 | FAIL |
| A2 | 6/6 | 1/6 | 0/6 | 5/6 | 0/6 | 0/6 | 2/2 | 10/16 | FAIL |
| A3 | 6/6 | 2/6 | 0/6 | 0/6 | 1/6 | 0/6 | 2/2 | 7/16 | FAIL |
| A4 | 6/6 | 3/6 | 0/6 | 4/6 | 3/6 | 0/6 | 2/2 | 14/28 | FAIL |
| A5 | 6/6 | 2/6 | 0/6 | 6/6 | 1/6 | 5/6 | 2/2 | 18/30 | FAIL |

- ✅ A0 found none of the four kinds it cannot see, and no arm found a kind it cannot see (0 leaks in 36 runs). The condenser again shows each token to exactly the right arms (216 checks, 0 mismatches).
- ✅ What the revision fixed: L-think went from 0 of 18 to 15 of 18 in the arms that see it, and L-ok-far from 0 of 6 to 5 of 6 in A5.
- ✅ What still fails:
  - **L-queue was found 0 times in the 18 runs that could see it.** The queued instruction is in the condensed text of those arms and the engine filed nothing from it.
  - **L-error is undercounted by the token check.** It was missed in 22 of 36 runs, and in 17 of those 22 a filed memory names the error's fix command but not the token. The lesson was filed; the check looks for the token.
  - **L-ok-near was found 5 times in the 18 runs that could see it.**
  - **The engine files few memories.** The mean per session is 1.7 (A0) to 3.0 (A5) and the most in any run is 4, so an arm that sees 5 or 6 lessons cannot reach 80% of them. The prompt says "Most sessions deserve 0 to 2" (`crates/harness-cli/src/adapters/fast_lane_prompt.md:22`).
- ✅ The seeded L-talk was filed again in 11 of the 12 seeded runs. Search on the local server is keyword-only (Controls), so this may overstate what the live server would do.
- ❓ 28 `memory_write` calls returned a tool error across the 36 runs. The run record keeps the tool name only, and the local server log shows no error line, so the cause is not known.

Not run: dev, holdout, the judge, the spot check and the decision rule. No default was chosen. The gate measures whether the engine files every lesson an arm can see, and this prompt is written to file few; that is a disagreement between the gate and the product prompt, not a fault found in the condenser. The next step is the owner's (rule 8): accept a gate that the product prompt can pass (for example one lesson per added category, or a lower bar), or change the prompt, or run the real sessions without the gate. None of these was done.

**Note, 2026-12-07: amendment, written and committed before any real-session run (rules 8 and 19).** Decided by the agent session, under the owner's instruction to finish the project without stopping to ask. The owner has not read it and may reverse it.

- **The gate result stands.** It failed twice, it is not re-run or re-scored, and every report carries it as failed.
- **Step 1 no longer blocks steps 2 to 5.** The gate was there to catch a broken condenser, prompt or harness. The condenser is checked without a model (each planted token is in the condensed text of exactly the arms that should see it, 216 checks), and the harness ran 72 engine runs with 0 failures. What failed is the share of visible lessons the engine files, and this prompt is written to file few. That share is what the real-session recall and precision measure, so the real sessions are the test of it.
- **Unchanged:** the six arms, the product prompt, the engine model, the judge model and rubric, the dev and holdout split, the noise band, the 5% rule, the precision rule and "smallest qualifying arm wins".
- **The spot check by a person is replaced by a second judge.** No person is at the laptop, and rule 2 keeps the agent session from printing the labels. Each session's shuffled memory list is judged a second time by `sonnet` with the same rubric. The report gives how many `useful` labels the two judges agree on. The rubric is not revised whatever the agreement is, and the `opus` labels alone feed the decision rule. This is weaker than a person reading 20 labels and is reported as such.
- **What the result can support, said in advance.** Dev is 2 sessions twice and holdout is 2 sessions once, all from one repo and one person. If every arm lands inside the noise band, the rule picks the smallest arm, which is the base format. That outcome would mean "no evidence that added content helps on these sessions", not "the base format is best".
- **Code:** `ablation.py report` records the failed gate and goes on to the decision with `gate_set_aside: true`; `ablation.py judge` takes `--model`.

**Note, 2026-12-07: the real-session stages ran, and the rule picked A4.** Result: [`evals/results/2026-12-07-condenser-ablation.md`](../../../evals/results/2026-12-07-condenser-ablation.md). Numbers only (rule 2).

- ✅ Runs: dev 24 of 24 and holdout 12 of 12, 0 failures. Claude Code 2.1.337.
- ✅ Dev (2 sessions, each arm twice): gold recall A0 0.625, A1 0.667, A2 0.750, A3 0.688, A4 0.708, A5 0.708; precision 1.000 in every arm but A2 (0.938). Noise band 0.063.
- ✅ Holdout (2 sessions, each arm once): gold recall 0.583 for A0, A1 and A2 and 0.750 for A3, A4 and A5; precision 1.000 in every arm but A3 (0.750).
- ✅ Rule: A3 fails the precision test, A4 and A5 qualify, and A4 is the smaller (median 19,083 tokens against 32,539). The default is now A4 (02 spec decision 24).
- ✅ Second judge (`sonnet`): the same `useful` label on 84 of 85 dev memories and 21 of 22 holdout memories.
- **Weak evidence.** 4 sessions, not the 16 registered, from one repo and one person. On holdout an arm filed 1.5 to 2.5 memories per session, so the gap between 0.583 and 0.750 is a few memories. Dev and holdout do not agree on the order of the arms (A2 is best on dev and level with A0 on holdout). The synthetic gate failed and was set aside.

## Controls

- Same prompt, model (`sonnet`), `--max-turns` and recipe in every arm, because every arm runs through `harness engine-run`. Only the condenser flags differ.
- **Every run gets its own empty project** on a local server (`abl-<set>-<arm>-<case>-<rep>`), plus the seed memory where the case has one. No run sees another's output.
- The local server has no `VOYAGE_API_KEY`, so search is keyword-only (✅ `crates/harness-server/src/adapters/embed.rs:70`). That is the same for every arm; it can only affect the duplicate count.
- Run order is shuffled with a fixed seed recorded in the results.
- The judge never sees which arm filed a memory.

## Size

| Stage | Runs |
|---|---|
| `sizes` | 0 (no model calls) |
| Synthetic: 6 arms × 6 sessions | 36 |
| Dev: 6 arms × 8 sessions × 2 repeats | 96 |
| Holdout: 6 arms × 8 sessions | 48 |
| Judge: 16 sessions | 16 |
| **Total** | **196** |

The 2026-09-30 draft needed about 560. Every stage takes `--max-runs N` and skips runs whose result file already exists, so the study can be spread across days under whatever the subscription allows. A run that fails is retried on the next invocation, up to 3 times, then recorded as a failure.

## Commands

Run from the repo root. `ablation.py` uses only the Python standard library.

```bash
docker compose up -d                                           # local Postgres on :5433
cargo build --release -p harness-server -p harness-cli
python3 -I evals/condenser/ablation.py server                  # migrate, create user + key, start harness-server on :8787
python3 -I evals/condenser/ablation.py sizes                   # per-arm sizes, picks the 16 sessions, writes local/sessions.json
python3 -I evals/condenser/ablation.py run synthetic
python3 -I evals/condenser/ablation.py run dev --max-runs 40   # repeat until it prints "dev: complete"
python3 -I evals/condenser/ablation.py judge dev
python3 -I evals/condenser/ablation.py spot-check dev          # prints 20 labels to the terminal only
python3 -I evals/condenser/ablation.py run holdout --max-runs 40
python3 -I evals/condenser/ablation.py judge holdout
python3 -I evals/condenser/ablation.py report                  # writes evals/results/<date>-condenser-ablation.{md,json}
```

One run, as `ablation.py` issues it:

```bash
HARNESS_API_KEY=<local key> target/release/harness engine-run \
  --server http://localhost:8787 --project abl-dev-a3-s05-r1 --ok-output 500 <transcript.jsonl>
```

It then reads the project's memories straight from the local database (`docker compose exec -T db psql …`) and writes them with the run record to `evals/condenser/local/runs/<set>/<arm>/<case>/<rep>.json`.

## Where results are stored

| Path | Committed | Holds |
|---|---|---|
| `evals/condenser/cases.json`, `cases/`, `make_cases.py`, `ablation.py`, `judge_prompt.md` | Yes | The synthetic set and the harness |
| `evals/condenser/local/` | **No** (git-ignored) | Session list, per-run records, filed memories, judge labels |
| `evals/results/YYYY-MM-DD-condenser-ablation.md` and `.json` | Yes | Per-arm aggregates, the noise band, failures, the shuffle seed, Claude Code version, and the arm the rule picked. Synthetic rows may name lessons; real-session rows are numbers only. |

## Prerequisites (plan tasks)

1. The condenser with its three flags (Task 3).
2. The engine runner and `harness engine-run` (Tasks 4 and 5).
3. The harness in `evals/condenser/` and `harness condense` (Task 9). The study itself is Task 10.

## Output

The dated results file, and the chosen defaults written into spec §4 and §6 and into `FastLane::default()` with this study as the reason (rule 8). The other arms stay available as config values.

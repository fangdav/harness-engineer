# Condenser ablation study (plan)

**Belongs to:** sub-project #2 (laptop app + fast lane). **Status:** planned, not started. **Date:** 2026-09-30.

## Why

Session transcripts are too large to hand to the fast-lane engine raw. Across 30 recent `prediction-market` sessions, the median raw transcript is ~700k tokens (2.9 MB) ✅. The daemon therefore condenses each transcript before the engine reads it. *What* the condenser keeps decides both the engine's **cost** and **which lessons it can find**, so the defaults must be chosen by measurement, not by assumption.

A first assumption ("~98% of transcript bytes are tool output") was already wrong: measured, successful tool output is ~17% counting both copies ✅. That is why this is an experiment and not a design guess.

## What a raw transcript contains (✅ measured locally, 30 sessions, 179 MB, sizes only)

| Share | Category | In `base` condensed? |
|---|---|---|
| 31% | Attachments: harness context logged per session (instructions 9.3%, hook output 5.7%, prompt snapshots 2.7%, output style 2.5%, memory 2.4%, token reminders 2.3%, skill listings 1.4%) | No |
| ~24% | Bookkeeping: JSON structure and escaping, ids, timestamps, `cwd`, usage stats | No |
| ~17% | Successful tool output, stored twice (`message` 6.2% + `toolUseResult` 10.8%) | No (becomes `→ ok`) |
| 11% | Thinking blocks, mostly the encrypted `signature` field; the readable text is small | No |
| ~8% | Tool call arguments, stored twice (`tool_use.input` 4.1% + `wireToolInputs` 4.3%) | Name + first 200 chars |
| 0.8% | Queue operations: prompts typed while Claude was working (`enqueue` / `dequeue` / `remove`) | No |
| 1.1% | User prompts | Yes, in full |
| 0.6% | Claude's replies | Yes, in full |
| 0.1% | Tool errors | First 300 chars |

## Arms

Sizes are in tokens (~4 chars per token) per session, measured ✅ on the same 30 sessions. "> 150k" counts sessions that won't fit in one engine pass without paging.

| Arm | Adds to `base` | Median | p90 | Max | > 150k |
|---|---|---|---|---|---|
| **A0 base** | conversation + tool calls + errors | 27k | 117k | 202k | 1/30 |
| **A1 +queue** | queue operations, **de-duplicated** against prompts that were later delivered | ≤ 34k | ≤ 129k | ≤ 258k | ≤ 2/30 |
| **A2 +think300** | first 300 chars of each thinking block | 32k | 123k | 222k | 1/30 |
| **A3 +thinkfull** | full thinking text (not the signature) | 32k | 123k | 223k | 1/30 |
| **A4 +ok500** | first 500 chars of each successful tool result | 44k | 155k | 298k | 4/30 |
| **A5 +okfull** | full successful tool results (one copy) | 128k | 322k | 611k | 11/30 |
| **A6 all-truncated** | A1 + A2 + A4 | 56k | 191k | 374k | 5/30 |
| **A7 all-full** | A1 + A3 + A5 | 140k | 342k | 688k | 13/30 |

The A1 sizes are upper bounds: they were measured *before* de-duplication, so they include queued prompts that also appear as normal prompts.

## Datasets

1. **Synthetic planted-lesson set (committed, `evals/condenser/`).** Invented transcripts in the real JSONL shape (rule 3), each with known lessons. At least one lesson is planted in **each** category, visible *only* there:
   - a config value visible only in a **successful file read** (tests A4/A5);
   - a realization visible only in **thinking** (A2/A3);
   - a correction visible only in a **queued mid-turn message** (A1);
   - a failure visible only in a **tool error** (control: every arm should find it).

   This measures whether each category carries unique signal.
2. **Real local sessions (never committed, rule 4).** Recent sessions from `prediction-market` and `fight-model`, split into a **dev** set and a **holdout** set before any arm runs. Only aggregate metrics are committed.

## Ground truth for real sessions

- **Gold set:** the union of memories produced by all arms, de-duplicated, then labelled by an LLM judge (Opus, fixed rubric: *correct*, *non-trivial*, *durable*, *novel versus the existing store*).
- **Spot check:** the user reviews a random sample of judge labels. If agreement is low, the rubric is fixed **before** any results are read.

## Metrics

| Metric | Source |
|---|---|
| Planted-lesson recall, per category | Synthetic set |
| Recall versus gold | Real sessions |
| Precision (share of filed memories the judge marks useful) | Real sessions |
| Duplicate memories filed | Server store after the run |
| Input tokens, turns and reported cost per run | Engine `--output-format json` |
| Overflow / paging rate | Condenser output size |

## Decision rule (fixed before running)

On the **holdout** set, choose the **cheapest arm** (by median input tokens) that meets both conditions:

- its gold recall is within **5% (relative)** of the best arm;
- its precision is no more than **5 points** below A0.

If a category's planted lessons are found *only* by arms that include it, that category is kept even if the recall rule alone would drop it.

## Controls against measurement traps

- Same engine prompt, model (`--model sonnet`) and `--max-turns` in every arm; only the condenser configuration varies.
- Each arm writes to an **isolated project on a local test Postgres** (Docker), seeded with the same starting memories. Arms never see each other's output.
- Run order is randomized. Each arm runs **twice** on the dev set to measure run-to-run variance, and a difference smaller than that variance counts as no difference.
- The holdout set is used **once**, after the arm list and decision rule are frozen.

## Where it runs and what it costs

- Entirely local. Transcripts and the resulting memories stay on the laptop, and only metrics are committed.
- Run count is arms × sessions × repeats. At 8 arms × 30 sessions × 2 repeats on dev, plus 8 × 10 on holdout, that is about **560 engine runs**. That is significant on a subscription, so spread them across nights under the daily cap, or trim the arm list after the synthetic set rules some out.

## Prerequisites (sub-project #2)

1. The condenser in `harness-core`, with one config flag per category (`queue`, `thinking: off | N | full`, `ok_output: off | N | full`), a pure function with unit tests.
2. The engine runner (`claude -p` recipe) with `--output-format json` capture.
3. The eval harness: synthetic set, judge rubric, metrics report written to `evals/results/`.
4. A local test Postgres plus a server build for isolated per-arm projects.

## Output

A dated results file in `evals/results/`, the chosen defaults recorded in the sub-project #2 spec with this study as the reason (rule 8), and the losing arms kept as config options.

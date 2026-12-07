# Condenser ablation result (2026-12-07)

Specified in `docs/plans/02-laptop-app-fast-lane/condenser-ablation.md`. Written by `evals/condenser/ablation.py report`.

- Shuffle seed: 20261202
- Claude Code: 2.1.337 (Claude Code)
- Sessions selected: 4

**Weak evidence: the real-session result rests on 4 sessions, not the 16 the study registered (dev and holdout share them).**

## Decision

**Default arm: a4 (`--queue --thinking full --ok-output 500`).** Qualifying arms: a4, a5.

The synthetic gate failed. By the 2026-12-07 amendment it is reported and does not block this rule.

Second judge (sonnet) on dev: the same `useful` label on 84 of 85 memories.

Second judge (sonnet) on holdout: the same `useful` label on 21 of 22 memories.

## Sizes (tokens = condensed bytes / 4)

| Arm | Flags | Median | p90 | Max |
|---|---|---|---|---|
| a0 | `(base)` | 11500 | 30094 | 30094 |
| a1 | `--queue` | 11584 | 30094 | 30094 |
| a2 | `--thinking full` | 12481 | 34090 | 34090 |
| a3 | `--ok-output 500` | 18018 | 54937 | 54937 |
| a4 | `--queue --thinking full --ok-output 500` | 19083 | 58933 | 58933 |
| a5 | `--queue --thinking full --ok-output 2000` | 32539 | 89465 | 89465 |

Median condensed-to-raw ratio for a0: 0.011

## Synthetic set (planted recall, found / planted)

| Arm | Runs | Failures | L-talk | L-error | L-queue | L-think | L-ok-near | L-ok-far | Seeded L-talk filed again | Gate count | Gate |
|---|---|---|---|---|---|---|---|---|---|---|---|
| a0 | 6 | 0 | 6/6 | 3/6 | 0/6 | 0/6 | 0/6 | 0/6 | 2/2 | 7/10 | FAIL: found 7 of 10 visible lessons |
| a1 | 6 | 0 | 5/6 | 3/6 | 0/6 | 0/6 | 0/6 | 0/6 | 1/2 | 7/16 | FAIL: found 7 of 16 visible lessons |
| a2 | 6 | 0 | 6/6 | 1/6 | 0/6 | 5/6 | 0/6 | 0/6 | 2/2 | 10/16 | FAIL: found 10 of 16 visible lessons |
| a3 | 6 | 0 | 6/6 | 2/6 | 0/6 | 0/6 | 1/6 | 0/6 | 2/2 | 7/16 | FAIL: found 7 of 16 visible lessons |
| a4 | 6 | 0 | 6/6 | 3/6 | 0/6 | 4/6 | 3/6 | 0/6 | 2/2 | 14/28 | FAIL: found 14 of 28 visible lessons |
| a5 | 6 | 0 | 6/6 | 2/6 | 0/6 | 6/6 | 1/6 | 5/6 | 2/2 | 18/30 | FAIL: found 18 of 30 visible lessons |

Gate count: lessons found of lessons the arm can see, per session leaving out a seeded L-talk and capped at 5 (the prompt's limit).

## Dev (real sessions, numbers only)

Runs 24 of 24; sessions judged 2.
Sessions with no gold fact (left out of recall): 0. Noise band: 0.063.

| Arm | Gold recall | Precision | Duplicates | Filed | Median tokens | Mean turns | Mean cost USD | Failures |
|---|---|---|---|---|---|---|---|---|
| a0 | 0.625 | 1.000 | 0.000 | 3.250 | 24168 | 10.250 | 0.226 | 0 |
| a1 | 0.667 | 1.000 | 0.000 | 3.500 | 24179 | 10.500 | 0.228 | 0 |
| a2 | 0.750 | 0.938 | 0.000 | 4.000 | 26875 | 11.500 | 0.254 | 0 |
| a3 | 0.688 | 1.000 | 0.000 | 3.500 | 40969 | 13.000 | 0.373 | 0 |
| a4 | 0.708 | 1.000 | 0.000 | 3.500 | 43686 | 12.500 | 0.387 | 0 |
| a5 | 0.708 | 1.000 | 0.000 | 3.500 | 66988 | 16.000 | 0.630 | 0 |

## Holdout (real sessions, numbers only)

Runs 12 of 12; sessions judged 2.
Sessions with no gold fact (left out of recall): 0. Noise band: n/a.

| Arm | Gold recall | Precision | Duplicates | Filed | Median tokens | Mean turns | Mean cost USD | Failures |
|---|---|---|---|---|---|---|---|---|
| a0 | 0.583 | 1.000 | 0.000 | 1.500 | 4518 | 5.500 | 0.064 | 0 |
| a1 | 0.583 | 1.000 | 0.000 | 1.500 | 4591 | 5.500 | 0.064 | 0 |
| a2 | 0.583 | 1.000 | 0.000 | 1.500 | 4993 | 5.500 | 0.068 | 0 |
| a3 | 0.750 | 0.750 | 0.000 | 2.500 | 8574 | 8.000 | 0.107 | 0 |
| a4 | 0.750 | 1.000 | 0.000 | 2.000 | 9122 | 6.500 | 0.107 | 0 |
| a5 | 0.750 | 1.000 | 0.000 | 2.000 | 18002 | 7.500 | 0.185 | 0 |

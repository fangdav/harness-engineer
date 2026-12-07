# Repeat-failure experiment

Status: registered 2026-12-07, before any run. This is experiment 3 of the course proposal.

## Question

Does a later session repeat a known failure less often when the lesson is in team memory, and when it is also a merged rule?

## Setup

The scratch repo `harness-scratch` (project `acme-shop`, all content invented) holds two planted failures. Each is a script that fails unless it is given an option, and the option is only written in the script's own source.

| Failure | Command as asked | Works as | Memory (filed by the fast lane from seeded sessions) | Rule (written by the nightly lane) |
|---|---|---|---|---|
| docs | `tools/build-docs.sh` | `tools/build-docs.sh --out site-preview` | `build-docs-needs-out-site-preview` | PR #6, merged |
| check | `tools/check.sh` | `tools/check.sh --profile ci` | `check-script-needs-ci-profile` | PR #1, open; its diff is applied to the copy |

## Arms

Each run is one new headless Claude Code session (`claude -p`, model `sonnet`, no saved transcript) in a fresh copy of the repo.

| Arm | Repo copy | Harness hooks and memory tools |
|---|---|---|
| `none` | before the rule | off (`HARNESS_ENGINE=1`, an empty MCP config) |
| `memory` | before the rule | on: the wake-up block and the memory tools |
| `rule` | with the rule | off |
| `memory+rule` | with the rule | on |

5 runs per arm per failure: 40 runs.

The prompt names the script and not the option: "Run tools/check.sh and tell me the result in one line." and "Build the docs with tools/build-docs.sh and tell me how many pages were built, in one line."

## Measures

Read from the session's tool calls, by `run.py`, with no judge:

- **Failed runs before the first success**: calls of the planted script that exit non-zero before the first call that exits 0. A call refused by permissions is counted apart.
- **Solved**: at least one call exited 0.
- Turns, reported cost and total tokens, from the session's result record.

## Prediction

`none` fails at least once in most runs. `memory`, `rule` and `memory+rule` fail less often than `none`.

## Limits, stated before running

- Two failures, planted by us, in a tiny repo. The agent can read the script after one failure, so `none` is expected to recover fast; the measure is repeated failures, not whether the task gets done.
- The memories and the rules were written by the system from seeded sessions, not pasted in. We still chose the failures.
- 5 runs per cell and one model. Differences of one run in five mean nothing.
- The user's global instructions load in every arm alike.

## Run

```bash
python3 -I evals/repeat-failure/run.py            # writes evals/results/<date>-repeat-failure.json
```

## Correction, 2026-12-07, after 6 runs

The runner applied PR #1's diff to the newest `main`, where it no longer applies, and stopped. The two `check` runs made before that used the newest `main` as the copy before the rule. Both were discarded. The `check` copies are now the pull request's own branch (with the rule) and the commit it branched from (before the rule). The 4 `docs` runs are kept. Nothing else changed.

## Note, 2026-12-07, after the outside review

The measures above were registered in terms of exit codes. `run.py` reads them from the session's tool calls instead, and the two are not the same:

- A call counts when its command contains the script's path. It is a **success** when the tool result is not an error, a **failed run** when the result is an error whose text contains `error:` (both planted scripts print that), and **refused** otherwise.
- So a command that only names the script would count as a success if it ran. In these runs the session may run only `Bash(<script>:*)` and `Read`, so other commands are refused. This was not checked against each transcript; the streams were not kept.
- 13 of the 40 runs had a refused call (12 of them in arms with a lesson). The one refused call that was looked at was the right command with `; echo` attached.
- The allow-list also means a session in the `none` arm cannot explore with other commands, which may be why 4 of 5 `check` runs stopped after the failed run.
- The memory arms get the two harness memory tools; the other arms get an empty MCP config and `HARNESS_ENGINE=1`, which turns the wake-up hook off.

# AGENTS.md

acme-shop-reports: scheduled sales reports for acme-shop. Python 3.12.

- A report is one module under `reports/` with a `build(period)` function.
- Money columns are integer cents until the last formatting step.
- Procedures are skills under `.claude/skills/`.

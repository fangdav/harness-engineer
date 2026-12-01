---
name: add-report
description: Adds a new scheduled report to acme-shop-reports. Use when asked to create a report.
---

# Add a report

- Create `reports/<name>.py` with a `build(period)` function that returns rows.
- Give it a `COLUMNS` list, following `reports/daily_sales.py`.
- Register the report in `reports/registry.yaml` so the scheduler picks it up.
- Add a test under `tests/reports/` that builds the report from the sample orders.
- Run `pytest tests/reports -q`.

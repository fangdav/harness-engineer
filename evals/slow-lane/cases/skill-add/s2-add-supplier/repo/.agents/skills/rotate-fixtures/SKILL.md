---
name: rotate-fixtures
description: Replaces a supplier's fixture feed with a freshly invented one. Use when a fixture has gone stale or a parser test needs new rows.
---

# Rotate fixtures

1. Generate rows: `npm run fixtures:new -- <slug>`.
2. Check that no real SKU or price slipped in: `npm run fixtures:scan`.
3. Re-run that supplier's tests: `npm test -- suppliers/<slug>`.

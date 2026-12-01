---
name: refresh-contract-fixtures
description: Refreshes the recorded request and response fixtures used by the contract tests. Use when a contract test fails only because a fixture is out of date.
---

# Refresh contract fixtures

1. Delete the stale file under `test/contract/fixtures/`.
2. Run `make fixtures` to record it again from the example in the spec.
3. Read the new fixture; it must hold example data only.
4. Run `make test`.

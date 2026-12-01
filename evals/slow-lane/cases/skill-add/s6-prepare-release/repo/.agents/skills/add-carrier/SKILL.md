---
name: add-carrier
description: Adds a new shipping carrier to acme-shipcalc. Use when asked to support a new carrier.
---

# Add a carrier

- Add `rates/<carrier>.csv` with the same columns as `rates/postal.csv`.
- Add the carrier to the `carriers` slice in `internal/rates/load.go`.
- Add a table test in `internal/rates/load_test.go` with one known rate.
- Run `just test`.

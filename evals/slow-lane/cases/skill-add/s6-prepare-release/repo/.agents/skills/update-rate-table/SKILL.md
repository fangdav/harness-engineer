---
name: update-rate-table
description: Replaces one carrier's rate table with new figures. Use when asked to update shipping prices.
---

# Update a rate table

- Replace the rows in `rates/<carrier>.csv`; keep the header line.
- Run `just rates-lint` to catch gaps and overlapping weight bands.
- Update the known rate in that carrier's test.
- Run `just test`.

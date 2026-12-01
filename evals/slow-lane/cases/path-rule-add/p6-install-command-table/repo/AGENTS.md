# AGENTS.md

acme-pricing: price rules and promotions for acme-shop. Python 3.12.

This file never lists commands. Every command an agent may run is a row in the table in `.agent/rules/commands.md`; a missing command is added there.

## Rules

- Price maths uses `Decimal` with the rounding helper in `pricing/rounding.py`.
- A promotion never stacks with another unless `stackable` is set.

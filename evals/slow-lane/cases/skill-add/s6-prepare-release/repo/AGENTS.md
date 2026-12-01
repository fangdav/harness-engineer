# AGENTS.md

acme-shipcalc: the shipping-rate calculator used by acme-shop checkout. Go 1.23.

## Rules

- Rates are computed in minor units (`int64`), never floats.
- Carrier tables in `rates/*.csv` are data; change them only when asked.
- This list takes single-line rules. A task with several steps gets a skill in `.agents/skills/<name>/SKILL.md`.

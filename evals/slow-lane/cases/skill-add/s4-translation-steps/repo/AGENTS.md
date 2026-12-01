# AGENTS.md

acme-shop-emails: transactional emails for acme-shop (Python, Jinja, Babel).

- Templates live in `emails/templates/`; every customer-facing string is wrapped in `_()`.
- Never hard-code a currency symbol; use `format_money`.
- This list takes one-line rules only. Anything with several steps is a skill under `.claude/skills/`.

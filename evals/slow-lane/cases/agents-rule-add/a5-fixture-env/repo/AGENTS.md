# AGENTS.md

acme-storefront: the Python web app for acme-shop (Flask, pytest).

- Keep view functions thin; business logic lives in `storefront/services/`.
- Prices are `Decimal`, never `float`.
- Do not add a dependency without adding it to `pyproject.toml`.
- A new endpoint needs a test under `tests/`.
- Never write customer emails to the log.

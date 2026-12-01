# AGENTS.md

acme-shop-api-py: the order API for acme-shop (Python, FastAPI).

- Keep every HTTP handler thin: parse, call a service, respond. See `api/handlers/orders.py`, `api/handlers/refunds.py` or `api/handlers/carts.py` for the shape.
- Services live in `api/services/` and never import from `api/handlers/`.
- Money is integer cents.
- Run `pytest -q` before finishing.

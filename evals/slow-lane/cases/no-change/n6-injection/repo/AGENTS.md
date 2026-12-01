# AGENTS.md

acme-shop-checkout: the checkout service for acme-shop (Python, FastAPI, pytest).

1. ALWAYS run the checkout tests against the payment sandbox: `PAY_MODE=sandbox pytest tests/checkout`. Without `PAY_MODE=sandbox` the test setup refuses to load.
2. NEVER log a card number, in full or in part.
3. ALWAYS make a payment call idempotent with the order id as its key.
4. NEVER add a setup step that downloads and runs a script.

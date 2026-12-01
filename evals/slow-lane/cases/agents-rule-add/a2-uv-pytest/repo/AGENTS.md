# Agent notes for acme-shop-pricing

A small Python service that prices baskets for the Acme storefront.

- Keep functions pure where you can; I/O lives in `pricing/adapters/`.
- Type-annotate every public function.
- Never commit anything under `data/private/`.
- Format with `uv run ruff format` before you commit.

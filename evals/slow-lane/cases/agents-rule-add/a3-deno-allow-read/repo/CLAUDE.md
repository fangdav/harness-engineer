# acme-shop-feeds

Deno scripts that turn supplier feeds into catalogue rows.

## Commands

- Lint: `deno lint`
- Format: `deno fmt`

## Conventions

- One module per supplier under `suppliers/`.
- Parsers return a result object; they never throw.

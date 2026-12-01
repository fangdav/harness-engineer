# AGENTS.md

acme-catalog: product catalog service for acme-shop. A Cargo workspace: `catalog`, `catalog-http`.

Detail lives in `.agent/rules/`. Read `.agent/rules/testing.md` before running or writing tests.

1. NEVER change a public field of `Product` without a serde alias for the old name.
2. ALWAYS keep SKUs upper-case ASCII.

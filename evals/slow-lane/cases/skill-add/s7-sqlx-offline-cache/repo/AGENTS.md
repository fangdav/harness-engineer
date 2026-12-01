# AGENTS.md

acme-shop-indexer: reads catalog changes from Postgres and feeds the search index. Rust, sqlx.

1. ALWAYS use `sqlx::query!` or `sqlx::query_as!`; no string-built SQL.
2. NEVER edit a migration that is already on `main`.
3. NEVER edit the query cache files by hand.

The rules above are one line each. A multi-step procedure is a skill under `.agents/skills/`.

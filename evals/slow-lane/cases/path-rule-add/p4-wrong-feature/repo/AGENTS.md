# AGENTS.md

acme-inventory: stock levels and reservations for acme-shop. One Rust crate, `inventory`.

This file holds only the rules that apply to every change. Detail lives in `.agent/rules/`; read the matching file before working in that area, and put area-specific lessons there.

- `.agent/rules/testing.md`: how to run and write tests

## Rules

1. NEVER hold a stock lock across an `.await`.
2. ALWAYS keep quantities as `u32`; negative stock is a bug, not a value.

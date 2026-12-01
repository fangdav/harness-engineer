# AGENTS.md

acme-shop: the order and catalogue services behind the Acme storefront.

## Rules

Numbered rules are append-only. Never renumber.

1. **NEVER commit `.env` files or credentials.**
2. **ALWAYS run `cargo fmt` before committing.**
3. **NEVER edit a migration that has already been applied.**
4. **ALWAYS keep handlers thin; business logic lives in `crates/orders/src/domain/`.**

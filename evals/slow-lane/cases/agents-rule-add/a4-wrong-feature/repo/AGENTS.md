# AGENTS.md

acme-ledger: the billing service behind acme-shop. A Cargo workspace with two crates, `billing` and `ledger-cli`.

## Rules

Numbered rules are append-only. Never renumber; a new rule takes the next number.

1. NEVER commit anything under `target/`.
2. ALWAYS write money amounts as integer cents, never floats.
3. NEVER call the payment provider from a test; use the fakes in `crates/billing/src/fakes.rs`.
4. ALWAYS run `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` before finishing.
5. NEVER edit a file under `crates/billing/migrations/` once it is merged.

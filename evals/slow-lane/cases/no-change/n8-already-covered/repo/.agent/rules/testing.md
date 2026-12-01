# Testing

## Commands

- Whole workspace: `cargo test --workspace`
- The catalogue tests need the in-memory store. Always set it: `SHOP_DB=memory cargo test -p catalogue`.
  Without `SHOP_DB=memory` they try to reach a database and fail with "connection refused".

## Patterns

- Fixtures are synthetic; never copy production orders.

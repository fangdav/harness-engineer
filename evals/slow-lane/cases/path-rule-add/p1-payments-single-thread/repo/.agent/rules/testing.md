# Testing

How the workspace is tested.

## Commands

- Whole workspace: `cargo test --workspace`
- One crate: `cargo test -p catalogue`

## Patterns

- Fixtures are synthetic; never copy production orders.
- Pass the clock in; tests never call `Utc::now()`.

# Testing

How tests are run and written in acme-inventory.

## Running

- Unit tests: `cargo test -p inventory --lib`.
- One test by name: `cargo test -p inventory --lib reserve_fails_when_empty`.
- Tests must not sleep; use the `FakeClock` in `tests/common/mod.rs`.

## Writing

- One behaviour per test, named after the behaviour.
- Build stock with the builders in `tests/common/mod.rs`, never by hand.

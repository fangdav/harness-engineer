# Testing

- The `catalog` tests load sample products from the crate's `fixtures` module, which is behind a feature. Always run them as `cargo test -p catalog --features fixtures`; without the feature they do not compile.
- `catalog-http` tests need no feature: `cargo test -p catalog-http`.
- A test names the behaviour it checks.

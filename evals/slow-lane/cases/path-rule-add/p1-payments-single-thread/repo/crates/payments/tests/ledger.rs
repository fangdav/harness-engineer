//! Every test here opens the one ledger file at `target/test-ledger.db`, so they cannot run in
//! parallel: run this crate's tests with `-- --test-threads=1`.

#[test]
fn a_refund_reverses_the_charge() {}

#[test]
fn two_charges_keep_their_order() {}

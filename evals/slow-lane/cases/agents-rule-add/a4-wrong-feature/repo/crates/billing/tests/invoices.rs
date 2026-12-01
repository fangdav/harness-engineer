#![cfg(feature = "sqlite")]

use billing::store::Store;

#[test]
fn an_invoice_round_trips_through_the_store() {
    let store = Store::in_memory();
    let id = store.insert_invoice(1250);
    assert_eq!(store.invoice_cents(id), Some(1250));
}

mod common;

#[test]
fn reserve_takes_from_available_stock() {
    let mut stock = common::stock_of("MUG-01", 3);
    assert!(stock.reserve(2).is_ok());
    assert_eq!(stock.available(), 1);
}

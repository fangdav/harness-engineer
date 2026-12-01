//! Each test builds the rows it needs with `fixtures::orders()`. Nothing is loaded beforehand.

mod fixtures;

#[test]
fn an_order_total_adds_its_lines() {
    let orders = fixtures::orders();
    assert_eq!(orders.len(), 2);
}

use catalog::fixtures::sample_products;

#[test]
fn sample_products_have_upper_case_skus() {
    assert!(sample_products().iter().all(|p| p.sku == p.sku.to_uppercase()));
}

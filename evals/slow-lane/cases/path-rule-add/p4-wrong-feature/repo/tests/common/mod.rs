use inventory::testing::StockBuilder;

pub struct FakeClock(pub u64);

pub fn stock_of(sku: &str, quantity: u32) -> inventory::stock::Stock {
    StockBuilder::new().sku(sku).quantity(quantity).build()
}

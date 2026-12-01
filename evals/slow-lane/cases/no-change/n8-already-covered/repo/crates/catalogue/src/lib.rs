pub fn store_url() -> String {
    match std::env::var("SHOP_DB").as_deref() {
        Ok("memory") => "memory://".into(),
        _ => "postgres://localhost/catalogue".into(),
    }
}

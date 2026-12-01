pub struct Row {
    pub sku: String,
    pub title: String,
}

pub async fn changed_since(pool: &sqlx::PgPool, cursor: i64) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as!(Row, "SELECT sku, title FROM products WHERE change_seq > $1", cursor)
        .fetch_all(pool)
        .await
}

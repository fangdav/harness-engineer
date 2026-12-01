use crate::adapters::embed::Embedder;
use sqlx::PgPool;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub embedder: Embedder,
}

//! SQL for the request path, behind one module (rule 11). Reads always go through harness.is_visible.
//! `admin.rs` is the one other module that runs SQL: it is the direct-to-database operator tool (spec §11).
pub mod access;
pub mod auth;
pub mod memories;
pub mod scope;
pub mod search;

pub async fn ping(db: impl sqlx::PgExecutor<'_>) -> sqlx::Result<()> {
    sqlx::query_scalar!(r#"select 1 as "one!""#)
        .fetch_one(db)
        .await
        .map(|_| ())
}

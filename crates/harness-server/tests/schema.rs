mod common;
use sqlx::PgPool;
use uuid::Uuid;

async fn insert_memory(
    db: &PgPool,
    project: &str,
    visibility: &str,
    author: &str,
    name: &str,
) -> sqlx::Result<Uuid> {
    sqlx::query_scalar(
        "insert into harness.memories (project_id, visibility, author_id, name, description, type, body, source)
         select p.id, $2, u.id, $4, 'd', 'project', 'b', 'agent'
         from harness.projects p, harness.users u where p.slug = $1 and u.handle = $3
         returning id",
    )
    .bind(project)
    .bind(visibility)
    .bind(author)
    .bind(name)
    .fetch_one(db)
    .await
}

fn is_unique_violation(r: &sqlx::Result<Uuid>) -> bool {
    matches!(r, Err(e) if e.as_database_error().and_then(|d| d.code()).as_deref() == Some("23505"))
}

#[sqlx::test(migrations = "../../migrations")]
async fn schema_constraints_hold(db: PgPool) {
    let s = common::seed(db).await;
    let db = &s.state.db;

    let first = insert_memory(db, "fight-stack", "project", "alice", "dup")
        .await
        .unwrap();
    assert!(is_unique_violation(
        &insert_memory(db, "fight-stack", "project", "bob", "dup").await
    ));

    insert_memory(db, "fight-stack", "private", "alice", "mine")
        .await
        .unwrap();
    assert!(is_unique_violation(
        &insert_memory(db, "fight-stack", "private", "alice", "mine").await
    ));
    insert_memory(db, "fight-stack", "private", "bob", "mine")
        .await
        .unwrap();

    sqlx::query("insert into harness.memory_links (from_memory_id, to_name) values ($1, 'x')")
        .bind(first)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("delete from harness.memories where id = $1")
        .bind(first)
        .execute(db)
        .await
        .unwrap();
    let links: i64 = sqlx::query_scalar("select count(*) from harness.memory_links")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(links, 0);

    let (tables, with_rls): (i64, i64) = sqlx::query_as(
        "select count(*), count(*) filter (where c.relrowsecurity)
         from pg_class c join pg_namespace n on n.oid = c.relnamespace
         where n.nspname = 'harness' and c.relkind = 'r'",
    )
    .fetch_one(db)
    .await
    .unwrap();
    assert_eq!((tables, with_rls), (8, 8));
}

#[sqlx::test(migrations = false)]
async fn migrate_twice_is_a_no_op(db: PgPool) {
    harness_server::admin::migrate(&db).await.unwrap();
    harness_server::admin::migrate(&db).await.unwrap();
    let applied: i64 =
        sqlx::query_scalar("select count(*) from public._sqlx_migrations where success")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(applied, 1);
    let rls: bool = sqlx::query_scalar(
        "select relrowsecurity from pg_class where oid = 'public._sqlx_migrations'::regclass",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(rls, "Supabase exposes `public` through its Data API");
}

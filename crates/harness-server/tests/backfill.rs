mod common;
use harness_core::types::{MemoryType, Visibility};
use harness_server::{
    adapters::{db::memories::store_embedding_at_revision, embed::Embedder, embed::fake_vector},
    backfill::backfill_once,
    domain::memories::{self, UpdateInput, WriteInput},
};
use sqlx::PgPool;

fn input(name: &str) -> WriteInput {
    WriteInput {
        name: name.into(),
        description: "d".into(),
        memory_type: MemoryType::Project,
        body: "b".into(),
        visibility: Visibility::Project,
        supersedes: None,
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn backfill_fills_missing_and_stale_embeddings(db: PgPool) {
    let mut s = common::seed(db).await;
    s.state.embedder = Embedder::Disabled;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("m"))
        .await
        .unwrap();
    assert_eq!(
        backfill_once(&s.state).await.unwrap(),
        0,
        "disabled embedder does nothing"
    );
    s.state.embedder = Embedder::Fake;
    assert_eq!(backfill_once(&s.state).await.unwrap(), 1);
    assert_eq!(
        backfill_once(&s.state).await.unwrap(),
        0,
        "nothing left to do"
    );
    sqlx::query("update harness.memories set embedding_model = 'old-model'")
        .execute(&s.state.db)
        .await
        .unwrap();
    assert_eq!(
        backfill_once(&s.state).await.unwrap(),
        1,
        "a model change triggers re-embedding"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn backfill_takes_at_most_64_and_skips_archived(db: PgPool) {
    let mut s = common::seed(db).await;
    s.state.embedder = Embedder::Disabled;
    let a = s.scope(&s.alice, "fight-stack").await;
    for i in 0..66 {
        memories::write(&s.state, &a, &s.alice, input(&format!("m{i}")))
            .await
            .unwrap();
    }
    memories::archive(&s.state, &a, &s.alice, "m0", "gone")
        .await
        .unwrap();
    s.state.embedder = Embedder::Fake;
    assert_eq!(backfill_once(&s.state).await.unwrap(), 64);
    assert_eq!(backfill_once(&s.state).await.unwrap(), 1);
    assert_eq!(backfill_once(&s.state).await.unwrap(), 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_vector_for_an_older_revision_is_not_stored(db: PgPool) {
    let mut s = common::seed(db).await;
    s.state.embedder = Embedder::Disabled;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("m"))
        .await
        .unwrap();
    memories::update(
        &s.state,
        &a,
        &s.alice,
        UpdateInput {
            name: "m".into(),
            base_revision: 1,
            description: None,
            body: Some("newer text".into()),
            memory_type: None,
            pinned: None,
        },
    )
    .await
    .unwrap();
    let id: uuid::Uuid = sqlx::query_scalar("select id from harness.memories")
        .fetch_one(&s.state.db)
        .await
        .unwrap();
    let stale = store_embedding_at_revision(&s.state.db, id, 1, fake_vector("old"), "fake")
        .await
        .unwrap();
    assert!(!stale);
    let current = store_embedding_at_revision(&s.state.db, id, 2, fake_vector("new"), "fake")
        .await
        .unwrap();
    assert!(current);
}

mod common;
use axum::{Json, Router, http::StatusCode, routing::post};
use harness_core::types::{MemoryType, Visibility};
use harness_server::{
    adapters::{db::memories::store_embedding_at_revision, embed::Embedder, embed::fake_vector},
    backfill::backfill_once,
    domain::memories::{self, UpdateInput, WriteInput},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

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
async fn one_tick_drains_a_backlog_larger_than_a_batch_and_skips_archived(db: PgPool) {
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
    assert_eq!(backfill_once(&s.state).await.unwrap(), 65);
    assert_eq!(backfill_once(&s.state).await.unwrap(), 0);
    let missing: i64 = sqlx::query_scalar(
        "select count(*) from harness.memories where embedding is null and archived_at is null",
    )
    .fetch_one(&s.state.db)
    .await
    .unwrap();
    assert_eq!(missing, 0);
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
    assert_eq!(
        embedding_model(&s, id).await,
        None,
        "stale store left the cleared row alone"
    );
    let current = store_embedding_at_revision(&s.state.db, id, 2, fake_vector("new"), "fake")
        .await
        .unwrap();
    assert!(current);
    let late = store_embedding_at_revision(&s.state.db, id, 1, fake_vector("old"), "late-model")
        .await
        .unwrap();
    assert!(!late);
    assert_eq!(embedding_model(&s, id).await.as_deref(), Some("fake"));
}

async fn embedding_model(s: &common::Seed, id: uuid::Uuid) -> Option<String> {
    sqlx::query_scalar("select embedding_model from harness.memories where id = $1")
        .bind(id)
        .fetch_one(&s.state.db)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_slow_embed_of_an_old_revision_does_not_overwrite_the_newer_state(db: PgPool) {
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
    s.state.embedder = Embedder::Fake;
    memories::embed_and_store(&s.state, id, 1, "old text".into()).await;
    assert_eq!(embedding_model(&s, id).await, None);
    memories::embed_and_store(&s.state, id, 2, "newer text".into()).await;
    assert_eq!(
        embedding_model(&s, id).await.as_deref(),
        Some("fake-bow-1024")
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn backfill_skips_superseded_memories(db: PgPool) {
    let mut s = common::seed(db).await;
    s.state.embedder = Embedder::Disabled;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("old"))
        .await
        .unwrap();
    let mut newer = input("new");
    newer.supersedes = Some("old".into());
    memories::write(&s.state, &a, &s.alice, newer)
        .await
        .unwrap();
    s.state.embedder = Embedder::Fake;
    assert_eq!(backfill_once(&s.state).await.unwrap(), 1);
}

/// A stand-in Voyage that rejects any request whose input contains POISON, like an oversized text would be.
async fn fake_voyage() -> (String, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let app = Router::new().route(
        "/v1/embeddings",
        post(move |Json(body): Json<Value>| {
            let seen = seen.clone();
            async move {
                seen.fetch_add(1, Ordering::SeqCst);
                let inputs = body["input"].as_array().unwrap();
                if inputs
                    .iter()
                    .any(|t| t.as_str().unwrap().contains("POISON"))
                {
                    return (StatusCode::BAD_REQUEST, Json(json!({"detail": "too long"})));
                }
                let data: Vec<_> = (0..inputs.len())
                    .map(|i| json!({"embedding": fake_vector("x"), "index": i}))
                    .collect();
                (StatusCode::OK, Json(json!({"data": data})))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), calls)
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_row_the_embedder_rejects_stays_null_while_its_neighbours_are_embedded(db: PgPool) {
    let mut s = common::seed(db).await;
    s.state.embedder = Embedder::Disabled;
    let a = s.scope(&s.alice, "fight-stack").await;
    for i in 0..69 {
        memories::write(&s.state, &a, &s.alice, input(&format!("m{i}")))
            .await
            .unwrap();
    }
    let mut poison = input("poison");
    poison.body = "POISON".into();
    memories::write(&s.state, &a, &s.alice, poison)
        .await
        .unwrap();
    let (base, calls) = fake_voyage().await;
    s.state.embedder = Embedder::voyage("k".into(), "voyage-4".into(), base);

    assert_eq!(backfill_once(&s.state).await.unwrap(), 69);
    let null_names: Vec<String> =
        sqlx::query_scalar("select name from harness.memories where embedding is null")
            .fetch_all(&s.state.db)
            .await
            .unwrap();
    assert_eq!(null_names, ["poison"]);
    // Newest first: the poisoned row is in the first batch of 64 (1 failed batch + 64 single
    // retries); the remaining 6 rows go in one batch.
    assert_eq!(calls.load(Ordering::SeqCst), 1 + 64 + 1);
    assert_eq!(
        backfill_once(&s.state).await.unwrap(),
        0,
        "the bad row is attempted once per tick and does not loop"
    );
}

mod common;
use harness_core::types::{MemoryType, Visibility};
use harness_server::domain::{
    DomainError,
    memories::{self, UpdateInput, WriteInput},
};
use sqlx::PgPool;

fn input(name: &str, body: &str) -> WriteInput {
    WriteInput {
        name: name.into(),
        description: format!("about {name}"),
        memory_type: MemoryType::Project,
        body: body.into(),
        visibility: Visibility::Project,
        supersedes: None,
    }
}

fn upd(name: &str, base: i32, body: &str) -> UpdateInput {
    UpdateInput {
        name: name.into(),
        base_revision: base,
        description: None,
        body: Some(body.into()),
        memory_type: None,
        pinned: None,
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn update_bumps_revision_and_keeps_history(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("m", "v1 body"))
        .await
        .unwrap();
    assert_eq!(
        memories::update(&s.state, &a, &s.bob, upd("m", 1, "v2 body"))
            .await
            .unwrap(),
        2
    );
    let v = memories::get(&s.state, &a, &s.alice, "m").await.unwrap();
    assert_eq!((v.revision, v.body.as_str()), (2, "v2 body"));
    let (rev, body, by): (i32, String, String) = sqlx::query_as(
        "select r.revision, r.body, u.handle from harness.memory_revisions r join harness.users u on u.id = r.edited_by",
    )
    .fetch_one(&s.state.db)
    .await
    .unwrap();
    assert_eq!((rev, body.as_str(), by.as_str()), (1, "v1 body", "bob"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn stale_base_revision_is_rejected(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("m", "v1"))
        .await
        .unwrap();
    memories::update(&s.state, &a, &s.alice, upd("m", 1, "v2"))
        .await
        .unwrap();
    let err = memories::update(&s.state, &a, &s.bob, upd("m", 1, "v2-bob"))
        .await
        .unwrap_err();
    assert!(matches!(err, DomainError::Stale(2)), "{err}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_updates_one_wins(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("race", "v1"))
        .await
        .unwrap();
    let (x, y) = tokio::join!(
        memories::update(&s.state, &a, &s.alice, upd("race", 1, "alice wins")),
        memories::update(&s.state, &a, &s.bob, upd("race", 1, "bob wins")),
    );
    assert_eq!(
        [x.is_ok(), y.is_ok()].iter().filter(|ok| **ok).count(),
        1,
        "exactly one update succeeds"
    );
    assert!(matches!(x.err().or(y.err()), Some(DomainError::Stale(2))));
}

#[sqlx::test(migrations = "../../migrations")]
async fn update_rescans_secrets_and_relinks(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("m", "no links"))
        .await
        .unwrap();
    assert!(matches!(
        memories::update(&s.state, &a, &s.alice, upd("m", 1, "AKIAABCDEFGHIJKLMNOP")).await,
        Err(DomainError::Invalid(_))
    ));
    memories::update(&s.state, &a, &s.alice, upd("m", 1, "now see [[other]]"))
        .await
        .unwrap();
    let v = memories::get(&s.state, &a, &s.alice, "m").await.unwrap();
    assert_eq!(v.links[0].name, "other");
}

#[sqlx::test(migrations = "../../migrations")]
async fn archive_hides_the_memory(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("old", "x"))
        .await
        .unwrap();
    memories::archive(&s.state, &a, &s.alice, "old", "obsolete")
        .await
        .unwrap();
    assert!(matches!(
        memories::get(&s.state, &a, &s.alice, "old").await,
        Err(DomainError::Archived)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn supersede_marks_the_old_memory(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("anchor-v1", "iter-24"))
        .await
        .unwrap();
    let mut w = input("anchor-v2", "iter-29");
    w.supersedes = Some("anchor-v1".into());
    memories::write(&s.state, &a, &s.alice, w).await.unwrap();
    let old = memories::get(&s.state, &a, &s.alice, "anchor-v1")
        .await
        .unwrap();
    assert_eq!(old.superseded_by.as_deref(), Some("anchor-v2"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn supersede_with_missing_target_rolls_back(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    let mut w = input("new-fact", "x");
    w.supersedes = Some("does-not-exist".into());
    assert!(matches!(
        memories::write(&s.state, &a, &s.alice, w).await,
        Err(DomainError::SupersedeTargetMissing(_))
    ));
    assert!(
        matches!(
            memories::get(&s.state, &a, &s.alice, "new-fact").await,
            Err(DomainError::NotFound(..))
        ),
        "the new memory must not exist after the rollback"
    );
}

mod common;
use harness_core::types::{MemoryType, Visibility};
use harness_server::domain::{
    DomainError,
    memories::{self, LinkRef, WriteInput},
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

#[sqlx::test(migrations = "../../migrations")]
async fn write_then_get_round_trip(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    let out = memories::write(
        &s.state,
        &a,
        &s.alice,
        input("join-keys", "use idempotency_key"),
    )
    .await
    .unwrap();
    assert_eq!((out.name.as_str(), out.revision), ("join-keys", 1));
    let b = s.scope(&s.bob, "fight-stack").await;
    let v = memories::get(&s.state, &b, &s.bob, "join-keys")
        .await
        .unwrap();
    assert_eq!(
        (
            v.author.as_str(),
            v.source.as_str(),
            v.revision,
            v.project.as_str()
        ),
        ("alice", "agent", 1, "fight-stack")
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn private_memories_are_invisible_to_others(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    let mut w = input("my-note", "personal");
    w.visibility = Visibility::Private;
    memories::write(&s.state, &a, &s.alice, w).await.unwrap();
    let b = s.scope(&s.bob, "fight-stack").await;
    assert!(matches!(
        memories::get(&s.state, &b, &s.bob, "my-note").await,
        Err(DomainError::NotFound(..))
    ));
    assert!(
        memories::get(&s.state, &a, &s.alice, "my-note")
            .await
            .is_ok()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn other_projects_are_invisible_but_team_is_shared(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("fs-only", "x"))
        .await
        .unwrap();
    let team = s.scope(&s.alice, "_team").await;
    memories::write(&s.state, &team, &s.alice, input("team-rule", "always pnpm"))
        .await
        .unwrap();
    let c = s.scope(&s.carol, "other").await;
    assert!(matches!(
        memories::get(&s.state, &c, &s.carol, "fs-only").await,
        Err(DomainError::NotFound(..))
    ));
    assert!(
        memories::get(&s.state, &c, &s.carol, "team-rule")
            .await
            .is_ok()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn duplicate_invalid_and_secret_writes_are_rejected(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("dup", "x"))
        .await
        .unwrap();
    assert!(matches!(
        memories::write(&s.state, &a, &s.alice, input("dup", "y")).await,
        Err(DomainError::NameExists)
    ));
    assert!(matches!(
        memories::write(&s.state, &a, &s.alice, input("bad name", "y")).await,
        Err(DomainError::Invalid(_))
    ));
    let err = memories::write(
        &s.state,
        &a,
        &s.alice,
        input(
            "leaky",
            "line one\nghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789",
        ),
    )
    .await
    .unwrap_err();
    assert_eq!(
        err.to_string(),
        "looks like a GitHub token on line 2 of body: redact and retry"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_project_memory_may_supersede_the_authors_own_private_one(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    let mut draft = input("draft-note", "private draft");
    draft.visibility = Visibility::Private;
    memories::write(&s.state, &a, &s.alice, draft)
        .await
        .unwrap();
    let mut shared = input("shared-note", "final text");
    shared.supersedes = Some("draft-note".into());
    memories::write(&s.state, &a, &s.alice, shared)
        .await
        .unwrap();
    let old = memories::get(&s.state, &a, &s.alice, "draft-note")
        .await
        .unwrap();
    assert_eq!(old.superseded_by.as_deref(), Some("shared-note"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn get_succeeds_when_only_the_access_log_insert_fails(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("m", "body"))
        .await
        .unwrap();
    sqlx::query("alter table harness.access_log rename to access_log_gone")
        .execute(&s.state.db)
        .await
        .unwrap();
    let v = memories::get(&s.state, &a, &s.alice, "m").await.unwrap();
    assert_eq!(v.body, "body");
}

#[sqlx::test(migrations = "../../migrations")]
async fn links_and_backlinks_resolve(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(
        &s.state,
        &a,
        &s.alice,
        input("a-mem", "see [[b-mem]] and [[missing-mem]]"),
    )
    .await
    .unwrap();
    memories::write(&s.state, &a, &s.alice, input("b-mem", "standalone"))
        .await
        .unwrap();
    let va = memories::get(&s.state, &a, &s.alice, "a-mem")
        .await
        .unwrap();
    assert_eq!(
        va.links,
        vec![
            LinkRef {
                name: "b-mem".into(),
                description: Some("about b-mem".into())
            },
            LinkRef {
                name: "missing-mem".into(),
                description: None
            },
        ]
    );
    let vb = memories::get(&s.state, &a, &s.alice, "b-mem")
        .await
        .unwrap();
    assert_eq!(
        vb.backlinks,
        vec![LinkRef {
            name: "a-mem".into(),
            description: Some("about a-mem".into())
        }]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn writes_store_embeddings_and_log_access(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("embedded", "text"))
        .await
        .unwrap();
    memories::get(&s.state, &a, &s.alice, "embedded")
        .await
        .unwrap();
    let (has_vec, model): (bool, Option<String>) = sqlx::query_as(
        "select embedding is not null, embedding_model from harness.memories where name = 'embedded'",
    )
    .fetch_one(&s.state.db)
    .await
    .unwrap();
    assert!(has_vec);
    assert_eq!(model.as_deref(), Some("fake-bow-1024"));
    let kinds: Vec<String> = sqlx::query_scalar("select kind from harness.access_log order by id")
        .fetch_all(&s.state.db)
        .await
        .unwrap();
    assert_eq!(kinds, ["write", "get"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn project_memory_wins_over_same_named_private_one(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    let mut p = input("shared-name", "alice private");
    p.visibility = Visibility::Private;
    memories::write(&s.state, &a, &s.alice, p).await.unwrap();
    let b = s.scope(&s.bob, "fight-stack").await;
    memories::write(&s.state, &b, &s.bob, input("shared-name", "bob project"))
        .await
        .unwrap();
    let v = memories::get(&s.state, &a, &s.alice, "shared-name")
        .await
        .unwrap();
    assert_eq!(v.body, "bob project");
    assert_eq!(
        v.note.as_deref(),
        Some("you also have a private memory named shared-name")
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn nul_bytes_and_secret_shaped_names_are_rejected_on_write_and_update(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    fn invalid<T>(r: Result<T, DomainError>) -> String {
        match r {
            Err(DomainError::Invalid(m)) => m,
            other => panic!("expected Invalid, got {:?}", other.err()),
        }
    }
    assert_eq!(
        invalid(memories::write(&s.state, &a, &s.alice, input("m", "a\u{0}b")).await),
        "body contains a control or invisible character (U+0000): remove it"
    );
    let mut w = input("m", "b");
    w.description = "a\u{0}b".into();
    assert_eq!(
        invalid(memories::write(&s.state, &a, &s.alice, w).await),
        "description contains a control or invisible character (U+0000): remove it"
    );
    let key_name = format!("hk_{}", "b".repeat(64));
    assert_eq!(
        invalid(memories::write(&s.state, &a, &s.alice, input(&key_name, "b")).await),
        "looks like a harness API key on line 1 of name: redact and retry"
    );
    memories::write(&s.state, &a, &s.alice, input("m", "b"))
        .await
        .unwrap();
    let update = |description: Option<&str>, body: Option<&str>| memories::UpdateInput {
        name: "m".into(),
        base_revision: 1,
        description: description.map(Into::into),
        body: body.map(Into::into),
        memory_type: None,
        pinned: None,
    };
    assert_eq!(
        invalid(memories::update(&s.state, &a, &s.alice, update(None, Some("a\u{0}b"))).await),
        "body contains a control or invisible character (U+0000): remove it"
    );
    assert_eq!(
        invalid(memories::update(&s.state, &a, &s.alice, update(Some("a\u{0}b"), None)).await),
        "description contains a control or invisible character (U+0000): remove it"
    );
}

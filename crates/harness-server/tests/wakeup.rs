mod common;
use harness_core::{
    types::{MemoryType, Visibility},
    wakeup::WAKEUP_BUDGET,
};
use harness_server::domain::{
    memories::{self, UpdateInput, WriteInput},
    wakeup::wakeup_text,
};
use sqlx::PgPool;

fn input(name: &str, t: MemoryType) -> WriteInput {
    WriteInput {
        name: name.into(),
        description: format!("about {name}"),
        memory_type: t,
        body: "b".into(),
        visibility: Visibility::Project,
        supersedes: None,
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn wakeup_shows_header_pins_and_ranked_but_hides_the_rest(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(
        &s.state,
        &a,
        &s.alice,
        input("pinned-fact", MemoryType::Project),
    )
    .await
    .unwrap();
    memories::update(
        &s.state,
        &a,
        &s.alice,
        UpdateInput {
            name: "pinned-fact".into(),
            base_revision: 1,
            description: None,
            body: None,
            memory_type: None,
            pinned: Some(true),
        },
    )
    .await
    .unwrap();
    memories::write(
        &s.state,
        &a,
        &s.alice,
        input("a-correction", MemoryType::Feedback),
    )
    .await
    .unwrap();
    memories::write(
        &s.state,
        &a,
        &s.alice,
        input("archived-one", MemoryType::Project),
    )
    .await
    .unwrap();
    memories::archive(&s.state, &a, &s.alice, "archived-one", "x")
        .await
        .unwrap();
    let mut old = input("orders-v1", MemoryType::Project);
    old.description = "old superseded fact".into();
    memories::write(&s.state, &a, &s.alice, old).await.unwrap();
    let mut newer = input("orders-v2", MemoryType::Project);
    newer.supersedes = Some("orders-v1".into());
    memories::write(&s.state, &a, &s.alice, newer)
        .await
        .unwrap();
    let team = s.scope(&s.alice, "_team").await;
    memories::write(
        &s.state,
        &team,
        &s.alice,
        input("team-wide", MemoryType::Feedback),
    )
    .await
    .unwrap();

    let b = s.scope(&s.bob, "fight-stack").await;
    let text = wakeup_text(&s.state, &b, &s.bob).await.unwrap();
    assert!(text.contains("project `fight-stack`"));
    assert!(text.contains("Pass `project: \"fight-stack\"`"));
    assert!(text.contains("## Pinned\n- pinned-fact — about pinned-fact"));
    assert!(text.contains("- a-correction — about a-correction"));
    assert!(text.contains("- team-wide"), "team memories are included");
    assert!(text.contains("- orders-v2"));
    assert!(!text.contains("archived-one"));
    assert!(!text.contains("orders-v1"), "superseded rows are hidden");
}

#[sqlx::test(migrations = "../../migrations")]
async fn wakeup_respects_budget_and_prefers_recent(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    for i in 0..120 {
        memories::write(
            &s.state,
            &a,
            &s.alice,
            input(&format!("note-{i:03}"), MemoryType::Project),
        )
        .await
        .unwrap();
    }
    sqlx::query(
        "update harness.memories set updated_at = now() - interval '30 days' where name = 'note-000'",
    )
    .execute(&s.state.db)
    .await
    .unwrap();
    let text = wakeup_text(&s.state, &a, &s.alice).await.unwrap();
    assert!(text.chars().count() <= WAKEUP_BUDGET);
    assert!(text.contains("more memories — use memory_search"));
    assert!(
        !text.contains("note-000"),
        "a 30-day-old note loses to recent ones when space runs out"
    );
    let shown = text.lines().filter(|l| l.starts_with("- note-")).count();
    assert!(shown > 0 && shown < 120);
    let logged: i32 = sqlx::query_scalar(
        "select cardinality(memory_ids) from harness.access_log where kind = 'wakeup'",
    )
    .fetch_one(&s.state.db)
    .await
    .unwrap();
    assert_eq!(
        logged as usize, shown,
        "the log records only what was shown"
    );
}

fn with_body(name: &str, body: &str) -> WriteInput {
    let mut i = input(name, MemoryType::Project);
    i.body = body.into();
    i
}

fn at(text: &str, name: &str) -> usize {
    text.find(&format!("- {name} ")).unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn in_links_from_live_memories_raise_rank(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    for (n, b) in [
        ("popular", "b"),
        ("plain", "b"),
        ("linker", "see [[popular]]"),
        ("gone-linker", "see [[plain]] and [[plain]]"),
    ] {
        memories::write(&s.state, &a, &s.alice, with_body(n, b))
            .await
            .unwrap();
    }
    memories::archive(&s.state, &a, &s.alice, "gone-linker", "x")
        .await
        .unwrap();
    let text = wakeup_text(&s.state, &a, &s.alice).await.unwrap();
    assert!(
        at(&text, "popular") < at(&text, "plain"),
        "one live in-link beats recency; an archived linker counts for nothing"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn another_users_private_links_do_not_count(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    let b = s.scope(&s.bob, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, with_body("boosted", "b"))
        .await
        .unwrap();
    memories::write(&s.state, &a, &s.alice, with_body("plain", "b"))
        .await
        .unwrap();
    let mut private = with_body("bob-notes", "see [[boosted]]");
    private.visibility = Visibility::Private;
    memories::write(&s.state, &b, &s.bob, private)
        .await
        .unwrap();
    let alice_sees = wakeup_text(&s.state, &a, &s.alice).await.unwrap();
    assert!(
        !alice_sees.contains("bob-notes"),
        "private memory is never shown"
    );
    assert!(at(&alice_sees, "plain") < at(&alice_sees, "boosted"));
    let bob_sees = wakeup_text(&s.state, &b, &s.bob).await.unwrap();
    assert!(at(&bob_sees, "boosted") < at(&bob_sees, "plain"));
}

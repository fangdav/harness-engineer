mod common;
use harness_core::types::{MemoryType, Visibility};
use harness_server::{
    adapters::embed::Embedder,
    domain::{
        DomainError,
        memories::{self, WriteInput},
        search::{self, SearchParams},
    },
};
use sqlx::PgPool;

fn input(name: &str, t: MemoryType, body: &str) -> WriteInput {
    WriteInput {
        name: name.into(),
        description: format!("about {name}"),
        memory_type: t,
        body: body.into(),
        visibility: Visibility::Project,
        supersedes: None,
    }
}

fn q(query: &str) -> SearchParams {
    SearchParams {
        query: query.into(),
        memory_type: None,
        limit: None,
    }
}

fn names(out: &search::SearchOutput) -> Vec<&str> {
    out.results.iter().map(|h| h.name.as_str()).collect()
}

async fn fixture(s: &common::Seed) -> harness_server::domain::Scope {
    let a = s.scope(&s.alice, "fight-stack").await;
    for (n, t, b) in [
        (
            "armed-but-no-orders",
            MemoryType::Feedback,
            "armed but no orders means relaunch the engine",
        ),
        (
            "kalshi-rsa-signing",
            MemoryType::Reference,
            "kalshi requests are signed with rsa pss",
        ),
        (
            "join-keys",
            MemoryType::Project,
            "join signal_intents on idempotency_key, see [[kalshi-rsa-signing]]",
        ),
    ] {
        memories::write(&s.state, &a, &s.alice, input(n, t, b))
            .await
            .unwrap();
    }
    a
}

#[sqlx::test(migrations = "../../migrations")]
async fn keyword_and_meaning_both_find_results(db: PgPool) {
    let s = common::seed(db).await;
    let a = fixture(&s).await;
    let out = search::search(&s.state, &a, &s.alice, q("relaunch"))
        .await
        .unwrap();
    assert_eq!(names(&out)[0], "armed-but-no-orders");
    // "firing" matches nothing by keyword; the shared word "orders" is found by the vector path.
    let out = search::search(&s.state, &a, &s.alice, q("orders firing"))
        .await
        .unwrap();
    let got = names(&out);
    assert_eq!(got[0], "armed-but-no-orders");
    let unrelated = got.iter().position(|n| *n == "kalshi-rsa-signing");
    assert!(unrelated.is_none_or(|p| p > 0), "unrelated ranks below");
    assert!(out.note.is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn disabled_embedder_falls_back_to_keyword(db: PgPool) {
    let mut s = common::seed(db).await;
    let a = fixture(&s).await;
    s.state.embedder = Embedder::Disabled;
    let out = search::search(&s.state, &a, &s.alice, q("relaunch"))
        .await
        .unwrap();
    assert_eq!(names(&out), ["armed-but-no-orders"]);
    assert_eq!(
        out.note.as_deref(),
        Some("keyword-only: embeddings unavailable")
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn hidden_memories_never_appear(db: PgPool) {
    let s = common::seed(db).await;
    let a = fixture(&s).await;
    memories::archive(&s.state, &a, &s.alice, "kalshi-rsa-signing", "gone")
        .await
        .unwrap();
    let mut private = input(
        "alice-secret-plan",
        MemoryType::Project,
        "relaunch privately",
    );
    private.visibility = Visibility::Private;
    memories::write(&s.state, &a, &s.alice, private)
        .await
        .unwrap();
    let mut newer = input(
        "orders-v2",
        MemoryType::Feedback,
        "relaunch is no longer needed",
    );
    newer.supersedes = Some("armed-but-no-orders".into());
    memories::write(&s.state, &a, &s.alice, newer)
        .await
        .unwrap();
    let b = s.scope(&s.bob, "fight-stack").await;
    let out = search::search(&s.state, &b, &s.bob, q("relaunch rsa"))
        .await
        .unwrap();
    let got = names(&out);
    assert!(!got.contains(&"kalshi-rsa-signing"), "archived");
    assert!(
        !got.contains(&"alice-secret-plan"),
        "someone else's private"
    );
    assert!(!got.contains(&"armed-but-no-orders"), "superseded");
    assert!(got.contains(&"orders-v2"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn type_filter_limit_and_related(db: PgPool) {
    let s = common::seed(db).await;
    let a = fixture(&s).await;
    let mut p = q("idempotency_key");
    p.memory_type = Some(MemoryType::Project);
    let out = search::search(&s.state, &a, &s.alice, p).await.unwrap();
    assert_eq!(names(&out), ["join-keys"]);
    assert!(
        out.related.iter().any(|r| r.name == "kalshi-rsa-signing"),
        "one-hop neighbour of the top hit"
    );
    for i in 0..30 {
        memories::write(
            &s.state,
            &a,
            &s.alice,
            input(
                &format!("bulk-{i}"),
                MemoryType::Project,
                "bulk relaunch note",
            ),
        )
        .await
        .unwrap();
    }
    let mut many = q("relaunch");
    many.limit = Some(100);
    assert_eq!(
        search::search(&s.state, &a, &s.alice, many)
            .await
            .unwrap()
            .results
            .len(),
        25
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn odd_queries_do_not_error(db: PgPool) {
    let s = common::seed(db).await;
    let a = fixture(&s).await;
    for empty in ["", "   "] {
        assert!(matches!(
            search::search(&s.state, &a, &s.alice, q(empty)).await,
            Err(DomainError::EmptyQuery)
        ));
    }
    assert!(matches!(
        search::search(&s.state, &a, &s.alice, q("a\u{0}b")).await,
        Err(DomainError::Invalid(m)) if m == "query contains a NUL byte"
    ));
    for odd in [
        "\"armed but\"",
        "-relaunch",
        "rsa OR kalshi",
        "'; drop table harness.memories; --",
        "the a an",
        "héllo wörld 日本語 🚀",
        "\"unbalanced quote",
        &"relaunch ".repeat(5_000),
    ] {
        search::search(&s.state, &a, &s.alice, q(odd))
            .await
            .unwrap_or_else(|e| panic!("{odd}: {e}"));
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn scope_decides_what_search_returns(db: PgPool) {
    let s = common::seed(db).await;
    let a = fixture(&s).await;
    let c = s.scope(&s.carol, "other").await;
    memories::write(
        &s.state,
        &c,
        &s.carol,
        input("carol-relaunch", MemoryType::Project, "relaunch in other"),
    )
    .await
    .unwrap();
    let mut private = input("alice-private", MemoryType::Project, "relaunch privately");
    private.visibility = Visibility::Private;
    memories::write(&s.state, &a, &s.alice, private)
        .await
        .unwrap();
    let team = s.scope(&s.alice, "_team").await;
    memories::write(
        &s.state,
        &team,
        &s.alice,
        input(
            "team-relaunch",
            MemoryType::Project,
            "relaunch for everyone",
        ),
    )
    .await
    .unwrap();

    let alice_got = search::search(&s.state, &a, &s.alice, q("relaunch"))
        .await
        .unwrap();
    assert!(
        !names(&alice_got).contains(&"carol-relaunch"),
        "other project"
    );
    assert!(names(&alice_got).contains(&"alice-private"), "own private");
    assert!(names(&alice_got).contains(&"team-relaunch"), "_team member");
    let b = s.scope(&s.bob, "fight-stack").await;
    let bob_got = search::search(&s.state, &b, &s.bob, q("relaunch"))
        .await
        .unwrap();
    assert!(!names(&bob_got).contains(&"alice-private"));
    assert!(names(&bob_got).contains(&"team-relaunch"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn vectors_from_another_model_are_ignored(db: PgPool) {
    let s = common::seed(db).await;
    let a = fixture(&s).await;
    sqlx::query("update harness.memories set embedding_model = 'old-model'")
        .execute(&s.state.db)
        .await
        .unwrap();
    let out = search::search(&s.state, &a, &s.alice, q("orders firing"))
        .await
        .unwrap();
    assert!(
        out.results.is_empty(),
        "no keyword hit and no same-model vector"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn searches_are_logged_with_query_and_results(db: PgPool) {
    let s = common::seed(db).await;
    let a = fixture(&s).await;
    search::search(&s.state, &a, &s.alice, q("relaunch"))
        .await
        .unwrap();
    let (query, n): (Option<String>, i32) = sqlx::query_as(
        "select query, cardinality(memory_ids) from harness.access_log where kind = 'search'",
    )
    .fetch_one(&s.state.db)
    .await
    .unwrap();
    assert_eq!(query.as_deref(), Some("relaunch"));
    assert!(n >= 1);
}

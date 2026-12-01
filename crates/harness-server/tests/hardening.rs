mod common;
use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
    middleware::from_fn_with_state,
    routing::get,
};
use harness_core::types::{MemoryType, Visibility};
use harness_server::{
    auth::auth_middleware,
    domain::{
        DomainError,
        memories::{self, ImportItem, ImportOutcome, UpdateInput, WriteInput},
        search::{self, SearchParams},
        wakeup::wakeup_text,
    },
};
use sqlx::PgPool;
use tower::ServiceExt;

const HELD: &str =
    "name is held by an archived memory: pick another name, or ask an admin to restore it";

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

fn q(query: &str) -> SearchParams {
    SearchParams {
        query: query.into(),
        memory_type: None,
        limit: None,
    }
}

fn message<T>(r: Result<T, DomainError>) -> String {
    match r {
        Err(e) => e.to_string(),
        Ok(_) => panic!("expected an error"),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_name_held_by_an_archived_memory_is_named_as_such(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("old-fact", "b"))
        .await
        .unwrap();
    memories::archive(&s.state, &a, &s.alice, "old-fact", "wrong")
        .await
        .unwrap();

    let b = s.scope(&s.bob, "fight-stack").await;
    assert_eq!(
        message(memories::write(&s.state, &b, &s.bob, input("old-fact", "new")).await),
        HELD
    );
    let update = UpdateInput {
        name: "old-fact".into(),
        base_revision: 1,
        description: None,
        body: Some("new".into()),
        memory_type: None,
        pinned: None,
    };
    assert_eq!(
        message(memories::update(&s.state, &b, &s.bob, update).await),
        "archived: restore via admin"
    );
    assert_eq!(
        message(memories::archive(&s.state, &b, &s.bob, "old-fact", "again").await),
        "archived: restore via admin"
    );

    let item = ImportItem {
        name: "old-fact".into(),
        description: "d".into(),
        memory_type: "project".into(),
        body: "b".into(),
        created_at: None,
    };
    match memories::import_one(&s.state, &b, &s.bob, &item).await {
        ImportOutcome::Rejected(reason) => assert_eq!(reason, HELD),
        ImportOutcome::Skipped => panic!("reported as skipped"),
        ImportOutcome::Imported => panic!("imported over an archived name"),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn control_and_bidi_characters_are_rejected_in_every_text_field(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    assert_eq!(
        message(memories::write(&s.state, &a, &s.alice, input("m", "red \u{1b}[31m")).await),
        "body contains a control or invisible character (U+001B): remove it"
    );
    let mut w = input("m", "b");
    w.description = "safe \u{202e}txt.exe".into();
    assert_eq!(
        message(memories::write(&s.state, &a, &s.alice, w).await),
        "description contains a control or invisible character (U+202E): remove it"
    );
    assert_eq!(
        message(memories::write(&s.state, &a, &s.alice, input("m", "a\u{2066}b")).await),
        "body contains a control or invisible character (U+2066): remove it"
    );
    assert_eq!(
        message(memories::write(&s.state, &a, &s.alice, input("m", "a\rb")).await),
        "body contains a control or invisible character (U+000D): remove it"
    );

    memories::write(&s.state, &a, &s.alice, input("m", "line one\n\tline two"))
        .await
        .unwrap();
    let update = UpdateInput {
        name: "m".into(),
        base_revision: 1,
        description: Some("c1 \u{9b}".into()),
        body: None,
        memory_type: None,
        pinned: None,
    };
    assert_eq!(
        message(memories::update(&s.state, &a, &s.alice, update).await),
        "description contains a control or invisible character (U+009B): remove it"
    );
    assert_eq!(
        message(memories::archive(&s.state, &a, &s.alice, "m", "bell \u{7}").await),
        "reason contains a control or invisible character (U+0007): remove it"
    );
    let v = memories::get(&s.state, &a, &s.alice, "m").await.unwrap();
    assert_eq!(v.body, "line one\n\tline two");
}

#[sqlx::test(migrations = "../../migrations")]
async fn wakeup_strips_control_characters_already_stored(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("legacy", "b"))
        .await
        .unwrap();
    sqlx::query("update harness.memories set description = $1 where name = 'legacy'")
        .bind("before \u{1b}[2J\u{202e}after")
        .execute(&s.state.db)
        .await
        .unwrap();
    let text = wakeup_text(&s.state, &a, &s.alice).await.unwrap();
    assert!(text.contains("- legacy — before [2Jafter\n"), "{text:?}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_long_or_secret_query_is_rejected_and_never_logged(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    search::search(&s.state, &a, &s.alice, q(&"x".repeat(1_000)))
        .await
        .unwrap();
    assert_eq!(
        message(search::search(&s.state, &a, &s.alice, q(&"x".repeat(1_001))).await),
        "query is too long: shorten it to 1,000 characters or fewer"
    );
    assert_eq!(
        message(search::search(&s.state, &a, &s.alice, q("why AKIAABCDEFGHIJKLMNOP fails")).await),
        "looks like a AWS access key id on line 1 of query: redact and retry"
    );
    let logged: Vec<i32> = sqlx::query_scalar(
        "select length(query) from harness.access_log where kind = 'search' order by id",
    )
    .fetch_all(&s.state.db)
    .await
    .unwrap();
    assert_eq!(logged, [1_000]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn search_and_wakeup_succeed_when_only_the_access_log_insert_fails(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("relaunch-rule", "relaunch"))
        .await
        .unwrap();
    sqlx::query("alter table harness.access_log rename to access_log_gone")
        .execute(&s.state.db)
        .await
        .unwrap();
    let out = search::search(&s.state, &a, &s.alice, q("relaunch"))
        .await
        .unwrap();
    assert_eq!(out.results[0].name, "relaunch-rule");
    let text = wakeup_text(&s.state, &a, &s.alice).await.unwrap();
    assert!(text.contains("- relaunch-rule — about relaunch-rule\n"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_token_that_is_not_key_shaped_never_reaches_the_database(db: PgPool) {
    let s = common::seed(db).await;
    let app: Router = Router::new()
        .route("/ping", get(|| async { "pong" }))
        .layer(from_fn_with_state(s.state.clone(), auth_middleware));
    s.state.db.close().await;
    for token in [
        "hk_nope".to_string(),
        format!("hk_{}", "g".repeat(64)),
        format!("xx_{}", "a".repeat(64)),
        format!("hk_{}", "a".repeat(65)),
    ] {
        let req = Request::get("/ping")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{token}");
        let body = axum::body::to_bytes(res.into_body(), 1 << 16)
            .await
            .unwrap();
        assert_eq!(&body[..], b"unknown key");
    }
}

mod common;
use axum::{
    Extension, Router,
    body::Body,
    http::{Request, StatusCode},
    middleware::from_fn_with_state,
    routing::get,
};
use harness_server::{
    admin,
    auth::{auth_middleware, generate_key, hash_key},
    domain::Actor,
};
use sqlx::PgPool;
use tower::ServiceExt;

#[test]
fn keys_are_hk_plus_64_hex_and_hash_deterministically() {
    let k = generate_key();
    assert!(k.starts_with("hk_") && k.len() == 67 && k[3..].chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(k, generate_key());
    assert_eq!(hash_key(&k), hash_key(&k));
    assert_eq!(hash_key(&k).len(), 32);
}

fn app(state: harness_server::state::AppState) -> Router {
    Router::new()
        .route(
            "/whoami",
            get(|Extension(a): Extension<Actor>| async move { format!("{} {}", a.handle, a.source) }),
        )
        .layer(from_fn_with_state(state, auth_middleware))
}

async fn call(app: &Router, key: Option<&str>, source: Option<&str>) -> (StatusCode, String) {
    let mut req = Request::get("/whoami");
    if let Some(k) = key {
        req = req.header("authorization", format!("Bearer {k}"));
    }
    if let Some(s) = source {
        req = req.header("x-harness-source", s);
    }
    let res = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let body = axum::body::to_bytes(res.into_body(), 1 << 16)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&body).into_owned())
}

#[sqlx::test(migrations = "../../migrations")]
async fn middleware_accepts_valid_keys_and_rejects_the_rest(db: PgPool) {
    let s = common::seed(db).await;
    let (key_id, key) = admin::add_key(&s.state.db, "alice", Some("laptop"))
        .await
        .unwrap();
    let app = app(s.state.clone());
    assert_eq!(
        call(&app, None, None).await,
        (StatusCode::UNAUTHORIZED, "missing bearer token".into())
    );
    assert_eq!(
        call(&app, Some("hk_nope"), None).await,
        (StatusCode::UNAUTHORIZED, "unknown key".into())
    );
    assert_eq!(
        call(&app, Some(&key), None).await,
        (StatusCode::OK, "alice agent".into())
    );
    assert_eq!(
        call(&app, Some(&key), Some("engine")).await,
        (StatusCode::OK, "alice engine".into())
    );
    assert_eq!(
        call(&app, Some(&key), Some("anything-else")).await,
        (StatusCode::OK, "alice agent".into()),
        "only `engine` is recognised; everything else is an agent"
    );
    admin::revoke_key(&s.state.db, key_id).await.unwrap();
    assert_eq!(
        call(&app, Some(&key), None).await,
        (StatusCode::UNAUTHORIZED, "key revoked".into())
    );
}

async fn call_with_header(app: &Router, authorization: &str) -> (StatusCode, String) {
    let req = Request::get("/whoami").header("authorization", authorization);
    let res = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let body = axum::body::to_bytes(res.into_body(), 1 << 16)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&body).into_owned())
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_bearer_scheme_is_case_insensitive_and_other_schemes_are_refused(db: PgPool) {
    let s = common::seed(db).await;
    let (_, key) = admin::add_key(&s.state.db, "alice", None).await.unwrap();
    let app = app(s.state.clone());
    for scheme in ["bearer", "BEARER", "Bearer"] {
        assert_eq!(
            call_with_header(&app, &format!("{scheme} {key}")).await,
            (StatusCode::OK, "alice agent".into())
        );
    }
    for header in [
        format!("Basic {key}"),
        "Bearer".into(),
        "Bearer ".into(),
        key,
    ] {
        assert_eq!(
            call_with_header(&app, &header).await,
            (StatusCode::UNAUTHORIZED, "missing bearer token".into()),
            "{header}"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn last_used_is_not_rewritten_within_a_minute(db: PgPool) {
    let s = common::seed(db).await;
    let (_, key) = admin::add_key(&s.state.db, "alice", None).await.unwrap();
    let app = app(s.state.clone());
    let last_used = || async {
        sqlx::query_scalar::<_, Option<chrono::DateTime<chrono::Utc>>>(
            "select last_used_at from harness.api_keys",
        )
        .fetch_one(&s.state.db)
        .await
        .unwrap()
    };
    call(&app, Some(&key), None).await;
    let first = last_used().await;
    assert!(first.is_some());
    call(&app, Some(&key), None).await;
    assert_eq!(last_used().await, first);
    sqlx::query("update harness.api_keys set last_used_at = now() - interval '2 minutes'")
        .execute(&s.state.db)
        .await
        .unwrap();
    call(&app, Some(&key), None).await;
    assert!(last_used().await > Some(chrono::Utc::now() - chrono::Duration::minutes(1)));
}

#[sqlx::test(migrations = "../../migrations")]
async fn remove_member_names_what_is_missing_and_removes_the_membership(db: PgPool) {
    let s = common::seed(db).await;
    admin::remove_member(&s.state.db, "fight-stack", "bob")
        .await
        .unwrap();
    let again = admin::remove_member(&s.state.db, "fight-stack", "bob")
        .await
        .unwrap_err();
    assert_eq!(
        again.to_string(),
        "bob is not a member of fight-stack (or no such project or user)"
    );
    for (slug, handle) in [("no-such-project", "alice"), ("fight-stack", "nobody")] {
        assert!(
            admin::remove_member(&s.state.db, slug, handle)
                .await
                .is_err()
        );
    }
    assert!(
        harness_server::domain::scope_for(&s.state.db, &s.bob, "fight-stack")
            .await
            .is_err()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn add_key_prints_only_the_key_on_stdout(db: PgPool) {
    let s = common::seed(db).await;
    let out = admin::run(
        &s.state.db,
        admin::AdminCmd::AddKey {
            handle: "alice".into(),
            label: None,
        },
    )
    .await
    .unwrap();
    let key = out.strip_suffix('\n').unwrap();
    assert!(!key.contains('\n'));
    assert!(
        key.len() == 67
            && key.starts_with("hk_")
            && key[3..].chars().all(|c| c.is_ascii_hexdigit())
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn admin_commands_say_what_they_did(db: PgPool) {
    let s = common::seed(db).await;
    let member = |slug: &str, handle: &str| (slug.to_string(), handle.to_string());
    let (slug, handle) = member("fight-stack", "alice");
    let removed = admin::run(&s.state.db, admin::AdminCmd::RemoveMember { slug, handle }).await;
    assert_eq!(removed.unwrap(), "alice removed from fight-stack\n");
    let (slug, handle) = member("fight-stack", "alice");
    let added = admin::run(
        &s.state.db,
        admin::AdminCmd::AddMember {
            slug,
            handle,
            admin: false,
        },
    )
    .await;
    assert_eq!(added.unwrap(), "alice added to fight-stack\n");
    let migrated = admin::run(&s.state.db, admin::AdminCmd::Migrate).await;
    assert_eq!(migrated.unwrap(), "migrations applied\n");
    let (key_id, _) = admin::add_key(&s.state.db, "alice", None).await.unwrap();
    let revoked = admin::run(&s.state.db, admin::AdminCmd::RevokeKey { key_id }).await;
    assert_eq!(revoked.unwrap(), format!("key {key_id} revoked\n"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_the_hash_is_stored_and_last_used_is_recorded(db: PgPool) {
    let s = common::seed(db).await;
    let (_, key) = admin::add_key(&s.state.db, "bob", None).await.unwrap();
    let stored: Vec<u8> = sqlx::query_scalar("select key_hash from harness.api_keys")
        .fetch_one(&s.state.db)
        .await
        .unwrap();
    assert_eq!(stored, hash_key(&key));
    let before: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("select last_used_at from harness.api_keys")
            .fetch_one(&s.state.db)
            .await
            .unwrap();
    assert!(before.is_none());
    call(&app(s.state.clone()), Some(&key), None).await;
    let used: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("select last_used_at from harness.api_keys")
            .fetch_one(&s.state.db)
            .await
            .unwrap();
    assert!(used.is_some());
}

#[sqlx::test(migrations = "../../migrations")]
async fn add_key_for_an_unknown_user_and_revoking_twice_say_what_is_wrong(db: PgPool) {
    let s = common::seed(db).await;
    let err = admin::add_key(&s.state.db, "nobody", None)
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "no such user nobody");
    let (id, _) = admin::add_key(&s.state.db, "alice", None).await.unwrap();
    admin::revoke_key(&s.state.db, id).await.unwrap();
    let err = admin::revoke_key(&s.state.db, id).await.unwrap_err();
    assert_eq!(err.to_string(), format!("no active key {id}"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn admin_restore_and_list(db: PgPool) {
    use harness_core::types::{MemoryType, Visibility};
    use harness_server::domain::memories::{self, WriteInput};
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(
        &s.state,
        &a,
        &s.alice,
        WriteInput {
            name: "m".into(),
            description: "d".into(),
            memory_type: MemoryType::Project,
            body: "b".into(),
            visibility: Visibility::Project,
            supersedes: None,
        },
    )
    .await
    .unwrap();
    memories::archive(&s.state, &a, &s.alice, "m", "oops")
        .await
        .unwrap();
    let restored = admin::run(
        &s.state.db,
        admin::AdminCmd::Restore {
            slug: "fight-stack".into(),
            name: "m".into(),
        },
    )
    .await;
    assert_eq!(restored.unwrap(), "m restored in fight-stack\n");
    assert!(memories::get(&s.state, &a, &s.alice, "m").await.is_ok());
    let err = admin::restore(&s.state.db, "fight-stack", "m")
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "no archived memory m in fight-stack");
    let (key_id, key) = admin::add_key(&s.state.db, "alice", Some("laptop"))
        .await
        .unwrap();
    let listing = admin::list(&s.state.db).await.unwrap();
    assert!(listing.contains("alice") && listing.contains("fight-stack"));
    assert!(listing.contains(&format!("{key_id} alice laptop")));
    assert!(!listing.contains("hk_") && !listing.contains(&key));
}

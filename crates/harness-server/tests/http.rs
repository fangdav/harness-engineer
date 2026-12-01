mod common;
use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use harness_server::{admin, http::router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 22)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes)
            .unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into())),
    )
}

fn get(path: &str, key: &str) -> Request<Body> {
    Request::get(path)
        .header("authorization", format!("Bearer {key}"))
        .body(Body::empty())
        .unwrap()
}

fn post_json(path: &str, key: &str, body: &Value) -> Request<Body> {
    Request::post(path)
        .header("authorization", format!("Bearer {key}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn setup(db: PgPool) -> (Router, String) {
    let s = common::seed(db).await;
    let (_, key) = admin::add_key(&s.state.db, "alice", None).await.unwrap();
    (router(s.state, vec!["localhost".into()]), key)
}

#[sqlx::test(migrations = "../../migrations")]
async fn healthz_is_public_and_v1_requires_auth(db: PgPool) {
    let (app, key) = setup(db).await;
    let (s, _) = send(&app, Request::get("/healthz").body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = send(&app, Request::get("/v1/me").body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, me) = send(&app, get("/v1/me", &key)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(me["handle"], "alice");
    assert_eq!(me["projects"], json!(["_team", "fight-stack"]));
}

#[sqlx::test(migrations = "../../migrations")]
async fn import_search_get_and_wakeup(db: PgPool) {
    let (app, key) = setup(db).await;
    let batch = json!({"project": "fight-stack", "memories": [
        {"name": "relaunch-rule", "description": "armed but no orders", "type": "feedback",
         "body": "relaunch the engine", "created_at": "2026-07-01T00:00:00Z"},
        {"name": "leaky", "description": "d", "type": "project", "body": "AKIAABCDEFGHIJKLMNOP"},
    ]});
    let (s, report) = send(&app, post_json("/v1/import", &key, &batch)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(report["imported"], json!(["relaunch-rule"]));
    assert!(
        report["rejected"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("AWS access key id")
    );
    let (_, again) = send(&app, post_json("/v1/import", &key, &batch)).await;
    assert_eq!(again["skipped"], json!(["relaunch-rule"]));

    let (s, found) = send(&app, get("/v1/search?project=fight-stack&q=relaunch", &key)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(found["results"][0]["name"], "relaunch-rule");

    let (s, m) = send(&app, get("/v1/memories/fight-stack/relaunch-rule", &key)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        (m["source"].as_str(), m["created_at"].as_str()),
        (Some("import"), Some("2026-07-01T00:00:00Z"))
    );

    let (s, w) = send(&app, get("/v1/wakeup?project=fight-stack", &key)).await;
    assert_eq!(s, StatusCode::OK);
    assert!(w["text"].as_str().unwrap().contains("relaunch-rule"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn errors_map_to_status_codes(db: PgPool) {
    let (app, key) = setup(db).await;
    assert_eq!(
        send(&app, get("/v1/memories/fight-stack/nope", &key))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&app, get("/v1/search?project=other&q=x", &key))
            .await
            .0,
        send(&app, get("/v1/search?project=no-such&q=x", &key))
            .await
            .0,
        "a project of others and a missing one answer alike"
    );
    assert_eq!(
        send(&app, get("/v1/search?project=other&q=x", &key))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&app, get("/v1/search?project=fight-stack&q=%20", &key))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let too_many = json!({"project": "fight-stack", "memories": (0..101).map(|i| json!({
        "name": format!("m{i}"), "description": "d", "type": "project", "body": "b"})).collect::<Vec<_>>()});
    assert_eq!(
        send(&app, post_json("/v1/import", &key, &too_many)).await.0,
        StatusCode::BAD_REQUEST
    );
    let huge =
        json!({"project": "fight-stack", "memories": [], "pad": "x".repeat(9 * 1024 * 1024)});
    assert_eq!(
        send(&app, post_json("/v1/import", &key, &huge)).await.0,
        StatusCode::PAYLOAD_TOO_LARGE
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn import_reports_bad_names_and_skips_team_collisions(db: PgPool) {
    let (app, key) = setup(db).await;
    let team = json!({"project": "_team", "memories": [
        {"name": "shared-fact", "description": "d", "type": "project", "body": "b"}]});
    let (_, first) = send(&app, post_json("/v1/import", &key, &team)).await;
    assert_eq!(first["imported"], json!(["shared-fact"]));
    let batch = json!({"project": "fight-stack", "memories": [
        {"name": "shared-fact", "description": "d", "type": "project", "body": "b"},
        {"name": "bad name!", "description": "d", "type": "project", "body": "b"},
        {"name": "fine", "description": "d", "type": "user", "body": "b"}]});
    let (s, report) = send(&app, post_json("/v1/import", &key, &batch)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(report["skipped"], json!(["shared-fact"]));
    assert_eq!(report["imported"], json!(["fine"]));
    assert_eq!(report["rejected"][0]["name"], "bad name!");
}

fn item(name: &str, memory_type: &str, created_at: Option<&str>) -> Value {
    json!({"name": name, "description": "d", "type": memory_type, "body": "b", "created_at": created_at})
}

#[sqlx::test(migrations = "../../migrations")]
async fn import_judges_each_item_on_its_own(db: PgPool) {
    let (app, key) = setup(db).await;
    let hk_name = format!("hk_{}", "a".repeat(64));
    let batch = json!({"project": "fight-stack", "memories": [
        item("ok-one", "project", None),
        item("bad-type", "note", None),
        item("bad-date", "project", Some("last tuesday")),
        item("future", "reference", Some("2999-01-01T00:00:00Z")),
        {"name": "nul-body", "description": "d", "type": "project", "body": "a\u{0}b"},
        {"name": "nul-description", "description": "a\u{0}b", "type": "project", "body": "b"},
        {"name": "secret-description", "description": "token = AKIAABCDEFGHIJKLMNOP", "type": "project", "body": "b"},
        item(&hk_name, "project", None),
        item("ok-two", "user", None)]});
    let (s, report) = send(&app, post_json("/v1/import", &key, &batch)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(report["imported"], json!(["ok-one", "future", "ok-two"]));
    let rejected: Vec<(&str, &str)> = report["rejected"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["name"].as_str().unwrap(), r["reason"].as_str().unwrap()))
        .collect();
    assert_eq!(
        rejected,
        [
            (
                "bad-type",
                "invalid type: use user, feedback, project or reference"
            ),
            (
                "bad-date",
                "invalid created_at: use an RFC 3339 timestamp such as 2026-07-01T00:00:00Z"
            ),
            (
                "nul-body",
                "body contains a control or invisible character (U+0000): remove it"
            ),
            (
                "nul-description",
                "description contains a control or invisible character (U+0000): remove it"
            ),
            (
                "secret-description",
                "looks like a AWS access key id on line 1 of description: redact and retry"
            ),
            (
                hk_name.as_str(),
                "looks like a harness API key on line 1 of name: redact and retry"
            ),
        ]
    );
    let (_, m) = send(&app, get("/v1/memories/fight-stack/future", &key)).await;
    let created = m["created_at"].as_str().unwrap();
    assert!(!created.starts_with("2999"), "{created}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_database_error_on_one_import_item_rejects_only_that_item(db: PgPool) {
    let (app, key) = setup(db.clone()).await;
    sqlx::query(
        "create function harness.boom() returns trigger language plpgsql as
         $$ begin if new.name = 'boom' then raise exception 'SECRET-ROW-VALUE'; end if; return new; end $$",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "create trigger boom before insert on harness.memories for each row execute function harness.boom()",
    )
    .execute(&db)
    .await
    .unwrap();
    let batch = json!({"project": "fight-stack", "memories": [
        item("before", "project", None), item("boom", "project", None), item("after", "project", None)]});
    let (s, report) = send(&app, post_json("/v1/import", &key, &batch)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(report["imported"], json!(["before", "after"]));
    assert_eq!(
        report["rejected"],
        json!([{"name": "boom", "reason": "internal error"}])
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_full_size_import_batch_is_accepted(db: PgPool) {
    let (app, key) = setup(db).await;
    let memories: Vec<Value> = (0..100)
        .map(|i| json!({"name": format!("bulk-{i}"), "description": "d", "type": "project", "body": "x".repeat(5000)}))
        .collect();
    let batch = json!({"project": "fight-stack", "memories": memories});
    assert!(batch.to_string().len() > 256 * 1024);
    let (s, report) = send(&app, post_json("/v1/import", &key, &batch)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(report["imported"].as_array().unwrap().len(), 100);
}

#[sqlx::test(migrations = "../../migrations")]
async fn search_and_wakeup_without_project_say_what_to_pass(db: PgPool) {
    let (app, key) = setup(db).await;
    for path in ["/v1/search?q=relaunch", "/v1/wakeup"] {
        let (s, body) = send(&app, get(path, &key)).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(
            body,
            json!({"error": "pass `project` from the session-start note (e.g. `fight-stack`)"})
        );
    }
}

#[test]
fn allowed_hosts_default_to_loopback_and_refuse_an_empty_list() {
    use harness_server::http::parse_allowed_hosts;
    assert_eq!(
        parse_allowed_hosts(None).unwrap(),
        ["localhost", "127.0.0.1", "::1"]
    );
    assert_eq!(
        parse_allowed_hosts(Some(" mem.example.com , localhost ,")).unwrap(),
        ["mem.example.com", "localhost"]
    );
    for raw in ["", " , ,", ","] {
        assert_eq!(
            parse_allowed_hosts(Some(raw)).unwrap_err().to_string(),
            "HARNESS_ALLOWED_HOSTS is set but lists no hosts; list the public hostname or unset it"
        );
    }
}

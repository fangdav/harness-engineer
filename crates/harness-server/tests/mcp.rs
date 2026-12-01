mod common;
use harness_server::{admin, http::router};
use http::{HeaderName, HeaderValue};
use rmcp::{
    ClientLifecycleMode, ClientServiceExt, RoleClient,
    model::{
        CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, Implementation,
        ProtocolVersion,
    },
    service::RunningService,
    transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::HashMap;

async fn serve(db: PgPool) -> (String, String) {
    let s = common::seed(db).await;
    let (_, key) = admin::add_key(&s.state.db, "alice", None).await.unwrap();
    let app = router(s.state, vec!["localhost".into(), "127.0.0.1".into()]);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, key)
}

fn args(v: Value) -> serde_json::Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn text(r: &CallToolResult) -> String {
    r.content[0].as_text().unwrap().text.clone()
}

async fn connect(
    url: String,
    key: &str,
    lifecycle: ClientLifecycleMode,
) -> RunningService<RoleClient, ClientConfig> {
    connect_with_headers(url, key, lifecycle, HashMap::new()).await
}

async fn connect_with_headers(
    url: String,
    key: &str,
    lifecycle: ClientLifecycleMode,
    headers: HashMap<HeaderName, HeaderValue>,
) -> RunningService<RoleClient, ClientConfig> {
    let transport = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(url)
            .auth_header(key)
            .custom_headers(headers),
    );
    ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("test", "0"),
    )
    .serve_with_lifecycle(transport, lifecycle)
    .await
    .unwrap()
}

async fn call(
    client: &RunningService<RoleClient, ClientConfig>,
    name: &'static str,
    a: Value,
) -> CallToolResult {
    client
        .call_tool(CallToolRequestParams::new(name).with_arguments(args(a)))
        .await
        .unwrap()
}

/// Both lifecycles: the stateless 2026-07-28 path and the legacy session path.
async fn exercise_every_tool(url: String, key: &str, lifecycle: ClientLifecycleMode) {
    let client = connect(url, key, lifecycle).await;

    let tools = client.list_tools(Default::default()).await.unwrap();
    let mut names: Vec<_> = tools.tools.iter().map(|t| t.name.to_string()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "memory_archive",
            "memory_get",
            "memory_search",
            "memory_update",
            "memory_write"
        ]
    );
    let description = |n: &str| {
        tools
            .tools
            .iter()
            .find(|t| t.name == n)
            .and_then(|t| t.description.as_deref().map(str::to_string))
            .unwrap()
    };
    assert!(
        description("memory_search")
            .starts_with("Search team memory before assuming how this repo works.")
    );
    assert!(description("memory_write").starts_with(
        "Search first; write durable, non-obvious facts future sessions need; one fact per memory."
    ));

    let w = call(
        &client,
        "memory_write",
        json!({"project": "fight-stack", "name": "relaunch-rule",
        "description": "armed but no orders", "type": "feedback", "body": "relaunch the engine"}),
    )
    .await;
    assert_ne!(w.is_error, Some(true), "{}", text(&w));
    assert_eq!(
        serde_json::from_str::<Value>(&text(&w)).unwrap(),
        json!({"name": "relaunch-rule", "revision": 1})
    );

    let s = call(
        &client,
        "memory_search",
        json!({"project": "fight-stack", "query": "relaunch"}),
    )
    .await;
    assert!(text(&s).contains("relaunch-rule"));

    let g = call(
        &client,
        "memory_get",
        json!({"project": "fight-stack", "name": "relaunch-rule"}),
    )
    .await;
    assert!(text(&g).contains("\"revision\": 1"));

    let u = call(
        &client,
        "memory_update",
        json!({"project": "fight-stack", "name": "relaunch-rule",
        "base_revision": 1, "body": "relaunch the engine, then check fills"}),
    )
    .await;
    assert_eq!(
        serde_json::from_str::<Value>(&text(&u)).unwrap(),
        json!({"revision": 2})
    );

    let stale = call(
        &client,
        "memory_update",
        json!({"project": "fight-stack", "name": "relaunch-rule", "base_revision": 1, "body": "x"}),
    )
    .await;
    assert_eq!(stale.is_error, Some(true));
    assert_eq!(
        text(&stale),
        "stale: current revision is 2; call memory_get, merge, retry"
    );

    let dup = call(
        &client,
        "memory_write",
        json!({"project": "fight-stack", "name": "relaunch-rule",
        "description": "d", "type": "feedback", "body": "b"}),
    )
    .await;
    assert_eq!(text(&dup), "name exists: use memory_update");

    let v2 = call(
        &client,
        "memory_write",
        json!({"project": "fight-stack", "name": "relaunch-rule-v2",
        "description": "d", "type": "feedback", "body": "b", "supersedes": "relaunch-rule"}),
    )
    .await;
    assert_ne!(v2.is_error, Some(true), "{}", text(&v2));
    let old = call(
        &client,
        "memory_get",
        json!({"project": "fight-stack", "name": "relaunch-rule"}),
    )
    .await;
    assert!(text(&old).contains("superseded by relaunch-rule-v2"));

    let a = call(
        &client,
        "memory_archive",
        json!({"project": "fight-stack", "name": "relaunch-rule-v2", "reason": "test"}),
    )
    .await;
    assert_eq!(
        serde_json::from_str::<Value>(&text(&a)).unwrap(),
        json!({"archived": true})
    );
    let gone = call(
        &client,
        "memory_get",
        json!({"project": "fight-stack", "name": "relaunch-rule-v2"}),
    )
    .await;
    assert_eq!(text(&gone), "archived: restore via admin");

    let missing = call(&client, "memory_search", json!({"query": "relaunch"})).await;
    assert_eq!(missing.is_error, Some(true));
    assert_eq!(
        text(&missing),
        "pass `project` from the session-start note (e.g. `fight-stack`)"
    );

    let denied = call(
        &client,
        "memory_search",
        json!({"project": "other", "query": "relaunch"}),
    )
    .await;
    assert_eq!(
        text(&denied),
        "no project named other that you are a member of: check the slug, or ask an admin to add you"
    );

    client.cancel().await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn tools_work_end_to_end_stateless(db: PgPool) {
    let (url, key) = serve(db).await;
    exercise_every_tool(
        url,
        &key,
        ClientLifecycleMode::Discover {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
        },
    )
    .await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn tools_work_end_to_end_with_legacy_sessions(db: PgPool) {
    let (url, key) = serve(db).await;
    exercise_every_tool(url, &key, ClientLifecycleMode::Initialize).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn unauthenticated_clients_are_refused(db: PgPool) {
    let (url, _) = serve(db).await;
    let transport = StreamableHttpClientTransport::from_uri(url);
    let result = ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("test", "0"),
    )
    .serve_with_lifecycle(
        transport,
        ClientLifecycleMode::Auto {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            legacy_version: Some(ProtocolVersion::V_2025_11_25),
        },
    )
    .await;
    assert!(result.is_err());
}

#[sqlx::test(migrations = "../../migrations")]
async fn foreign_hosts_and_oversized_bodies_are_refused(db: PgPool) {
    let (url, key) = serve(db).await;
    let http = reqwest::Client::new();
    let post = |body: String| {
        http.post(&url)
            .bearer_auth(&key)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(body)
    };
    let big = json!({"jsonrpc": "2.0", "id": 1, "method": "ping", "pad": "x".repeat(300 * 1024)});
    assert_eq!(post(big.to_string()).send().await.unwrap().status(), 413);
    let evil = post("{}".into()).header("host", "evil.example");
    assert_eq!(evil.send().await.unwrap().status(), 403);
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_engine_source_header_is_recorded_on_mcp_writes(db: PgPool) {
    let (url, key) = serve(db.clone()).await;
    let client = engine(&url, &key, Some("fight-stack")).await;
    let w = call(
        &client,
        "memory_write",
        json!({"project": "fight-stack", "name": "from-engine",
        "description": "d", "type": "project", "body": "b"}),
    )
    .await;
    assert_ne!(w.is_error, Some(true), "{}", text(&w));
    client.cancel().await.unwrap();
    let plain = connect(url, &key, ClientLifecycleMode::Initialize).await;
    call(
        &plain,
        "memory_write",
        json!({"project": "fight-stack", "name": "from-agent",
        "description": "d", "type": "project", "body": "b"}),
    )
    .await;
    plain.cancel().await.unwrap();
    let sources: Vec<(String, String)> =
        sqlx::query_as("select name, source from harness.memories order by name")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(
        sources,
        [
            ("from-agent".into(), "agent".into()),
            ("from-engine".into(), "engine".into())
        ]
    );
}

/// Codex's default approval mode prompts for every tool except read-only ones and those that are
/// non-destructive and closed-world, so each tool's hints must say what it really does.
#[sqlx::test(migrations = "../../migrations")]
async fn tool_annotations_say_what_each_tool_does(db: PgPool) {
    let (url, key) = serve(db).await;
    let client = connect(url, &key, ClientLifecycleMode::Initialize).await;
    let tools = client.list_tools(Default::default()).await.unwrap();
    let mut hints: Vec<_> = tools
        .tools
        .iter()
        .map(|t| {
            let a = t.annotations.as_ref().unwrap();
            (
                t.name.to_string(),
                a.read_only_hint,
                a.destructive_hint,
                a.open_world_hint,
            )
        })
        .collect();
    hints.sort();
    assert_eq!(
        hints,
        [
            ("memory_archive".to_string(), None, Some(true), Some(false)),
            ("memory_get".to_string(), Some(true), None, None),
            ("memory_search".to_string(), Some(true), None, None),
            ("memory_update".to_string(), None, Some(false), Some(false)),
            ("memory_write".to_string(), None, Some(false), Some(false)),
        ]
    );
    client.cancel().await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn initialize_does_not_open_a_server_side_session(db: PgPool) {
    let (url, key) = serve(db).await;
    let initialize = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}});
    let res = reqwest::Client::new()
        .post(&url)
        .bearer_auth(&key)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .body(initialize.to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert!(res.headers().get("mcp-session-id").is_none());
    assert!(res.text().await.unwrap().contains("\"serverInfo\""));
}

async fn engine(
    url: &str,
    key: &str,
    project: Option<&'static str>,
) -> RunningService<RoleClient, ClientConfig> {
    let mut headers = HashMap::from([(
        HeaderName::from_static("x-harness-source"),
        HeaderValue::from_static("engine"),
    )]);
    if let Some(project) = project {
        headers.insert(
            HeaderName::from_static("x-harness-project"),
            HeaderValue::from_static(project),
        );
    }
    connect_with_headers(
        url.to_string(),
        key,
        ClientLifecycleMode::Initialize,
        headers,
    )
    .await
}

fn memory(project: &str, name: &str) -> Value {
    json!({"project": project, "name": name, "description": "d", "type": "project", "body": "b"})
}

fn replacing(old: &str, name: &str) -> Value {
    json!({"project": "fight-stack", "name": name, "description": "d", "type": "project",
        "body": "b", "supersedes": old})
}

async fn accepted(client: &RunningService<RoleClient, ClientConfig>, tool: &'static str, a: Value) {
    let r = call(client, tool, a).await;
    assert_ne!(r.is_error, Some(true), "{}", text(&r));
}

async fn refused(
    client: &RunningService<RoleClient, ClientConfig>,
    tool: &'static str,
    a: Value,
    why: &str,
) {
    let r = call(client, tool, a).await;
    assert_eq!((r.is_error, text(&r).as_str()), (Some(true), why));
}

async fn names(db: &PgPool, sql: &'static str) -> Vec<String> {
    sqlx::query_scalar(sql).fetch_all(db).await.unwrap()
}

const SUPERSEDED: &str =
    "select name from harness.memories where superseded_by is not null order by name";

#[sqlx::test(migrations = "../../migrations")]
async fn the_engine_replaces_only_unpinned_memories_the_engine_wrote(db: PgPool) {
    let (url, key) = serve(db.clone()).await;
    let person = connect(url.clone(), &key, ClientLifecycleMode::Initialize).await;
    let engine = engine(&url, &key, Some("fight-stack")).await;
    accepted(&person, "memory_write", memory("fight-stack", "human-fact")).await;
    for name in ["engine-fact", "engine-pinned"] {
        accepted(&engine, "memory_write", memory("fight-stack", name)).await;
    }
    accepted(
        &person,
        "memory_update",
        json!({"project": "fight-stack", "name": "engine-pinned", "base_revision": 1, "pinned": true}),
    )
    .await;

    for old in ["human-fact", "engine-pinned"] {
        refused(
            &engine,
            "memory_write",
            replacing(old, "injected"),
            &format!(
                "the engine can't supersede {old}: it is pinned, or it was written or edited by someone other than the engine. File a new memory instead; a person can supersede this one"
            ),
        )
        .await;
    }
    assert_eq!(names(&db, SUPERSEDED).await, [""; 0]);
    assert_eq!(
        names(
            &db,
            "select name from harness.memories where name = 'injected'"
        )
        .await,
        [""; 0]
    );

    accepted(
        &engine,
        "memory_write",
        replacing("engine-fact", "engine-fact-2"),
    )
    .await;
    accepted(
        &person,
        "memory_write",
        replacing("engine-pinned", "human-replacement"),
    )
    .await;
    assert_eq!(
        names(&db, SUPERSEDED).await,
        ["engine-fact", "engine-pinned"]
    );
    engine.cancel().await.unwrap();
    person.cancel().await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_engine_cannot_replace_an_engine_memory_a_person_edited(db: PgPool) {
    let (url, key) = serve(db.clone()).await;
    let person = connect(url.clone(), &key, ClientLifecycleMode::Initialize).await;
    let engine = engine(&url, &key, Some("fight-stack")).await;
    accepted(&engine, "memory_write", memory("fight-stack", "x")).await;
    accepted(
        &person,
        "memory_update",
        json!({"project": "fight-stack", "name": "x", "base_revision": 1, "body": "corrected by a person"}),
    )
    .await;
    refused(
        &engine,
        "memory_write",
        replacing("x", "injected"),
        "the engine can't supersede x: it is pinned, or it was written or edited by someone other than the engine. File a new memory instead; a person can supersede this one",
    )
    .await;
    assert_eq!(names(&db, SUPERSEDED).await, [""; 0]);
    assert_eq!(
        names(
            &db,
            "select name from harness.memories where name = 'injected'"
        )
        .await,
        [""; 0]
    );
    accepted(&person, "memory_write", replacing("x", "x-2")).await;
    assert_eq!(names(&db, SUPERSEDED).await, ["x"]);
    engine.cancel().await.unwrap();
    person.cancel().await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_engine_reaches_only_the_project_in_its_header(db: PgPool) {
    let (url, key) = serve(db.clone()).await;
    let bound = engine(&url, &key, Some("fight-stack")).await;
    let elsewhere = "the engine is bound to project fight-stack: pass `project` as fight-stack";
    refused(
        &bound,
        "memory_write",
        memory("_team", "injected"),
        elsewhere,
    )
    .await;
    refused(
        &bound,
        "memory_search",
        json!({"project": "_team", "query": "anything"}),
        elsewhere,
    )
    .await;
    accepted(&bound, "memory_write", memory("fight-stack", "in-project")).await;
    bound.cancel().await.unwrap();

    let unbound = engine(&url, &key, None).await;
    refused(
        &unbound,
        "memory_write",
        memory("fight-stack", "injected"),
        "the engine can't write without an X-Harness-Project header: update the harness daemon",
    )
    .await;
    accepted(
        &unbound,
        "memory_search",
        json!({"project": "fight-stack", "query": "anything"}),
    )
    .await;
    unbound.cancel().await.unwrap();

    let project_header_only = HashMap::from([(
        HeaderName::from_static("x-harness-project"),
        HeaderValue::from_static("fight-stack"),
    )]);
    let person = connect_with_headers(
        url,
        &key,
        ClientLifecycleMode::Initialize,
        project_header_only,
    )
    .await;
    accepted(&person, "memory_write", memory("_team", "team-fact")).await;
    person.cancel().await.unwrap();
    assert_eq!(
        names(&db, "select name from harness.memories order by name").await,
        ["in-project", "team-fact"]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_engine_cannot_update_or_archive(db: PgPool) {
    let (url, key) = serve(db.clone()).await;
    let engine = engine(&url, &key, Some("fight-stack")).await;
    accepted(
        &engine,
        "memory_write",
        memory("fight-stack", "engine-fact"),
    )
    .await;
    let why =
        "the engine can't update or archive memories: file a new memory with memory_write instead";
    refused(
        &engine,
        "memory_update",
        json!({"project": "fight-stack", "name": "engine-fact", "base_revision": 1, "body": "injected"}),
        why,
    )
    .await;
    refused(
        &engine,
        "memory_archive",
        json!({"project": "fight-stack", "name": "engine-fact", "reason": "injected"}),
        why,
    )
    .await;
    engine.cancel().await.unwrap();
    assert_eq!(
        names(
            &db,
            "select name from harness.memories where revision = 1 and body = 'b' and archived_at is null"
        )
        .await,
        ["engine-fact"]
    );
}

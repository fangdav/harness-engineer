mod common;
use harness_core::types::{MemoryType, Visibility};
use harness_server::domain::{
    Actor, DomainError,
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
    let a = s.scope(&s.alice, "acme-shop").await;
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
    let a = s.scope(&s.alice, "acme-shop").await;
    memories::write(&s.state, &a, &s.alice, input("m", "v1"))
        .await
        .unwrap();
    memories::update(&s.state, &a, &s.alice, upd("m", 1, "v2"))
        .await
        .unwrap();
    let err = memories::update(&s.state, &a, &s.bob, upd("m", 1, "v2-bob"))
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "stale: current revision is 2; call memory_get, merge, retry"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_updates_one_wins(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
    memories::write(&s.state, &a, &s.alice, input("race", "v1"))
        .await
        .unwrap();
    let racer = |actor: &Actor, body: &'static str| {
        let (state, scope, actor) = (s.state.clone(), a.clone(), actor.clone());
        tokio::spawn(
            async move { memories::update(&state, &scope, &actor, upd("race", 1, body)).await },
        )
    };
    let (x, y) = (racer(&s.alice, "alice wins"), racer(&s.bob, "bob wins"));
    let (x, y) = (x.await.unwrap(), y.await.unwrap());
    let (winner, rev, loser) = match (x, y) {
        (Ok(rev), Err(e)) => ("alice wins", rev, e),
        (Err(e), Ok(rev)) => ("bob wins", rev, e),
        (x, y) => panic!("exactly one update must succeed: {x:?} / {y:?}"),
    };
    assert_eq!(rev, 2);
    assert_eq!(
        loser.to_string(),
        "stale: current revision is 2; call memory_get, merge, retry"
    );
    let v = memories::get(&s.state, &a, &s.alice, "race").await.unwrap();
    assert_eq!((v.revision, v.body.as_str()), (2, winner));
    let revisions: i64 = sqlx::query_scalar("select count(*) from harness.memory_revisions")
        .fetch_one(&s.state.db)
        .await
        .unwrap();
    assert_eq!(revisions, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn update_rescans_secrets_and_relinks(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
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
    let a = s.scope(&s.alice, "acme-shop").await;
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
    let a = s.scope(&s.alice, "acme-shop").await;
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
    let a = s.scope(&s.alice, "acme-shop").await;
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

const FAKE_TOKEN: &str = "ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

#[sqlx::test(migrations = "../../migrations")]
async fn archived_memory_reads_as_archived(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
    memories::write(&s.state, &a, &s.alice, input("old", "x"))
        .await
        .unwrap();
    memories::archive(&s.state, &a, &s.alice, "old", "obsolete")
        .await
        .unwrap();
    let err = memories::get(&s.state, &a, &s.alice, "old")
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "archived: restore via admin");
}

#[sqlx::test(migrations = "../../migrations")]
async fn update_rejects_a_secret_in_the_description_without_echoing_it(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
    memories::write(&s.state, &a, &s.alice, input("m", "body"))
        .await
        .unwrap();
    let mut u = upd("m", 1, "body");
    u.body = None;
    u.description = Some(format!("first line\n{FAKE_TOKEN}"));
    let err = memories::update(&s.state, &a, &s.alice, u)
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "looks like a GitHub token on line 2 of description: redact and retry"
    );
    assert!(!err.to_string().contains(FAKE_TOKEN));
}

#[sqlx::test(migrations = "../../migrations")]
async fn another_users_private_memory_cannot_be_updated_or_archived(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
    let mut w = input("mine", "alice only");
    w.visibility = Visibility::Private;
    memories::write(&s.state, &a, &s.alice, w).await.unwrap();
    let b = s.scope(&s.bob, "acme-shop").await;
    let err = memories::update(&s.state, &b, &s.bob, upd("mine", 1, "bob edit"))
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "no memory named mine in acme-shop (a team-wide memory is edited with project \"_team\")"
    );
    let err = memories::archive(&s.state, &b, &s.bob, "mine", "nope")
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "no memory named mine in acme-shop (a team-wide memory is edited with project \"_team\")"
    );
    let v = memories::get(&s.state, &a, &s.alice, "mine").await.unwrap();
    assert_eq!((v.revision, v.body.as_str()), (1, "alice only"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_memory_cannot_supersede_itself(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
    memories::write(&s.state, &a, &s.alice, input("same", "v1"))
        .await
        .unwrap();
    for name in ["same", "fresh"] {
        let mut w = input(name, "v2");
        w.supersedes = Some(name.into());
        let err = memories::write(&s.state, &a, &s.alice, w)
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "a memory can't supersede itself: give the replacement a new name"
        );
    }
    let v = memories::get(&s.state, &a, &s.alice, "same").await.unwrap();
    assert_eq!((v.body.as_str(), v.superseded_by), ("v1", None));
    assert!(
        memories::get(&s.state, &a, &s.alice, "fresh")
            .await
            .is_err()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_private_memory_cannot_supersede_a_project_memory(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
    memories::write(&s.state, &a, &s.alice, input("shared-fact", "v1"))
        .await
        .unwrap();
    let mut w = input("my-fact", "v2");
    w.visibility = Visibility::Private;
    w.supersedes = Some("shared-fact".into());
    let err = memories::write(&s.state, &a, &s.alice, w)
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "a private memory can't supersede a project memory: write it with visibility project"
    );
    let v = memories::get(&s.state, &a, &s.alice, "shared-fact")
        .await
        .unwrap();
    assert_eq!(v.superseded_by, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn superseded_by_name_is_shown_only_when_visible(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
    memories::write(&s.state, &a, &s.alice, input("old-fact", "v1"))
        .await
        .unwrap();
    let mut w = input("alice-secret-successor", "v2");
    w.visibility = Visibility::Private;
    memories::write(&s.state, &a, &s.alice, w).await.unwrap();
    // The domain forbids this link, so plant it directly to check the read side.
    sqlx::query(
        "update harness.memories set superseded_by = (select id from harness.memories where name = 'alice-secret-successor')
         where name = 'old-fact'",
    )
    .execute(&s.state.db)
    .await
    .unwrap();
    let mine = memories::get(&s.state, &a, &s.alice, "old-fact")
        .await
        .unwrap();
    assert_eq!(
        mine.superseded_by.as_deref(),
        Some("alice-secret-successor")
    );
    let b = s.scope(&s.bob, "acme-shop").await;
    let theirs = memories::get(&s.state, &b, &s.bob, "old-fact")
        .await
        .unwrap();
    assert_eq!((theirs.superseded_by, theirs.note), (None, None));
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_supersedes_of_one_target_let_one_win(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
    memories::write(&s.state, &a, &s.alice, input("target", "v1"))
        .await
        .unwrap();
    let racer = |actor: &Actor, name: &str| {
        let (state, scope, actor) = (s.state.clone(), a.clone(), actor.clone());
        let mut w = input(name, "replacement");
        w.supersedes = Some("target".into());
        tokio::spawn(async move { memories::write(&state, &scope, &actor, w).await })
    };
    let (x, y) = (racer(&s.alice, "by-alice"), racer(&s.bob, "by-bob"));
    let (x, y) = (x.await.unwrap(), y.await.unwrap());
    let (winner, loser) = match (x, y) {
        (Ok(_), Err(e)) => ("by-alice", e),
        (Err(e), Ok(_)) => ("by-bob", e),
        (x, y) => panic!("exactly one write must succeed: {x:?} / {y:?}"),
    };
    assert_eq!(loser.to_string(), "supersedes target target not found");
    let v = memories::get(&s.state, &a, &s.alice, "target")
        .await
        .unwrap();
    assert_eq!(v.superseded_by.as_deref(), Some(winner));
    let live: i64 = sqlx::query_scalar(
        "select count(*) from harness.memories where name in ('by-alice', 'by-bob')",
    )
    .fetch_one(&s.state.db)
    .await
    .unwrap();
    assert_eq!(live, 1, "the loser's row rolled back");
}

#[sqlx::test(migrations = "../../migrations")]
async fn superseded_note_and_private_twin_note_are_joined(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
    let mut p = input("dup", "alice private");
    p.visibility = Visibility::Private;
    memories::write(&s.state, &a, &s.alice, p).await.unwrap();
    let b = s.scope(&s.bob, "acme-shop").await;
    memories::write(&s.state, &b, &s.bob, input("dup", "bob project"))
        .await
        .unwrap();
    let mut w = input("dup-v2", "newer");
    w.supersedes = Some("dup".into());
    memories::write(&s.state, &b, &s.bob, w).await.unwrap();
    let v = memories::get(&s.state, &a, &s.alice, "dup").await.unwrap();
    assert_eq!(v.superseded_by.as_deref(), Some("dup-v2"));
    assert_eq!(
        v.note.as_deref(),
        Some("superseded by dup-v2; you also have a private memory named dup")
    );
    let only = memories::get(&s.state, &b, &s.bob, "dup").await.unwrap();
    assert_eq!(only.note.as_deref(), Some("superseded by dup-v2"));
}

async fn embedding_state(db: &PgPool) -> (bool, Option<String>) {
    sqlx::query_as(
        "select embedding is not null, embedding_model from harness.memories where name = 'm'",
    )
    .fetch_one(db)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn changing_text_clears_the_embedding_so_backfill_can_redo_it(db: PgPool) {
    let mut s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
    memories::write(&s.state, &a, &s.alice, input("m", "v1"))
        .await
        .unwrap();
    let embedded = (true, Some("fake-bow-1024".to_string()));
    assert_eq!(embedding_state(&s.state.db).await, embedded);
    let mut pin = upd("m", 1, "");
    pin.body = None;
    pin.pinned = Some(true);
    memories::update(&s.state, &a, &s.alice, pin).await.unwrap();
    assert_eq!(
        embedding_state(&s.state.db).await,
        embedded,
        "a pin change keeps the embedding"
    );
    s.state.embedder = harness_server::adapters::embed::Embedder::Disabled;
    memories::update(&s.state, &a, &s.alice, upd("m", 2, "v2"))
        .await
        .unwrap();
    assert_eq!(embedding_state(&s.state.db).await, (false, None));
}

/// Waits until some other session is blocked on a lock, so the race below is deterministic.
async fn wait_for_blocked_session(db: &PgPool, expected: i64) {
    for _ in 0..100 {
        let blocked: i64 = sqlx::query_scalar(
            "select count(*) from pg_stat_activity where wait_event_type = 'Lock' and datname = current_database()",
        )
        .fetch_one(db)
        .await
        .unwrap();
        if blocked >= expected {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("sessions never blocked on the row lock");
}

#[sqlx::test(migrations = "../../migrations")]
async fn update_and_archive_that_lose_the_race_to_an_archive_say_archived(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
    for name in ["u", "r"] {
        memories::write(&s.state, &a, &s.alice, input(name, "v1"))
            .await
            .unwrap();
    }
    let mut holder = s.state.db.begin().await.unwrap();
    sqlx::query("select 1 from harness.memories where name in ('u', 'r') for update")
        .fetch_all(&mut *holder)
        .await
        .unwrap();
    let (state, scope, actor) = (s.state.clone(), a.clone(), s.bob.clone());
    let update =
        tokio::spawn(
            async move { memories::update(&state, &scope, &actor, upd("u", 1, "late")).await },
        );
    let (state, scope, actor) = (s.state.clone(), a.clone(), s.bob.clone());
    let archive =
        tokio::spawn(async move { memories::archive(&state, &scope, &actor, "r", "late").await });
    wait_for_blocked_session(&s.state.db, 2).await;
    sqlx::query("update harness.memories set archived_at = now() where name in ('u', 'r')")
        .execute(&mut *holder)
        .await
        .unwrap();
    holder.commit().await.unwrap();
    let err = update.await.unwrap().unwrap_err();
    assert_eq!(err.to_string(), "archived: restore via admin");
    let err = archive.await.unwrap().unwrap_err();
    assert_eq!(err.to_string(), "archived: restore via admin");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_failing_access_log_does_not_fail_a_committed_write(db: PgPool) {
    let s = common::seed(db).await;
    sqlx::query("drop table harness.access_log")
        .execute(&s.state.db)
        .await
        .unwrap();
    let a = s.scope(&s.alice, "acme-shop").await;
    let out = memories::write(&s.state, &a, &s.alice, input("m", "v1"))
        .await
        .unwrap();
    assert_eq!((out.name.as_str(), out.revision), ("m", 1));
    assert_eq!(
        memories::update(&s.state, &a, &s.alice, upd("m", 1, "v2"))
            .await
            .unwrap(),
        2
    );
    memories::archive(&s.state, &a, &s.alice, "m", "done")
        .await
        .unwrap();
    let reason: Option<String> =
        sqlx::query_scalar("select archive_reason from harness.memories where name = 'm'")
            .fetch_one(&s.state.db)
            .await
            .unwrap();
    assert_eq!(reason.as_deref(), Some("done"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn names_taken_in_team_block_a_project_write(db: PgPool) {
    let s = common::seed(db).await;
    let team = s.scope(&s.alice, "_team").await;
    memories::write(&s.state, &team, &s.alice, input("team-rule", "always pnpm"))
        .await
        .unwrap();
    let b = s.scope(&s.bob, "acme-shop").await;
    let err = memories::write(&s.state, &b, &s.bob, input("team-rule", "dup"))
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "name exists: use memory_update");
}

#[sqlx::test(migrations = "../../migrations")]
async fn archive_reason_is_scanned_and_capped(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
    memories::write(&s.state, &a, &s.alice, input("m", "x"))
        .await
        .unwrap();
    let err = memories::archive(&s.state, &a, &s.alice, "m", FAKE_TOKEN)
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "looks like a GitHub token on line 1 of reason: redact and retry"
    );
    let err = memories::archive(&s.state, &a, &s.alice, "m", &"x".repeat(501))
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "reason is too long: keep it under 500 characters"
    );
    memories::archive(&s.state, &a, &s.alice, "m", &"x".repeat(500))
        .await
        .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_team_memory_is_updated_through_team_and_the_error_says_so(db: PgPool) {
    let s = common::seed(db).await;
    let team = s.scope(&s.alice, "_team").await;
    memories::write(&s.state, &team, &s.alice, input("team-rule", "always pnpm"))
        .await
        .unwrap();
    let b = s.scope(&s.bob, "acme-shop").await;
    let err = memories::update(&s.state, &b, &s.bob, upd("team-rule", 1, "always bun"))
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "no memory named team-rule in acme-shop (a team-wide memory is edited with project \"_team\")"
    );
    let bobs_team = s.scope(&s.bob, "_team").await;
    let revision = memories::update(
        &s.state,
        &bobs_team,
        &s.bob,
        upd("team-rule", 1, "always bun"),
    )
    .await
    .unwrap();
    assert_eq!(revision, 2);
}

/// Refusing the second write would tell its author that someone holds a private memory of that
/// name. So it is taken, and the name then means the project's memory for everyone.
#[sqlx::test(migrations = "../../migrations")]
async fn a_project_memory_may_take_a_name_someone_holds_privately(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
    let b = s.scope(&s.bob, "acme-shop").await;
    let mut private = input("deploy-notes", "alice's own");
    private.visibility = Visibility::Private;
    memories::write(&s.state, &a, &s.alice, private)
        .await
        .unwrap();
    memories::write(&s.state, &b, &s.bob, input("deploy-notes", "the team's"))
        .await
        .unwrap();
    let seen = memories::get(&s.state, &a, &s.alice, "deploy-notes")
        .await
        .unwrap();
    assert_eq!(seen.body, "the team's");
    memories::update(
        &s.state,
        &a,
        &s.alice,
        upd("deploy-notes", 1, "alice edits"),
    )
    .await
    .unwrap();
    let after = memories::get(&s.state, &b, &s.bob, "deploy-notes")
        .await
        .unwrap();
    assert_eq!(
        after.body, "alice edits",
        "the edit went to the project's memory"
    );
    let kept: i64 = sqlx::query_scalar(
        "select count(*) from harness.memories where name = 'deploy-notes' and visibility = 'private' and body = 'alice''s own' and archived_at is null",
    )
    .fetch_one(&s.state.db)
    .await
    .unwrap();
    assert_eq!(
        kept, 1,
        "the private memory is untouched, though no longer reachable by name"
    );
    use harness_server::domain::search::{self, SearchParams};
    let own = |query: &str| SearchParams {
        query: query.into(),
        memory_type: None,
        limit: None,
    };
    let private_hits = |out: search::SearchOutput| {
        let hits = out.results.into_iter();
        hits.filter(|h| h.visibility == "private").count()
    };
    let hers = search::search(&s.state, &a, &s.alice, own("own")).await;
    assert_eq!(
        private_hits(hers.unwrap()),
        1,
        "search still finds it for its holder"
    );
    let his = search::search(&s.state, &b, &s.bob, own("own")).await;
    assert_eq!(private_hits(his.unwrap()), 0, "and for nobody else");
}

/// The project's own memory of that name is archived, but the one the caller can read is the
/// team's, and it is live: "archived: restore via admin" would send them the wrong way.
#[sqlx::test(migrations = "../../migrations")]
async fn an_edit_that_meets_a_live_team_memory_is_not_told_archived(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "acme-shop").await;
    memories::write(&s.state, &a, &s.alice, input("team-rule", "old, local"))
        .await
        .unwrap();
    memories::archive(&s.state, &a, &s.alice, "team-rule", "replaced")
        .await
        .unwrap();
    let team = s.scope(&s.alice, "_team").await;
    memories::write(&s.state, &team, &s.alice, input("team-rule", "always pnpm"))
        .await
        .unwrap();
    let err = memories::update(&s.state, &a, &s.alice, upd("team-rule", 1, "always bun"))
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "no memory named team-rule in acme-shop (a team-wide memory is edited with project \"_team\")"
    );
}

mod common;
use harness_server::admin;
use harness_server::domain::{DomainError, scope_for};
use sqlx::PgPool;

#[sqlx::test(migrations = "../../migrations")]
async fn members_get_a_scope_that_includes_team(db: PgPool) {
    let s = common::seed(db).await;
    let scope = s.scope(&s.alice, "fight-stack").await;
    assert_eq!(scope.project_slug, "fight-stack");
    assert!(scope.read_ids().contains(&scope.team_id));
    assert_eq!(scope.read_ids().len(), 2);
}

#[sqlx::test(migrations = "../../migrations")]
async fn everyone_can_use_team(db: PgPool) {
    let s = common::seed(db).await;
    let scope = s.scope(&s.carol, "_team").await;
    assert_eq!(scope.read_ids(), vec![scope.team_id]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn non_members_unknown_and_missing_projects_are_rejected(db: PgPool) {
    let s = common::seed(db).await;
    let db = &s.state.db;
    let not_member = scope_for(db, &s.carol, "fight-stack").await.unwrap_err();
    assert_eq!(
        not_member.to_string(),
        "no project named fight-stack that you are a member of: check the slug, or ask an admin to add you"
    );
    let unknown = scope_for(db, &s.carol, "nope").await.unwrap_err();
    assert_eq!(
        unknown.to_string(),
        not_member.to_string().replace("fight-stack", "nope"),
        "a slug that does not exist reads the same as one the caller is not in"
    );
    assert!(matches!(
        scope_for(db, &s.alice, "  ").await,
        Err(DomainError::MissingProject)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn is_visible_truth_table(db: PgPool) {
    use uuid::Uuid;
    let (p, q, me, other) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    // (project, visibility, author, archived, user, projects, expected)
    type Case = (
        Uuid,
        &'static str,
        Uuid,
        bool,
        Option<Uuid>,
        Option<Vec<Uuid>>,
        bool,
    );
    let cases: [Case; 13] = [
        (p, "project", other, false, Some(me), Some(vec![p]), true), // project memory in my project
        (p, "project", me, false, Some(me), Some(vec![p]), true),    // project memory I wrote
        (p, "private", me, false, Some(me), Some(vec![p]), true),    // my private memory
        (p, "private", other, false, Some(me), Some(vec![p]), false), // someone else's private memory
        (q, "project", other, false, Some(me), Some(vec![p]), false), // a project I can't read
        (p, "project", me, true, Some(me), Some(vec![p]), false),     // archived
        (p, "private", other, true, Some(me), Some(vec![p]), false),  // archived, other's private
        (p, "private", me, true, Some(me), Some(vec![p]), false),     // archived, my private
        (p, "project", other, false, None, Some(vec![p]), false),     // NULL user
        (p, "project", other, false, Some(me), Some(vec![]), false),  // empty projects
        (p, "project", other, false, Some(me), None, false),          // NULL projects
        (p, "project", other, false, Some(me), Some(vec![q, p]), true), // several projects
        (q, "private", me, false, Some(me), Some(vec![q, p]), true), // several projects, my private
    ];
    for (i, (project, vis, author, archived, user, projects, expected)) in
        cases.into_iter().enumerate()
    {
        let got: bool = sqlx::query_scalar(
            "select harness.is_visible($1, $2, $3, case when $4 then now() end, $5, $6)",
        )
        .bind(project)
        .bind(vis)
        .bind(author)
        .bind(archived)
        .bind(user)
        .bind(projects)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(got, expected, "case {i}: {vis} archived={archived}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn team_is_readable_only_while_a_member_of_team(db: PgPool) {
    let s = common::seed(db).await;
    let before = s.scope(&s.alice, "fight-stack").await;
    assert!(before.read_ids().contains(&before.team_id));
    admin::remove_member(&s.state.db, "_team", "alice")
        .await
        .unwrap();
    let after = s.scope(&s.alice, "fight-stack").await;
    assert_eq!(after.read_ids(), vec![after.project_id]);
    let bob = s.scope(&s.bob, "fight-stack").await;
    assert_eq!(bob.read_ids(), vec![bob.project_id, bob.team_id]);
}

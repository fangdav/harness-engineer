mod common;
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
    assert!(matches!(
        scope_for(db, s.carol.user_id, "fight-stack").await,
        Err(DomainError::NotMember(_))
    ));
    assert!(matches!(
        scope_for(db, s.alice.user_id, "nope").await,
        Err(DomainError::UnknownProject(_))
    ));
    assert!(matches!(
        scope_for(db, s.alice.user_id, "  ").await,
        Err(DomainError::MissingProject)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn is_visible_truth_table(db: PgPool) {
    let (p, q, me, other) = (
        uuid::Uuid::new_v4(),
        uuid::Uuid::new_v4(),
        uuid::Uuid::new_v4(),
        uuid::Uuid::new_v4(),
    );
    let cases = [
        (p, "project", other, false, true), // project memory in my project
        (p, "private", me, false, true),    // my private memory
        (p, "private", other, false, false), // someone else's private memory
        (q, "project", other, false, false), // a project I can't read
        (p, "project", me, true, false),    // archived
    ];
    for (project, vis, author, archived, expected) in cases {
        let got: bool = sqlx::query_scalar(
            "select harness.is_visible($1, $2, $3, case when $4 then now() end, $5, $6)",
        )
        .bind(project)
        .bind(vis)
        .bind(author)
        .bind(archived)
        .bind(me)
        .bind(vec![p])
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(got, expected, "{vis} archived={archived}");
    }
}

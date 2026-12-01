#![allow(dead_code)]
use harness_core::types::Source;
use harness_server::{
    adapters::embed::Embedder,
    admin,
    domain::{Actor, Scope, scope_for},
    state::AppState,
};
use sqlx::PgPool;

pub struct Seed {
    pub state: AppState,
    pub alice: Actor, // member of fight-stack
    pub bob: Actor,   // member of fight-stack
    pub carol: Actor, // member of other, NOT fight-stack
}

impl Seed {
    pub async fn scope(&self, who: &Actor, slug: &str) -> Scope {
        scope_for(&self.state.db, who, slug).await.unwrap()
    }
}

fn actor(user_id: uuid::Uuid, handle: &str) -> Actor {
    Actor {
        user_id,
        handle: handle.into(),
        source: Source::Agent,
        engine_project: None,
    }
}

pub async fn seed(db: PgPool) -> Seed {
    let a = admin::add_user(&db, "alice").await.unwrap();
    let b = admin::add_user(&db, "bob").await.unwrap();
    let c = admin::add_user(&db, "carol").await.unwrap();
    admin::add_project(&db, "fight-stack", "Fight stack")
        .await
        .unwrap();
    admin::add_project(&db, "other", "Other").await.unwrap();
    admin::add_member(&db, "fight-stack", "alice", false)
        .await
        .unwrap();
    admin::add_member(&db, "fight-stack", "bob", false)
        .await
        .unwrap();
    admin::add_member(&db, "other", "carol", false)
        .await
        .unwrap();
    Seed {
        state: AppState {
            db,
            embedder: Embedder::Fake,
        },
        alice: actor(a, "alice"),
        bob: actor(b, "bob"),
        carol: actor(c, "carol"),
    }
}

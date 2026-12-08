use crate::auth::{generate_key, hash_key};
use anyhow::{Context, bail};
use harness_core::types::TEAM_PROJECT;
use sqlx::PgPool;
use uuid::Uuid;

/// Creates a user and adds them to `_team`, so team-wide memory is visible to everyone.
pub async fn add_user(db: &PgPool, handle: &str) -> anyhow::Result<Uuid> {
    let mut tx = db.begin().await?;
    let id = sqlx::query_scalar!(
        "insert into harness.users (handle) values ($1) returning id",
        handle
    )
    .fetch_one(&mut *tx)
    .await
    .with_context(|| format!("creating user {handle}"))?;
    sqlx::query!(
        "insert into harness.project_members (project_id, user_id) select id, $1 from harness.projects where slug = $2",
        id,
        TEAM_PROJECT
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn add_project(db: &PgPool, slug: &str, name: &str) -> anyhow::Result<Uuid> {
    sqlx::query_scalar!(
        "insert into harness.projects (slug, name) values ($1, $2) returning id",
        slug,
        name
    )
    .fetch_one(db)
    .await
    .with_context(|| format!("creating project {slug}"))
}

pub async fn add_member(db: &PgPool, slug: &str, handle: &str, admin: bool) -> anyhow::Result<()> {
    let role = if admin { "admin" } else { "member" };
    let n = sqlx::query!(
        r#"insert into harness.project_members (project_id, user_id, role)
           select p.id, u.id, $3 from harness.projects p, harness.users u where p.slug = $1 and u.handle = $2
           on conflict (project_id, user_id) do update set role = excluded.role"#,
        slug,
        handle,
        role
    )
    .execute(db)
    .await?
    .rows_affected();
    if n == 0 {
        bail!("no such project {slug} or user {handle}");
    }
    Ok(())
}

pub async fn remove_member(db: &PgPool, slug: &str, handle: &str) -> anyhow::Result<()> {
    let n = sqlx::query!(
        r#"delete from harness.project_members m using harness.projects p, harness.users u
           where m.project_id = p.id and m.user_id = u.id and p.slug = $1 and u.handle = $2"#,
        slug,
        handle
    )
    .execute(db)
    .await?
    .rows_affected();
    if n == 0 {
        bail!("{handle} is not a member of {slug} (or no such project or user)");
    }
    Ok(())
}

pub async fn add_key(
    db: &PgPool,
    handle: &str,
    label: Option<&str>,
) -> anyhow::Result<(Uuid, String)> {
    let key = generate_key();
    let id = sqlx::query_scalar!(
        "insert into harness.api_keys (user_id, key_hash, label) select id, $2, $3 from harness.users where handle = $1 returning id",
        handle,
        hash_key(&key),
        label
    )
    .fetch_optional(db)
    .await?
    .with_context(|| format!("no such user {handle}"))?;
    Ok((id, key))
}

pub async fn revoke_key(db: &PgPool, key_id: Uuid) -> anyhow::Result<()> {
    let n = sqlx::query!(
        "update harness.api_keys set revoked_at = now() where id = $1 and revoked_at is null",
        key_id
    )
    .execute(db)
    .await?
    .rows_affected();
    if n == 0 {
        bail!("no active key {key_id}");
    }
    Ok(())
}

pub async fn restore(db: &PgPool, slug: &str, name: &str) -> anyhow::Result<()> {
    let n = sqlx::query!(
        r#"update harness.memories m set archived_at = null, archive_reason = null, updated_at = now()
           from harness.projects p where p.id = m.project_id and p.slug = $1 and m.name = $2 and m.archived_at is not null"#,
        slug,
        name
    )
    .execute(db)
    .await?
    .rows_affected();
    if n == 0 {
        bail!("no archived memory {name} in {slug}");
    }
    Ok(())
}

pub async fn list(db: &PgPool) -> anyhow::Result<String> {
    let mut out = String::from("users:\n");
    for r in sqlx::query!("select handle from harness.users order by handle")
        .fetch_all(db)
        .await?
    {
        out.push_str(&format!("  {}\n", r.handle));
    }
    out.push_str("projects:\n");
    for r in sqlx::query!(
        r#"select p.slug, coalesce(string_agg(u.handle, ', ' order by u.handle), '') as "members!"
           from harness.projects p left join harness.project_members m on m.project_id = p.id
           left join harness.users u on u.id = m.user_id group by p.slug order by p.slug"#
    )
    .fetch_all(db)
    .await?
    {
        out.push_str(&format!("  {}: {}\n", r.slug, r.members));
    }
    out.push_str("keys (ids only):\n");
    for r in sqlx::query!(
        r#"select k.id, u.handle, k.label, k.revoked_at is not null as "revoked!" from harness.api_keys k
           join harness.users u on u.id = k.user_id order by u.handle, k.created_at"#
    )
    .fetch_all(db)
    .await?
    {
        out.push_str(&format!(
            "  {} {} {}{}\n",
            r.id,
            r.handle,
            r.label.unwrap_or_default(),
            if r.revoked { " (revoked)" } else { "" }
        ));
    }
    Ok(out)
}

pub async fn migrate(db: &PgPool) -> anyhow::Result<()> {
    let mut migrator = sqlx::migrate!("../../migrations");
    // Unqualified, the table lands in `public` on the first run but in `harness` on later runs
    // when the role is named `harness` (`search_path` starts with "$user"), so 0001 re-runs.
    migrator.dangerous_set_table_name("public._sqlx_migrations");
    migrator.run(db).await?;
    // Supabase exposes `public` through its Data API, so the bookkeeping table needs RLS too.
    sqlx::query("alter table public._sqlx_migrations enable row level security")
        .execute(db)
        .await?;
    Ok(())
}

#[derive(clap::Subcommand)]
pub enum AdminCmd {
    /// Apply database migrations
    Migrate,
    /// Create a user (auto-joins _team)
    AddUser { handle: String },
    /// Create an API key for a user; prints it ONCE
    AddKey {
        handle: String,
        #[arg(long)]
        label: Option<String>,
    },
    /// Revoke an API key by id (see `list`)
    RevokeKey { key_id: Uuid },
    /// Create a project
    AddProject {
        slug: String,
        #[arg(long)]
        name: Option<String>,
    },
    /// Add a user to a project
    AddMember {
        slug: String,
        handle: String,
        #[arg(long)]
        admin: bool,
    },
    /// Remove a user from a project
    RemoveMember { slug: String, handle: String },
    /// Un-archive a memory
    Restore { slug: String, name: String },
    /// List users, projects and key ids (never secrets)
    List,
}

/// Runs one command and returns what belongs on stdout. `add-key` returns only the key, so
/// `KEY=$(harness-server admin add-key alice)` works; its key id goes to stderr.
pub async fn run(db: &PgPool, cmd: AdminCmd) -> anyhow::Result<String> {
    Ok(match cmd {
        AdminCmd::Migrate => {
            migrate(db).await?;
            "migrations applied\n".into()
        }
        AdminCmd::AddUser { handle } => format!("user {} created\n", add_user(db, &handle).await?),
        AdminCmd::AddKey { handle, label } => {
            let (id, key) = add_key(db, &handle, label.as_deref()).await?;
            eprintln!("key id {id} (shown once; store the key now)");
            format!("{key}\n")
        }
        AdminCmd::RevokeKey { key_id } => {
            revoke_key(db, key_id).await?;
            format!("key {key_id} revoked\n")
        }
        AdminCmd::AddProject { slug, name } => {
            let name = name.unwrap_or_else(|| slug.clone());
            format!("project {} created\n", add_project(db, &slug, &name).await?)
        }
        AdminCmd::AddMember {
            slug,
            handle,
            admin,
        } => {
            add_member(db, &slug, &handle, admin).await?;
            format!("{handle} added to {slug}\n")
        }
        AdminCmd::RemoveMember { slug, handle } => {
            remove_member(db, &slug, &handle).await?;
            format!("{handle} removed from {slug}\n")
        }
        AdminCmd::Restore { slug, name } => {
            restore(db, &slug, &name).await?;
            format!("{name} restored in {slug}\n")
        }
        AdminCmd::List => list(db).await?,
    })
}

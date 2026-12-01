create extension if not exists vector;
create schema if not exists harness;

create table harness.users (
  id uuid primary key default gen_random_uuid(),
  handle text not null unique check (handle ~ '^[a-z0-9][a-z0-9_-]{0,63}$'),
  created_at timestamptz not null default now()
);

create table harness.api_keys (
  id uuid primary key default gen_random_uuid(),
  user_id uuid not null references harness.users(id),
  key_hash bytea not null unique,
  label text,
  created_at timestamptz not null default now(),
  last_used_at timestamptz,
  revoked_at timestamptz
);

create table harness.projects (
  id uuid primary key default gen_random_uuid(),
  slug text not null unique check (slug ~ '^[a-z0-9_][a-z0-9_-]{0,63}$'),
  name text not null,
  created_at timestamptz not null default now()
);

create table harness.project_members (
  project_id uuid not null references harness.projects(id),
  user_id uuid not null references harness.users(id),
  role text not null default 'member' check (role in ('member', 'admin')),
  primary key (project_id, user_id)
);

create table harness.memories (
  id uuid primary key default gen_random_uuid(),
  project_id uuid not null references harness.projects(id),
  visibility text not null check (visibility in ('project', 'private')),
  author_id uuid not null references harness.users(id),
  name text not null check (name ~ '^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$'),
  description text not null check (length(description) between 1 and 2000),
  type text not null check (type in ('user', 'feedback', 'project', 'reference')),
  body text not null check (octet_length(body) <= 65536),
  pinned boolean not null default false,
  source text not null check (source in ('agent', 'human', 'import', 'engine')),
  revision integer not null default 1,
  fts tsvector generated always as (
    setweight(to_tsvector('english', replace(replace(name, '-', ' '), '_', ' ')), 'A') ||
    setweight(to_tsvector('english', description), 'B') ||
    setweight(to_tsvector('english', body), 'C')
  ) stored,
  embedding vector(1024),
  embedding_model text,
  superseded_by uuid references harness.memories(id),
  superseded_at timestamptz,
  archived_at timestamptz,
  archive_reason text,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index memories_project_name on harness.memories (project_id, name) where visibility = 'project';
create unique index memories_private_name on harness.memories (project_id, author_id, name) where visibility = 'private';
create index memories_fts on harness.memories using gin (fts);
create index memories_recent on harness.memories (project_id, updated_at desc);

create table harness.memory_revisions (
  id bigserial primary key,
  memory_id uuid not null references harness.memories(id),
  revision integer not null,
  description text not null,
  body text not null,
  type text not null,
  edited_by uuid not null references harness.users(id),
  source text not null,
  edited_at timestamptz not null default now(),
  unique (memory_id, revision)
);

create table harness.memory_links (
  from_memory_id uuid not null references harness.memories(id) on delete cascade,
  to_name text not null,
  primary key (from_memory_id, to_name)
);
create index memory_links_to on harness.memory_links (to_name);

create table harness.access_log (
  id bigserial primary key,
  at timestamptz not null default now(),
  user_id uuid not null references harness.users(id),
  project_id uuid references harness.projects(id),
  kind text not null check (kind in ('wakeup', 'search', 'get', 'write', 'update', 'archive')),
  query text,
  memory_ids uuid[] not null default '{}',
  source text not null
);
create index access_log_project_at on harness.access_log (project_id, at);

-- The ONE visibility rule (spec §4). Every read query calls this; nothing else builds visibility SQL.
create function harness.is_visible(
  p_project uuid, p_visibility text, p_author uuid, p_archived timestamptz, p_user uuid, p_projects uuid[]
) returns boolean language sql immutable parallel safe as $$
  select coalesce(
    p_user is not null and p_project = any(p_projects) and (p_visibility = 'project' or p_author = p_user) and p_archived is null,
    false)
$$;

insert into harness.projects (slug, name) values ('_team', 'Team-wide');

-- Tables are only reached by the server's own role; RLS with no policies blocks Supabase's Data API roles.
alter table harness.users enable row level security;
alter table harness.api_keys enable row level security;
alter table harness.projects enable row level security;
alter table harness.project_members enable row level security;
alter table harness.memories enable row level security;
alter table harness.memory_revisions enable row level security;
alter table harness.memory_links enable row level security;
alter table harness.access_log enable row level security;

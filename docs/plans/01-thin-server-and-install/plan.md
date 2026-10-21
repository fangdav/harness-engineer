# 01 — Thin server + install: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the shared Rust memory server (Postgres + pgvector, hybrid search, 5 MCP tools, wake-up block, access log) and the `harness` CLI (setup, init, doctor, search, get, import, session-start hook), deploy the server to one AWS EC2 machine against Supabase, and import the fight-stack pool.

**Architecture:** A Cargo workspace with three crates.
- `harness-core`: pure logic, no I/O.
- `harness-server`: axum + rmcp + sqlx, a library plus a binary.
- `harness-cli`: reqwest + clap.

Every read query enforces visibility through one SQL function, `harness.is_visible`. MCP tools and REST routes call the same `domain` functions. The server makes no LLM calls; Voyage is its only outbound AI call.

**Tech Stack:** Rust 1.97 (edition 2024), tokio 1.53, axum 0.8, rmcp 3.5, sqlx 0.9 (Postgres, macros, migrate), pgvector 0.4, reqwest 0.13 (rustls), clap 4.6, serde, serde_json, toml_edit 0.25, serde_yaml_ng 0.10, regex, sha2 0.11, uuid 1, chrono 0.4, thiserror 2, anyhow 1, tracing. Local Postgres via Docker `pgvector/pgvector:pg17`. One AWS EC2 machine (Docker Compose + Caddy) + Supabase Cloud Pro.

**Spec:** `docs/plans/01-thin-server-and-install/spec.md`, including §18 "Changes made during implementation planning". The architecture is in `docs/plans/00-architecture/spec.md`. Read both; this plan argues from them.

**Note on library APIs:** crate versions were checked on 2026-09-30, and the rmcp APIs were read from its v3.5.0 source. If a compile error shows a small API drift (a renamed method, for example), fix it minimally **without changing behaviour**, and note it in the task's commit message.

## Global Constraints

Copied from the spec. Every task implicitly includes these.

**Code and layout**
- Edition 2024, three crates: `harness-core` (no I/O, rule 10), `harness-server` (lib + bin), `harness-cli` (bin `harness`). Server and CLI depend on core, never on each other (rule 9).
- Use `sqlx::query!` / `query_as!` macros, **except** statements that bind or compare `vector` values, which use runtime `sqlx::query` with a one-line comment saying why. Commit `.sqlx/`.
- The gate before claiming any task done (rule 16): `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`. From Task 8 onward, also run `cargo sqlx prepare --workspace --check`.
- Commit after each task with a clear message ending in `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

**Database**
- Postgres schema `harness`. RLS enabled with no policies on every table. `vector(1024)`. `_team` project seeded by migration.
- Memory name regex: `^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$`. Description: 1–2000 characters. Body: at most 65,536 bytes.
- Every read filters through `harness.is_visible(project_id, visibility, author_id, archived_at, $user, $projects)`. Search and wake-up also add `superseded_by is null`.
- Never connect through Supabase's **transaction-mode** pooler; use a direct connection or session mode (prepared statements).

**Search, wake-up and embeddings**
- Search: top 50 keyword + top 50 vector, merged with RRF k = 60 using 1-based ranks. `limit` defaults to 10, maximum 25. `related` holds at most 3 entries, drawn from the top 3 results. Query embedding times out after 2 s; write embedding after 3 s.
- Wake-up: 3,200-character budget, pinned entries capped at half, descriptions cut at 140 characters. Ranked entries: updated in the last 14 days first, then by in-link count. Group order: feedback, project, reference, user.
- Embeddings: `voyage-4`, 1024 dimensions, `input_type` `document` for memories and `query` for searches. Backfill every 300 s in batches of 64.

**API, MCP and security**
- API keys: `hk_` + 64 hex characters, stored as SHA-256. `last_used_at` is written at most once a minute.
- Request body limit 256 KB; `/v1/import` 8 MB with batches of at most 100.
- MCP: `rmcp` Streamable HTTP at `/mcp`, `LocalSessionManager`, `allowed_hosts` taken from `HARNESS_ALLOWED_HOSTS` (default `localhost,127.0.0.1`). Exactly one server process runs.
- The server never logs keys, memory bodies or query text (rule 2), and holds no Anthropic key.
- Tests use synthetic data only (rule 3).

**CLI hook**
- 3 s total timeout, **always exits 0**, prints nothing when `HARNESS_ENGINE=1` or when no `.harness/config.toml` is found.

## Review Focus

These are inputs the spec implies but no task would otherwise test. Each has a test in the task that owns it.

1. **Concurrent edits.** Two `memory_update` calls with the same `base_revision` at the same moment must produce exactly one success and one "stale" error, never two successes. (Task 10: `concurrent_updates_one_wins`.)
2. **Odd search queries.** An empty or whitespace query returns "query must not be empty"; quotes, `-` and `OR` must not raise SQL errors. (Task 11: `odd_queries_do_not_error`.)
3. **Agent config files that are empty, missing or invalid JSON.** Empty or missing files are treated as `{}`. Invalid JSON aborts `setup` **without writing**, so the user's file is never clobbered. (Task 7: `invalid_json_is_rejected_not_overwritten`; Task 18: `setup_aborts_on_invalid_settings`.)
4. **The hook getting junk stdin, a missing `cwd`, or no credentials.** It prints nothing or a one-line note, and exits 0. (Task 17: `hook_tolerates_junk_input`.)
5. **Import files with bad names, missing types or planted secrets.** Each is reported per file, and the rest of the batch still imports. (Task 19: `import_reports_bad_files_and_continues`.)

---

## File Structure

```
Cargo.toml                         # workspace
compose.yaml                       # local pgvector Postgres on :5433
.env.example                       # DATABASE_URL for sqlx macros + tests
.github/workflows/ci.yml           # gate + db tests
migrations/0001_init.sql           # schema, is_visible(), _team seed, RLS
.sqlx/                             # offline query cache (generated)
crates/harness-core/src/
  lib.rs
  types.rs          # MemoryType, Visibility, Source; validate_*; constants
  secrets.rs        # scan() → Vec<Finding>
  links.rs          # extract_links()
  rrf.rs            # rrf_merge()
  wakeup.rs         # WakeupEntry, pack_wakeup()
  frontmatter.rs    # parse_memory_file(), parse_project_config()
  agent_config.rs   # JSON hook merge, Codex TOML merge, shell-profile block
crates/harness-server/src/
  lib.rs, main.rs   # lib for tests; bin: `serve` | `admin …`
  state.rs          # AppState { db, embedder }
  domain/mod.rs     # Actor, Scope, scope_for(), DomainError
  domain/memories.rs, domain/search.rs, domain/wakeup.rs
  adapters/mod.rs, adapters/embed.rs (Embedder enum), adapters/db/{mod,memories,access}.rs
  admin.rs          # admin library fns + clap subcommands
  auth.rs           # generate_key, hash_key, auth_middleware
  http/mod.rs (router), http/v1.rs
  mcp.rs            # HarnessMcp: 5 tools
  backfill.rs
crates/harness-server/tests/
  common/mod.rs, scope.rs, memories.rs, update.rs, search.rs, wakeup.rs, auth.rs, http.rs, mcp.rs, backfill.rs
crates/harness-cli/src/
  main.rs, paths.rs, settings.rs, client.rs
  commands/{mod,setup,init,doctor,search,import,hook}.rs
Dockerfile, .dockerignore
deploy/                            # compose.yaml + Caddyfile for the AWS machine
```

---

### Task 1: Workspace scaffold, local database, CI

**Files:**
- Create: `Cargo.toml`, `compose.yaml`, `.env.example`, `.github/workflows/ci.yml`
- Create: `crates/harness-core/Cargo.toml`, `crates/harness-core/src/lib.rs`
- Create: `crates/harness-server/Cargo.toml`, `crates/harness-server/src/lib.rs`, `crates/harness-server/src/main.rs`
- Create: `crates/harness-cli/Cargo.toml`, `crates/harness-cli/src/main.rs`
- Modify: `.gitignore` (add `.env`; `/target` is already there)

**Interfaces:**
- Produces: a workspace where `cargo test --workspace` runs; a local Postgres at `postgres://harness:harness@localhost:5433/harness`.

- [ ] **Step 1: Start Docker and install sqlx-cli**

Run: `open -a Docker` and wait until `docker info` succeeds. On 2026-09-30 the daemon was not running.
Run: `cargo install sqlx-cli --version ^0.9 --no-default-features --features rustls,postgres`
Expected: `sqlx --version` prints `sqlx-cli 0.9.x`.

- [ ] **Step 2: Write the workspace manifest**

`Cargo.toml`:
```toml
[workspace]
resolver = "3"
members = ["crates/harness-core", "crates/harness-server", "crates/harness-cli"]

[workspace.package]
edition = "2024"
version = "0.1.0"

[workspace.dependencies]
anyhow = "1"
thiserror = "2"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
serde_yaml_ng = "0.10"
schemars = "1"
uuid = { version = "1", features = ["v4", "serde"] }
chrono = { version = "0.4", features = ["serde"] }
regex = "1"
toml_edit = "0.25"
tokio = { version = "1", features = ["full"] }
axum = "0.8"
http = "1"
tower = { version = "0.5", features = ["util"] }
sqlx = { version = "0.9", default-features = false, features = ["runtime-tokio", "tls-rustls", "postgres", "macros", "migrate", "uuid", "chrono", "json"] }
pgvector = { version = "0.4", features = ["sqlx"] }
rmcp = { version = "3.5", features = ["server", "macros", "transport-streamable-http-server", "schemars"] }
reqwest = { version = "0.13", default-features = false, features = ["json", "rustls"] }
clap = { version = "4", features = ["derive", "env"] }
sha2 = "0.11"
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter", "json"] }
tempfile = "3"
dirs = "7"
harness-core = { path = "crates/harness-core" }
```

- [ ] **Step 3: Write the three crate manifests and stub sources**

`crates/harness-core/Cargo.toml`:
```toml
[package]
name = "harness-core"
edition.workspace = true
version.workspace = true

[dependencies]
serde.workspace = true
serde_json.workspace = true
serde_yaml_ng.workspace = true
schemars.workspace = true
regex.workspace = true
toml_edit.workspace = true
```

`crates/harness-core/src/lib.rs`:
```rust
//! Pure logic shared by the server and the CLI. No I/O lives here (rule 10).

#[cfg(test)]
mod tests {
    #[test]
    fn workspace_builds() {}
}
```

`crates/harness-server/Cargo.toml`:
```toml
[package]
name = "harness-server"
edition.workspace = true
version.workspace = true

[dependencies]
harness-core.workspace = true
anyhow.workspace = true
thiserror.workspace = true
serde.workspace = true
serde_json.workspace = true
schemars.workspace = true
uuid.workspace = true
chrono.workspace = true
tokio.workspace = true
axum.workspace = true
http.workspace = true
sqlx.workspace = true
pgvector.workspace = true
rmcp.workspace = true
reqwest.workspace = true
clap.workspace = true
sha2.workspace = true
tracing.workspace = true
tracing-subscriber.workspace = true

[dev-dependencies]
tower.workspace = true
rmcp = { workspace = true, features = ["client", "transport-streamable-http-client-reqwest"] }
```

`crates/harness-server/src/lib.rs`: `//! harness-server library: everything the binary and the integration tests share.`
`crates/harness-server/src/main.rs`: `fn main() {}`

`crates/harness-cli/Cargo.toml`:
```toml
[package]
name = "harness-cli"
edition.workspace = true
version.workspace = true

[[bin]]
name = "harness"
path = "src/main.rs"

[dependencies]
harness-core.workspace = true
anyhow.workspace = true
serde.workspace = true
serde_json.workspace = true
toml_edit.workspace = true
tokio.workspace = true
reqwest.workspace = true
clap.workspace = true
chrono.workspace = true
dirs.workspace = true

[dev-dependencies]
tempfile.workspace = true
```
`crates/harness-cli/src/main.rs`: `fn main() {}`

- [ ] **Step 4: Local database and env**

`compose.yaml`:
```yaml
services:
  db:
    image: pgvector/pgvector:pg17
    environment:
      POSTGRES_USER: harness
      POSTGRES_PASSWORD: harness
      POSTGRES_DB: harness
    ports: ["5433:5432"]
```
`.env.example`:
```
# Copy to .env (git-ignored). sqlx macros and #[sqlx::test] read DATABASE_URL.
DATABASE_URL=postgres://harness:harness@localhost:5433/harness
```
Run: `cp .env.example .env && printf '.env\n' >> .gitignore && docker compose up -d db`
Expected: `docker compose ps` shows `db` running.

- [ ] **Step 5: CI workflow**

`.github/workflows/ci.yml`:
```yaml
name: ci
on: [push, pull_request]
jobs:
  gate:
    runs-on: ubuntu-latest
    services:
      db:
        image: pgvector/pgvector:pg17
        env: { POSTGRES_USER: harness, POSTGRES_PASSWORD: harness, POSTGRES_DB: harness }
        ports: ["5433:5432"]
        options: --health-cmd "pg_isready -U harness" --health-interval 2s --health-retries 20
    env:
      DATABASE_URL: postgres://harness:harness@localhost:5433/harness
      SQLX_OFFLINE: "true"
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
        with: { components: "rustfmt, clippy" }
      - uses: Swatinem/rust-cache@v2
      - run: cargo fmt --check
      - run: cargo clippy --all-targets -- -D warnings
      - run: cargo test --workspace
```

- [ ] **Step 6: Run the gate**

Run: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`
Expected: PASS (1 test: `workspace_builds`).

- [ ] **Step 7: Commit**

```bash
git add Cargo.toml Cargo.lock compose.yaml .env.example .gitignore .github crates
git commit -m "Scaffold Cargo workspace, local pgvector Postgres and CI"
```

---

### Task 2: Core types and validation

**Files:**
- Create: `crates/harness-core/src/types.rs`
- Modify: `crates/harness-core/src/lib.rs`

**Interfaces:**
- Produces:
  - `harness_core::types::{MemoryType, Visibility, Source}`: `Copy` enums with `as_str()`, `FromStr`, `Display`, lowercase serde, and `JsonSchema`.
  - Constants `TEAM_PROJECT: &str = "_team"`, `MAX_BODY_BYTES: usize = 65_536`, `MAX_DESCRIPTION_CHARS: usize = 2_000`.
  - `validate_name(&str) -> Result<(), String>`, `validate_description(&str) -> Result<(), String>`, `validate_body(&str) -> Result<(), String>`.

- [ ] **Step 1: Write the failing tests** at the bottom of `types.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enums_round_trip_through_strings() {
        for t in [MemoryType::User, MemoryType::Feedback, MemoryType::Project, MemoryType::Reference] {
            assert_eq!(t.as_str().parse::<MemoryType>().unwrap(), t);
        }
        assert_eq!("private".parse::<Visibility>().unwrap(), Visibility::Private);
        assert_eq!(Source::Engine.to_string(), "engine");
        assert!("bogus".parse::<Source>().is_err());
        assert_eq!(serde_json::to_string(&MemoryType::Feedback).unwrap(), "\"feedback\"");
    }

    #[test]
    fn names_follow_the_pool_charset() {
        for ok in ["alpha-mma-attribution-join-keys", "0808-card-book-tape-is-gone",
                   "autotrade-v3-perSecond-depth-lift-spent", "shrink-floor-open-below-0.40-2026-07-31", "a_b"] {
            assert!(validate_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "-leading-dash", "has space", "slash/name", "ünïcode", &"x".repeat(129)] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn description_and_body_limits() {
        assert!(validate_description("").is_err());
        assert!(validate_description(&"d".repeat(2_000)).is_ok());
        assert!(validate_description(&"d".repeat(2_001)).is_err());
        assert!(validate_body(&"b".repeat(65_536)).is_ok());
        assert!(validate_body(&"b".repeat(65_537)).is_err());
    }
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test -p harness-core`
Expected: FAIL to compile (`MemoryType` not found).

- [ ] **Step 3: Implement** in `types.rs`, above the tests:

```rust
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

pub const TEAM_PROJECT: &str = "_team";
pub const MAX_BODY_BYTES: usize = 65_536;
pub const MAX_DESCRIPTION_CHARS: usize = 2_000;

/// A closed set of lowercase string values shared by the DB, the API and the CLI.
macro_rules! str_enum {
    ($name:ident { $($variant:ident => $s:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
        #[serde(rename_all = "lowercase")]
        pub enum $name { $($variant),+ }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $s),+ }
            }
        }

        impl FromStr for $name {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, String> {
                match s {
                    $($s => Ok(Self::$variant),)+
                    other => Err(format!("unknown {}: {other}", stringify!($name))),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

str_enum!(MemoryType { User => "user", Feedback => "feedback", Project => "project", Reference => "reference" });
str_enum!(Visibility { Project => "project", Private => "private" });
str_enum!(Source { Agent => "agent", Human => "human", Import => "import", Engine => "engine" });

/// Mirrors the DB check `^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$`.
pub fn validate_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
    let rest_ok = chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if first_ok && rest_ok && name.len() <= 128 {
        Ok(())
    } else {
        Err(format!("invalid name {name:?}: use kebab-case (letters, digits, . _ -), at most 128 characters"))
    }
}

pub fn validate_description(description: &str) -> Result<(), String> {
    let n = description.chars().count();
    if (1..=MAX_DESCRIPTION_CHARS).contains(&n) {
        Ok(())
    } else {
        Err(format!("description must be 1-{MAX_DESCRIPTION_CHARS} characters (aim for under 200); got {n}"))
    }
}

pub fn validate_body(body: &str) -> Result<(), String> {
    if body.len() <= MAX_BODY_BYTES {
        Ok(())
    } else {
        Err(format!("body is {} bytes; the limit is {MAX_BODY_BYTES}", body.len()))
    }
}
```
In `lib.rs`, replace the stub test module with `pub mod types;`. The test uses `serde_json`, which is already a dependency of `harness-core`.

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test -p harness-core`
Expected: PASS (3 tests).

- [ ] **Step 5: Commit**

```bash
git add crates/harness-core
git commit -m "Add core memory types and validation"
```

---

### Task 3: Secret scanner

**Files:**
- Create: `crates/harness-core/src/secrets.rs`
- Modify: `crates/harness-core/src/lib.rs` (add `pub mod secrets;`)

**Interfaces:**
- Produces:
  - `harness_core::secrets::Finding { kind: &'static str, line: usize }` (1-based line numbers).
  - `scan(text: &str) -> Vec<Finding>`: at most one finding per line.
  - `describe(findings: &[Finding], field: &str) -> String`, for example `"looks like a GitHub token on line 3 of body: redact and retry"`. It never contains the matched value.

- [ ] **Step 1: Write the failing tests.** Every secret below is synthetic (rule 3).

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<&'static str> {
        scan(text).into_iter().map(|f| f.kind).collect()
    }

    #[test]
    fn detects_each_pattern() {
        assert_eq!(kinds("-----BEGIN RSA PRIVATE KEY-----"), ["private key block"]);
        assert_eq!(kinds("key sk-ant-api03-ABCDEFGHIJKLMNOPQRSTUVWX"), ["Anthropic API key"]);
        assert_eq!(kinds("sk-ABCDEFGHIJKLMNOPQRSTUVWXYZ123456"), ["API key (sk-)"]);
        assert_eq!(kinds("AKIAABCDEFGHIJKLMNOP"), ["AWS access key id"]);
        assert_eq!(kinds("ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"), ["GitHub token"]);
        assert_eq!(kinds("xoxb-1234567890-abcdefghij"), ["Slack token"]);
        assert_eq!(kinds(&format!("hk_{}", "a".repeat(64))), ["harness API key"]);
        assert_eq!(kinds("postgres://user:hunter2@db.example.com/x"), ["database URL with password"]);
        assert_eq!(kinds("API_KEY = 'abcdefghijklmnopqrstuvwxyz012345'"), ["credential assignment"]);
    }

    #[test]
    fn hex64_only_counts_near_key_words() {
        let hex = format!("0x{}", "ab".repeat(32));
        assert!(scan(&format!("tx hash {hex}")).is_empty(), "transaction hashes must pass");
        assert_eq!(kinds(&format!("wallet private key {hex}")), ["private key (hex)"]);
    }

    #[test]
    fn reports_line_numbers_and_never_the_value() {
        let text = "fine\nfine\nghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let f = scan(text);
        assert_eq!(f, vec![Finding { kind: "GitHub token", line: 3 }]);
        let msg = describe(&f, "body");
        assert_eq!(msg, "looks like a GitHub token on line 3 of body: redact and retry");
        assert!(!msg.contains("ghp_"));
    }

    #[test]
    fn ordinary_prose_is_clean() {
        assert!(scan("The join key is signal_intents.idempotency_key; see [[other-memory]].").is_empty());
        assert!(scan("Set the token budget to 5000 tokens per session.").is_empty());
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-core secrets`
Expected: FAIL to compile (`scan` not found).

- [ ] **Step 3: Implement**

```rust
use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub kind: &'static str,
    pub line: usize,
}

// Order matters: the first matching pattern names the finding (Anthropic before generic sk-).
static PATTERNS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    [
        ("private key block", r"-----BEGIN [A-Z ]*PRIVATE KEY-----"),
        ("Anthropic API key", r"sk-ant-[A-Za-z0-9_-]{20,}"),
        ("API key (sk-)", r"\bsk-[A-Za-z0-9]{20,}"),
        ("AWS access key id", r"\bAKIA[0-9A-Z]{16}\b"),
        ("GitHub token", r"\b(?:ghp_|gho_|ghu_|ghs_|github_pat_)[A-Za-z0-9_]{20,}"),
        ("Slack token", r"\bxox[abprs]-[A-Za-z0-9-]{10,}"),
        ("harness API key", r"\bhk_[0-9a-f]{64}\b"),
        ("database URL with password", r"postgres(?:ql)?://[^:\s/]+:[^@\s]+@"),
        ("credential assignment", r#"(?i)\b(?:api[_-]?key|secret|token|password|passwd)\b\s*[:=]\s*['"]?[A-Za-z0-9/+_\-]{24,}"#),
    ]
    .into_iter()
    .map(|(kind, re)| (kind, Regex::new(re).expect("valid secret pattern")))
    .collect()
});

static HEX64: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b0x[0-9a-fA-F]{64}\b").expect("valid"));
static KEY_WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)private|secret|\bkey\b").expect("valid"));

pub fn scan(text: &str) -> Vec<Finding> {
    text.lines()
        .enumerate()
        .filter_map(|(i, line)| {
            PATTERNS
                .iter()
                .find(|(_, re)| re.is_match(line))
                .map(|(kind, _)| *kind)
                .or_else(|| (HEX64.is_match(line) && KEY_WORDS.is_match(line)).then_some("private key (hex)"))
                .map(|kind| Finding { kind, line: i + 1 })
        })
        .collect()
}

pub fn describe(findings: &[Finding], field: &str) -> String {
    findings
        .iter()
        .map(|f| format!("looks like a {} on line {} of {field}: redact and retry", f.kind, f.line))
        .collect::<Vec<_>>()
        .join("; ")
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cargo test -p harness-core secrets`
Expected: PASS (4 tests).

- [ ] **Step 5: Commit**

```bash
git add crates/harness-core
git commit -m "Add secret scanner with hex-key context rule"
```

---

### Task 4: Link parser and RRF merge

**Files:**
- Create: `crates/harness-core/src/links.rs`, `crates/harness-core/src/rrf.rs`
- Modify: `crates/harness-core/src/lib.rs` (`pub mod links; pub mod rrf;`)

**Interfaces:**
- Produces:
  - `harness_core::links::extract_links(body: &str) -> Vec<String>`: unique, in first-seen order, valid names only.
  - `harness_core::rrf::{RRF_K: f64 = 60.0, rrf_merge<T: Clone + Eq + Hash>(lists: &[Vec<T>], limit: usize) -> Vec<(T, f64)>}`: highest score first; ties keep first-appearance order.

- [ ] **Step 1: Write the failing tests**

`links.rs` tests:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_unique_links_in_order() {
        let body = "see [[b-memory]] and [[a-memory]], again [[b-memory]]; not [[bad name]] or [[]]";
        assert_eq!(extract_links(body), vec!["b-memory", "a-memory"]);
    }

    #[test]
    fn accepts_pool_style_names() {
        assert_eq!(extract_links("[[autotrade-v3-perSecond-depth-lift-spent]]"),
                   vec!["autotrade-v3-perSecond-depth-lift-spent"]);
    }
}
```
`rrf.rs` tests:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_in_both_lists_rank_first() {
        let keyword = vec!["a", "b", "c"];
        let vector = vec!["c", "d", "a"];
        let merged: Vec<&str> = rrf_merge(&[keyword, vector], 10).into_iter().map(|(id, _)| id).collect();
        assert_eq!(merged[0], "a"); // 1/61 + 1/63
        assert_eq!(merged[1], "c"); // 1/63 + 1/61, tie broken by first appearance
        assert_eq!(merged.len(), 4);
    }

    #[test]
    fn score_uses_one_based_ranks_and_limit() {
        let merged = rrf_merge(&[vec![1, 2, 3]], 2);
        assert_eq!(merged.len(), 2);
        assert!((merged[0].1 - 1.0 / 61.0).abs() < 1e-12);
    }

    #[test]
    fn empty_lists_give_empty_result() {
        assert!(rrf_merge::<u8>(&[vec![], vec![]], 10).is_empty());
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-core links rrf`
Expected: FAIL to compile.

- [ ] **Step 3: Implement**

`links.rs`:
```rust
use regex::Regex;
use std::sync::LazyLock;

static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\[([A-Za-z0-9][A-Za-z0-9._-]{0,127})\]\]").expect("valid link pattern"));

pub fn extract_links(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for cap in LINK.captures_iter(body) {
        let name = cap[1].to_string();
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}
```
`rrf.rs`:
```rust
use std::collections::HashMap;
use std::hash::Hash;

pub const RRF_K: f64 = 60.0;

/// Reciprocal Rank Fusion: score = Σ 1 / (RRF_K + rank), with 1-based ranks.
pub fn rrf_merge<T: Clone + Eq + Hash>(lists: &[Vec<T>], limit: usize) -> Vec<(T, f64)> {
    let mut scores: HashMap<T, f64> = HashMap::new();
    let mut order: Vec<T> = Vec::new();
    for list in lists {
        for (i, id) in list.iter().enumerate() {
            let score = scores.entry(id.clone()).or_insert_with(|| {
                order.push(id.clone());
                0.0
            });
            *score += 1.0 / (RRF_K + (i + 1) as f64);
        }
    }
    let mut merged: Vec<(T, f64)> = order.into_iter().map(|id| { let s = scores[&id]; (id, s) }).collect();
    // sort_by is stable, so equal scores keep first-appearance order.
    merged.sort_by(|a, b| b.1.total_cmp(&a.1));
    merged.truncate(limit);
    merged
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cargo test -p harness-core links rrf`
Expected: PASS (5 tests).

- [ ] **Step 5: Commit**

```bash
git add crates/harness-core
git commit -m "Add link parser and reciprocal rank fusion"
```

---

### Task 5: Wake-up packer

**Files:**
- Create: `crates/harness-core/src/wakeup.rs`
- Modify: `crates/harness-core/src/lib.rs` (`pub mod wakeup;`)

**Interfaces:**
- Consumes: `types::MemoryType`
- Produces:
  - `harness_core::wakeup::WakeupEntry { name: String, description: String, memory_type: MemoryType }`.
  - Constants `WAKEUP_BUDGET: usize = 3_200` and `DESCRIPTION_CUT: usize = 140`.
  - `pack_wakeup(header: &str, pinned: &[WakeupEntry], ranked: &[WakeupEntry], budget: usize) -> String`, whose output is always at most `budget` characters.

- [ ] **Step 1: Write the failing tests**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, desc: &str, t: MemoryType) -> WakeupEntry {
        WakeupEntry { name: name.into(), description: desc.into(), memory_type: t }
    }

    #[test]
    fn small_inputs_render_everything_grouped_by_type() {
        let pinned = vec![entry("pin-a", "pinned fact", MemoryType::Project)];
        let ranked = vec![
            entry("ref-1", "a pointer", MemoryType::Reference),
            entry("fb-1", "a correction", MemoryType::Feedback),
        ];
        let out = pack_wakeup("HEADER", &pinned, &ranked, WAKEUP_BUDGET);
        assert!(out.starts_with("HEADER\n"));
        assert!(out.contains("## Pinned\n- pin-a — pinned fact\n"));
        let fb = out.find("### feedback").unwrap();
        let rf = out.find("### reference").unwrap();
        assert!(fb < rf, "feedback group comes before reference");
        assert!(!out.contains("more memories"));
    }

    #[test]
    fn never_exceeds_budget_and_reports_the_rest() {
        let ranked: Vec<_> = (0..500)
            .map(|i| entry(&format!("memory-{i}"), &"x".repeat(300), MemoryType::Project))
            .collect();
        let out = pack_wakeup("HEADER", &[], &ranked, WAKEUP_BUDGET);
        assert!(out.chars().count() <= WAKEUP_BUDGET, "len {}", out.chars().count());
        assert!(out.contains("more memories — use memory_search"));
    }

    #[test]
    fn pinned_uses_at_most_half_the_budget() {
        let pinned: Vec<_> = (0..200)
            .map(|i| entry(&format!("pin-{i}"), "pinned", MemoryType::Project))
            .collect();
        let ranked = vec![entry("recent", "still shown", MemoryType::Feedback)];
        let out = pack_wakeup("H", &pinned, &ranked, WAKEUP_BUDGET);
        assert!(out.contains("- recent — still shown"), "ranked entries are not starved by pins");
        let pinned_part = &out[..out.find("### feedback").unwrap()];
        assert!(pinned_part.chars().count() <= WAKEUP_BUDGET / 2 + 2);
    }

    #[test]
    fn long_descriptions_are_cut() {
        let ranked = vec![entry("long", &"y".repeat(500), MemoryType::Project)];
        let out = pack_wakeup("H", &[], &ranked, WAKEUP_BUDGET);
        let line = out.lines().find(|l| l.starts_with("- long")).unwrap();
        assert!(line.ends_with('…'));
        assert!(line.chars().count() <= "- long — ".chars().count() + DESCRIPTION_CUT + 1);
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-core wakeup`
Expected: FAIL to compile.

- [ ] **Step 3: Implement**

```rust
use crate::types::MemoryType;

pub const WAKEUP_BUDGET: usize = 3_200;
pub const DESCRIPTION_CUT: usize = 140;
const GROUP_ORDER: [MemoryType; 4] = [MemoryType::Feedback, MemoryType::Project, MemoryType::Reference, MemoryType::User];
const FOOTER_RESERVE: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeupEntry {
    pub name: String,
    pub description: String,
    pub memory_type: MemoryType,
}

fn line(e: &WakeupEntry) -> String {
    let desc: String = if e.description.chars().count() > DESCRIPTION_CUT {
        e.description.chars().take(DESCRIPTION_CUT).collect::<String>() + "…"
    } else {
        e.description.clone()
    };
    format!("- {} — {}\n", e.name, desc)
}

fn len(s: &str) -> usize {
    s.chars().count()
}

pub fn pack_wakeup(header: &str, pinned: &[WakeupEntry], ranked: &[WakeupEntry], budget: usize) -> String {
    let mut out = format!("{header}\n");
    let mut omitted = 0usize;

    let pinned_cap = budget / 2;
    let mut pinned_block = String::new();
    for e in pinned {
        let l = line(e);
        let candidate = if pinned_block.is_empty() { format!("## Pinned\n{l}") } else { l };
        if len(&pinned_block) + len(&candidate) <= pinned_cap {
            pinned_block.push_str(&candidate);
        } else {
            omitted += 1;
        }
    }
    out.push_str(&pinned_block);

    // Choose ranked entries in rank order until the budget (minus a footer reserve) is spent,
    // then render the chosen ones grouped by type.
    let mut chosen: Vec<&WakeupEntry> = Vec::new();
    let mut used = len(&out);
    for e in ranked {
        let cost = len(&line(e)) + if chosen.iter().any(|c| c.memory_type == e.memory_type) { 0 } else { 16 };
        if used + cost + FOOTER_RESERVE <= budget {
            used += cost;
            chosen.push(e);
        } else {
            omitted += 1;
        }
    }
    for t in GROUP_ORDER {
        let group: Vec<_> = chosen.iter().filter(|e| e.memory_type == t).collect();
        if !group.is_empty() {
            out.push_str(&format!("### {t}\n"));
            for e in group {
                out.push_str(&line(e));
            }
        }
    }
    if omitted > 0 {
        out.push_str(&format!("\n{omitted} more memories — use memory_search.\n"));
    }
    out
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cargo test -p harness-core wakeup`
Expected: PASS (4 tests). If `never_exceeds_budget` fails, raise `FOOTER_RESERVE` rather than loosening the assertion.

- [ ] **Step 5: Commit**

```bash
git add crates/harness-core
git commit -m "Add size-capped wake-up packer"
```

---

### Task 6: Frontmatter and project-config parsing

**Files:**
- Create: `crates/harness-core/src/frontmatter.rs`
- Modify: `crates/harness-core/src/lib.rs` (`pub mod frontmatter;`)

**Interfaces:**
- Consumes: `types::MemoryType`
- Produces:
  - `harness_core::frontmatter::ParsedMemory { name: String, description: String, memory_type: Option<MemoryType>, body: String, modified: Option<String> }`.
  - `parse_memory_file(text: &str) -> Result<ParsedMemory, String>`.
  - `parse_project_config(text: &str) -> Result<String, String>`, which returns the `project` slug from `.harness/config.toml`.

- [ ] **Step 1: Write the failing tests.** The fixtures mirror the pool's frontmatter shape, with invented content.

```rust
#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "---\nname: example-join-keys\ndescription: \"The only working join: a.x = b.y; obvious keys return zero rows\"\nmetadata: \n  node_type: memory\n  type: project\n  originSessionId: 00000000-0000-0000-0000-000000000000\n  modified: 2026-09-09T12:55:58.367Z\n---\n\nBody line 1 with [[other-memory]].\n";

    #[test]
    fn parses_pool_style_frontmatter() {
        let m = parse_memory_file(SAMPLE).unwrap();
        assert_eq!(m.name, "example-join-keys");
        assert!(m.description.starts_with("The only working join"));
        assert_eq!(m.memory_type, Some(MemoryType::Project));
        assert_eq!(m.modified.as_deref(), Some("2026-09-09T12:55:58.367Z"));
        assert_eq!(m.body, "Body line 1 with [[other-memory]].\n");
    }

    #[test]
    fn missing_type_is_none_not_an_error() {
        let m = parse_memory_file("---\nname: n\ndescription: d\n---\nbody").unwrap();
        assert_eq!(m.memory_type, None);
    }

    #[test]
    fn rejects_files_without_frontmatter() {
        assert!(parse_memory_file("no frontmatter here").is_err());
        assert!(parse_memory_file("---\nname: n\n(no closing fence)").is_err());
    }

    #[test]
    fn project_config() {
        assert_eq!(parse_project_config("project = \"fight-stack\"\n").unwrap(), "fight-stack");
        assert!(parse_project_config("other = 1").is_err());
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-core frontmatter`
Expected: FAIL to compile.

- [ ] **Step 3: Implement**

```rust
use crate::types::MemoryType;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMemory {
    pub name: String,
    pub description: String,
    pub memory_type: Option<MemoryType>,
    pub body: String,
    pub modified: Option<String>,
}

#[derive(Deserialize)]
struct Front {
    name: String,
    description: String,
    #[serde(default)]
    metadata: Option<Meta>,
}

#[derive(Deserialize)]
struct Meta {
    #[serde(rename = "type")]
    memory_type: Option<String>,
    modified: Option<String>,
}

pub fn parse_memory_file(text: &str) -> Result<ParsedMemory, String> {
    let rest = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")).ok_or("missing frontmatter")?;
    let end = rest.find("\n---").ok_or("unclosed frontmatter")?;
    let (yaml, after) = rest.split_at(end);
    let body = after.trim_start_matches("\n---").trim_start_matches(['\r', '\n']).to_string();
    let front: Front = serde_yaml_ng::from_str(yaml).map_err(|e| format!("bad frontmatter: {e}"))?;
    let meta = front.metadata;
    let memory_type = match meta.as_ref().and_then(|m| m.memory_type.as_deref()) {
        Some(t) => Some(t.parse::<MemoryType>()?),
        None => None,
    };
    Ok(ParsedMemory {
        name: front.name,
        description: front.description,
        memory_type,
        body,
        modified: meta.and_then(|m| m.modified),
    })
}

pub fn parse_project_config(text: &str) -> Result<String, String> {
    let doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("bad .harness/config.toml: {e}"))?;
    doc.get("project")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| "missing `project = \"<slug>\"` in .harness/config.toml".into())
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cargo test -p harness-core frontmatter`
Expected: PASS (4 tests).

- [ ] **Step 5: Commit**

```bash
git add crates/harness-core
git commit -m "Parse memory frontmatter and project config"
```

---

### Task 7: Agent config merging (hooks JSON, Codex TOML, shell block)

**Files:**
- Create: `crates/harness-core/src/agent_config.rs`
- Modify: `crates/harness-core/src/lib.rs` (`pub mod agent_config;`)

**Interfaces:**
- Produces:
  - `parse_json_config(text: &str) -> Result<serde_json::Value, String>`: empty or whitespace text gives `{}`; invalid JSON gives `Err`.
  - `add_session_start_hook(doc: &mut serde_json::Value, command: &str) -> Result<bool, String>`: returns `true` if it changed the doc. It works for both Claude `settings.json` and Codex `hooks.json`, which share `{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":…,"timeout":5}]}]}}`.
  - `has_session_start_hook(doc: &serde_json::Value, command: &str) -> bool`.
  - `add_codex_mcp_server(doc: &mut toml_edit::DocumentMut, url: &str) -> bool`: sets `[mcp_servers.harness]` to `url = <url>` and `bearer_token_env_var = "HARNESS_API_KEY"`.
  - `has_codex_mcp_server(doc: &toml_edit::DocumentMut) -> bool`.
  - Constants `SHELL_BLOCK_START = "# >>> harness >>>"` and `SHELL_BLOCK_END = "# <<< harness <<<"`.
  - `upsert_shell_block(profile: &str, body: &str) -> String`.

- [ ] **Step 1: Write the failing tests.** The fixtures mirror real config shapes with invented values.

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CMD: &str = "/usr/local/bin/harness hook session-start";

    #[test]
    fn adds_hook_and_preserves_existing_hooks() {
        let mut doc = parse_json_config(r#"{"model":"x","hooks":{"Stop":[{"hooks":[{"type":"command","command":"reindex"}]}]}}"#).unwrap();
        assert!(add_session_start_hook(&mut doc, CMD).unwrap());
        assert_eq!(doc["model"], "x");
        assert_eq!(doc["hooks"]["Stop"][0]["hooks"][0]["command"], "reindex");
        assert_eq!(doc["hooks"]["SessionStart"][0]["hooks"][0],
                   json!({"type":"command","command":CMD,"timeout":5}));
    }

    #[test]
    fn adding_twice_is_idempotent() {
        let mut doc = parse_json_config("").unwrap();
        assert!(add_session_start_hook(&mut doc, CMD).unwrap());
        assert!(!add_session_start_hook(&mut doc, CMD).unwrap());
        assert_eq!(doc["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        assert!(has_session_start_hook(&doc, CMD));
    }

    #[test]
    fn invalid_json_is_rejected_not_overwritten() {
        assert!(parse_json_config("{ not json").is_err());
        let mut wrong_shape = json!({"hooks": "oops"});
        assert!(add_session_start_hook(&mut wrong_shape, CMD).is_err());
        assert_eq!(wrong_shape, json!({"hooks": "oops"}), "doc untouched on error");
    }

    #[test]
    fn codex_mcp_server_is_merged_preserving_other_tables() {
        let mut doc: toml_edit::DocumentMut = "model = \"gpt\"\n\n[projects.\"/x\"]\ntrust_level = \"trusted\"\n".parse().unwrap();
        assert!(add_codex_mcp_server(&mut doc, "https://h.example/mcp"));
        assert!(!add_codex_mcp_server(&mut doc, "https://h.example/mcp"));
        let s = doc.to_string();
        assert!(s.contains("trust_level = \"trusted\""));
        assert!(s.contains("[mcp_servers.harness]"));
        assert!(s.contains("bearer_token_env_var = \"HARNESS_API_KEY\""));
        assert!(has_codex_mcp_server(&doc));
    }

    #[test]
    fn shell_block_is_appended_then_replaced() {
        let once = upsert_shell_block("export A=1\n", "export HARNESS_API_KEY=old");
        assert!(once.starts_with("export A=1\n"));
        let twice = upsert_shell_block(&once, "export HARNESS_API_KEY=new");
        assert_eq!(twice.matches(SHELL_BLOCK_START).count(), 1);
        assert!(twice.contains("new") && !twice.contains("old"));
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-core agent_config`
Expected: FAIL to compile.

- [ ] **Step 3: Implement**

```rust
use serde_json::{Value, json};

pub const SHELL_BLOCK_START: &str = "# >>> harness >>>";
pub const SHELL_BLOCK_END: &str = "# <<< harness <<<";

pub fn parse_json_config(text: &str) -> Result<Value, String> {
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(text).map_err(|e| format!("not valid JSON ({e}); fix the file by hand, nothing was written"))
}

fn session_start(doc: &Value) -> Option<&Vec<Value>> {
    doc.get("hooks")?.get("SessionStart")?.as_array()
}

pub fn has_session_start_hook(doc: &Value, command: &str) -> bool {
    session_start(doc).is_some_and(|groups| {
        groups.iter().any(|g| {
            g.get("hooks").and_then(Value::as_array).is_some_and(|hs| hs.iter().any(|h| h["command"] == command))
        })
    })
}

pub fn add_session_start_hook(doc: &mut Value, command: &str) -> Result<bool, String> {
    // Validate the whole shape before mutating, so an error leaves the doc untouched.
    let obj = doc.as_object().ok_or("expected a JSON object at the top level")?;
    if let Some(h) = obj.get("hooks") {
        let h = h.as_object().ok_or("`hooks` is not an object")?;
        if let Some(s) = h.get("SessionStart") {
            s.as_array().ok_or("`hooks.SessionStart` is not an array")?;
        }
    }
    if has_session_start_hook(doc, command) {
        return Ok(false);
    }
    let hooks = doc.as_object_mut().expect("checked").entry("hooks").or_insert_with(|| json!({}));
    let groups = hooks.as_object_mut().expect("checked").entry("SessionStart").or_insert_with(|| json!([]));
    groups
        .as_array_mut()
        .expect("checked")
        .push(json!({"hooks": [{"type": "command", "command": command, "timeout": 5}]}));
    Ok(true)
}

pub fn has_codex_mcp_server(doc: &toml_edit::DocumentMut) -> bool {
    doc.get("mcp_servers").and_then(|t| t.get("harness")).is_some()
}

pub fn add_codex_mcp_server(doc: &mut toml_edit::DocumentMut, url: &str) -> bool {
    let current = doc
        .get("mcp_servers")
        .and_then(|t| t.get("harness"))
        .map(|h| (h.get("url").and_then(|v| v.as_str()).map(str::to_string),
                  h.get("bearer_token_env_var").and_then(|v| v.as_str()).map(str::to_string)));
    if current == Some((Some(url.to_string()), Some("HARNESS_API_KEY".to_string()))) {
        return false;
    }
    let servers = doc.entry("mcp_servers").or_insert(toml_edit::table());
    if let Some(t) = servers.as_table_mut() {
        t.set_implicit(true);
    }
    servers["harness"]["url"] = toml_edit::value(url);
    servers["harness"]["bearer_token_env_var"] = toml_edit::value("HARNESS_API_KEY");
    true
}

pub fn upsert_shell_block(profile: &str, body: &str) -> String {
    let block = format!("{SHELL_BLOCK_START}\n{body}\n{SHELL_BLOCK_END}");
    match (profile.find(SHELL_BLOCK_START), profile.find(SHELL_BLOCK_END)) {
        (Some(s), Some(e)) if e > s => {
            format!("{}{}{}", &profile[..s], block, &profile[e + SHELL_BLOCK_END.len()..])
        }
        _ => {
            let sep = if profile.is_empty() || profile.ends_with('\n') { "" } else { "\n" };
            format!("{profile}{sep}\n{block}\n")
        }
    }
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cargo test -p harness-core agent_config`
Expected: PASS (5 tests).

- [ ] **Step 5: Run the full gate and commit**

Run: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`
Expected: PASS.
```bash
git add crates/harness-core
git commit -m "Add agent config merging for hooks, Codex MCP and shell profile"
```

---

### Task 8: Schema migration, server skeleton, Scope and `is_visible`

**Files:**
- Create: `migrations/0001_init.sql`
- Create: `crates/harness-server/src/{state.rs, admin.rs}`, `src/domain/mod.rs`, `src/adapters/{mod.rs, embed.rs}`, `src/adapters/db/mod.rs`
- Modify: `crates/harness-server/src/lib.rs`
- Test: `crates/harness-server/tests/common/mod.rs`, `crates/harness-server/tests/scope.rs`

**Interfaces:**
- Consumes: `harness_core::types::{Source, TEAM_PROJECT}`
- Produces:
  - `state::AppState { pub db: PgPool, pub embedder: Embedder }` (`Clone`).
  - `adapters::embed::{Embedder (Fake | Disabled; Voyage added in Task 14), Kind, EmbedError, EMBED_DIM = 1024, fake_vector(&str) -> Vec<f32>}`, with `Embedder::model(&self) -> &str` and `async Embedder::embed(&self, texts: &[String], kind: Kind) -> Result<Vec<Vec<f32>>, EmbedError>`.
  - `domain::{Actor { user_id: Uuid, handle: String, source: Source }, Scope { user_id, project_id, project_slug: String, team_id }, Scope::read_ids(&self) -> Vec<Uuid>, scope_for(db: &PgPool, user_id: Uuid, slug: &str) -> Result<Scope, DomainError>, DomainError}`.
  - `admin::{add_user(db, handle) -> anyhow::Result<Uuid>, add_project(db, slug, name) -> anyhow::Result<Uuid>, add_member(db, slug, handle, admin: bool) -> anyhow::Result<()>, remove_member(db, slug, handle) -> anyhow::Result<()>}`.
  - SQL: `harness.is_visible(project uuid, visibility text, author uuid, archived timestamptz, user uuid, projects uuid[]) -> boolean`.

- [ ] **Step 1: Write the migration**

`migrations/0001_init.sql`:
```sql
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
  select p_project = any(p_projects) and (p_visibility = 'project' or p_author = p_user) and p_archived is null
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
```
Run: `sqlx migrate run`
Expected: `Applied 1/migrate init`.

- [ ] **Step 2: Write the shared test seed and the failing Scope tests**

`crates/harness-server/tests/common/mod.rs`:
```rust
#![allow(dead_code)]
use harness_core::types::Source;
use harness_server::{admin, adapters::embed::Embedder, domain::{Actor, Scope, scope_for}, state::AppState};
use sqlx::PgPool;

pub struct Seed {
    pub state: AppState,
    pub alice: Actor, // member of fight-stack
    pub bob: Actor,   // member of fight-stack
    pub carol: Actor, // member of other, NOT fight-stack
}

impl Seed {
    pub async fn scope(&self, who: &Actor, slug: &str) -> Scope {
        scope_for(&self.state.db, who.user_id, slug).await.unwrap()
    }
}

fn actor(user_id: uuid::Uuid, handle: &str) -> Actor {
    Actor { user_id, handle: handle.into(), source: Source::Agent }
}

pub async fn seed(db: PgPool) -> Seed {
    let a = admin::add_user(&db, "alice").await.unwrap();
    let b = admin::add_user(&db, "bob").await.unwrap();
    let c = admin::add_user(&db, "carol").await.unwrap();
    admin::add_project(&db, "fight-stack", "Fight stack").await.unwrap();
    admin::add_project(&db, "other", "Other").await.unwrap();
    admin::add_member(&db, "fight-stack", "alice", false).await.unwrap();
    admin::add_member(&db, "fight-stack", "bob", false).await.unwrap();
    admin::add_member(&db, "other", "carol", false).await.unwrap();
    Seed {
        state: AppState { db, embedder: Embedder::Fake },
        alice: actor(a, "alice"),
        bob: actor(b, "bob"),
        carol: actor(c, "carol"),
    }
}
```
Integration tests can use the crate's normal dependencies (`uuid`, `chrono`, `axum`, `harness-core`), so no extra dev-dependencies are needed.

`crates/harness-server/tests/scope.rs`:
```rust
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
    assert!(matches!(scope_for(db, s.carol.user_id, "fight-stack").await, Err(DomainError::NotMember(_))));
    assert!(matches!(scope_for(db, s.alice.user_id, "nope").await, Err(DomainError::UnknownProject(_))));
    assert!(matches!(scope_for(db, s.alice.user_id, "  ").await, Err(DomainError::MissingProject)));
}

#[sqlx::test(migrations = "../../migrations")]
async fn is_visible_truth_table(db: PgPool) {
    let (p, q, me, other) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4(), uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let cases = [
        (p, "project", other, false, true),  // project memory in my project
        (p, "private", me, false, true),     // my private memory
        (p, "private", other, false, false), // someone else's private memory
        (q, "project", other, false, false), // a project I can't read
        (p, "project", me, true, false),     // archived
    ];
    for (project, vis, author, archived, expected) in cases {
        let got: bool = sqlx::query_scalar(
            "select harness.is_visible($1, $2, $3, case when $4 then now() end, $5, $6)")
            .bind(project).bind(vis).bind(author).bind(archived).bind(me).bind(vec![p])
            .fetch_one(&db).await.unwrap();
        assert_eq!(got, expected, "{vis} archived={archived}");
    }
}
```

- [ ] **Step 3: Run to verify failure**

Run: `cargo test -p harness-server --test scope`
Expected: FAIL to compile (`harness_server::admin` not found).

- [ ] **Step 4: Implement the skeleton**

`crates/harness-server/src/lib.rs`:
```rust
//! harness-server library: everything the binary and the integration tests share.
pub mod adapters;
pub mod admin;
pub mod domain;
pub mod state;
```
`src/state.rs`:
```rust
use crate::adapters::embed::Embedder;
use sqlx::PgPool;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub embedder: Embedder,
}
```
`src/adapters/mod.rs`: `pub mod db;\npub mod embed;`
`src/adapters/db/mod.rs`: `//! All SQL lives under this module (rule 11). Reads always go through harness.is_visible.`

`src/adapters/embed.rs`:
```rust
pub const EMBED_DIM: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Document,
    Query,
}

#[derive(Debug, thiserror::Error)]
pub enum EmbedError {
    #[error("embeddings disabled (no VOYAGE_API_KEY)")]
    Disabled,
    #[error("embedding request failed: {0}")]
    Request(String),
}

/// `Fake` is deterministic bag-of-words hashing for tests and local development.
/// `Disabled` makes search fall back to keyword-only.
#[derive(Clone)]
pub enum Embedder {
    Fake,
    Disabled,
}

impl Embedder {
    pub fn model(&self) -> &str {
        match self {
            Embedder::Fake => "fake-bow-1024",
            Embedder::Disabled => "disabled",
        }
    }

    pub async fn embed(&self, texts: &[String], _kind: Kind) -> Result<Vec<Vec<f32>>, EmbedError> {
        match self {
            Embedder::Fake => Ok(texts.iter().map(|t| fake_vector(t)).collect()),
            Embedder::Disabled => Err(EmbedError::Disabled),
        }
    }
}

fn fnv1a(word: &str) -> u64 {
    word.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

pub fn fake_vector(text: &str) -> Vec<f32> {
    let mut v = vec![0f32; EMBED_DIM];
    for word in text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        v[(fnv1a(&word.to_lowercase()) % EMBED_DIM as u64) as usize] += 1.0;
    }
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm == 0.0 {
        v[0] = 1.0;
    } else {
        v.iter_mut().for_each(|x| *x /= norm);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cos(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).map(|(x, y)| x * y).sum()
    }

    #[test]
    fn fake_vectors_are_unit_length_and_word_sensitive() {
        let a = fake_vector("armed but no orders");
        let b = fake_vector("why are orders not firing");
        let c = fake_vector("kalshi rsa signing");
        assert!((cos(&a, &a) - 1.0).abs() < 1e-5);
        assert!(cos(&a, &b) > cos(&a, &c), "shared word 'orders' makes a and b closer");
        assert_eq!(a.len(), EMBED_DIM);
    }
}
```

`src/domain/mod.rs`:
```rust
use harness_core::types::{Source, TEAM_PROJECT};
use sqlx::PgPool;
use uuid::Uuid;

/// Who is calling: resolved from the API key by the auth middleware.
#[derive(Debug, Clone)]
pub struct Actor {
    pub user_id: Uuid,
    pub handle: String,
    pub source: Source,
}

/// The project a call targets plus `_team`. Reads use `read_ids()`; writes go to `project_id`.
#[derive(Debug, Clone)]
pub struct Scope {
    pub user_id: Uuid,
    pub project_id: Uuid,
    pub project_slug: String,
    pub team_id: Uuid,
}

impl Scope {
    pub fn read_ids(&self) -> Vec<Uuid> {
        if self.project_id == self.team_id { vec![self.project_id] } else { vec![self.project_id, self.team_id] }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DomainError {
    #[error("pass `project` from the session-start note (e.g. `fight-stack`)")]
    MissingProject,
    #[error("unknown project {0}")]
    UnknownProject(String),
    #[error("not a member of {0}")]
    NotMember(String),
    #[error("no memory named {0} in {1}")]
    NotFound(String, String),
    #[error("archived: restore via admin")]
    Archived,
    #[error("name exists: use memory_update")]
    NameExists,
    #[error("stale: current revision is {0}; call memory_get, merge, retry")]
    Stale(i32),
    #[error("supersedes target {0} not found")]
    SupersedeTargetMissing(String),
    #[error("query must not be empty")]
    EmptyQuery,
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

pub async fn scope_for(db: &PgPool, user_id: Uuid, slug: &str) -> Result<Scope, DomainError> {
    let slug = slug.trim();
    if slug.is_empty() {
        return Err(DomainError::MissingProject);
    }
    let row = sqlx::query!(
        r#"select p.id,
                  exists(select 1 from harness.project_members m where m.project_id = p.id and m.user_id = $2) as "member!"
           from harness.projects p where p.slug = $1"#,
        slug,
        user_id
    )
    .fetch_optional(db)
    .await?
    .ok_or_else(|| DomainError::UnknownProject(slug.to_string()))?;
    if !row.member {
        return Err(DomainError::NotMember(slug.to_string()));
    }
    let team_id = sqlx::query_scalar!("select id from harness.projects where slug = $1", TEAM_PROJECT)
        .fetch_one(db)
        .await?;
    Ok(Scope { user_id, project_id: row.id, project_slug: slug.to_string(), team_id })
}
```

`src/admin.rs` (library functions; the clap commands come in Task 13):
```rust
use anyhow::{Context, bail};
use harness_core::types::TEAM_PROJECT;
use sqlx::PgPool;
use uuid::Uuid;

/// Creates a user and adds them to `_team`, so team-wide memory is visible to everyone.
pub async fn add_user(db: &PgPool, handle: &str) -> anyhow::Result<Uuid> {
    let mut tx = db.begin().await?;
    let id = sqlx::query_scalar!("insert into harness.users (handle) values ($1) returning id", handle)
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
    Ok(sqlx::query_scalar!("insert into harness.projects (slug, name) values ($1, $2) returning id", slug, name)
        .fetch_one(db)
        .await
        .with_context(|| format!("creating project {slug}"))?)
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
    sqlx::query!(
        r#"delete from harness.project_members m using harness.projects p, harness.users u
           where m.project_id = p.id and m.user_id = u.id and p.slug = $1 and u.handle = $2"#,
        slug,
        handle
    )
    .execute(db)
    .await?;
    Ok(())
}
```

- [ ] **Step 5: Run to verify pass**

Run: `cargo test -p harness-server`
Expected: PASS (4 scope tests + 1 embed unit test).

- [ ] **Step 6: Prepare the offline cache, run the gate, commit**

Run: `cargo sqlx prepare --workspace && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`
Expected: PASS, and `.sqlx/` now contains query JSON files.
```bash
git add migrations crates/harness-server .sqlx
git commit -m "Add schema, is_visible rule, Scope and admin user/project functions"
```

---

### Task 9: Write and get memories (links, backlinks, secrets, access log)

**Files:**
- Create: `crates/harness-server/src/adapters/db/memories.rs`, `src/adapters/db/access.rs`, `src/domain/memories.rs`
- Modify: `src/adapters/db/mod.rs` (`pub mod access; pub mod memories;`), `src/domain/mod.rs` (`pub mod memories;`)
- Test: `crates/harness-server/tests/memories.rs`

**Interfaces:**
- Consumes:
  - `harness_core::{types::*, secrets::{scan, describe}, links::extract_links}`
  - `domain::{Actor, Scope, DomainError}`
  - `AppState`, `Embedder`, `Kind`
- Produces:
  - `adapters::db::access::{AccessKind (Wakeup|Search|Get|Write|Update|Archive), log_access(db, user_id, project_id: Option<Uuid>, kind, query: Option<&str>, memory_ids: &[Uuid], source: Source) -> sqlx::Result<()>}`.
  - `adapters::db::memories::{MemoryRow, LinkRow { name: String, description: Option<String> }, NewMemory, visible_name_exists, find_visible_id, insert, mark_superseded, replace_links, store_embedding, find_by_name, archived_exists, links_of, backlinks_of}`.
  - `domain::memories::{WriteInput, WriteOutput { name, revision }, LinkRef { name, description: Option<String> }, MemoryView, write(state, scope, actor, WriteInput) -> Result<WriteOutput, DomainError>, get(state, scope, actor, name: &str) -> Result<MemoryView, DomainError>, embedding_text(name, description, body) -> String, embed_and_store(state, id, text)}`.

- [ ] **Step 1: Write the failing tests**

`crates/harness-server/tests/memories.rs`:
```rust
mod common;
use harness_core::types::{MemoryType, Visibility};
use harness_server::domain::{DomainError, memories::{self, LinkRef, WriteInput}};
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

#[sqlx::test(migrations = "../../migrations")]
async fn write_then_get_round_trip(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    let out = memories::write(&s.state, &a, &s.alice, input("join-keys", "use idempotency_key")).await.unwrap();
    assert_eq!((out.name.as_str(), out.revision), ("join-keys", 1));
    let b = s.scope(&s.bob, "fight-stack").await;
    let v = memories::get(&s.state, &b, &s.bob, "join-keys").await.unwrap();
    assert_eq!((v.author.as_str(), v.source.as_str(), v.revision, v.project.as_str()), ("alice", "agent", 1, "fight-stack"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn private_memories_are_invisible_to_others(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    let mut w = input("my-note", "personal");
    w.visibility = Visibility::Private;
    memories::write(&s.state, &a, &s.alice, w).await.unwrap();
    let b = s.scope(&s.bob, "fight-stack").await;
    assert!(matches!(memories::get(&s.state, &b, &s.bob, "my-note").await, Err(DomainError::NotFound(..))));
    assert!(memories::get(&s.state, &a, &s.alice, "my-note").await.is_ok());
}

#[sqlx::test(migrations = "../../migrations")]
async fn other_projects_are_invisible_but_team_is_shared(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("fs-only", "x")).await.unwrap();
    let team = s.scope(&s.alice, "_team").await;
    memories::write(&s.state, &team, &s.alice, input("team-rule", "always pnpm")).await.unwrap();
    let c = s.scope(&s.carol, "other").await;
    assert!(matches!(memories::get(&s.state, &c, &s.carol, "fs-only").await, Err(DomainError::NotFound(..))));
    assert!(memories::get(&s.state, &c, &s.carol, "team-rule").await.is_ok());
}

#[sqlx::test(migrations = "../../migrations")]
async fn duplicate_invalid_and_secret_writes_are_rejected(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("dup", "x")).await.unwrap();
    assert!(matches!(memories::write(&s.state, &a, &s.alice, input("dup", "y")).await, Err(DomainError::NameExists)));
    assert!(matches!(memories::write(&s.state, &a, &s.alice, input("bad name", "y")).await, Err(DomainError::Invalid(_))));
    let err = memories::write(&s.state, &a, &s.alice,
        input("leaky", "line one\nghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789")).await.unwrap_err();
    assert_eq!(err.to_string(), "looks like a GitHub token on line 2 of body: redact and retry");
}

#[sqlx::test(migrations = "../../migrations")]
async fn links_and_backlinks_resolve(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("a-mem", "see [[b-mem]] and [[missing-mem]]")).await.unwrap();
    memories::write(&s.state, &a, &s.alice, input("b-mem", "standalone")).await.unwrap();
    let va = memories::get(&s.state, &a, &s.alice, "a-mem").await.unwrap();
    assert_eq!(va.links, vec![
        LinkRef { name: "b-mem".into(), description: Some("about b-mem".into()) },
        LinkRef { name: "missing-mem".into(), description: None },
    ]);
    let vb = memories::get(&s.state, &a, &s.alice, "b-mem").await.unwrap();
    assert_eq!(vb.backlinks, vec![LinkRef { name: "a-mem".into(), description: Some("about a-mem".into()) }]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn writes_store_embeddings_and_log_access(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("embedded", "text")).await.unwrap();
    memories::get(&s.state, &a, &s.alice, "embedded").await.unwrap();
    let (has_vec, model): (bool, Option<String>) = sqlx::query_as(
        "select embedding is not null, embedding_model from harness.memories where name = 'embedded'")
        .fetch_one(&s.state.db).await.unwrap();
    assert!(has_vec);
    assert_eq!(model.as_deref(), Some("fake-bow-1024"));
    let kinds: Vec<String> = sqlx::query_scalar("select kind from harness.access_log order by id")
        .fetch_all(&s.state.db).await.unwrap();
    assert_eq!(kinds, ["write", "get"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn project_memory_wins_over_same_named_private_one(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    let mut p = input("shared-name", "alice private");
    p.visibility = Visibility::Private;
    memories::write(&s.state, &a, &s.alice, p).await.unwrap();
    let b = s.scope(&s.bob, "fight-stack").await;
    memories::write(&s.state, &b, &s.bob, input("shared-name", "bob project")).await.unwrap();
    let v = memories::get(&s.state, &a, &s.alice, "shared-name").await.unwrap();
    assert_eq!(v.body, "bob project");
    assert_eq!(v.note.as_deref(), Some("you also have a private memory named shared-name"));
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-server --test memories`
Expected: FAIL to compile (`domain::memories` not found).

- [ ] **Step 3: Implement the access log adapter**

`src/adapters/db/access.rs`:
```rust
use harness_core::types::Source;
use uuid::Uuid;

#[derive(Debug, Clone, Copy)]
pub enum AccessKind {
    Wakeup,
    Search,
    Get,
    Write,
    Update,
    Archive,
}

impl AccessKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Wakeup => "wakeup",
            Self::Search => "search",
            Self::Get => "get",
            Self::Write => "write",
            Self::Update => "update",
            Self::Archive => "archive",
        }
    }
}

pub async fn log_access(
    db: impl sqlx::PgExecutor<'_>,
    user_id: Uuid,
    project_id: Option<Uuid>,
    kind: AccessKind,
    query: Option<&str>,
    memory_ids: &[Uuid],
    source: Source,
) -> sqlx::Result<()> {
    sqlx::query!(
        "insert into harness.access_log (user_id, project_id, kind, query, memory_ids, source) values ($1, $2, $3, $4, $5, $6)",
        user_id,
        project_id,
        kind.as_str(),
        query,
        memory_ids,
        source.as_str()
    )
    .execute(db)
    .await?;
    Ok(())
}
```

- [ ] **Step 4: Implement the memories adapter**

`src/adapters/db/memories.rs`:
```rust
use crate::domain::Scope;
use chrono::{DateTime, Utc};
use harness_core::types::{MemoryType, Source, Visibility};
use sqlx::PgConnection;
use uuid::Uuid;

#[derive(Debug)]
pub struct MemoryRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub project_slug: String,
    pub visibility: String,
    pub author: String,
    pub name: String,
    pub description: String,
    pub memory_type: String,
    pub body: String,
    pub pinned: bool,
    pub source: String,
    pub revision: i32,
    pub superseded_by: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug)]
pub struct LinkRow {
    pub name: String,
    pub description: Option<String>,
}

pub struct NewMemory<'a> {
    pub project_id: Uuid,
    pub visibility: Visibility,
    pub author_id: Uuid,
    pub name: &'a str,
    pub description: &'a str,
    pub memory_type: MemoryType,
    pub body: &'a str,
    pub source: Source,
    pub created_at: Option<DateTime<Utc>>,
}

/// Is `name` already used by a memory the caller can see in the WRITE project?
pub async fn visible_name_exists(db: impl sqlx::PgExecutor<'_>, scope: &Scope, name: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar!(
        r#"select exists(select 1 from harness.memories m where m.name = $1
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)) as "exists!""#,
        name,
        scope.user_id,
        &[scope.project_id][..]
    )
    .fetch_one(db)
    .await
}

/// The live (not superseded) memory named `name` in the write project, project-visible first.
pub async fn find_visible_id(db: impl sqlx::PgExecutor<'_>, scope: &Scope, name: &str) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar!(
        r#"select m.id from harness.memories m where m.name = $1 and m.superseded_by is null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)
           order by (m.visibility = 'project') desc limit 1"#,
        name,
        scope.user_id,
        &[scope.project_id][..]
    )
    .fetch_optional(db)
    .await
}

pub async fn insert(conn: &mut PgConnection, m: &NewMemory<'_>) -> sqlx::Result<Uuid> {
    sqlx::query_scalar!(
        r#"insert into harness.memories (project_id, visibility, author_id, name, description, type, body, source, created_at, updated_at)
           values ($1, $2, $3, $4, $5, $6, $7, $8, coalesce($9, now()), coalesce($9, now())) returning id"#,
        m.project_id,
        m.visibility.as_str(),
        m.author_id,
        m.name,
        m.description,
        m.memory_type.as_str(),
        m.body,
        m.source.as_str(),
        m.created_at
    )
    .fetch_one(conn)
    .await
}

pub async fn mark_superseded(conn: &mut PgConnection, old_id: Uuid, new_id: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "update harness.memories set superseded_by = $2, superseded_at = now(), updated_at = now() where id = $1",
        old_id,
        new_id
    )
    .execute(conn)
    .await?;
    Ok(())
}

pub async fn replace_links(conn: &mut PgConnection, id: Uuid, links: &[String]) -> sqlx::Result<()> {
    sqlx::query!("delete from harness.memory_links where from_memory_id = $1", id).execute(&mut *conn).await?;
    sqlx::query!(
        "insert into harness.memory_links (from_memory_id, to_name) select $1, unnest($2::text[])",
        id,
        links
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn store_embedding(db: impl sqlx::PgExecutor<'_>, id: Uuid, vector: Vec<f32>, model: &str) -> sqlx::Result<()> {
    // Runtime query: sqlx macros can't type-check pgvector's `vector` parameter.
    sqlx::query("update harness.memories set embedding = $1, embedding_model = $2 where id = $3")
        .bind(pgvector::Vector::from(vector))
        .bind(model)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Up to two visible, non-archived memories with this name (superseded included), best match first.
pub async fn find_by_name(db: impl sqlx::PgExecutor<'_>, scope: &Scope, name: &str) -> sqlx::Result<Vec<MemoryRow>> {
    sqlx::query_as!(
        MemoryRow,
        r#"select m.id, m.project_id, p.slug as project_slug, m.visibility, u.handle as author, m.name, m.description,
                  m.type as memory_type, m.body, m.pinned, m.source, m.revision, s.name as "superseded_by?",
                  m.created_at, m.updated_at
           from harness.memories m
           join harness.projects p on p.id = m.project_id
           join harness.users u on u.id = m.author_id
           left join harness.memories s on s.id = m.superseded_by
           where m.name = $1 and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)
           order by (m.project_id = $4) desc, (m.visibility = 'project') desc
           limit 2"#,
        name,
        scope.user_id,
        &scope.read_ids()[..],
        scope.project_id
    )
    .fetch_all(db)
    .await
}

/// Same visibility rule, ignoring archival, then require archived: "it exists but is archived".
pub async fn archived_exists(db: impl sqlx::PgExecutor<'_>, scope: &Scope, name: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar!(
        r#"select exists(select 1 from harness.memories m where m.name = $1 and m.archived_at is not null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, null, $2, $3)) as "exists!""#,
        name,
        scope.user_id,
        &scope.read_ids()[..]
    )
    .fetch_one(db)
    .await
}

pub async fn links_of(db: impl sqlx::PgExecutor<'_>, scope: &Scope, id: Uuid) -> sqlx::Result<Vec<LinkRow>> {
    sqlx::query_as!(
        LinkRow,
        r#"select l.to_name as name,
                  (select m2.description from harness.memories m2
                   where m2.name = l.to_name and m2.superseded_by is null
                     and harness.is_visible(m2.project_id, m2.visibility, m2.author_id, m2.archived_at, $2, $3)
                   order by (m2.project_id = $4) desc limit 1) as "description?"
           from harness.memory_links l where l.from_memory_id = $1 order by l.to_name"#,
        id,
        scope.user_id,
        &scope.read_ids()[..],
        scope.project_id
    )
    .fetch_all(db)
    .await
}

pub async fn backlinks_of(db: impl sqlx::PgExecutor<'_>, scope: &Scope, name: &str) -> sqlx::Result<Vec<LinkRow>> {
    sqlx::query_as!(
        LinkRow,
        r#"select distinct m.name, m.description as "description?"
           from harness.memory_links l join harness.memories m on m.id = l.from_memory_id
           where l.to_name = $1 and m.superseded_by is null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)
           order by m.name"#,
        name,
        scope.user_id,
        &scope.read_ids()[..]
    )
    .fetch_all(db)
    .await
}
```

- [ ] **Step 5: Implement the domain functions**

`src/domain/memories.rs`:
```rust
use super::{Actor, DomainError, Scope};
use crate::adapters::db::{access::{self, AccessKind}, memories as db};
use crate::adapters::embed::Kind;
use crate::state::AppState;
use chrono::{DateTime, Utc};
use harness_core::{links::extract_links, secrets, types::*};
use serde::Serialize;
use std::time::Duration;
use uuid::Uuid;

pub struct WriteInput {
    pub name: String,
    pub description: String,
    pub memory_type: MemoryType,
    pub body: String,
    pub visibility: Visibility,
    pub supersedes: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct WriteOutput {
    pub name: String,
    pub revision: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkRef {
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct MemoryView {
    pub name: String,
    pub project: String,
    pub description: String,
    #[serde(rename = "type")]
    pub memory_type: String,
    pub visibility: String,
    pub body: String,
    pub pinned: bool,
    pub revision: i32,
    pub source: String,
    pub author: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    pub links: Vec<LinkRef>,
    pub backlinks: Vec<LinkRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

pub fn embedding_text(name: &str, description: &str, body: &str) -> String {
    format!("{name}\n{description}\n{body}")
}

fn reject_secrets(field: &str, text: &str) -> Result<(), DomainError> {
    let found = secrets::scan(text);
    if found.is_empty() { Ok(()) } else { Err(DomainError::Invalid(secrets::describe(&found, field))) }
}

pub(crate) fn check_description(description: &str) -> Result<(), DomainError> {
    validate_description(description).map_err(DomainError::Invalid)?;
    reject_secrets("description", description)
}

pub(crate) fn check_body(body: &str) -> Result<(), DomainError> {
    validate_body(body).map_err(DomainError::Invalid)?;
    reject_secrets("body", body)
}

pub(crate) fn map_unique(e: sqlx::Error) -> DomainError {
    match e.as_database_error().and_then(|d| d.code()) {
        Some(code) if code == "23505" => DomainError::NameExists,
        _ => DomainError::Db(e),
    }
}

/// Best effort: a slow or failing embedder never fails the write; the backfill task retries.
pub async fn embed_and_store(state: &AppState, id: Uuid, text: String) {
    let call = state.embedder.embed(&[text], Kind::Document);
    if let Ok(Ok(mut vectors)) = tokio::time::timeout(Duration::from_secs(3), call).await {
        if let Some(v) = vectors.pop() {
            if let Err(e) = db::store_embedding(&state.db, id, v, state.embedder.model()).await {
                tracing::warn!(error = %e, "storing embedding failed");
            }
        }
    }
}

fn refs(rows: Vec<db::LinkRow>) -> Vec<LinkRef> {
    rows.into_iter().map(|r| LinkRef { name: r.name, description: r.description }).collect()
}

pub async fn write(state: &AppState, scope: &Scope, actor: &Actor, input: WriteInput) -> Result<WriteOutput, DomainError> {
    validate_name(&input.name).map_err(DomainError::Invalid)?;
    check_description(&input.description)?;
    check_body(&input.body)?;
    if db::visible_name_exists(&state.db, scope, &input.name).await? {
        return Err(DomainError::NameExists);
    }
    let mut tx = state.db.begin().await?;
    let id = db::insert(&mut tx, &db::NewMemory {
        project_id: scope.project_id,
        visibility: input.visibility,
        author_id: actor.user_id,
        name: &input.name,
        description: &input.description,
        memory_type: input.memory_type,
        body: &input.body,
        source: actor.source,
        created_at: None,
    })
    .await
    .map_err(map_unique)?;
    if let Some(old) = &input.supersedes {
        let old_id = db::find_visible_id(&mut *tx, scope, old)
            .await?
            .ok_or_else(|| DomainError::SupersedeTargetMissing(old.clone()))?;
        db::mark_superseded(&mut tx, old_id, id).await?;
    }
    db::replace_links(&mut tx, id, &extract_links(&input.body)).await?;
    tx.commit().await?;
    embed_and_store(state, id, embedding_text(&input.name, &input.description, &input.body)).await;
    access::log_access(&state.db, actor.user_id, Some(scope.project_id), AccessKind::Write, None, &[id], actor.source).await?;
    Ok(WriteOutput { name: input.name, revision: 1 })
}

pub async fn get(state: &AppState, scope: &Scope, actor: &Actor, name: &str) -> Result<MemoryView, DomainError> {
    let mut rows = db::find_by_name(&state.db, scope, name).await?;
    if rows.is_empty() {
        return Err(if db::archived_exists(&state.db, scope, name).await? {
            DomainError::Archived
        } else {
            DomainError::NotFound(name.to_string(), scope.project_slug.clone())
        });
    }
    let note = (rows.len() == 2 && rows[1].visibility == "private")
        .then(|| format!("you also have a private memory named {name}"));
    let m = rows.remove(0);
    let links = refs(db::links_of(&state.db, scope, m.id).await?);
    let backlinks = refs(db::backlinks_of(&state.db, scope, &m.name).await?);
    access::log_access(&state.db, actor.user_id, Some(scope.project_id), AccessKind::Get, None, &[m.id], actor.source).await?;
    Ok(MemoryView {
        name: m.name,
        project: m.project_slug,
        description: m.description,
        memory_type: m.memory_type,
        visibility: m.visibility,
        body: m.body,
        pinned: m.pinned,
        revision: m.revision,
        source: m.source,
        author: m.author,
        created_at: m.created_at,
        updated_at: m.updated_at,
        superseded_by: m.superseded_by,
        links,
        backlinks,
        note,
    })
}
```

- [ ] **Step 6: Run to verify pass**

Run: `cargo test -p harness-server --test memories`
Expected: PASS (7 tests).

- [ ] **Step 7: Prepare, run the gate, commit**

Run: `cargo sqlx prepare --workspace && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`
```bash
git add crates/harness-server .sqlx
git commit -m "Write and get memories with links, backlinks, secret scan and access log"
```

---

### Task 10: Update, archive and supersede

**Files:**
- Modify: `crates/harness-server/src/adapters/db/memories.rs` (add `lock_revision`, `insert_revision`, `update_fields`, `archive`)
- Modify: `crates/harness-server/src/domain/memories.rs` (add `UpdateInput`, `update`, `archive`)
- Test: `crates/harness-server/tests/update.rs`

**Interfaces:**
- Consumes: everything from Task 9.
- Produces:
  - `domain::memories::UpdateInput { name: String, base_revision: i32, description: Option<String>, body: Option<String>, memory_type: Option<MemoryType>, pinned: Option<bool> }`.
  - `update(state, scope, actor, UpdateInput) -> Result<i32 /*new revision*/, DomainError>`.
  - `archive(state, scope, actor, name: &str, reason: &str) -> Result<(), DomainError>`.

- [ ] **Step 1: Write the failing tests**

`crates/harness-server/tests/update.rs`:
```rust
mod common;
use harness_core::types::{MemoryType, Visibility};
use harness_server::domain::{DomainError, memories::{self, UpdateInput, WriteInput}};
use sqlx::PgPool;

fn input(name: &str, body: &str) -> WriteInput {
    WriteInput { name: name.into(), description: format!("about {name}"), memory_type: MemoryType::Project,
                 body: body.into(), visibility: Visibility::Project, supersedes: None }
}

fn upd(name: &str, base: i32, body: &str) -> UpdateInput {
    UpdateInput { name: name.into(), base_revision: base, description: None, body: Some(body.into()),
                  memory_type: None, pinned: None }
}

#[sqlx::test(migrations = "../../migrations")]
async fn update_bumps_revision_and_keeps_history(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("m", "v1 body")).await.unwrap();
    assert_eq!(memories::update(&s.state, &a, &s.bob, upd("m", 1, "v2 body")).await.unwrap(), 2);
    let v = memories::get(&s.state, &a, &s.alice, "m").await.unwrap();
    assert_eq!((v.revision, v.body.as_str()), (2, "v2 body"));
    let (rev, body, by): (i32, String, String) = sqlx::query_as(
        "select r.revision, r.body, u.handle from harness.memory_revisions r join harness.users u on u.id = r.edited_by")
        .fetch_one(&s.state.db).await.unwrap();
    assert_eq!((rev, body.as_str(), by.as_str()), (1, "v1 body", "bob"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn stale_base_revision_is_rejected(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("m", "v1")).await.unwrap();
    memories::update(&s.state, &a, &s.alice, upd("m", 1, "v2")).await.unwrap();
    let err = memories::update(&s.state, &a, &s.bob, upd("m", 1, "v2-bob")).await.unwrap_err();
    assert!(matches!(err, DomainError::Stale(2)), "{err}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_updates_one_wins(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("race", "v1")).await.unwrap();
    let (x, y) = tokio::join!(
        memories::update(&s.state, &a, &s.alice, upd("race", 1, "alice wins")),
        memories::update(&s.state, &a, &s.bob, upd("race", 1, "bob wins")),
    );
    assert_eq!([x.is_ok(), y.is_ok()].iter().filter(|ok| **ok).count(), 1, "exactly one update succeeds");
    assert!(matches!(x.err().or(y.err()), Some(DomainError::Stale(2))));
}

#[sqlx::test(migrations = "../../migrations")]
async fn update_rescans_secrets_and_relinks(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("m", "no links")).await.unwrap();
    assert!(matches!(memories::update(&s.state, &a, &s.alice, upd("m", 1, "AKIAABCDEFGHIJKLMNOP")).await,
                     Err(DomainError::Invalid(_))));
    memories::update(&s.state, &a, &s.alice, upd("m", 1, "now see [[other]]")).await.unwrap();
    let v = memories::get(&s.state, &a, &s.alice, "m").await.unwrap();
    assert_eq!(v.links[0].name, "other");
}

#[sqlx::test(migrations = "../../migrations")]
async fn archive_hides_the_memory(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("old", "x")).await.unwrap();
    memories::archive(&s.state, &a, &s.alice, "old", "obsolete").await.unwrap();
    assert!(matches!(memories::get(&s.state, &a, &s.alice, "old").await, Err(DomainError::Archived)));
}

#[sqlx::test(migrations = "../../migrations")]
async fn supersede_marks_the_old_memory(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("anchor-v1", "iter-24")).await.unwrap();
    let mut w = input("anchor-v2", "iter-29");
    w.supersedes = Some("anchor-v1".into());
    memories::write(&s.state, &a, &s.alice, w).await.unwrap();
    let old = memories::get(&s.state, &a, &s.alice, "anchor-v1").await.unwrap();
    assert_eq!(old.superseded_by.as_deref(), Some("anchor-v2"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn supersede_with_missing_target_rolls_back(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    let mut w = input("new-fact", "x");
    w.supersedes = Some("does-not-exist".into());
    assert!(matches!(memories::write(&s.state, &a, &s.alice, w).await, Err(DomainError::SupersedeTargetMissing(_))));
    assert!(matches!(memories::get(&s.state, &a, &s.alice, "new-fact").await, Err(DomainError::NotFound(..))),
            "the new memory must not exist after the rollback");
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-server --test update`
Expected: FAIL to compile (`UpdateInput` not found).

- [ ] **Step 3: Add the adapter functions** (append to `adapters/db/memories.rs`):

```rust
/// Locks the row for this transaction and returns its current revision.
pub async fn lock_revision(conn: &mut PgConnection, id: Uuid) -> sqlx::Result<i32> {
    sqlx::query_scalar!("select revision from harness.memories where id = $1 for update", id)
        .fetch_one(conn)
        .await
}

/// Snapshots the CURRENT state into memory_revisions before an update.
pub async fn insert_revision(conn: &mut PgConnection, id: Uuid, edited_by: Uuid, source: Source) -> sqlx::Result<()> {
    sqlx::query!(
        r#"insert into harness.memory_revisions (memory_id, revision, description, body, type, edited_by, source)
           select id, revision, description, body, type, $2, $3 from harness.memories where id = $1"#,
        id,
        edited_by,
        source.as_str()
    )
    .execute(conn)
    .await?;
    Ok(())
}

pub async fn update_fields(
    conn: &mut PgConnection,
    id: Uuid,
    description: Option<&str>,
    body: Option<&str>,
    memory_type: Option<MemoryType>,
    pinned: Option<bool>,
) -> sqlx::Result<(i32, String, String, String)> {
    let row = sqlx::query!(
        r#"update harness.memories set
             description = coalesce($2, description), body = coalesce($3, body),
             type = coalesce($4, type), pinned = coalesce($5, pinned),
             revision = revision + 1, updated_at = now()
           where id = $1 returning revision, name, description, body"#,
        id,
        description,
        body,
        memory_type.map(|t| t.as_str()),
        pinned
    )
    .fetch_one(conn)
    .await?;
    Ok((row.revision, row.name, row.description, row.body))
}

pub async fn archive(conn: &mut PgConnection, id: Uuid, reason: &str) -> sqlx::Result<()> {
    sqlx::query!(
        "update harness.memories set archived_at = now(), archive_reason = $2, updated_at = now() where id = $1",
        id,
        reason
    )
    .execute(conn)
    .await?;
    Ok(())
}
```
Also add a variant of the target lookup that includes superseded memories, since updating a superseded memory is allowed:
```rust
pub async fn find_editable_id(db: impl sqlx::PgExecutor<'_>, scope: &Scope, name: &str) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar!(
        r#"select m.id from harness.memories m where m.name = $1
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)
           order by (m.visibility = 'project') desc limit 1"#,
        name,
        scope.user_id,
        &[scope.project_id][..]
    )
    .fetch_optional(db)
    .await
}
```

- [ ] **Step 4: Add the domain functions** (append to `domain/memories.rs`):

```rust
pub struct UpdateInput {
    pub name: String,
    pub base_revision: i32,
    pub description: Option<String>,
    pub body: Option<String>,
    pub memory_type: Option<MemoryType>,
    pub pinned: Option<bool>,
}

pub async fn update(state: &AppState, scope: &Scope, actor: &Actor, input: UpdateInput) -> Result<i32, DomainError> {
    if let Some(d) = &input.description {
        check_description(d)?;
    }
    if let Some(b) = &input.body {
        check_body(b)?;
    }
    let id = db::find_editable_id(&state.db, scope, &input.name)
        .await?
        .ok_or_else(|| DomainError::NotFound(input.name.clone(), scope.project_slug.clone()))?;
    let mut tx = state.db.begin().await?;
    // The row lock makes concurrent updates serialize: the loser sees the bumped revision.
    let current = db::lock_revision(&mut tx, id).await?;
    if current != input.base_revision {
        return Err(DomainError::Stale(current));
    }
    db::insert_revision(&mut tx, id, actor.user_id, actor.source).await?;
    let (revision, name, description, body) = db::update_fields(
        &mut tx, id, input.description.as_deref(), input.body.as_deref(), input.memory_type, input.pinned,
    )
    .await?;
    if input.body.is_some() {
        db::replace_links(&mut tx, id, &extract_links(&body)).await?;
    }
    tx.commit().await?;
    if input.body.is_some() || input.description.is_some() {
        embed_and_store(state, id, embedding_text(&name, &description, &body)).await;
    }
    access::log_access(&state.db, actor.user_id, Some(scope.project_id), AccessKind::Update, None, &[id], actor.source).await?;
    Ok(revision)
}

pub async fn archive(state: &AppState, scope: &Scope, actor: &Actor, name: &str, reason: &str) -> Result<(), DomainError> {
    let id = db::find_editable_id(&state.db, scope, name)
        .await?
        .ok_or_else(|| DomainError::NotFound(name.to_string(), scope.project_slug.clone()))?;
    let mut tx = state.db.begin().await?;
    db::archive(&mut tx, id, reason).await?;
    tx.commit().await?;
    access::log_access(&state.db, actor.user_id, Some(scope.project_id), AccessKind::Archive, None, &[id], actor.source).await?;
    Ok(())
}
```

- [ ] **Step 5: Run to verify pass**

Run: `cargo test -p harness-server --test update`
Expected: PASS (7 tests). If `concurrent_updates_one_wins` ever shows two successes, the `for update` lock is not inside the same transaction as the update. Fix that; never weaken the test.

- [ ] **Step 6: Prepare, run the gate, commit**

Run: `cargo sqlx prepare --workspace && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`
```bash
git add crates/harness-server .sqlx
git commit -m "Add optimistic-locked update, archive and atomic supersede"
```

---

### Task 11: Hybrid search

**Files:**
- Create: `crates/harness-server/src/adapters/db/search.rs`, `crates/harness-server/src/domain/search.rs`
- Modify: `src/adapters/db/mod.rs` (`pub mod search;`), `src/domain/mod.rs` (`pub mod search;`)
- Test: `crates/harness-server/tests/search.rs`

**Interfaces:**
- Consumes: `harness_core::rrf::rrf_merge`, `Embedder`/`Kind`, `access::log_access`, `domain::memories::LinkRef`
- Produces:
  - `domain::search::SearchParams { query: String, memory_type: Option<MemoryType>, limit: Option<u8> }`.
  - `SearchHit { name, project, description, memory_type: String (serialized as "type"), visibility, updated_at, snippet, score: f64 }`.
  - `SearchOutput { results: Vec<SearchHit>, related: Vec<LinkRef>, note: Option<String> }`.
  - `search(state, scope, actor, SearchParams) -> Result<SearchOutput, DomainError>`.

- [ ] **Step 1: Write the failing tests**

`crates/harness-server/tests/search.rs`:
```rust
mod common;
use harness_core::types::{MemoryType, Visibility};
use harness_server::{adapters::embed::Embedder,
    domain::{DomainError, memories::{self, WriteInput}, search::{self, SearchParams}}};
use sqlx::PgPool;

fn input(name: &str, t: MemoryType, body: &str) -> WriteInput {
    WriteInput { name: name.into(), description: format!("about {name}"), memory_type: t,
                 body: body.into(), visibility: Visibility::Project, supersedes: None }
}

fn q(query: &str) -> SearchParams {
    SearchParams { query: query.into(), memory_type: None, limit: None }
}

fn names(out: &search::SearchOutput) -> Vec<&str> {
    out.results.iter().map(|h| h.name.as_str()).collect()
}

async fn fixture(s: &common::Seed) -> harness_server::domain::Scope {
    let a = s.scope(&s.alice, "fight-stack").await;
    for (n, t, b) in [
        ("armed-but-no-orders", MemoryType::Feedback, "armed but no orders means relaunch the engine"),
        ("kalshi-rsa-signing", MemoryType::Reference, "kalshi requests are signed with rsa pss"),
        ("join-keys", MemoryType::Project, "join signal_intents on idempotency_key, see [[kalshi-rsa-signing]]"),
    ] {
        memories::write(&s.state, &a, &s.alice, input(n, t, b)).await.unwrap();
    }
    a
}

#[sqlx::test(migrations = "../../migrations")]
async fn keyword_and_meaning_both_find_results(db: PgPool) {
    let s = common::seed(db).await;
    let a = fixture(&s).await;
    let out = search::search(&s.state, &a, &s.alice, q("relaunch")).await.unwrap();
    assert_eq!(names(&out)[0], "armed-but-no-orders");
    // "firing" matches nothing by keyword; the shared word "orders" is found by the vector path.
    let out = search::search(&s.state, &a, &s.alice, q("orders firing")).await.unwrap();
    assert!(names(&out).contains(&"armed-but-no-orders"));
    assert!(out.note.is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn disabled_embedder_falls_back_to_keyword(db: PgPool) {
    let mut s = common::seed(db).await;
    let a = fixture(&s).await;
    s.state.embedder = Embedder::Disabled;
    let out = search::search(&s.state, &a, &s.alice, q("relaunch")).await.unwrap();
    assert_eq!(names(&out), ["armed-but-no-orders"]);
    assert_eq!(out.note.as_deref(), Some("keyword-only: embeddings unavailable"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn hidden_memories_never_appear(db: PgPool) {
    let s = common::seed(db).await;
    let a = fixture(&s).await;
    memories::archive(&s.state, &a, &s.alice, "kalshi-rsa-signing", "gone").await.unwrap();
    let mut private = input("alice-secret-plan", MemoryType::Project, "relaunch privately");
    private.visibility = Visibility::Private;
    memories::write(&s.state, &a, &s.alice, private).await.unwrap();
    let mut newer = input("orders-v2", MemoryType::Feedback, "relaunch is no longer needed");
    newer.supersedes = Some("armed-but-no-orders".into());
    memories::write(&s.state, &a, &s.alice, newer).await.unwrap();
    let b = s.scope(&s.bob, "fight-stack").await;
    let out = search::search(&s.state, &b, &s.bob, q("relaunch rsa")).await.unwrap();
    let got = names(&out);
    assert!(!got.contains(&"kalshi-rsa-signing"), "archived");
    assert!(!got.contains(&"alice-secret-plan"), "someone else's private");
    assert!(!got.contains(&"armed-but-no-orders"), "superseded");
    assert!(got.contains(&"orders-v2"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn type_filter_limit_and_related(db: PgPool) {
    let s = common::seed(db).await;
    let a = fixture(&s).await;
    let mut p = q("idempotency_key");
    p.memory_type = Some(MemoryType::Project);
    let out = search::search(&s.state, &a, &s.alice, p).await.unwrap();
    assert_eq!(names(&out), ["join-keys"]);
    assert!(out.related.iter().any(|r| r.name == "kalshi-rsa-signing"), "one-hop neighbour of the top hit");
    for i in 0..30 {
        memories::write(&s.state, &a, &s.alice, input(&format!("bulk-{i}"), MemoryType::Project, "bulk relaunch note")).await.unwrap();
    }
    let mut many = q("relaunch");
    many.limit = Some(100);
    assert_eq!(search::search(&s.state, &a, &s.alice, many).await.unwrap().results.len(), 25);
}

#[sqlx::test(migrations = "../../migrations")]
async fn odd_queries_do_not_error(db: PgPool) {
    let s = common::seed(db).await;
    let a = fixture(&s).await;
    for empty in ["", "   "] {
        assert!(matches!(search::search(&s.state, &a, &s.alice, q(empty)).await, Err(DomainError::EmptyQuery)));
    }
    for odd in ["\"armed but\"", "-relaunch", "rsa OR kalshi", "'; drop table harness.memories; --", "the a an"] {
        search::search(&s.state, &a, &s.alice, q(odd)).await.unwrap_or_else(|e| panic!("{odd}: {e}"));
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn searches_are_logged_with_query_and_results(db: PgPool) {
    let s = common::seed(db).await;
    let a = fixture(&s).await;
    search::search(&s.state, &a, &s.alice, q("relaunch")).await.unwrap();
    let (query, n): (Option<String>, i32) = sqlx::query_as(
        "select query, cardinality(memory_ids) from harness.access_log where kind = 'search'")
        .fetch_one(&s.state.db).await.unwrap();
    assert_eq!(query.as_deref(), Some("relaunch"));
    assert!(n >= 1);
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-server --test search`
Expected: FAIL to compile.

- [ ] **Step 3: Implement the search adapter**

`src/adapters/db/search.rs`:
```rust
use super::memories::LinkRow;
use crate::domain::Scope;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

pub struct HitRow {
    pub id: Uuid,
    pub name: String,
    pub project: String,
    pub description: String,
    pub memory_type: String,
    pub visibility: String,
    pub updated_at: DateTime<Utc>,
    pub snippet: String,
}

pub async fn keyword_ids(db: &PgPool, scope: &Scope, query: &str, memory_type: Option<&str>) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar!(
        r#"select m.id from harness.memories m, websearch_to_tsquery('english', $1) q
           where m.fts @@ q and m.superseded_by is null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)
             and ($4::text is null or m.type = $4)
           order by ts_rank_cd(m.fts, q) desc, m.updated_at desc
           limit 50"#,
        query,
        scope.user_id,
        &scope.read_ids()[..],
        memory_type
    )
    .fetch_all(db)
    .await
}

pub async fn vector_ids(db: &PgPool, scope: &Scope, vector: Vec<f32>, memory_type: Option<&str>) -> sqlx::Result<Vec<Uuid>> {
    // Runtime query: sqlx macros can't type-check pgvector's `vector` parameter.
    sqlx::query_scalar(
        r#"select m.id from harness.memories m
           where m.embedding is not null and m.superseded_by is null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)
             and ($4::text is null or m.type = $4)
           order by m.embedding <=> $1
           limit 50"#,
    )
    .bind(pgvector::Vector::from(vector))
    .bind(scope.user_id)
    .bind(scope.read_ids())
    .bind(memory_type)
    .fetch_all(db)
    .await
}

pub async fn hits(db: &PgPool, ids: &[Uuid], query: &str) -> sqlx::Result<Vec<HitRow>> {
    sqlx::query_as!(
        HitRow,
        r#"select m.id, m.name, p.slug as project, m.description, m.type as memory_type, m.visibility, m.updated_at,
                  ts_headline('english', m.body, websearch_to_tsquery('english', $2),
                              'MaxFragments=1, MaxWords=25, MinWords=8') as "snippet!"
           from harness.memories m join harness.projects p on p.id = m.project_id
           where m.id = any($1)"#,
        ids,
        query
    )
    .fetch_all(db)
    .await
}

/// Outgoing links and backlinks of `top`, visible and live, excluding `top` itself.
pub async fn neighbours(db: &PgPool, scope: &Scope, top: &[Uuid]) -> sqlx::Result<Vec<LinkRow>> {
    sqlx::query_as!(
        LinkRow,
        r#"with top as (select id, name from harness.memories where id = any($1)),
           cand as (
             select m.id from harness.memory_links l join top on top.id = l.from_memory_id
               join harness.memories m on m.name = l.to_name
             union
             select m.id from harness.memory_links l join top on top.name = l.to_name
               join harness.memories m on m.id = l.from_memory_id
           )
           select m.name, m.description as "description?"
           from cand join harness.memories m on m.id = cand.id
           where not (m.id = any($1)) and m.superseded_by is null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $2, $3)
           order by m.name limit 10"#,
        top,
        scope.user_id,
        &scope.read_ids()[..]
    )
    .fetch_all(db)
    .await
}
```

- [ ] **Step 4: Implement the search domain function**

`src/domain/search.rs`:
```rust
use super::{Actor, DomainError, Scope, memories::LinkRef};
use crate::adapters::db::{access::{self, AccessKind}, search as db};
use crate::adapters::embed::Kind;
use crate::state::AppState;
use chrono::{DateTime, Utc};
use harness_core::{rrf::rrf_merge, types::MemoryType};
use serde::Serialize;
use std::{collections::HashMap, time::Duration};

pub struct SearchParams {
    pub query: String,
    pub memory_type: Option<MemoryType>,
    pub limit: Option<u8>,
}

#[derive(Debug, Serialize)]
pub struct SearchHit {
    pub name: String,
    pub project: String,
    pub description: String,
    #[serde(rename = "type")]
    pub memory_type: String,
    pub visibility: String,
    pub updated_at: DateTime<Utc>,
    pub snippet: String,
    pub score: f64,
}

#[derive(Debug, Serialize)]
pub struct SearchOutput {
    pub results: Vec<SearchHit>,
    pub related: Vec<LinkRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

pub async fn search(state: &AppState, scope: &Scope, actor: &Actor, params: SearchParams) -> Result<SearchOutput, DomainError> {
    let query = params.query.trim();
    if query.is_empty() {
        return Err(DomainError::EmptyQuery);
    }
    let limit = params.limit.unwrap_or(10).clamp(1, 25) as usize;
    let type_filter = params.memory_type.map(|t| t.as_str());

    let keyword = db::keyword_ids(&state.db, scope, query, type_filter).await?;
    let embedded = tokio::time::timeout(Duration::from_secs(2), state.embedder.embed(&[query.to_string()], Kind::Query)).await;
    let (vector, note) = match embedded {
        Ok(Ok(mut v)) if !v.is_empty() => (db::vector_ids(&state.db, scope, v.remove(0), type_filter).await?, None),
        _ => (Vec::new(), Some("keyword-only: embeddings unavailable".to_string())),
    };

    let merged = rrf_merge(&[keyword, vector], limit);
    let ids: Vec<_> = merged.iter().map(|(id, _)| *id).collect();
    let mut rows: HashMap<_, _> = db::hits(&state.db, &ids, query).await?.into_iter().map(|r| (r.id, r)).collect();
    let results: Vec<SearchHit> = merged
        .iter()
        .filter_map(|(id, score)| rows.remove(id).map(|r| SearchHit {
            name: r.name, project: r.project, description: r.description, memory_type: r.memory_type,
            visibility: r.visibility, updated_at: r.updated_at, snippet: r.snippet, score: *score,
        }))
        .collect();

    let top = &ids[..ids.len().min(3)];
    let related = db::neighbours(&state.db, scope, top)
        .await?
        .into_iter()
        .filter(|n| !results.iter().any(|h| h.name == n.name))
        .take(3)
        .map(|n| LinkRef { name: n.name, description: n.description })
        .collect();

    access::log_access(&state.db, actor.user_id, Some(scope.project_id), AccessKind::Search, Some(query), &ids, actor.source).await?;
    Ok(SearchOutput { results, related, note })
}
```

- [ ] **Step 5: Run to verify pass**

Run: `cargo test -p harness-server --test search`
Expected: PASS (6 tests).

- [ ] **Step 6: Prepare, run the gate, commit**

Run: `cargo sqlx prepare --workspace && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`
```bash
git add crates/harness-server .sqlx
git commit -m "Add hybrid keyword + vector search with RRF and related links"
```

---

### Task 12: Wake-up block

**Files:**
- Create: `crates/harness-server/src/domain/wakeup.rs`
- Modify: `src/adapters/db/memories.rs` (add `WakeRow`, `wakeup_pinned`, `wakeup_ranked`), `src/domain/mod.rs` (`pub mod wakeup;`)
- Test: `crates/harness-server/tests/wakeup.rs`

**Interfaces:**
- Consumes: `harness_core::wakeup::{pack_wakeup, WakeupEntry, WAKEUP_BUDGET}`
- Produces: `domain::wakeup::wakeup_text(state, scope, actor) -> Result<String, DomainError>`, and `domain::wakeup::header(slug: &str) -> String`.

- [ ] **Step 1: Write the failing tests**

`crates/harness-server/tests/wakeup.rs`:
```rust
mod common;
use harness_core::{types::{MemoryType, Visibility}, wakeup::WAKEUP_BUDGET};
use harness_server::domain::{memories::{self, UpdateInput, WriteInput}, wakeup::wakeup_text};
use sqlx::PgPool;

fn input(name: &str, t: MemoryType) -> WriteInput {
    WriteInput { name: name.into(), description: format!("about {name}"), memory_type: t,
                 body: "b".into(), visibility: Visibility::Project, supersedes: None }
}

#[sqlx::test(migrations = "../../migrations")]
async fn wakeup_shows_header_pins_and_ranked_but_hides_the_rest(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, input("pinned-fact", MemoryType::Project)).await.unwrap();
    memories::update(&s.state, &a, &s.alice, UpdateInput { name: "pinned-fact".into(), base_revision: 1,
        description: None, body: None, memory_type: None, pinned: Some(true) }).await.unwrap();
    memories::write(&s.state, &a, &s.alice, input("a-correction", MemoryType::Feedback)).await.unwrap();
    memories::write(&s.state, &a, &s.alice, input("archived-one", MemoryType::Project)).await.unwrap();
    memories::archive(&s.state, &a, &s.alice, "archived-one", "x").await.unwrap();
    let team = s.scope(&s.alice, "_team").await;
    memories::write(&s.state, &team, &s.alice, input("team-wide", MemoryType::Feedback)).await.unwrap();

    let b = s.scope(&s.bob, "fight-stack").await;
    let text = wakeup_text(&s.state, &b, &s.bob).await.unwrap();
    assert!(text.contains("project `fight-stack`"));
    assert!(text.contains("Pass `project: \"fight-stack\"`"));
    assert!(text.contains("## Pinned\n- pinned-fact — about pinned-fact"));
    assert!(text.contains("- a-correction — about a-correction"));
    assert!(text.contains("- team-wide"), "team memories are included");
    assert!(!text.contains("archived-one"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn wakeup_respects_budget_and_prefers_recent(db: PgPool) {
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    for i in 0..120 {
        memories::write(&s.state, &a, &s.alice, input(&format!("note-{i:03}"), MemoryType::Project)).await.unwrap();
    }
    sqlx::query("update harness.memories set updated_at = now() - interval '30 days' where name = 'note-000'")
        .execute(&s.state.db).await.unwrap();
    let text = wakeup_text(&s.state, &a, &s.alice).await.unwrap();
    assert!(text.chars().count() <= WAKEUP_BUDGET);
    assert!(text.contains("more memories — use memory_search"));
    assert!(!text.contains("note-000"), "a 30-day-old note loses to recent ones when space runs out");
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-server --test wakeup`
Expected: FAIL to compile.

- [ ] **Step 3: Implement** (append to `adapters/db/memories.rs`):

```rust
pub struct WakeRow {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub memory_type: String,
}

pub async fn wakeup_pinned(db: impl sqlx::PgExecutor<'_>, scope: &Scope) -> sqlx::Result<Vec<WakeRow>> {
    sqlx::query_as!(
        WakeRow,
        r#"select m.id, m.name, m.description, m.type as memory_type from harness.memories m
           where m.pinned and m.superseded_by is null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $1, $2)
           order by m.updated_at desc limit 50"#,
        scope.user_id,
        &scope.read_ids()[..]
    )
    .fetch_all(db)
    .await
}

pub async fn wakeup_ranked(db: impl sqlx::PgExecutor<'_>, scope: &Scope) -> sqlx::Result<Vec<WakeRow>> {
    sqlx::query_as!(
        WakeRow,
        r#"select m.id, m.name, m.description, m.type as memory_type from harness.memories m
           where not m.pinned and m.superseded_by is null
             and harness.is_visible(m.project_id, m.visibility, m.author_id, m.archived_at, $1, $2)
           order by (m.updated_at > now() - interval '14 days') desc,
                    (select count(*) from harness.memory_links l where l.to_name = m.name) desc,
                    m.updated_at desc
           limit 200"#,
        scope.user_id,
        &scope.read_ids()[..]
    )
    .fetch_all(db)
    .await
}
```
`src/domain/wakeup.rs`:
```rust
use super::{Actor, DomainError, Scope};
use crate::adapters::db::{access::{self, AccessKind}, memories as db};
use crate::state::AppState;
use harness_core::{types::MemoryType, wakeup::{WAKEUP_BUDGET, WakeupEntry, pack_wakeup}};

pub fn header(slug: &str) -> String {
    format!(
        "Team memory (harness) — project `{slug}`.\n\
         Pass `project: \"{slug}\"` to memory tools. Search team memory before assuming how this repo works. \
         Write durable, non-obvious team facts (search first; one fact per memory). Supersede facts that are no longer true."
    )
}

fn entries(rows: &[db::WakeRow]) -> Vec<WakeupEntry> {
    rows.iter()
        .map(|r| WakeupEntry {
            name: r.name.clone(),
            description: r.description.clone(),
            memory_type: r.memory_type.parse().unwrap_or(MemoryType::Project),
        })
        .collect()
}

pub async fn wakeup_text(state: &AppState, scope: &Scope, actor: &Actor) -> Result<String, DomainError> {
    let pinned = db::wakeup_pinned(&state.db, scope).await?;
    let ranked = db::wakeup_ranked(&state.db, scope).await?;
    let text = pack_wakeup(&header(&scope.project_slug), &entries(&pinned), &entries(&ranked), WAKEUP_BUDGET);
    let ids: Vec<_> = pinned.iter().chain(&ranked).map(|r| r.id).collect();
    access::log_access(&state.db, actor.user_id, Some(scope.project_id), AccessKind::Wakeup, None, &ids, actor.source).await?;
    Ok(text)
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cargo test -p harness-server --test wakeup`
Expected: PASS (2 tests).

- [ ] **Step 5: Prepare, run the gate, commit**

Run: `cargo sqlx prepare --workspace && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`
```bash
git add crates/harness-server .sqlx
git commit -m "Add ranked, size-capped wake-up block"
```

---

### Task 13: API keys, auth middleware and admin commands

**Files:**
- Create: `crates/harness-server/src/auth.rs`
- Modify: `crates/harness-server/src/admin.rs` (add key, revoke, restore, list, migrate, `AdminCmd`, `run`), `src/lib.rs` (`pub mod auth;`), `src/main.rs`
- Test: `crates/harness-server/tests/auth.rs`

**Interfaces:**
- Consumes: `domain::Actor`, `AppState`, `harness_core::types::Source`
- Produces:
  - `auth::{generate_key() -> String, hash_key(&str) -> Vec<u8>, auth_middleware(State<AppState>, Request, Next) -> Response}`. The middleware inserts `Actor` into the request extensions.
  - `admin::{add_key(db, handle, label: Option<&str>) -> anyhow::Result<(Uuid, String)>, revoke_key(db, key_id: Uuid) -> anyhow::Result<()>, restore(db, slug, name) -> anyhow::Result<()>, list(db) -> anyhow::Result<String>, migrate(db) -> anyhow::Result<()>, AdminCmd (clap Subcommand), run(db, AdminCmd) -> anyhow::Result<()>}`.

- [ ] **Step 1: Write the failing tests**

`crates/harness-server/tests/auth.rs`:
```rust
mod common;
use axum::{Extension, Router, body::Body, http::{Request, StatusCode}, middleware::from_fn_with_state, routing::get};
use harness_server::{admin, auth::{auth_middleware, generate_key, hash_key}, domain::Actor};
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
        .route("/whoami", get(|Extension(a): Extension<Actor>| async move { format!("{} {}", a.handle, a.source) }))
        .layer(from_fn_with_state(state.clone(), auth_middleware))
        .with_state(state)
}

async fn call(app: &Router, key: Option<&str>, source: Option<&str>) -> (StatusCode, String) {
    let mut req = Request::get("/whoami");
    if let Some(k) = key { req = req.header("authorization", format!("Bearer {k}")); }
    if let Some(s) = source { req = req.header("x-harness-source", s); }
    let res = app.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
    let status = res.status();
    let body = axum::body::to_bytes(res.into_body(), 1 << 16).await.unwrap();
    (status, String::from_utf8_lossy(&body).into_owned())
}

#[sqlx::test(migrations = "../../migrations")]
async fn middleware_accepts_valid_keys_and_rejects_the_rest(db: PgPool) {
    let s = common::seed(db).await;
    let (key_id, key) = admin::add_key(&s.state.db, "alice", Some("laptop")).await.unwrap();
    let app = app(s.state.clone());
    assert_eq!(call(&app, None, None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(&app, Some("hk_nope"), None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(&app, Some(&key), None).await, (StatusCode::OK, "alice agent".into()));
    assert_eq!(call(&app, Some(&key), Some("engine")).await, (StatusCode::OK, "alice engine".into()));
    admin::revoke_key(&s.state.db, key_id).await.unwrap();
    assert_eq!(call(&app, Some(&key), None).await, (StatusCode::UNAUTHORIZED, "key revoked".into()));
}

#[sqlx::test(migrations = "../../migrations")]
async fn last_used_is_recorded(db: PgPool) {
    let s = common::seed(db).await;
    let (_, key) = admin::add_key(&s.state.db, "bob", None).await.unwrap();
    call(&app(s.state.clone()), Some(&key), None).await;
    let used: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar("select last_used_at from harness.api_keys")
        .fetch_one(&s.state.db).await.unwrap();
    assert!(used.is_some());
}

#[sqlx::test(migrations = "../../migrations")]
async fn admin_restore_and_list(db: PgPool) {
    use harness_core::types::{MemoryType, Visibility};
    use harness_server::domain::memories::{self, WriteInput};
    let s = common::seed(db).await;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, WriteInput { name: "m".into(), description: "d".into(),
        memory_type: MemoryType::Project, body: "b".into(), visibility: Visibility::Project, supersedes: None }).await.unwrap();
    memories::archive(&s.state, &a, &s.alice, "m", "oops").await.unwrap();
    admin::restore(&s.state.db, "fight-stack", "m").await.unwrap();
    assert!(memories::get(&s.state, &a, &s.alice, "m").await.is_ok());
    let listing = admin::list(&s.state.db).await.unwrap();
    assert!(listing.contains("alice") && listing.contains("fight-stack") && !listing.contains("hk_"));
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-server --test auth`
Expected: FAIL to compile.

- [ ] **Step 3: Implement `auth.rs`**

```rust
use crate::{domain::Actor, state::AppState};
use axum::{extract::{Request, State}, http::{StatusCode, header::AUTHORIZATION}, middleware::Next, response::{IntoResponse, Response}};
use harness_core::types::Source;
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// `hk_` + 64 hex characters: two UUIDv4s, which give 244 random bits from the OS RNG.
pub fn generate_key() -> String {
    format!("hk_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// A fast hash is fine: keys are high-entropy, unlike passwords.
pub fn hash_key(key: &str) -> Vec<u8> {
    Sha256::digest(key.as_bytes()).to_vec()
}

pub async fn auth_middleware(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let token = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string);
    let Some(token) = token else {
        return (StatusCode::UNAUTHORIZED, "missing bearer token").into_response();
    };
    let row = sqlx::query!(
        r#"select k.id, k.revoked_at, u.id as user_id, u.handle
           from harness.api_keys k join harness.users u on u.id = k.user_id where k.key_hash = $1"#,
        hash_key(&token)
    )
    .fetch_optional(&state.db)
    .await;
    match row {
        Ok(Some(r)) if r.revoked_at.is_some() => (StatusCode::UNAUTHORIZED, "key revoked").into_response(),
        Ok(Some(r)) => {
            let touched = sqlx::query!(
                "update harness.api_keys set last_used_at = now() where id = $1 and (last_used_at is null or last_used_at < now() - interval '1 minute')",
                r.id
            )
            .execute(&state.db)
            .await;
            if let Err(e) = touched {
                tracing::warn!(error = %e, "updating last_used_at failed");
            }
            let source = match req.headers().get("x-harness-source").and_then(|v| v.to_str().ok()) {
                Some("engine") => Source::Engine,
                _ => Source::Agent,
            };
            req.extensions_mut().insert(Actor { user_id: r.user_id, handle: r.handle, source });
            next.run(req).await
        }
        Ok(None) => (StatusCode::UNAUTHORIZED, "unknown key").into_response(),
        Err(e) => {
            tracing::error!(error = %e, "auth lookup failed");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response()
        }
    }
}
```

- [ ] **Step 4: Extend `admin.rs`** (append):

```rust
use crate::auth::{generate_key, hash_key};

pub async fn add_key(db: &PgPool, handle: &str, label: Option<&str>) -> anyhow::Result<(Uuid, String)> {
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
    let n = sqlx::query!("update harness.api_keys set revoked_at = now() where id = $1 and revoked_at is null", key_id)
        .execute(db).await?.rows_affected();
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
    .execute(db).await?.rows_affected();
    if n == 0 {
        bail!("no archived memory {name} in {slug}");
    }
    Ok(())
}

pub async fn list(db: &PgPool) -> anyhow::Result<String> {
    let mut out = String::from("users:\n");
    for r in sqlx::query!("select handle from harness.users order by handle").fetch_all(db).await? {
        out.push_str(&format!("  {}\n", r.handle));
    }
    out.push_str("projects:\n");
    for r in sqlx::query!(
        r#"select p.slug, coalesce(string_agg(u.handle, ', ' order by u.handle), '') as "members!"
           from harness.projects p left join harness.project_members m on m.project_id = p.id
           left join harness.users u on u.id = m.user_id group by p.slug order by p.slug"#
    ).fetch_all(db).await? {
        out.push_str(&format!("  {}: {}\n", r.slug, r.members));
    }
    out.push_str("keys (ids only):\n");
    for r in sqlx::query!(
        r#"select k.id, u.handle, k.label, k.revoked_at is not null as "revoked!" from harness.api_keys k
           join harness.users u on u.id = k.user_id order by u.handle, k.created_at"#
    ).fetch_all(db).await? {
        out.push_str(&format!("  {} {} {}{}\n", r.id, r.handle, r.label.unwrap_or_default(), if r.revoked { " (revoked)" } else { "" }));
    }
    Ok(out)
}

pub async fn migrate(db: &PgPool) -> anyhow::Result<()> {
    sqlx::migrate!("../../migrations").run(db).await?;
    Ok(())
}

#[derive(clap::Subcommand)]
pub enum AdminCmd {
    /// Apply database migrations
    Migrate,
    /// Create a user (auto-joins _team)
    AddUser { handle: String },
    /// Create an API key for a user; prints it ONCE
    AddKey { handle: String, #[arg(long)] label: Option<String> },
    /// Revoke an API key by id (see `list`)
    RevokeKey { key_id: Uuid },
    /// Create a project
    AddProject { slug: String, #[arg(long)] name: Option<String> },
    /// Add a user to a project
    AddMember { slug: String, handle: String, #[arg(long)] admin: bool },
    /// Remove a user from a project
    RemoveMember { slug: String, handle: String },
    /// Un-archive a memory
    Restore { slug: String, name: String },
    /// List users, projects and key ids (never secrets)
    List,
}

pub async fn run(db: &PgPool, cmd: AdminCmd) -> anyhow::Result<()> {
    match cmd {
        AdminCmd::Migrate => migrate(db).await?,
        AdminCmd::AddUser { handle } => println!("user {} created", add_user(db, &handle).await?),
        AdminCmd::AddKey { handle, label } => {
            let (id, key) = add_key(db, &handle, label.as_deref()).await?;
            println!("key id {id}\n{key}\n(shown once; store it now)");
        }
        AdminCmd::RevokeKey { key_id } => revoke_key(db, key_id).await?,
        AdminCmd::AddProject { slug, name } => {
            let name = name.unwrap_or_else(|| slug.clone());
            println!("project {} created", add_project(db, &slug, &name).await?);
        }
        AdminCmd::AddMember { slug, handle, admin } => add_member(db, &slug, &handle, admin).await?,
        AdminCmd::RemoveMember { slug, handle } => remove_member(db, &slug, &handle).await?,
        AdminCmd::Restore { slug, name } => restore(db, &slug, &name).await?,
        AdminCmd::List => print!("{}", list(db).await?),
    }
    Ok(())
}
```

- [ ] **Step 5: Wire up `main.rs`** (admin only for now; `serve` arrives in Task 15):

```rust
use clap::{Parser, Subcommand};
use harness_server::admin::{self, AdminCmd};
use sqlx::postgres::PgPoolOptions;

#[derive(Parser)]
#[command(name = "harness-server", about = "harness-engineer shared memory server")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Administrative commands (run with DATABASE_URL; never exposed over HTTP)
    Admin {
        #[command(subcommand)]
        cmd: AdminCmd,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let cli = Cli::parse();
    let db = PgPoolOptions::new().max_connections(10).connect(&std::env::var("DATABASE_URL")?).await?;
    match cli.cmd {
        Cmd::Admin { cmd } => admin::run(&db, cmd).await,
    }
}
```

- [ ] **Step 6: Run to verify pass**

Run: `cargo test -p harness-server --test auth && cargo run -p harness-server -- admin list`
Expected: tests PASS (3). The `list` output shows `_team` under projects.

- [ ] **Step 7: Prepare, run the gate, commit**

Run: `cargo sqlx prepare --workspace && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`
```bash
git add crates/harness-server .sqlx
git commit -m "Add API keys, bearer auth middleware and admin subcommands"
```

---

### Task 14: Voyage embeddings and backfill

**Files:**
- Modify: `crates/harness-server/src/adapters/embed.rs` (add the `Voyage` variant and `from_env`)
- Create: `crates/harness-server/src/backfill.rs`
- Modify: `src/lib.rs` (`pub mod backfill;`)
- Test: `crates/harness-server/tests/backfill.rs`, plus unit tests in `embed.rs`

**Interfaces:**
- Produces:
  - `Embedder::Voyage { client: reqwest::Client, api_key: String, model: String, base_url: String }`.
  - `Embedder::voyage(api_key, model, base_url) -> Embedder`.
  - `Embedder::from_env() -> Embedder` (no `VOYAGE_API_KEY` gives `Disabled`, logged as a warning).
  - `backfill::{backfill_once(&AppState) -> anyhow::Result<usize>, run_backfill(AppState)}`.

- [ ] **Step 1: Write the failing tests**

Unit test in `embed.rs`. It runs a fake Voyage endpoint with axum, so no network is used:
```rust
#[cfg(test)]
mod voyage_tests {
    use super::*;
    use axum::{Json, Router, http::HeaderMap, routing::post};
    use serde_json::{Value, json};

    #[tokio::test]
    async fn voyage_sends_input_type_and_bearer_and_orders_by_index() {
        let app = Router::new().route("/v1/embeddings", post(|headers: HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers["authorization"], "Bearer test-key");
            assert_eq!(body["input_type"], "query");
            assert_eq!(body["model"], "voyage-4");
            let one = vec![0.5f32; EMBED_DIM];
            let two = vec![0.25f32; EMBED_DIM];
            Json(json!({"data": [{"embedding": two, "index": 1}, {"embedding": one, "index": 0}]}))
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let e = Embedder::voyage("test-key".into(), "voyage-4".into(), format!("http://{addr}"));
        let v = e.embed(&["a".into(), "b".into()], Kind::Query).await.unwrap();
        assert_eq!((v[0][0], v[1][0]), (0.5, 0.25));
    }

    #[tokio::test]
    #[ignore = "live Voyage call: VOYAGE_API_KEY=… cargo test -p harness-server -- --ignored voyage_live"]
    async fn voyage_live() {
        let key = std::env::var("VOYAGE_API_KEY").expect("VOYAGE_API_KEY");
        let e = Embedder::voyage(key, "voyage-4".into(), "https://api.voyageai.com".into());
        let v = e.embed(&["hello world".into()], Kind::Document).await.unwrap();
        assert_eq!(v[0].len(), EMBED_DIM);
    }
}
```
`crates/harness-server/tests/backfill.rs`:
```rust
mod common;
use harness_core::types::{MemoryType, Visibility};
use harness_server::{adapters::embed::Embedder, backfill::backfill_once, domain::memories::{self, WriteInput}};
use sqlx::PgPool;

#[sqlx::test(migrations = "../../migrations")]
async fn backfill_fills_missing_and_stale_embeddings(db: PgPool) {
    let mut s = common::seed(db).await;
    s.state.embedder = Embedder::Disabled;
    let a = s.scope(&s.alice, "fight-stack").await;
    memories::write(&s.state, &a, &s.alice, WriteInput { name: "m".into(), description: "d".into(),
        memory_type: MemoryType::Project, body: "b".into(), visibility: Visibility::Project, supersedes: None }).await.unwrap();
    assert_eq!(backfill_once(&s.state).await.unwrap(), 0, "disabled embedder does nothing");
    s.state.embedder = Embedder::Fake;
    assert_eq!(backfill_once(&s.state).await.unwrap(), 1);
    assert_eq!(backfill_once(&s.state).await.unwrap(), 0, "nothing left to do");
    sqlx::query("update harness.memories set embedding_model = 'old-model'").execute(&s.state.db).await.unwrap();
    assert_eq!(backfill_once(&s.state).await.unwrap(), 1, "a model change triggers re-embedding");
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-server voyage backfill`
Expected: FAIL to compile.

- [ ] **Step 3: Implement the Voyage variant** (modify `embed.rs`):

```rust
use serde::Deserialize;

#[derive(Clone)]
pub enum Embedder {
    Voyage { client: reqwest::Client, api_key: String, model: String, base_url: String },
    Fake,
    Disabled,
}

#[derive(Deserialize)]
struct VoyageResponse {
    data: Vec<VoyageItem>,
}

#[derive(Deserialize)]
struct VoyageItem {
    embedding: Vec<f32>,
    index: usize,
}

impl Embedder {
    pub fn voyage(api_key: String, model: String, base_url: String) -> Self {
        Embedder::Voyage { client: reqwest::Client::new(), api_key, model, base_url }
    }

    pub fn from_env() -> Self {
        match std::env::var("VOYAGE_API_KEY") {
            Ok(key) if !key.is_empty() => Self::voyage(
                key,
                std::env::var("HARNESS_EMBED_MODEL").unwrap_or_else(|_| "voyage-4".into()),
                "https://api.voyageai.com".into(),
            ),
            _ => {
                tracing::warn!("VOYAGE_API_KEY not set: search is keyword-only");
                Embedder::Disabled
            }
        }
    }

    pub fn model(&self) -> &str {
        match self {
            Embedder::Voyage { model, .. } => model,
            Embedder::Fake => "fake-bow-1024",
            Embedder::Disabled => "disabled",
        }
    }

    pub async fn embed(&self, texts: &[String], kind: Kind) -> Result<Vec<Vec<f32>>, EmbedError> {
        match self {
            Embedder::Voyage { client, api_key, model, base_url } => {
                let input_type = match kind { Kind::Document => "document", Kind::Query => "query" };
                let res = client
                    .post(format!("{base_url}/v1/embeddings"))
                    .bearer_auth(api_key)
                    .json(&serde_json::json!({"input": texts, "model": model, "input_type": input_type}))
                    .send()
                    .await
                    .map_err(|e| EmbedError::Request(e.to_string()))?
                    .error_for_status()
                    .map_err(|e| EmbedError::Request(e.to_string()))?;
                let mut body: VoyageResponse = res.json().await.map_err(|e| EmbedError::Request(e.to_string()))?;
                body.data.sort_by_key(|d| d.index);
                if body.data.iter().any(|d| d.embedding.len() != EMBED_DIM) {
                    return Err(EmbedError::Request(format!("expected {EMBED_DIM}-dimension vectors")));
                }
                Ok(body.data.into_iter().map(|d| d.embedding).collect())
            }
            Embedder::Fake => Ok(texts.iter().map(|t| fake_vector(t)).collect()),
            Embedder::Disabled => Err(EmbedError::Disabled),
        }
    }
}
```
(Replace the Task 8 `enum Embedder` and its `impl` with this version. `fake_vector` and its test stay.)

- [ ] **Step 4: Implement `backfill.rs`**

```rust
use crate::{adapters::{db::memories::store_embedding, embed::{Embedder, Kind}}, domain::memories::embedding_text, state::AppState};
use std::time::Duration;

pub async fn backfill_once(state: &AppState) -> anyhow::Result<usize> {
    if matches!(state.embedder, Embedder::Disabled) {
        return Ok(0);
    }
    let rows = sqlx::query!(
        r#"select id, name, description, body from harness.memories
           where archived_at is null and (embedding is null or embedding_model is distinct from $1)
           order by updated_at desc limit 64"#,
        state.embedder.model()
    )
    .fetch_all(&state.db)
    .await?;
    if rows.is_empty() {
        return Ok(0);
    }
    let texts: Vec<String> = rows.iter().map(|r| embedding_text(&r.name, &r.description, &r.body)).collect();
    let vectors = state.embedder.embed(&texts, Kind::Document).await?;
    for (row, v) in rows.iter().zip(vectors) {
        store_embedding(&state.db, row.id, v, state.embedder.model()).await?;
    }
    Ok(rows.len())
}

pub async fn run_backfill(state: AppState) {
    let mut tick = tokio::time::interval(Duration::from_secs(300));
    loop {
        tick.tick().await;
        match backfill_once(&state).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(count = n, "backfilled embeddings"),
            Err(e) => tracing::warn!(error = %e, "embedding backfill failed"),
        }
    }
}
```

- [ ] **Step 5: Run to verify pass**

Run: `cargo test -p harness-server voyage backfill`
Expected: PASS (`voyage_sends_input_type…` + `backfill_fills…`; `voyage_live` is ignored).

- [ ] **Step 6: Prepare, run the gate, commit**

Run: `cargo sqlx prepare --workspace && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`
```bash
git add crates/harness-server .sqlx
git commit -m "Add Voyage embedder and periodic embedding backfill"
```

---

### Task 15: REST API, import endpoint and `serve`

**Files:**
- Create: `crates/harness-server/src/http/mod.rs`, `crates/harness-server/src/http/v1.rs`
- Modify: `src/domain/memories.rs` (add `ImportItem`, `ImportOutcome`, `import_one`), `src/lib.rs` (`pub mod http;`), `src/main.rs` (add `serve`)
- Test: `crates/harness-server/tests/http.rs`

**Interfaces:**
- Consumes: all domain functions, `auth_middleware`, `backfill::run_backfill`, `Embedder::from_env`
- Produces:
  - `http::router(state: AppState, allowed_hosts: Vec<String>) -> axum::Router`. Task 16 adds `/mcp` to it.
  - `http::ApiError`.
  - `domain::memories::{ImportItem { name, description, memory_type (serde "type"), body, created_at: Option<DateTime<Utc>> }, ImportOutcome { Imported, Skipped, Rejected(String) }, import_one(state, scope, actor, &ImportItem) -> Result<ImportOutcome, DomainError>}`.

- [ ] **Step 1: Write the failing tests**

`crates/harness-server/tests/http.rs`:
```rust
mod common;
use axum::{Router, body::Body, http::{Request, StatusCode}};
use harness_server::{admin, http::router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 22).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into())))
}

fn get(path: &str, key: &str) -> Request<Body> {
    Request::get(path).header("authorization", format!("Bearer {key}")).body(Body::empty()).unwrap()
}

fn post_json(path: &str, key: &str, body: &Value) -> Request<Body> {
    Request::post(path).header("authorization", format!("Bearer {key}")).header("content-type", "application/json")
        .body(Body::from(body.to_string())).unwrap()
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
    assert!(report["rejected"][0]["reason"].as_str().unwrap().contains("AWS access key id"));
    let (_, again) = send(&app, post_json("/v1/import", &key, &batch)).await;
    assert_eq!(again["skipped"], json!(["relaunch-rule"]));

    let (s, found) = send(&app, get("/v1/search?project=fight-stack&q=relaunch", &key)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(found["results"][0]["name"], "relaunch-rule");

    let (s, m) = send(&app, get("/v1/memories/fight-stack/relaunch-rule", &key)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((m["source"].as_str(), m["created_at"].as_str()), (Some("import"), Some("2026-07-01T00:00:00Z")));

    let (s, w) = send(&app, get("/v1/wakeup?project=fight-stack", &key)).await;
    assert_eq!(s, StatusCode::OK);
    assert!(w["text"].as_str().unwrap().contains("relaunch-rule"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn errors_map_to_status_codes(db: PgPool) {
    let (app, key) = setup(db).await;
    assert_eq!(send(&app, get("/v1/memories/fight-stack/nope", &key)).await.0, StatusCode::NOT_FOUND);
    assert_eq!(send(&app, get("/v1/search?project=other&q=x", &key)).await.0, StatusCode::FORBIDDEN);
    assert_eq!(send(&app, get("/v1/search?project=fight-stack&q=%20", &key)).await.0, StatusCode::BAD_REQUEST);
    let too_many = json!({"project": "fight-stack", "memories": (0..101).map(|i| json!({
        "name": format!("m{i}"), "description": "d", "type": "project", "body": "b"})).collect::<Vec<_>>()});
    assert_eq!(send(&app, post_json("/v1/import", &key, &too_many)).await.0, StatusCode::BAD_REQUEST);
    let huge = json!({"project": "fight-stack", "memories": [], "pad": "x".repeat(9 * 1024 * 1024)});
    assert_eq!(send(&app, post_json("/v1/import", &key, &huge)).await.0, StatusCode::PAYLOAD_TOO_LARGE);
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-server --test http`
Expected: FAIL to compile.

- [ ] **Step 3: Add `import_one`** (append to `domain/memories.rs`):

```rust
#[derive(Debug, serde::Deserialize)]
pub struct ImportItem {
    pub name: String,
    pub description: String,
    #[serde(rename = "type")]
    pub memory_type: MemoryType,
    pub body: String,
    pub created_at: Option<DateTime<Utc>>,
}

pub enum ImportOutcome {
    Imported,
    Skipped,
    Rejected(String),
}

/// Imports skip synchronous embedding; the backfill task embeds them within one interval.
pub async fn import_one(state: &AppState, scope: &Scope, actor: &Actor, item: &ImportItem) -> Result<ImportOutcome, DomainError> {
    let checked = validate_name(&item.name).map_err(DomainError::Invalid)
        .and_then(|_| check_description(&item.description))
        .and_then(|_| check_body(&item.body));
    if let Err(e) = checked {
        return Ok(ImportOutcome::Rejected(e.to_string()));
    }
    if db::visible_name_exists(&state.db, scope, &item.name).await? {
        return Ok(ImportOutcome::Skipped);
    }
    let mut tx = state.db.begin().await?;
    let id = match db::insert(&mut tx, &db::NewMemory {
        project_id: scope.project_id,
        visibility: Visibility::Project,
        author_id: actor.user_id,
        name: &item.name,
        description: &item.description,
        memory_type: item.memory_type,
        body: &item.body,
        source: Source::Import,
        created_at: item.created_at,
    })
    .await
    {
        Ok(id) => id,
        Err(e) => return match map_unique(e) { DomainError::NameExists => Ok(ImportOutcome::Skipped), other => Err(other) },
    };
    db::replace_links(&mut tx, id, &extract_links(&item.body)).await?;
    tx.commit().await?;
    Ok(ImportOutcome::Imported)
}
```

- [ ] **Step 4: Implement the HTTP layer**

`src/http/mod.rs`:
```rust
pub mod v1;

use crate::{auth::auth_middleware, domain::DomainError, state::AppState};
use axum::{Json, Router, extract::{DefaultBodyLimit, State}, http::StatusCode, middleware::from_fn_with_state, response::{IntoResponse, Response}, routing::get};

pub struct ApiError(pub DomainError);

impl From<DomainError> for ApiError {
    fn from(e: DomainError) -> Self { ApiError(e) }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self { ApiError(DomainError::Db(e)) }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        use DomainError::*;
        let status = match &self.0 {
            MissingProject | EmptyQuery | Invalid(_) | SupersedeTargetMissing(_) => StatusCode::BAD_REQUEST,
            NotMember(_) => StatusCode::FORBIDDEN,
            UnknownProject(_) | NotFound(..) => StatusCode::NOT_FOUND,
            Archived => StatusCode::GONE,
            NameExists | Stale(_) => StatusCode::CONFLICT,
            Db(e) => {
                tracing::error!(error = %e, "database error");
                return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error": "internal error"}))).into_response();
            }
        };
        (status, Json(serde_json::json!({"error": self.0.to_string()}))).into_response()
    }
}

async fn healthz(State(state): State<AppState>) -> Result<&'static str, StatusCode> {
    sqlx::query_scalar!(r#"select 1 as "one!""#)
        .fetch_one(&state.db)
        .await
        .map(|_| "ok")
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

pub fn router(state: AppState, _allowed_hosts: Vec<String>) -> Router {
    let protected = Router::new()
        .nest("/v1", v1::routes())
        .layer(from_fn_with_state(state.clone(), auth_middleware));
    Router::new()
        .route("/healthz", get(healthz))
        .merge(protected)
        .layer(DefaultBodyLimit::max(256 * 1024))
        .with_state(state)
}
```
`src/http/v1.rs`:
```rust
use super::ApiError;
use crate::{domain::{Actor, DomainError, memories::{self, ImportItem, ImportOutcome, MemoryView}, scope_for, search::{self, SearchOutput, SearchParams}, wakeup}, state::AppState};
use axum::{Extension, Json, Router, extract::{DefaultBodyLimit, Path, Query, State}, routing::{get, post}};
use harness_core::types::MemoryType;
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/me", get(me))
        .route("/wakeup", get(wakeup_handler))
        .route("/search", get(search_handler))
        .route("/memories/{project}/{name}", get(get_memory))
        .route("/import", post(import).layer(DefaultBodyLimit::max(8 * 1024 * 1024)))
}

#[derive(Serialize)]
struct Me { handle: String, projects: Vec<String> }

async fn me(State(state): State<AppState>, Extension(actor): Extension<Actor>) -> Result<Json<Me>, ApiError> {
    let projects = sqlx::query_scalar!(
        "select p.slug from harness.projects p join harness.project_members m on m.project_id = p.id where m.user_id = $1 order by p.slug collate \"C\"",
        actor.user_id
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Me { handle: actor.handle, projects }))
}

#[derive(Deserialize)]
struct ProjectQuery { project: String }

#[derive(Serialize)]
struct WakeupOut { text: String }

async fn wakeup_handler(State(state): State<AppState>, Extension(actor): Extension<Actor>, Query(q): Query<ProjectQuery>) -> Result<Json<WakeupOut>, ApiError> {
    let scope = scope_for(&state.db, actor.user_id, &q.project).await?;
    Ok(Json(WakeupOut { text: wakeup::wakeup_text(&state, &scope, &actor).await? }))
}

#[derive(Deserialize)]
struct SearchQuery {
    project: String,
    q: String,
    #[serde(rename = "type")]
    memory_type: Option<MemoryType>,
    limit: Option<u8>,
}

async fn search_handler(State(state): State<AppState>, Extension(actor): Extension<Actor>, Query(q): Query<SearchQuery>) -> Result<Json<SearchOutput>, ApiError> {
    let scope = scope_for(&state.db, actor.user_id, &q.project).await?;
    let params = SearchParams { query: q.q, memory_type: q.memory_type, limit: q.limit };
    Ok(Json(search::search(&state, &scope, &actor, params).await?))
}

async fn get_memory(State(state): State<AppState>, Extension(actor): Extension<Actor>, Path((project, name)): Path<(String, String)>) -> Result<Json<MemoryView>, ApiError> {
    let scope = scope_for(&state.db, actor.user_id, &project).await?;
    Ok(Json(memories::get(&state, &scope, &actor, &name).await?))
}

#[derive(Deserialize)]
struct ImportBody { project: String, memories: Vec<ImportItem> }

#[derive(Serialize, Default)]
struct Rejected { name: String, reason: String }

#[derive(Serialize, Default)]
struct ImportReport { imported: Vec<String>, skipped: Vec<String>, rejected: Vec<Rejected> }

async fn import(State(state): State<AppState>, Extension(actor): Extension<Actor>, Json(body): Json<ImportBody>) -> Result<Json<ImportReport>, ApiError> {
    if body.memories.len() > 100 {
        return Err(DomainError::Invalid("at most 100 memories per import batch".into()).into());
    }
    let scope = scope_for(&state.db, actor.user_id, &body.project).await?;
    let mut report = ImportReport::default();
    for item in &body.memories {
        match memories::import_one(&state, &scope, &actor, item).await? {
            ImportOutcome::Imported => report.imported.push(item.name.clone()),
            ImportOutcome::Skipped => report.skipped.push(item.name.clone()),
            ImportOutcome::Rejected(reason) => report.rejected.push(Rejected { name: item.name.clone(), reason }),
        }
    }
    Ok(Json(report))
}
```

- [ ] **Step 5: Add `serve` to `main.rs`**

Add `Serve` to `enum Cmd` (`/// Run the HTTP + MCP server`) and this arm and function:
```rust
        Cmd::Serve => serve(db).await,
```
```rust
async fn serve(db: sqlx::PgPool) -> anyhow::Result<()> {
    use harness_server::{adapters::embed::Embedder, backfill, http, state::AppState};
    let allowed_hosts: Vec<String> = std::env::var("HARNESS_ALLOWED_HOSTS")
        .unwrap_or_else(|_| "localhost,127.0.0.1".into())
        .split(',')
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .collect();
    let state = AppState { db, embedder: Embedder::from_env() };
    tokio::spawn(backfill::run_backfill(state.clone()));
    let port = std::env::var("PORT").unwrap_or_else(|_| "8080".into());
    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}")).await?;
    tracing::info!(port = %port, "harness-server listening");
    axum::serve(listener, http::router(state, allowed_hosts)).await?;
    Ok(())
}
```

- [ ] **Step 6: Run to verify pass**

Run: `cargo test -p harness-server --test http`
Expected: PASS (3 tests).
Smoke test: `DATABASE_URL=… cargo run -p harness-server -- serve &` then `curl -s localhost:8080/healthz` prints `ok`. Stop the server afterwards.

- [ ] **Step 7: Prepare, run the gate, commit**

Run: `cargo sqlx prepare --workspace && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`
```bash
git add crates/harness-server .sqlx
git commit -m "Add REST v1 API, import endpoint and serve command"
```

---

### Task 16: MCP server (5 tools)

**Files:**
- Create: `crates/harness-server/src/mcp.rs`
- Modify: `src/lib.rs` (`pub mod mcp;`), `src/http/mod.rs` (mount `/mcp` and use `allowed_hosts`)
- Test: `crates/harness-server/tests/mcp.rs`

**Interfaces:**
- Consumes: all domain functions, `Actor` from request extensions
- Produces:
  - `mcp::HarnessMcp` (an `rmcp` `ServerHandler`) with tools `memory_search`, `memory_get`, `memory_write`, `memory_update`, `memory_archive`.
  - `mcp::service(state, allowed_hosts) -> StreamableHttpService<HarnessMcp, LocalSessionManager>`.

- [ ] **Step 1: Write the failing end-to-end test**

`crates/harness-server/tests/mcp.rs`:
```rust
mod common;
use harness_server::{admin, http::router};
use rmcp::{ClientLifecycleMode, ClientServiceExt,
    model::{CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation, ProtocolVersion},
    transport::{StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig}};
use serde_json::{Value, json};
use sqlx::PgPool;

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

#[sqlx::test(migrations = "../../migrations")]
async fn tools_work_end_to_end_over_streamable_http(db: PgPool) {
    let (url, key) = serve(db).await;
    let transport = StreamableHttpClientTransport::from_config(StreamableHttpClientTransportConfig::with_uri(url).auth_header(key));
    let client = ClientConfig::new(ClientCapabilities::default(), Implementation::new("test", "0"))
        .serve_with_lifecycle(transport, ClientLifecycleMode::Auto {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            legacy_version: Some(ProtocolVersion::V_2025_11_25),
        })
        .await
        .unwrap();

    let tools = client.list_tools(Default::default()).await.unwrap();
    let mut names: Vec<_> = tools.tools.iter().map(|t| t.name.to_string()).collect();
    names.sort();
    assert_eq!(names, ["memory_archive", "memory_get", "memory_search", "memory_update", "memory_write"]);

    let call = |name: &'static str, a: Value| {
        let client = &client;
        async move { client.call_tool(CallToolRequestParams::new(name).with_arguments(args(a))).await.unwrap() }
    };
    let text = |r: &rmcp::model::CallToolResult| r.content[0].as_text().unwrap().text.clone();

    let w = call("memory_write", json!({"project": "fight-stack", "name": "relaunch-rule",
        "description": "armed but no orders", "type": "feedback", "body": "relaunch the engine"})).await;
    assert_ne!(w.is_error, Some(true), "{}", text(&w));

    let s = call("memory_search", json!({"project": "fight-stack", "query": "relaunch"})).await;
    assert!(text(&s).contains("relaunch-rule"));

    let g = call("memory_get", json!({"project": "fight-stack", "name": "relaunch-rule"})).await;
    assert!(text(&g).contains("\"revision\": 1"));

    let stale = call("memory_update", json!({"project": "fight-stack", "name": "relaunch-rule", "base_revision": 7, "body": "x"})).await;
    assert_eq!(stale.is_error, Some(true));
    assert!(text(&stale).starts_with("stale: current revision is 1"));

    let missing = call("memory_search", json!({"query": "relaunch"})).await;
    assert_eq!(missing.is_error, Some(true));
    assert!(text(&missing).contains("pass `project` from the session-start note"));

    client.cancel().await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn unauthenticated_clients_are_refused(db: PgPool) {
    let (url, _) = serve(db).await;
    let transport = StreamableHttpClientTransport::from_uri(url);
    let result = ClientConfig::new(ClientCapabilities::default(), Implementation::new("test", "0"))
        .serve_with_lifecycle(transport, ClientLifecycleMode::Auto {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            legacy_version: Some(ProtocolVersion::V_2025_11_25),
        })
        .await;
    assert!(result.is_err());
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-server --test mcp`
Expected: FAIL (no `/mcp` route, so the client fails to connect; or a compile error once you start adding types).

- [ ] **Step 3: Implement `mcp.rs`**

```rust
use crate::{domain::{Actor, DomainError, memories::{self, UpdateInput, WriteInput}, scope_for, search::{self, SearchParams}}, state::AppState};
use harness_core::types::{MemoryType, Visibility};
use rmcp::{
    ErrorData as McpError, ServerHandler,
    handler::server::{router::tool::ToolRouter, tool::Extension, wrapper::Parameters},
    model::*,
    schemars, tool, tool_handler, tool_router,
    transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SearchArgs {
    /// Project slug from the session-start note, e.g. "fight-stack". Required.
    #[serde(default)]
    pub project: Option<String>,
    /// What you want to know: plain words or exact identifiers.
    pub query: String,
    /// Optional filter: user, feedback, project or reference.
    #[serde(rename = "type", default)]
    pub memory_type: Option<MemoryType>,
    /// Maximum results (default 10, max 25).
    #[serde(default)]
    pub limit: Option<u8>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetArgs {
    /// Project slug from the session-start note. Required.
    #[serde(default)]
    pub project: Option<String>,
    /// Memory name, e.g. "alpha-mma-attribution-join-keys".
    pub name: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WriteArgs {
    /// Project slug from the session-start note (or "_team" for team-wide facts). Required.
    #[serde(default)]
    pub project: Option<String>,
    /// kebab-case name, unique in the project.
    pub name: String,
    /// One-line hook shown in search results and the wake-up block. Aim for under 200 characters.
    pub description: String,
    /// user, feedback, project or reference.
    #[serde(rename = "type")]
    pub memory_type: MemoryType,
    /// The fact, in markdown. Link related memories with [[name]].
    pub body: String,
    /// "project" (default; visible to the project) or "private" (only you).
    #[serde(default)]
    pub visibility: Option<Visibility>,
    /// Name of a memory this one replaces; it is hidden from search and the wake-up block.
    #[serde(default)]
    pub supersedes: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdateArgs {
    /// Project slug from the session-start note. Required.
    #[serde(default)]
    pub project: Option<String>,
    pub name: String,
    /// The `revision` you last read via memory_get; rejected if someone edited since.
    pub base_revision: i32,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(rename = "type", default)]
    pub memory_type: Option<MemoryType>,
    #[serde(default)]
    pub pinned: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ArchiveArgs {
    /// Project slug from the session-start note. Required.
    #[serde(default)]
    pub project: Option<String>,
    pub name: String,
    /// Why it is being archived.
    pub reason: String,
}

#[derive(Serialize)]
struct Revision { revision: i32 }

#[derive(Serialize)]
struct Archived { archived: bool }

#[derive(Clone)]
pub struct HarnessMcp {
    state: AppState,
    tool_router: ToolRouter<HarnessMcp>,
}

fn actor(parts: &http::request::Parts) -> Result<Actor, McpError> {
    parts.extensions.get::<Actor>().cloned().ok_or_else(|| McpError::internal_error("missing auth context", None))
}

/// Domain errors become tool errors the agent can read and act on; DB errors stay opaque.
fn respond<T: Serialize>(result: Result<T, DomainError>) -> Result<CallToolResult, McpError> {
    Ok(match result {
        Ok(v) => CallToolResult::success(vec![ContentBlock::text(serde_json::to_string_pretty(&v).expect("serializable"))]),
        Err(DomainError::Db(e)) => {
            tracing::error!(error = %e, "database error in MCP tool");
            CallToolResult::error(vec![ContentBlock::text("internal error")])
        }
        Err(e) => CallToolResult::error(vec![ContentBlock::text(e.to_string())]),
    })
}

#[tool_router]
impl HarnessMcp {
    pub fn new(state: AppState) -> Self {
        Self { state, tool_router: Self::tool_router() }
    }

    #[tool(description = "Search team memory before assuming how this repo works. Returns short hooks and snippets; call memory_get for the full text.")]
    async fn memory_search(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<SearchArgs>) -> Result<CallToolResult, McpError> {
        let actor = actor(&parts)?;
        respond(async {
            let scope = scope_for(&self.state.db, actor.user_id, a.project.as_deref().unwrap_or("")).await?;
            search::search(&self.state, &scope, &actor, SearchParams { query: a.query, memory_type: a.memory_type, limit: a.limit }).await
        }.await)
    }

    #[tool(description = "Read one memory in full, with its revision, links and backlinks.")]
    async fn memory_get(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<GetArgs>) -> Result<CallToolResult, McpError> {
        let actor = actor(&parts)?;
        respond(async {
            let scope = scope_for(&self.state.db, actor.user_id, a.project.as_deref().unwrap_or("")).await?;
            memories::get(&self.state, &scope, &actor, &a.name).await
        }.await)
    }

    #[tool(description = "Save a durable, non-obvious fact future sessions need. Search first; one fact per memory. Use supersedes to replace a fact that is no longer true.")]
    async fn memory_write(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<WriteArgs>) -> Result<CallToolResult, McpError> {
        let actor = actor(&parts)?;
        respond(async {
            let scope = scope_for(&self.state.db, actor.user_id, a.project.as_deref().unwrap_or("")).await?;
            memories::write(&self.state, &scope, &actor, WriteInput {
                name: a.name, description: a.description, memory_type: a.memory_type, body: a.body,
                visibility: a.visibility.unwrap_or(Visibility::Project), supersedes: a.supersedes,
            }).await
        }.await)
    }

    #[tool(description = "Edit a memory. Pass the base_revision from memory_get; if someone edited it since, re-read and merge.")]
    async fn memory_update(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<UpdateArgs>) -> Result<CallToolResult, McpError> {
        let actor = actor(&parts)?;
        respond(async {
            let scope = scope_for(&self.state.db, actor.user_id, a.project.as_deref().unwrap_or("")).await?;
            memories::update(&self.state, &scope, &actor, UpdateInput {
                name: a.name, base_revision: a.base_revision, description: a.description, body: a.body,
                memory_type: a.memory_type, pinned: a.pinned,
            }).await.map(|revision| Revision { revision })
        }.await)
    }

    #[tool(description = "Archive a memory that is wrong or obsolete. It disappears from search and can be restored by an admin.")]
    async fn memory_archive(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<ArchiveArgs>) -> Result<CallToolResult, McpError> {
        let actor = actor(&parts)?;
        respond(async {
            let scope = scope_for(&self.state.db, actor.user_id, a.project.as_deref().unwrap_or("")).await?;
            memories::archive(&self.state, &scope, &actor, &a.name, &a.reason).await.map(|_| Archived { archived: true })
        }.await)
    }
}

#[tool_handler]
impl ServerHandler for HarnessMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::from_build_env())
    }
}

pub fn service(state: AppState, allowed_hosts: Vec<String>) -> StreamableHttpService<HarnessMcp, LocalSessionManager> {
    StreamableHttpService::new(
        move || Ok(HarnessMcp::new(state.clone())),
        LocalSessionManager::default().into(),
        // rmcp only accepts loopback Host headers by default; production MUST list its public hostname.
        StreamableHttpServerConfig::default().with_allowed_hosts(allowed_hosts),
    )
}
```

- [ ] **Step 4: Mount it.** In `http/mod.rs`, rename `_allowed_hosts` to `allowed_hosts` and add the MCP service to `protected`:

```rust
    let protected = Router::new()
        .nest("/v1", v1::routes())
        .nest_service("/mcp", crate::mcp::service(state.clone(), allowed_hosts))
        .layer(from_fn_with_state(state.clone(), auth_middleware));
```

- [ ] **Step 5: Run to verify pass**

Run: `cargo test -p harness-server --test mcp`
Expected: PASS (2 tests). If `CallToolRequestParams::with_arguments` or `ClientConfig` differ in rmcp 3.5, mirror `examples/clients/src/streamable_http.rs` from the rmcp v3.5.0 tag, which is the source this test was written from.

- [ ] **Step 6: Run the gate and commit**

Run: `cargo sqlx prepare --workspace --check && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`
```bash
git add crates/harness-server
git commit -m "Add MCP server with five memory tools over streamable HTTP"
```

---

### Task 17: CLI foundations: settings, client, `init`, `search`, `get`, session-start hook

**Files:**
- Create: `crates/harness-cli/src/{settings.rs, client.rs}`, `src/commands/{mod.rs, init.rs, search.rs, hook.rs}`
- Modify: `crates/harness-cli/src/main.rs`, `crates/harness-cli/Cargo.toml` (dev-dep `axum.workspace = true`)
- Test: unit tests in `settings.rs` and `commands/hook.rs`

**Interfaces:**
- Consumes: `harness_core::frontmatter::parse_project_config`
- Produces:
  - `settings::Home { root: PathBuf }` with `Home::from_env()` (uses the real home directory) and accessors `config_dir()`, `config_file()`, `credentials_file()`, `claude_settings()`, `codex_hooks()`, `codex_config()`, `shell_profile(shell: &str) -> Option<PathBuf>`.
  - `settings::Config { server_url: String }`, `settings::load(&Home) -> anyhow::Result<(Config, String)>`, `settings::save(&Home, &Config, key: &str) -> anyhow::Result<()>` (credentials written with mode 0600), `settings::find_project(start: &Path) -> Option<String>`.
  - `client::Client::new(base_url: &str, key: &str, timeout: Duration)` with async methods `healthz() -> anyhow::Result<()>`, `me() -> anyhow::Result<Me { handle, projects }>`, `wakeup(project) -> anyhow::Result<String>`, `search(project, q) -> anyhow::Result<serde_json::Value>`, `get(project, name) -> anyhow::Result<serde_json::Value>`, `import(project, items: &[serde_json::Value]) -> anyhow::Result<serde_json::Value>`.
  - `commands::hook::session_start(home: &Home, stdin: &str, engine: bool, fallback_cwd: &Path) -> Option<String>`: the JSON line to print, or `None` for silence. `fallback_cwd` is used when stdin has no usable `cwd` (main passes the process's current directory).
  - `commands::init::init(home, repo: &Path, slug: &str) -> anyhow::Result<PathBuf>`.

- [ ] **Step 1: Write the failing tests**

In `settings.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn save_then_load_and_credentials_are_private() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home { root: dir.path().to_path_buf() };
        save(&home, &Config { server_url: "https://h.example".into() }, "hk_test").unwrap();
        let (cfg, key) = load(&home).unwrap();
        assert_eq!((cfg.server_url.as_str(), key.as_str()), ("https://h.example", "hk_test"));
        let mode = std::fs::metadata(home.credentials_file()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn find_project_walks_up_so_worktrees_resolve() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".harness")).unwrap();
        std::fs::write(dir.path().join(".harness/config.toml"), "project = \"fight-stack\"\n").unwrap();
        let deep = dir.path().join(".claude/worktrees/feature-x/src");
        std::fs::create_dir_all(&deep).unwrap();
        assert_eq!(find_project(&deep).as_deref(), Some("fight-stack"));
        assert_eq!(find_project(Path::new("/nonexistent/path")), None);
    }
}
```
In `commands/hook.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Config, save};
    use axum::{Json, Router, routing::get};

    fn repo_with_project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".harness")).unwrap();
        std::fs::write(dir.path().join(".harness/config.toml"), "project = \"fight-stack\"\n").unwrap();
        dir
    }

    fn stdin_for(cwd: &std::path::Path) -> String {
        serde_json::json!({"hook_event_name": "SessionStart", "source": "startup", "cwd": cwd}).to_string()
    }

    #[tokio::test]
    async fn hook_tolerates_junk_input() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home { root: tmp.path().to_path_buf() };
        let no_project = tempfile::tempdir().unwrap();
        assert_eq!(session_start(&home, "not json at all", false, no_project.path()).await, None);
        assert_eq!(session_start(&home, r#"{"cwd": "/nonexistent/path"}"#, false, no_project.path()).await, None);
        assert_eq!(session_start(&home, "", false, no_project.path()).await, None);
    }

    #[tokio::test]
    async fn engine_runs_are_silent() {
        let repo = repo_with_project();
        let tmp = tempfile::tempdir().unwrap();
        let home = Home { root: tmp.path().to_path_buf() };
        assert_eq!(session_start(&home, &stdin_for(repo.path()), true, repo.path()).await, None);
    }

    #[tokio::test]
    async fn not_set_up_and_unreachable_give_one_line_notes() {
        let repo = repo_with_project();
        let tmp = tempfile::tempdir().unwrap();
        let home = Home { root: tmp.path().to_path_buf() };
        let out = session_start(&home, &stdin_for(repo.path()), false, repo.path()).await.unwrap();
        assert!(out.contains("run `harness setup`"));
        save(&home, &Config { server_url: "http://127.0.0.1:9".into() }, "hk_x").unwrap();
        let started = std::time::Instant::now();
        let out = session_start(&home, &stdin_for(repo.path()), false, repo.path()).await.unwrap();
        assert!(out.contains("team memory unreachable"));
        assert!(started.elapsed() < std::time::Duration::from_secs(4));
    }

    #[tokio::test]
    async fn injects_the_wakeup_text_as_additional_context() {
        let app = Router::new().route("/v1/wakeup", get(|| async { Json(serde_json::json!({"text": "WAKE UP BLOCK"})) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let repo = repo_with_project();
        let tmp = tempfile::tempdir().unwrap();
        let home = Home { root: tmp.path().to_path_buf() };
        save(&home, &Config { server_url: url }, "hk_x").unwrap();
        let out: serde_json::Value = serde_json::from_str(&session_start(&home, &stdin_for(repo.path()), false, repo.path()).await.unwrap()).unwrap();
        assert_eq!(out["hookSpecificOutput"]["hookEventName"], "SessionStart");
        assert_eq!(out["hookSpecificOutput"]["additionalContext"], "WAKE UP BLOCK");
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-cli`
Expected: FAIL to compile.

- [ ] **Step 3: Implement `settings.rs`**

```rust
use anyhow::{Context, bail};
use std::path::{Path, PathBuf};

/// Every path the CLI touches hangs off `root` (the user's home), so tests can use a temp dir.
pub struct Home {
    pub root: PathBuf,
}

impl Home {
    pub fn from_env() -> Self {
        Home { root: dirs::home_dir().expect("a home directory") }
    }
    pub fn config_dir(&self) -> PathBuf { self.root.join(".config/harness") }
    pub fn config_file(&self) -> PathBuf { self.config_dir().join("config.toml") }
    pub fn credentials_file(&self) -> PathBuf { self.config_dir().join("credentials") }
    pub fn claude_settings(&self) -> PathBuf { self.root.join(".claude/settings.json") }
    pub fn codex_hooks(&self) -> PathBuf { self.root.join(".codex/hooks.json") }
    pub fn codex_config(&self) -> PathBuf { self.root.join(".codex/config.toml") }
    pub fn shell_profile(&self, shell: &str) -> Option<PathBuf> {
        match Path::new(shell).file_name()?.to_str()? {
            "zsh" => Some(self.root.join(".zshrc")),
            "bash" => Some(self.root.join(".bashrc")),
            _ => None,
        }
    }
}

pub struct Config {
    pub server_url: String,
}

pub fn save(home: &Home, config: &Config, key: &str) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(home.config_dir())?;
    let mut doc = toml_edit::DocumentMut::new();
    doc["server_url"] = toml_edit::value(config.server_url.trim_end_matches('/'));
    std::fs::write(home.config_file(), doc.to_string())?;
    let cred = home.credentials_file();
    std::fs::write(&cred, key)?;
    std::fs::set_permissions(&cred, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

pub fn load(home: &Home) -> anyhow::Result<(Config, String)> {
    let text = std::fs::read_to_string(home.config_file()).context("harness is not set up: run `harness setup`")?;
    let doc: toml_edit::DocumentMut = text.parse()?;
    let Some(url) = doc.get("server_url").and_then(|v| v.as_str()) else {
        bail!("{} has no server_url", home.config_file().display());
    };
    let key = std::fs::read_to_string(home.credentials_file()).context("missing credentials: run `harness setup`")?;
    Ok((Config { server_url: url.to_string() }, key.trim().to_string()))
}

/// Walks up from `start` to the nearest `.harness/config.toml`. Worktrees contain the committed file.
pub fn find_project(start: &Path) -> Option<String> {
    start.ancestors().find_map(|dir| {
        let text = std::fs::read_to_string(dir.join(".harness/config.toml")).ok()?;
        harness_core::frontmatter::parse_project_config(&text).ok()
    })
}
```

- [ ] **Step 4: Implement `client.rs`**

```rust
use anyhow::{anyhow, bail};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;

pub struct Client {
    http: reqwest::Client,
    base: String,
    key: String,
}

#[derive(Debug, Deserialize)]
pub struct Me {
    pub handle: String,
    pub projects: Vec<String>,
}

impl Client {
    pub fn new(base_url: &str, key: &str, timeout: Duration) -> Self {
        let http = reqwest::Client::builder().timeout(timeout).build().expect("http client");
        Client { http, base: base_url.trim_end_matches('/').to_string(), key: key.to_string() }
    }

    async fn json(&self, req: reqwest::RequestBuilder) -> anyhow::Result<Value> {
        let res = req.bearer_auth(&self.key).send().await?;
        let status = res.status();
        let body: Value = res.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            bail!("{status}: {}", body["error"].as_str().unwrap_or("request failed"));
        }
        Ok(body)
    }

    pub async fn healthz(&self) -> anyhow::Result<()> {
        let res = self.http.get(format!("{}/healthz", self.base)).send().await?;
        if res.status().is_success() { Ok(()) } else { Err(anyhow!("healthz returned {}", res.status())) }
    }

    pub async fn me(&self) -> anyhow::Result<Me> {
        Ok(serde_json::from_value(self.json(self.http.get(format!("{}/v1/me", self.base))).await?)?)
    }

    pub async fn wakeup(&self, project: &str) -> anyhow::Result<String> {
        let v = self.json(self.http.get(format!("{}/v1/wakeup", self.base)).query(&[("project", project)])).await?;
        Ok(v["text"].as_str().unwrap_or_default().to_string())
    }

    pub async fn search(&self, project: &str, q: &str) -> anyhow::Result<Value> {
        self.json(self.http.get(format!("{}/v1/search", self.base)).query(&[("project", project), ("q", q)])).await
    }

    pub async fn get(&self, project: &str, name: &str) -> anyhow::Result<Value> {
        self.json(self.http.get(format!("{}/v1/memories/{project}/{name}", self.base))).await
    }

    pub async fn import(&self, project: &str, items: &[Value]) -> anyhow::Result<Value> {
        let body = serde_json::json!({"project": project, "memories": items});
        self.json(self.http.post(format!("{}/v1/import", self.base)).json(&body)).await
    }
}
```

- [ ] **Step 5: Implement the commands**

`commands/mod.rs`: `pub mod hook;\npub mod init;\npub mod search;`

`commands/hook.rs` (above the tests):
```rust
use crate::{client::Client, settings::{self, Home}};
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, time::Duration};

/// Returns the JSON line to print, or None for silence. Never errors: a hook must not break a session.
pub async fn session_start(home: &Home, stdin: &str, engine: bool, fallback_cwd: &Path) -> Option<String> {
    if engine {
        return None;
    }
    let input: Value = serde_json::from_str(stdin).unwrap_or(Value::Null);
    let cwd = input.get("cwd").and_then(Value::as_str).map(PathBuf::from).unwrap_or_else(|| fallback_cwd.to_path_buf());
    let project = settings::find_project(&cwd)?;
    let note = match settings::load(home) {
        Err(_) => "harness: not set up on this machine (run `harness setup`)".to_string(),
        Ok((cfg, key)) => {
            let client = Client::new(&cfg.server_url, &key, Duration::from_secs(3));
            match tokio::time::timeout(Duration::from_secs(3), client.wakeup(&project)).await {
                Ok(Ok(text)) => text,
                _ => "harness: team memory unreachable".to_string(),
            }
        }
    };
    Some(json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": note}}).to_string())
}
```
`commands/init.rs`:
```rust
use crate::{client::Client, settings::{self, Home}};
use anyhow::bail;
use std::{path::{Path, PathBuf}, time::Duration};

pub async fn init(home: &Home, repo: &Path, slug: &str) -> anyhow::Result<PathBuf> {
    let (cfg, key) = settings::load(home)?;
    let me = Client::new(&cfg.server_url, &key, Duration::from_secs(10)).me().await?;
    if !me.projects.iter().any(|p| p == slug) {
        bail!("you ({}) are not a member of {slug}; ask an admin to run `harness-server admin add-member {slug} {}`", me.handle, me.handle);
    }
    let path = repo.join(".harness/config.toml");
    std::fs::create_dir_all(path.parent().expect("has parent"))?;
    std::fs::write(&path, format!("project = \"{slug}\"\n"))?;
    Ok(path)
}
```
`commands/search.rs`:
```rust
use crate::{client::Client, settings::{self, Home}};
use anyhow::Context;
use std::{path::Path, time::Duration};

fn resolve(home: &Home, project: Option<String>, cwd: &Path) -> anyhow::Result<(Client, String)> {
    let (cfg, key) = settings::load(home)?;
    let project = project.or_else(|| settings::find_project(cwd)).context("no project: pass --project or run `harness init`")?;
    Ok((Client::new(&cfg.server_url, &key, Duration::from_secs(10)), project))
}

pub async fn search(home: &Home, cwd: &Path, project: Option<String>, query: &str) -> anyhow::Result<()> {
    let (client, project) = resolve(home, project, cwd)?;
    let out = client.search(&project, query).await?;
    for hit in out["results"].as_array().into_iter().flatten() {
        println!("{} — {}\n    {}", hit["name"].as_str().unwrap_or(""), hit["description"].as_str().unwrap_or(""), hit["snippet"].as_str().unwrap_or(""));
    }
    if let Some(note) = out["note"].as_str() {
        println!("({note})");
    }
    Ok(())
}

pub async fn get(home: &Home, cwd: &Path, project: Option<String>, name: &str) -> anyhow::Result<()> {
    let (client, project) = resolve(home, project, cwd)?;
    let m = client.get(&project, name).await?;
    println!("# {} (rev {}, by {})\n{}\n\n{}", m["name"].as_str().unwrap_or(""), m["revision"], m["author"].as_str().unwrap_or(""),
             m["description"].as_str().unwrap_or(""), m["body"].as_str().unwrap_or(""));
    Ok(())
}
```

- [ ] **Step 6: Wire up `main.rs`**

```rust
mod client;
mod commands;
mod settings;

use clap::{Parser, Subcommand};
use settings::Home;
use std::io::Read;

#[derive(Parser)]
#[command(name = "harness", about = "Team memory for Claude Code and Codex")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Map this repo to a harness project (writes .harness/config.toml; commit it)
    Init { #[arg(long)] project: String },
    /// Search team memory
    Search { query: String, #[arg(long)] project: Option<String> },
    /// Show one memory
    Get { name: String, #[arg(long)] project: Option<String> },
    /// Agent hook entry points (installed by `harness setup`)
    Hook { #[command(subcommand)] event: HookEvent },
}

#[derive(Subcommand)]
enum HookEvent {
    SessionStart,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let home = Home::from_env();
    let cwd = std::env::current_dir()?;
    match cli.cmd {
        Cmd::Init { project } => {
            let path = commands::init::init(&home, &cwd, &project).await?;
            println!("wrote {} — commit it so teammates and worktrees map to {project}", path.display());
        }
        Cmd::Search { query, project } => commands::search::search(&home, &cwd, project, &query).await?,
        Cmd::Get { name, project } => commands::search::get(&home, &cwd, project, &name).await?,
        Cmd::Hook { event: HookEvent::SessionStart } => {
            let mut stdin = String::new();
            let _ = std::io::stdin().take(1 << 20).read_to_string(&mut stdin);
            let engine = std::env::var("HARNESS_ENGINE").is_ok_and(|v| v == "1");
            if let Some(line) = commands::hook::session_start(&home, &stdin, engine, &cwd).await {
                println!("{line}");
            }
            std::process::exit(0); // a hook must never fail the session
        }
    }
    Ok(())
}
```

- [ ] **Step 7: Run to verify pass, run the gate, commit**

Run: `cargo test -p harness-cli && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`
Expected: PASS (2 settings + 4 hook tests).
```bash
git add crates/harness-cli
git commit -m "Add CLI settings, server client, init/search/get and session-start hook"
```

---

### Task 18: `harness setup` and `harness doctor`

**Files:**
- Create: `crates/harness-cli/src/commands/{setup.rs, doctor.rs}`
- Modify: `src/commands/mod.rs` (`pub mod doctor; pub mod setup;`), `src/main.rs`
- Test: unit tests in `setup.rs` and `doctor.rs`

**Interfaces:**
- Consumes: `harness_core::agent_config::*`, `settings`, `client`
- Produces:
  - `setup::SetupOpts { server: String, key: String, literal_key: bool, shell: String, harness_bin: PathBuf }`.
  - `setup::setup(home: &Home, opts: &SetupOpts, run: &mut dyn FnMut(&str, &[String]) -> anyhow::Result<()>) -> anyhow::Result<Vec<String>>`, which returns human-readable lines describing what changed.
  - `doctor::Check { name: &'static str, ok: bool, detail: String }`.
  - `doctor::doctor(home: &Home, cwd: &Path, claude_has_server: bool) -> Vec<Check>`.

- [ ] **Step 1: Write the failing tests**

In `setup.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, routing::get};

    async fn fake_server() -> String {
        let app = Router::new().route("/v1/me", get(|| async { Json(serde_json::json!({"handle": "alice", "projects": ["_team"]})) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    fn opts(server: String) -> SetupOpts {
        SetupOpts { server, key: "hk_test".into(), literal_key: false, shell: "/bin/zsh".into(),
                    harness_bin: "/opt/bin/harness".into() }
    }

    #[tokio::test]
    async fn setup_writes_every_config_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home { root: dir.path().to_path_buf() };
        std::fs::create_dir_all(dir.path().join(".claude")).unwrap();
        std::fs::write(home.claude_settings(), r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"keep-me"}]}]}}"#).unwrap();
        let server = fake_server().await;
        let mut calls: Vec<Vec<String>> = Vec::new();
        let mut run = |cmd: &str, args: &[String]| { calls.push([vec![cmd.to_string()], args.to_vec()].concat()); Ok(()) };
        setup(&home, &opts(server.clone()), &mut run).await.unwrap();
        setup(&home, &opts(server.clone()), &mut run).await.unwrap();

        let claude: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(home.claude_settings()).unwrap()).unwrap();
        assert_eq!(claude["hooks"]["Stop"][0]["hooks"][0]["command"], "keep-me");
        assert_eq!(claude["hooks"]["SessionStart"].as_array().unwrap().len(), 1, "idempotent");
        assert_eq!(claude["hooks"]["SessionStart"][0]["hooks"][0]["command"], "/opt/bin/harness hook session-start");
        assert!(std::fs::read_to_string(home.codex_hooks()).unwrap().contains("/opt/bin/harness hook session-start"));
        assert!(std::fs::read_to_string(home.codex_config()).unwrap().contains("bearer_token_env_var = \"HARNESS_API_KEY\""));
        let zshrc = std::fs::read_to_string(dir.path().join(".zshrc")).unwrap();
        assert_eq!(zshrc.matches("# >>> harness >>>").count(), 1);
        assert!(zshrc.contains("export HARNESS_API_KEY="));
        let add = calls.iter().find(|c| c.get(2).map(String::as_str) == Some("add")).unwrap();
        assert!(add.contains(&format!("{server}/mcp")));
        assert!(add.contains(&"Authorization: Bearer ${HARNESS_API_KEY}".to_string()));
        assert!(std::fs::read_dir(dir.path().join(".claude")).unwrap()
            .any(|e| e.unwrap().file_name().to_string_lossy().contains("harness-backup")), "a backup was written");
    }

    #[tokio::test]
    async fn setup_aborts_on_invalid_settings() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home { root: dir.path().to_path_buf() };
        std::fs::create_dir_all(dir.path().join(".claude")).unwrap();
        std::fs::write(home.claude_settings(), "{ not json").unwrap();
        let server = fake_server().await;
        let err = setup(&home, &opts(server), &mut |_: &str, _: &[String]| Ok(())).await.unwrap_err();
        assert!(err.to_string().contains("settings.json"));
        assert_eq!(std::fs::read_to_string(home.claude_settings()).unwrap(), "{ not json", "user file untouched");
        assert!(!home.credentials_file().exists(), "nothing written when validation fails");
    }

    #[tokio::test]
    async fn setup_refuses_a_bad_key_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home { root: dir.path().to_path_buf() };
        let err = setup(&home, &opts("http://127.0.0.1:9".into()), &mut |_: &str, _: &[String]| Ok(())).await.unwrap_err();
        assert!(err.to_string().contains("could not verify"));
        assert!(!home.config_file().exists());
    }
}
```
In `doctor.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn doctor_fails_cleanly_when_nothing_is_set_up() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home { root: dir.path().to_path_buf() };
        let checks = doctor(&home, dir.path(), false).await;
        assert!(checks.iter().any(|c| c.name == "credentials" && !c.ok));
        assert!(checks.iter().any(|c| c.name == "claude mcp" && !c.ok));
        assert!(checks.iter().all(|c| !c.detail.contains("hk_")), "never prints the key");
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-cli setup doctor`
Expected: FAIL to compile.

- [ ] **Step 3: Implement `setup.rs`**

```rust
use crate::{client::Client, settings::{self, Config, Home}};
use anyhow::Context;
use harness_core::agent_config::{add_codex_mcp_server, add_session_start_hook, parse_json_config, upsert_shell_block};
use std::{path::{Path, PathBuf}, time::Duration};

pub struct SetupOpts {
    pub server: String,
    pub key: String,
    pub literal_key: bool,
    pub shell: String,
    pub harness_bin: PathBuf,
}

fn read_or_empty(path: &Path) -> anyhow::Result<String> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

fn backup_and_write(path: &Path, contents: &str) -> anyhow::Result<()> {
    if path.exists() {
        let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S");
        std::fs::copy(path, format!("{}.harness-backup-{stamp}", path.display()))?;
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, contents)?;
    Ok(())
}

/// Validates EVERYTHING first (key, every config file), then writes. A bad file aborts with nothing written.
pub async fn setup(home: &Home, opts: &SetupOpts, run: &mut dyn FnMut(&str, &[String]) -> anyhow::Result<()>) -> anyhow::Result<Vec<String>> {
    let server = opts.server.trim_end_matches('/').to_string();
    let me = Client::new(&server, &opts.key, Duration::from_secs(10))
        .me()
        .await
        .with_context(|| format!("could not verify the key against {server}"))?;

    let hook_cmd = format!("{} hook session-start", opts.harness_bin.display());
    let mut claude = parse_json_config(&read_or_empty(&home.claude_settings())?)
        .map_err(|e| anyhow::anyhow!("{}: {e}", home.claude_settings().display()))?;
    let mut codex_hooks = parse_json_config(&read_or_empty(&home.codex_hooks())?)
        .map_err(|e| anyhow::anyhow!("{}: {e}", home.codex_hooks().display()))?;
    let mut codex_config: toml_edit::DocumentMut = read_or_empty(&home.codex_config())?
        .parse()
        .with_context(|| format!("{} is not valid TOML; nothing was written", home.codex_config().display()))?;
    let claude_changed = add_session_start_hook(&mut claude, &hook_cmd).map_err(|e| anyhow::anyhow!("{}: {e}", home.claude_settings().display()))?;
    let codex_hook_changed = add_session_start_hook(&mut codex_hooks, &hook_cmd).map_err(|e| anyhow::anyhow!("{}: {e}", home.codex_hooks().display()))?;
    let codex_mcp_changed = add_codex_mcp_server(&mut codex_config, &format!("{server}/mcp"));

    let mut done = vec![format!("verified key for {} ({} projects)", me.handle, me.projects.len())];
    settings::save(home, &Config { server_url: server.clone() }, &opts.key)?;
    done.push(format!("wrote {}", home.credentials_file().display()));

    match home.shell_profile(&opts.shell) {
        Some(profile) => {
            let block = "export HARNESS_API_KEY=\"$(cat \"$HOME/.config/harness/credentials\")\"";
            backup_and_write(&profile, &upsert_shell_block(&read_or_empty(&profile)?, block))?;
            done.push(format!("exported HARNESS_API_KEY in {}", profile.display()));
        }
        None => done.push(format!("unknown shell {}: add `export HARNESS_API_KEY=$(cat ~/.config/harness/credentials)` yourself", opts.shell)),
    }

    let header = if opts.literal_key { format!("Authorization: Bearer {}", opts.key) } else { "Authorization: Bearer ${HARNESS_API_KEY}".to_string() };
    let _ = run("claude", &["mcp".into(), "remove".into(), "--scope".into(), "user".into(), "harness".into()]);
    run("claude", &["mcp", "add", "--scope", "user", "--transport", "http", "harness"].map(String::from).into_iter()
        .chain([format!("{server}/mcp"), "--header".into(), header]).collect::<Vec<_>>())
        .context("registering the MCP server with Claude Code (is `claude` on PATH?)")?;
    done.push("registered MCP server `harness` with Claude Code (user scope)".into());

    if codex_mcp_changed {
        backup_and_write(&home.codex_config(), &codex_config.to_string())?;
        done.push(format!("added [mcp_servers.harness] to {}", home.codex_config().display()));
    }
    if claude_changed {
        backup_and_write(&home.claude_settings(), &serde_json::to_string_pretty(&claude)?)?;
        done.push("installed Claude Code SessionStart hook".into());
    }
    if codex_hook_changed {
        backup_and_write(&home.codex_hooks(), &serde_json::to_string_pretty(&codex_hooks)?)?;
        done.push("installed Codex SessionStart hook: approve it once in Codex's /hooks".into());
    }
    if me.projects.iter().all(|p| p == "_team") {
        done.push("note: you belong to no projects yet besides _team; ask an admin to add you".into());
    }
    Ok(done)
}
```

- [ ] **Step 4: Implement `doctor.rs`**

```rust
use crate::{client::Client, settings::{self, Home}};
use harness_core::agent_config::{has_codex_mcp_server, parse_json_config};
use std::{os::unix::fs::PermissionsExt, path::Path, time::Duration};

pub struct Check {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
}

fn check(name: &'static str, ok: bool, detail: impl Into<String>) -> Check {
    Check { name, ok, detail: detail.into() }
}

/// Setup writes an absolute binary path, so match any command ending in `hook session-start`.
fn has_hook(path: &Path) -> bool {
    let Some(doc) = std::fs::read_to_string(path).ok().and_then(|t| parse_json_config(&t).ok()) else {
        return false;
    };
    doc["hooks"]["SessionStart"].as_array().is_some_and(|groups| {
        groups.iter().any(|g| {
            g["hooks"].as_array().is_some_and(|hs| {
                hs.iter().any(|h| h["command"].as_str().is_some_and(|c| c.ends_with("hook session-start")))
            })
        })
    })
}

pub async fn doctor(home: &Home, cwd: &Path, claude_has_server: bool) -> Vec<Check> {
    let mut out = Vec::new();
    let cred = home.credentials_file();
    let mode = std::fs::metadata(&cred).map(|m| m.permissions().mode() & 0o777).ok();
    out.push(check("credentials", mode == Some(0o600), match mode {
        Some(m) => format!("{} mode {m:o}", cred.display()),
        None => "missing: run `harness setup`".into(),
    }));
    let mut projects = Vec::new();
    match settings::load(home) {
        Ok((cfg, key)) => {
            let client = Client::new(&cfg.server_url, &key, Duration::from_secs(5));
            let health = client.healthz().await;
            out.push(check("server", health.is_ok(), format!("{} {}", cfg.server_url, health.err().map(|e| e.to_string()).unwrap_or_else(|| "ok".into()))));
            match client.me().await {
                Ok(me) => {
                    out.push(check("key", true, format!("{} in {:?}", me.handle, me.projects)));
                    projects = me.projects;
                }
                Err(e) => out.push(check("key", false, e.to_string())),
            }
        }
        Err(e) => out.push(check("server", false, e.to_string())),
    }
    out.push(check("claude mcp", claude_has_server, if claude_has_server { "harness registered" } else { "not registered: run `harness setup`" }));
    let codex_mcp = std::fs::read_to_string(home.codex_config()).ok()
        .and_then(|t| t.parse::<toml_edit::DocumentMut>().ok()).is_some_and(|d| has_codex_mcp_server(&d));
    out.push(check("codex mcp", codex_mcp, home.codex_config().display().to_string()));
    out.push(check("claude hook", has_hook(&home.claude_settings()), home.claude_settings().display().to_string()));
    out.push(check("codex hook", has_hook(&home.codex_hooks()), "also approve it once in Codex's /hooks"));
    match settings::find_project(cwd) {
        Some(p) => out.push(check("project", projects.contains(&p), format!("{} → {p}", cwd.display()))),
        None => out.push(check("project", true, "no .harness/config.toml here (fine outside opted-in repos)")),
    }
    out
}
```

- [ ] **Step 5: Wire both into `main.rs`**

Add these variants to `Cmd`:
```rust
    /// Connect this machine: store the key, register MCP with Claude Code and Codex, install hooks
    Setup { #[arg(long)] server: String, #[arg(long)] key: String, #[arg(long)] literal_key: bool },
    /// Check this machine's harness setup
    Doctor,
```
and these arms:
```rust
        Cmd::Setup { server, key, literal_key } => {
            let opts = commands::setup::SetupOpts {
                server, key, literal_key,
                shell: std::env::var("SHELL").unwrap_or_default(),
                harness_bin: std::env::current_exe()?,
            };
            let mut run = |cmd: &str, args: &[String]| -> anyhow::Result<()> {
                let status = std::process::Command::new(cmd).args(args).status()?;
                anyhow::ensure!(status.success(), "{cmd} {} failed", args.join(" "));
                Ok(())
            };
            for line in commands::setup::setup(&home, &opts, &mut run).await? {
                println!("✓ {line}");
            }
            println!("Next: `harness init --project <slug>` in each repo, then restart your shell.");
        }
        Cmd::Doctor => {
            let claude_ok = std::process::Command::new("claude").args(["mcp", "get", "harness"])
                .output().map(|o| o.status.success()).unwrap_or(false);
            let checks = commands::doctor::doctor(&home, &cwd, claude_ok).await;
            for c in &checks {
                println!("{} {:<12} {}", if c.ok { "PASS" } else { "FAIL" }, c.name, c.detail);
            }
            if checks.iter().any(|c| !c.ok) {
                std::process::exit(1);
            }
        }
```

- [ ] **Step 6: Run to verify pass, run the gate, commit**

Run: `cargo test -p harness-cli && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`
Expected: PASS (3 setup + 1 doctor tests, plus the earlier ones).
```bash
git add crates/harness-cli
git commit -m "Add harness setup (validate-then-write) and doctor"
```

---

### Task 19: `harness import`

**Files:**
- Create: `crates/harness-cli/src/commands/import.rs`
- Modify: `src/commands/mod.rs` (`pub mod import;`), `src/main.rs`
- Test: unit tests in `import.rs`

**Interfaces:**
- Consumes: `harness_core::{frontmatter::parse_memory_file, types::{validate_name, validate_description, validate_body, MemoryType}, secrets}`, `client::Client::import`
- Produces:
  - `import::Summary { imported: usize, skipped: usize, rejected: Vec<(String, String)>, defaulted_type: Vec<String> }`.
  - `import::collect(dir: &Path) -> (Vec<serde_json::Value>, Summary)`, a pure-ish read of the directory.
  - `import::import(home, dir, project, dry_run) -> anyhow::Result<Summary>`.

- [ ] **Step 1: Write the failing test**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) {
        std::fs::write(dir.join(name), text).unwrap();
    }

    #[test]
    fn import_reports_bad_files_and_continues() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        write(d, "MEMORY.md", "# index, skipped");
        write(d, "good.md", "---\nname: good-one\ndescription: fine\nmetadata:\n  type: feedback\n  modified: 2026-07-01T00:00:00Z\n---\nbody [[x]]\n");
        write(d, "notype.md", "---\nname: no-type\ndescription: fine\n---\nbody\n");
        write(d, "badname.md", "---\nname: bad name\ndescription: d\n---\nb\n");
        write(d, "leak.md", "---\nname: leaky\ndescription: d\n---\nghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789\n");
        write(d, "nofront.md", "just text");
        write(d, "olddate.md", "---\nname: old-date\ndescription: d\nmetadata:\n  modified: yesterday\n---\nb\n");
        let (items, summary) = collect(d);
        let names: Vec<_> = items.iter().map(|i| i["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["good-one", "no-type", "old-date"], "files are processed in sorted path order");
        assert_eq!(items[0]["type"], "feedback");
        assert_eq!(items[0]["created_at"], "2026-07-01T00:00:00Z");
        assert_eq!(items[1]["type"], "project", "missing type defaults to project");
        assert_eq!(items[2]["created_at"], serde_json::Value::Null, "non-RFC-3339 dates are dropped");
        assert_eq!(summary.defaulted_type, ["no-type", "old-date"]);
        let rejected: Vec<_> = summary.rejected.iter().map(|(f, _)| f.as_str()).collect();
        assert_eq!(rejected, ["badname.md", "leak.md", "nofront.md"]);
        assert!(summary.rejected.iter().all(|(_, why)| !why.contains("ghp_")), "never echoes secrets");
    }
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p harness-cli import`
Expected: FAIL to compile.

- [ ] **Step 3: Implement**

```rust
use crate::{client::Client, settings::{self, Home}};
use harness_core::{frontmatter::parse_memory_file, secrets, types::{MemoryType, validate_body, validate_description, validate_name}};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

#[derive(Debug, Default)]
pub struct Summary {
    pub imported: usize,
    pub skipped: usize,
    pub rejected: Vec<(String, String)>,
    pub defaulted_type: Vec<String>,
}

fn check(m: &harness_core::frontmatter::ParsedMemory) -> Result<(), String> {
    validate_name(&m.name)?;
    validate_description(&m.description)?;
    validate_body(&m.body)?;
    for (field, text) in [("description", &m.description), ("body", &m.body)] {
        let f = secrets::scan(text);
        if !f.is_empty() {
            return Err(secrets::describe(&f, field));
        }
    }
    Ok(())
}

pub fn collect(dir: &Path) -> (Vec<Value>, Summary) {
    let mut summary = Summary::default();
    let mut files: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "md") && p.file_name().is_some_and(|n| n != "MEMORY.md"))
        .collect();
    files.sort();
    let mut items = Vec::new();
    for path in files {
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        let parsed = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| parse_memory_file(&t));
        match parsed.and_then(|m| check(&m).map(|_| m)) {
            Ok(m) => {
                if m.memory_type.is_none() {
                    summary.defaulted_type.push(m.name.clone());
                }
                items.push(json!({
                    "name": m.name, "description": m.description, "body": m.body,
                    "type": m.memory_type.unwrap_or(MemoryType::Project).as_str(),
                    // The server parses RFC 3339; anything else is sent as null, not a batch-breaking 422.
                    "created_at": m.modified.filter(|s| chrono::DateTime::parse_from_rfc3339(s).is_ok()),
                }));
            }
            Err(why) => summary.rejected.push((file, why)),
        }
    }
    (items, summary)
}

pub async fn import(home: &Home, dir: &Path, project: &str, dry_run: bool) -> anyhow::Result<Summary> {
    let (items, mut summary) = collect(dir);
    if dry_run {
        summary.imported = items.len();
        return Ok(summary);
    }
    let (cfg, key) = settings::load(home)?;
    let client = Client::new(&cfg.server_url, &key, Duration::from_secs(60));
    for batch in items.chunks(100) {
        let report = client.import(project, batch).await?;
        summary.imported += report["imported"].as_array().map_or(0, Vec::len);
        summary.skipped += report["skipped"].as_array().map_or(0, Vec::len);
        for r in report["rejected"].as_array().into_iter().flatten() {
            summary.rejected.push((r["name"].as_str().unwrap_or("?").into(), r["reason"].as_str().unwrap_or("").into()));
        }
    }
    Ok(summary)
}
```

- [ ] **Step 4: Wire into `main.rs`**

```rust
    /// Import a directory of frontmatter memory files (e.g. ~/.claude/memory-pools/fight-stack)
    Import { dir: std::path::PathBuf, #[arg(long)] project: String, #[arg(long)] dry_run: bool },
```
```rust
        Cmd::Import { dir, project, dry_run } => {
            let s = commands::import::import(&home, &dir, &project, dry_run).await?;
            println!("imported {}  skipped (already existed) {}  rejected {}  type defaulted to project {}",
                     s.imported, s.skipped, s.rejected.len(), s.defaulted_type.len());
            for (file, why) in &s.rejected {
                println!("  rejected {file}: {why}");
            }
        }
```

- [ ] **Step 5: Run to verify pass, dry-run against the real pool, run the gate, commit**

Run: `cargo test -p harness-cli import`
Expected: PASS.
Run: `cargo run -p harness-cli -- import ~/.claude/memory-pools/fight-stack --project fight-stack --dry-run`
Expected: about 898 counted. Every rejection is listed with a reason. Look for rejected names (pool names fit the regex, see spec §3), and expect `type defaulted to project 1`. Investigate any rejection you didn't expect before Task 20.
Run: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`
```bash
git add crates/harness-cli
git commit -m "Add harness import for frontmatter memory pools"
```

---

### Task 20: Deploy to AWS + Supabase, import the pool, acceptance A1–A7

**Files:**
- Create: `Dockerfile`, `.dockerignore`, `deploy/compose.yaml`, `deploy/Caddyfile`
- Create: `docs/plans/change_logs/<date>-thin-server-deploy.md` (with evidence)
- Modify: `docs/plans/01-thin-server-and-install/spec.md` §16 (resolve each ❓ with what was observed)

**Interfaces:**
- Consumes: the whole server and CLI.
- Produces: a live server URL. Acceptance criteria A1–A7 are each verified, with the evidence recorded in the change log.

- [ ] **Step 1: Container files**

`Dockerfile`:
```dockerfile
FROM rust:1.97-slim-bookworm AS build
WORKDIR /src
ENV SQLX_OFFLINE=true
COPY . .
RUN cargo build --release -p harness-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/harness-server /usr/local/bin/harness-server
ENV PORT=8080
EXPOSE 8080
CMD ["harness-server", "serve"]
```
If the `rust:1.97-slim-bookworm` tag doesn't exist, use the matching `-trixie` pair for **both** stages. The two stages must share a glibc version.

`.dockerignore` (`**/.env` also keeps the machine's `deploy/.env` out of the build):
```
target
**/.env
.git
docs
```
Run: `docker build -t harness-server .`
Expected: the build succeeds offline thanks to the committed `.sqlx/`.

- [ ] **Step 2: Supabase**

1. Create a Supabase project on the **Pro** plan. Free projects pause after a week of inactivity.
2. Database → Extensions: enable `vector`.
3. Settings → Database: copy the **direct** connection string, or the **session-mode** pooler string (port 5432). **Never use the transaction-mode string (6543).**
4. Run the migration from your laptop once, as a dry check: `DATABASE_URL='<supabase>' cargo run -p harness-server -- admin migrate`.
   - If it fails with `type "vector" does not exist`, Supabase installed pgvector in the `extensions` schema. Run `alter role postgres set search_path = "$user", public, extensions;` in the SQL editor, then retry.
   - Record which fix was needed in the change log.

- [ ] **Step 3: AWS machine**

1. Launch one EC2 machine with the Linux image you already use and attach an Elastic IP. Security group: 80 and 443 from anywhere, 22 from your IP only.
2. Install git and Docker with the Compose plugin, then `sudo systemctl enable --now docker` so the containers come back after a reboot.
3. Point a DNS `A` record (e.g. `harness.<your-domain>`) at the Elastic IP.
4. Use the Supabase region nearest the machine's AWS region.

`deploy/compose.yaml`:
```yaml
services:
  server:
    build: ..
    env_file: .env
    environment:
      PORT: "8080"
      HARNESS_EMBED_MODEL: voyage-4
      HARNESS_ALLOWED_HOSTS: ${HARNESS_DOMAIN}
    restart: always
  caddy:
    image: caddy:2
    ports: ["80:80", "443:443"]
    environment:
      HARNESS_DOMAIN: ${HARNESS_DOMAIN}
    volumes:
      - ./Caddyfile:/etc/caddy/Caddyfile:ro
      - caddy_data:/data   # keeps certificates across restarts
    depends_on: [server]
    restart: always
volumes:
  caddy_data: {}
```
`deploy/Caddyfile`:
```
{$HARNESS_DOMAIN} {
	reverse_proxy server:8080
}
```
On the machine only, write `deploy/.env` and `chmod 600` it. It is never committed; `.gitignore`'s `.env` matches at any depth.
```
HARNESS_DOMAIN=harness.<your-domain>
DATABASE_URL=<supabase direct or session-mode string>
VOYAGE_API_KEY=<key>
```
Run on the machine:
```bash
git clone <repo-url> ~/harness-engineer && cd ~/harness-engineer/deploy   # then write .env as above
docker compose build                    # if the Rust build runs out of memory, add a swap file and retry
docker compose run --rm server harness-server admin migrate
docker compose up -d
```
Later deploys repeat the last three commands after `git pull`, from `~/harness-engineer/deploy`.

**A1:** `curl -s https://harness.<your-domain>/healthz` prints `ok`. If the direct Supabase connection fails on IPv6, switch `DATABASE_URL` in `.env` to the session-mode string, run `docker compose up -d`, and note it.

- [ ] **Step 4: Admin bootstrap (A2, part 1)**

On the machine, from `~/harness-engineer/deploy`:
```bash
docker compose exec server harness-server admin add-user david
docker compose exec server harness-server admin add-project fight-stack --name 'Fight stack'
docker compose exec server harness-server admin add-member fight-stack david --admin
docker compose exec server harness-server admin add-key david --label laptop   # copy the hk_… key now
```

- [ ] **Step 5: Install the CLI and run setup (A2, part 2)**

```bash
cargo install --path crates/harness-cli
harness setup --server https://harness.<your-domain> --key hk_…
exec $SHELL
harness doctor
```
Expected: every line PASS.
- Open Claude Code and run `/mcp`; `harness` should show as connected. If it shows an auth error, Claude Code did not expand `${HARNESS_API_KEY}` at user scope. Re-run with `--literal-key` and record that in spec §16.
- Open Codex and approve the new hook in `/hooks`.

- [ ] **Step 6: Map the repos and import the pool (A3, A5)**

```bash
cd ~/Documents/GitHub/prediction-market && harness init --project fight-stack   # then commit .harness/config.toml
cd ~/Documents/GitHub/fight-model      && harness init --project fight-stack   # commit it too
harness import ~/.claude/memory-pools/fight-stack --project fight-stack
```
Expected: the imported count matches the Task 19 dry run, minus anything already present. Within one backfill interval (5 min), embeddings exist:
`docker compose exec server harness-server admin list` on the machine for counts, or query `select count(*) from harness.memories where embedding is null` in the Supabase SQL editor; it should trend to 0.

- [ ] **Step 7: Agent acceptance (A3, A4, A6, A7)**

| Check | How |
|---|---|
| A3 | A new Claude Code session in `prediction-market` shows the wake-up block (ask: "what does the session-start note say?"). Do the same in Codex. |
| A4 | In each agent: search for something you know is in the pool (e.g. "attribution join key"), get the result, write a test memory, update it with a stale revision (expect the stale error), supersede it, then archive it. |
| A6 | `git worktree add ../pm-wt-test` and open a session there; the wake-up block names `fight-stack`. Remove the worktree afterwards. |
| A7 | `docker compose stop server` on the machine, open a session: it starts within about 3 s with "team memory unreachable". Then `docker compose start server`. |

- [ ] **Step 8: Record evidence and resolve the ❓ items**

Write `docs/plans/change_logs/<date>-thin-server-deploy.md` using the format in `.agent/rules/change-logs.md`. Include the commands, outputs (no keys), the import counts, and a screenshot or transcript excerpt for A3 and A4 (redacted, rule 4). Update spec §16 with what was observed for each ❓.
```bash
git add Dockerfile .dockerignore deploy docs/plans
git commit -m "Deploy thin server to AWS + Supabase; acceptance A1-A7 recorded"
git push
```

---

### Task 21: Release binaries for teammates (cargo-dist)

**Files:**
- Create: generated `dist-workspace.toml` and `.github/workflows/release.yml`
- Modify: `crates/harness-server/Cargo.toml` and `crates/harness-core/Cargo.toml` (exclude them from distribution)

**Interfaces:**
- Produces: GitHub Releases containing `harness` for `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu`, plus a shell installer.

- [ ] **Step 1: Initialize cargo-dist**

Run: `cargo install cargo-dist --locked && dist init`
At the interactive prompts, choose **GitHub CI**, the **shell installer**, and the four targets above. Then add this to the server and core manifests so only `harness` ships:
```toml
[package.metadata.dist]
dist = false
```
Run: `dist plan`
Expected: one app (`harness-cli` → binary `harness`), four targets.

- [ ] **Step 2: Release and verify**

```bash
git add dist-workspace.toml .github/workflows/release.yml crates/*/Cargo.toml
git commit -m "Release harness CLI binaries with cargo-dist"
git push && git tag v0.1.0 && git push --tags
```
Expected: the `release` workflow publishes binaries. On a clean shell, the installer command printed on the release page installs `harness`, and `harness --help` runs. Put the install one-liner in the README's teammate section, alongside the `harness setup` instructions.

---

## Self-review notes (writer's checklist, completed)

- **Spec coverage.** §1 acceptance → Task 20; §2 → Task 1; §3 → Task 8; §4 → Tasks 8–12; §5 → Tasks 9–11 and 16; §6 → Task 15; §7 → Task 11; §8 → Tasks 5 and 12; §9 → Tasks 8 and 14; §10 → Task 3; §11 → Task 13; §12 → Tasks 17–19; §13 → Tasks 15, 16 and 20; §14 → each task's tests plus Task 20; §15 build order → task order; §16 ❓ → Task 20 Step 8; §18 planning changes → reflected throughout. Distribution (§13) → Task 21.
- **Type consistency.** These names are the same in every task:
  - `Actor`, `Scope::read_ids`, `scope_for`, `DomainError` variants.
  - `WriteInput`, `UpdateInput`, `ImportItem`, `ImportOutcome`, `MemoryView`, `LinkRef`.
  - `SearchParams`, `SearchOutput`.
  - `Embedder::{Voyage, Fake, Disabled}`, `Kind`, `embedding_text`, `embed_and_store`, `store_embedding`.
  - `log_access`/`AccessKind`, `router(state, allowed_hosts)`.
  - `Home`, `Config`, `settings::{load, save, find_project}`, `Client` methods.
  - `add_session_start_hook`/`has_session_start_hook`, `add_codex_mcp_server`/`has_codex_mcp_server`, `upsert_shell_block`.
- **Placeholder scan.** No TBD/TODO. Every code step has code. Fixed during review: the cleanup Task 18's `has_hook` had been left for later; Task 19's RFC 3339 guard was prose, now code plus a test; the hook test no longer depends on the process's working directory; `/v1/me` sorts with `collate "C"` so `_team` reliably comes first; `setup` reports "no projects" as a warning instead of raising an error after writing; `check_content` was split into `check_description`/`check_body`.

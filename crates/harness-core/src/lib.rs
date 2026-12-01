//! Pure logic shared by the server and the CLI. No I/O lives here (rule 10).

pub mod agent_config;
pub mod change;
pub mod condenser;
pub mod effect;
pub mod frontmatter;
pub mod hash;
pub mod links;
pub mod rrf;
pub mod secrets;
pub mod signals;
pub mod stale;
pub mod text;
pub mod types;
pub mod wakeup;

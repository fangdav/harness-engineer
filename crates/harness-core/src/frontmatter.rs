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
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
        .ok_or("missing frontmatter")?;
    let end = rest.find("\n---").ok_or("unclosed frontmatter")?;
    let (yaml, after) = rest.split_at(end);
    let body = after
        .trim_start_matches("\n---")
        .trim_start_matches(['\r', '\n'])
        .to_string();
    let front: Front =
        serde_yaml_ng::from_str(yaml).map_err(|e| format!("bad frontmatter: {e}"))?;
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
    let doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e| format!("bad .harness/config.toml: {e}"))?;
    doc.get("project")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| "missing `project = \"<slug>\"` in .harness/config.toml".into())
}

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
        assert_eq!(
            parse_project_config("project = \"fight-stack\"\n").unwrap(),
            "fight-stack"
        );
        assert!(parse_project_config("other = 1").is_err());
    }
}

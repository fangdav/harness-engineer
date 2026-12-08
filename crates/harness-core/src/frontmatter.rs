use crate::types::MemoryType;
use serde::{Deserialize, de::DeserializeOwned};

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

/// Splits at the first line that is exactly `---`, returning the YAML before it and the text after it.
fn split_at_closing_fence(rest: &str) -> Option<(&str, String)> {
    let mut start = 0;
    while let Some(i) = rest[start..].find("\n---") {
        let fence = start + i;
        let after = &rest[fence + 4..];
        if after.is_empty() || after.starts_with(['\n', '\r']) {
            let body = after.trim_start_matches(['\r', '\n']);
            return Some((&rest[..fence], body.to_string()));
        }
        start = fence + 1;
    }
    None
}

/// What a skill the agent proposes may declare. Any other key is refused: Claude Code reads
/// keys such as `allowed-tools` and `hooks` as permissions.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillFront {
    name: String,
    description: String,
}

fn front_and_body<F: DeserializeOwned>(text: &str) -> Result<(F, String), String> {
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
        .ok_or("missing frontmatter")?;
    let (yaml, body) = split_at_closing_fence(rest).ok_or("unclosed frontmatter")?;
    let front = serde_yaml_ng::from_str(yaml).map_err(|e| format!("bad frontmatter: {e}"))?;
    Ok((front, body))
}

/// True when `text` opens with frontmatter that gives a `name`, a `description` and nothing
/// else: what a `SKILL.md` needs for both Claude Code and Codex to load it.
pub fn has_only_name_and_description(text: &str) -> bool {
    front_and_body::<SkillFront>(text).is_ok_and(|(front, _)| {
        !front.name.trim().is_empty() && !front.description.trim().is_empty()
    })
}

pub fn parse_memory_file(text: &str) -> Result<ParsedMemory, String> {
    let (front, body): (Front, String) = front_and_body(text)?;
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

/// The change kinds a repo lets the agent merge: `[slow_lane] auto_merge` in its committed
/// `.harness/config.toml`. A file that cannot be read this way lists none.
pub fn auto_merge_kinds(text: &str) -> Vec<String> {
    let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
        return Vec::new();
    };
    doc.get("slow_lane")
        .and_then(|lane| lane.get("auto_merge"))
        .and_then(|kinds| kinds.as_array())
        .map(|kinds| {
            kinds
                .iter()
                .filter_map(|kind| kind.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The config with `kind` taken off `auto_merge` and nothing else touched. None if it is not
/// listed.
pub fn without_auto_merge(text: &str, kind: &str) -> Option<String> {
    let mut doc = text.parse::<toml_edit::DocumentMut>().ok()?;
    let kinds = doc
        .get_mut("slow_lane")?
        .get_mut("auto_merge")?
        .as_array_mut()?;
    let listed = kinds.len();
    kinds.retain(|listed| listed.as_str() != Some(kind));
    (kinds.len() < listed).then(|| doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_merge_is_read_from_and_removed_in_the_repo_config() {
        let config = "# acme\nproject = \"acme-shop\"\n\n[slow_lane]\nauto_merge = [\"stale-removal\", \"skill-add\"] # reviewed\n";
        assert_eq!(auto_merge_kinds(config), ["stale-removal", "skill-add"]);
        assert_eq!(
            without_auto_merge(config, "stale-removal").as_deref(),
            Some(
                "# acme\nproject = \"acme-shop\"\n\n[slow_lane]\nauto_merge = [ \"skill-add\"] # reviewed\n"
            )
        );
        assert_eq!(without_auto_merge(config, "agents-rule-add"), None);
        for none in [
            "project = \"acme-shop\"\n",
            "[slow_lane]\nauto_merge = \"stale-removal\"\n",
            "[slow_lane\n",
        ] {
            assert_eq!(auto_merge_kinds(none), Vec::<String>::new(), "{none}");
            assert_eq!(without_auto_merge(none, "stale-removal"), None, "{none}");
        }
    }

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
        assert_eq!(
            parse_memory_file("no frontmatter here").unwrap_err(),
            "missing frontmatter"
        );
        assert_eq!(
            parse_memory_file("---\nname: n\n(no closing fence)").unwrap_err(),
            "unclosed frontmatter"
        );
    }

    #[test]
    fn closing_fence_is_a_whole_line() {
        let m = parse_memory_file("---\nname: n\ndescription: d\n---\n---\nhr above\n").unwrap();
        assert_eq!(m.body, "---\nhr above\n");
        assert_eq!(
            parse_memory_file("---\nname: n\ndescription: d\n----\nbody").unwrap_err(),
            "unclosed frontmatter"
        );
        let m = parse_memory_file("---\r\nname: n\r\ndescription: d\r\n---\r\nbody").unwrap();
        assert_eq!((m.name.as_str(), m.body.as_str()), ("n", "body"));
        let m = parse_memory_file("---\nname: n\ndescription: d\n---").unwrap();
        assert_eq!(m.body, "");
    }

    #[test]
    fn bad_yaml_and_unknown_type_are_errors_with_text() {
        let err = parse_memory_file("---\nname: n\n---\nbody").unwrap_err();
        assert!(err.starts_with("bad frontmatter: "), "{err}");
        let err =
            parse_memory_file("---\nname: n\ndescription: d\nmetadata:\n  type: bogus\n---\nbody")
                .unwrap_err();
        assert_eq!(err, "unknown MemoryType: bogus");
    }

    #[test]
    fn a_skill_needs_a_name_and_a_description_and_may_hold_no_other_key() {
        let skill = "---\nname: seed-the-db\ndescription: Use when order tests need data.\n---\n\n1. Run `just seed`.\n";
        assert!(has_only_name_and_description(skill));
        for bad in [
            "1. Run `just seed`.\n",
            "---\nname: seed-the-db\n---\nbody",
            "---\nname: seed-the-db\ndescription: \"\"\n---\nbody",
            "---\nname: seed-the-db\ndescription: d\n",
            "---\nname: seed-the-db\ndescription: d\nallowed-tools: Bash\n---\nbody",
            "---\nname: seed-the-db\ndescription: d\nhooks:\n  PreToolUse: []\n---\nbody",
            "---\nname: seed-the-db\ndescription: d\nname: other\n---\nbody",
            "---\nname: seed-the-db\ndescription: d\n\"allowed-tools\": Bash\n---\nbody",
            "---\nname: seed-the-db\ndescription: d\n<<: {allowed-tools: Bash}\n---\nbody",
            "---\r\nname: seed-the-db\r\ndescription: d\r\nhooks: {}\r\n---\r\nbody",
            "\n---\nname: seed-the-db\ndescription: d\n---\nbody",
            "\u{feff}---\nname: seed-the-db\ndescription: d\n---\nbody",
            "---\nname: [seed-the-db]\ndescription: d\n---\nbody",
        ] {
            assert!(!has_only_name_and_description(bad), "{bad:?}");
        }
    }

    #[test]
    fn project_config() {
        assert_eq!(
            parse_project_config("project = \"fight-stack\"\n").unwrap(),
            "fight-stack"
        );
        assert_eq!(
            parse_project_config("other = 1").unwrap_err(),
            "missing `project = \"<slug>\"` in .harness/config.toml"
        );
    }
}

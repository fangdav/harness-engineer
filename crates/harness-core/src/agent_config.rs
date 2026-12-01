use serde_json::{Value, json};

pub const SHELL_BLOCK_START: &str = "# >>> harness >>>";
pub const SHELL_BLOCK_END: &str = "# <<< harness <<<";

pub fn parse_json_config(text: &str) -> Result<Value, String> {
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(text)
        .map_err(|e| format!("not valid JSON ({e}); fix the file by hand, nothing was written"))
}

fn session_start(doc: &Value) -> Option<&Vec<Value>> {
    doc.get("hooks")?.get("SessionStart")?.as_array()
}

pub fn has_session_start_hook(doc: &Value, command: &str) -> bool {
    session_start(doc).is_some_and(|groups| {
        groups.iter().any(|g| {
            g.get("hooks")
                .and_then(Value::as_array)
                .is_some_and(|hs| hs.iter().any(|h| h["command"] == command))
        })
    })
}

pub fn add_session_start_hook(doc: &mut Value, command: &str) -> Result<bool, String> {
    // Validate the whole shape before mutating, so an error leaves the doc untouched.
    let obj = doc
        .as_object()
        .ok_or("expected a JSON object at the top level")?;
    if let Some(h) = obj.get("hooks") {
        let h = h.as_object().ok_or("`hooks` is not an object")?;
        if let Some(s) = h.get("SessionStart") {
            s.as_array().ok_or("`hooks.SessionStart` is not an array")?;
        }
    }
    if has_session_start_hook(doc, command) {
        return Ok(false);
    }
    let hooks = doc
        .as_object_mut()
        .expect("shape validated above")
        .entry("hooks")
        .or_insert_with(|| json!({}));
    let groups = hooks
        .as_object_mut()
        .expect("shape validated above")
        .entry("SessionStart")
        .or_insert_with(|| json!([]));
    groups
        .as_array_mut()
        .expect("shape validated above")
        .push(json!({"hooks": [{"type": "command", "command": command, "timeout": 5}]}));
    Ok(true)
}

pub fn has_codex_mcp_server(doc: &toml_edit::DocumentMut) -> bool {
    doc.get("mcp_servers")
        .and_then(|t| t.get("harness"))
        .is_some()
}

pub fn add_codex_mcp_server(doc: &mut toml_edit::DocumentMut, url: &str) -> Result<bool, String> {
    if doc.get("mcp_servers").is_some_and(|s| !s.is_table()) {
        return Err("`mcp_servers` is not a table".into());
    }
    let current = doc
        .get("mcp_servers")
        .and_then(|t| t.get("harness"))
        .map(|h| {
            (
                h.get("url").and_then(|v| v.as_str()).map(str::to_string),
                h.get("bearer_token_env_var")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
            )
        });
    if current == Some((Some(url.to_string()), Some("HARNESS_API_KEY".to_string()))) {
        return Ok(false);
    }
    let servers = doc.entry("mcp_servers").or_insert(toml_edit::table());
    if let Some(t) = servers.as_table_mut() {
        t.set_implicit(true);
    }
    // toml_edit 0.25 would otherwise create `harness` as an inline table, not `[mcp_servers.harness]`.
    if !servers.get("harness").is_some_and(|h| h.is_table()) {
        servers["harness"] = toml_edit::table();
    }
    servers["harness"]["url"] = toml_edit::value(url);
    servers["harness"]["bearer_token_env_var"] = toml_edit::value("HARNESS_API_KEY");
    Ok(true)
}

pub fn upsert_shell_block(profile: &str, body: &str) -> String {
    let block = format!("{SHELL_BLOCK_START}\n{body}\n{SHELL_BLOCK_END}");
    match (
        profile.find(SHELL_BLOCK_START),
        profile.find(SHELL_BLOCK_END),
    ) {
        (Some(s), Some(e)) if e > s => {
            format!(
                "{}{}{}",
                &profile[..s],
                block,
                &profile[e + SHELL_BLOCK_END.len()..]
            )
        }
        _ => {
            let sep = if profile.is_empty() || profile.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            format!("{profile}{sep}\n{block}\n")
        }
    }
}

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
        assert_eq!(
            doc["hooks"]["SessionStart"][0]["hooks"][0],
            json!({"type":"command","command":CMD,"timeout":5})
        );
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
        assert_eq!(
            wrong_shape,
            json!({"hooks": "oops"}),
            "doc untouched on error"
        );
    }

    #[test]
    fn codex_mcp_server_is_merged_preserving_other_tables() {
        let mut doc: toml_edit::DocumentMut =
            "model = \"gpt\"\n\n[projects.\"/x\"]\ntrust_level = \"trusted\"\n"
                .parse()
                .unwrap();
        assert!(add_codex_mcp_server(&mut doc, "https://h.example/mcp").unwrap());
        assert!(!add_codex_mcp_server(&mut doc, "https://h.example/mcp").unwrap());
        let s = doc.to_string();
        assert!(s.contains("trust_level = \"trusted\""));
        assert!(s.contains("[mcp_servers.harness]"));
        assert!(s.contains("bearer_token_env_var = \"HARNESS_API_KEY\""));
        assert!(has_codex_mcp_server(&doc));
    }

    #[test]
    fn codex_mcp_servers_of_the_wrong_type_is_an_error_not_a_panic() {
        let mut doc: toml_edit::DocumentMut = "mcp_servers = 1\n".parse().unwrap();
        assert_eq!(
            add_codex_mcp_server(&mut doc, "https://h.example/mcp").unwrap_err(),
            "`mcp_servers` is not a table"
        );
        assert_eq!(
            doc.to_string(),
            "mcp_servers = 1\n",
            "doc untouched on error"
        );
    }

    #[test]
    fn user_key_order_survives_a_rewrite() {
        let mut doc = parse_json_config(r#"{"zeta":1,"alpha":2}"#).unwrap();
        add_session_start_hook(&mut doc, CMD).unwrap();
        let out = serde_json::to_string(&doc).unwrap();
        assert!(
            out.find("zeta").unwrap() < out.find("alpha").unwrap(),
            "{out}"
        );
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

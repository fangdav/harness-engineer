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

/// Our hook for `command` is any command that runs a binary called `harness` with the same words
/// after it, e.g. `hook end`. Setup refuses binary paths with whitespace, so the first space ends the path.
fn is_ours(hook: &Value, command: &str) -> bool {
    let tail = command.split_once(' ').map_or(command, |(_, tail)| tail);
    hook["command"].as_str().is_some_and(|c| {
        c.split_once(' ')
            .is_some_and(|(program, t)| t == tail && program.rsplit('/').next() == Some("harness"))
    })
}

pub fn has_hook(doc: &Value, event: &str, command: &str) -> bool {
    let groups = doc
        .get("hooks")
        .and_then(|h| h.get(event))
        .and_then(Value::as_array);
    groups.is_some_and(|groups| {
        groups.iter().any(|g| {
            g.get("hooks")
                .and_then(Value::as_array)
                .is_some_and(|hs| hs.iter().any(|h| is_ours(h, command)))
        })
    })
}

/// Installs `command` as our hook for `event`. An existing harness hook with another binary path is
/// rewritten in place (and any further copies removed) instead of getting a second entry.
pub fn add_hook(
    doc: &mut Value,
    event: &str,
    command: &str,
    timeout_secs: u64,
) -> Result<bool, String> {
    // Validate the whole shape before mutating, so an error leaves the doc untouched.
    let obj = doc
        .as_object()
        .ok_or("expected a JSON object at the top level")?;
    if let Some(h) = obj.get("hooks") {
        let h = h.as_object().ok_or("`hooks` is not an object")?;
        if let Some(s) = h.get(event) {
            s.as_array()
                .ok_or(format!("`hooks.{event}` is not an array"))?;
        }
    }
    if !has_hook(doc, event, command) {
        let hooks = doc
            .as_object_mut()
            .expect("shape validated above")
            .entry("hooks")
            .or_insert_with(|| json!({}));
        let groups = hooks
            .as_object_mut()
            .expect("shape validated above")
            .entry(event)
            .or_insert_with(|| json!([]));
        groups.as_array_mut().expect("shape validated above").push(
            json!({"hooks": [{"type": "command", "command": command, "timeout": timeout_secs}]}),
        );
        return Ok(true);
    }
    let before = doc.clone();
    let groups = doc["hooks"][event]
        .as_array_mut()
        .expect("has_hook found the array");
    let mut seen = false;
    for group in groups.iter_mut() {
        let Some(hs) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
            continue;
        };
        hs.retain_mut(|h| {
            if !is_ours(h, command) {
                return true;
            }
            let keep = !seen;
            seen = true;
            if keep {
                h["command"] = json!(command);
            }
            keep
        });
    }
    groups.retain(|g| {
        g.get("hooks")
            .and_then(Value::as_array)
            .is_none_or(|hs| !hs.is_empty())
    });
    Ok(*doc != before)
}

pub fn has_codex_mcp_server(doc: &toml_edit::DocumentMut) -> bool {
    doc.get("mcp_servers")
        .and_then(|t| t.get("harness"))
        .is_some()
}

/// Replaces `[mcp_servers.harness]` as a whole, so a stale `command`/`args` from a stdio entry cannot linger.
pub fn add_codex_mcp_server(doc: &mut toml_edit::DocumentMut, url: &str) -> Result<bool, String> {
    if doc.get("mcp_servers").is_some_and(|s| !s.is_table()) {
        return Err("`mcp_servers` is not a table".into());
    }
    let up_to_date = doc
        .get("mcp_servers")
        .and_then(|t| t.get("harness"))
        .and_then(|h| h.as_table_like())
        .is_some_and(|h| {
            h.len() == 2
                && h.get("url").and_then(|v| v.as_str()) == Some(url)
                && h.get("bearer_token_env_var").and_then(|v| v.as_str()) == Some("HARNESS_API_KEY")
        });
    if up_to_date {
        return Ok(false);
    }
    let servers = doc.entry("mcp_servers").or_insert(toml_edit::table());
    if let Some(t) = servers.as_table_mut() {
        t.set_implicit(true);
    }
    // toml_edit 0.25 would otherwise create `harness` as an inline table, not `[mcp_servers.harness]`.
    servers["harness"] = toml_edit::table();
    servers["harness"]["url"] = toml_edit::value(url);
    servers["harness"]["bearer_token_env_var"] = toml_edit::value("HARNESS_API_KEY");
    Ok(true)
}

pub fn upsert_shell_block(profile: &str, body: &str) -> String {
    let block = format!("{SHELL_BLOCK_START}\n{body}\n{SHELL_BLOCK_END}");
    match profile.find(SHELL_BLOCK_START) {
        Some(s) => {
            // A block whose end marker is gone is only its start marker: replacing that much
            // keeps a re-run from appending a second block, and removes nothing of the user's.
            let end = profile[s..]
                .find(SHELL_BLOCK_END)
                .map_or(s + SHELL_BLOCK_START.len(), |e| {
                    s + e + SHELL_BLOCK_END.len()
                });
            format!("{}{}{}", &profile[..s], block, &profile[end..])
        }
        None => {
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
        assert!(add_hook(&mut doc, "SessionStart", CMD, 5).unwrap());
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
        assert!(add_hook(&mut doc, "SessionStart", CMD, 5).unwrap());
        assert!(!add_hook(&mut doc, "SessionStart", CMD, 5).unwrap());
        assert_eq!(doc["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        assert!(has_hook(&doc, "SessionStart", CMD));
    }

    #[test]
    fn a_moved_binary_replaces_our_hook_in_place_and_leaves_others_alone() {
        let mut doc = parse_json_config(
            r#"{"hooks":{"SessionStart":[
                {"hooks":[{"type":"command","command":"/old/harness hook session-start","timeout":5}]},
                {"hooks":[{"type":"command","command":"theirs --on-start"}]},
                {"hooks":[{"type":"command","command":"/older/harness hook session-start"}]}]}}"#,
        )
        .unwrap();
        assert!(add_hook(&mut doc, "SessionStart", CMD, 5).unwrap());
        assert_eq!(
            doc["hooks"]["SessionStart"],
            json!([
                {"hooks":[{"type":"command","command":CMD,"timeout":5}]},
                {"hooks":[{"type":"command","command":"theirs --on-start"}]}
            ])
        );
        assert!(!add_hook(&mut doc, "SessionStart", CMD, 5).unwrap());
    }

    #[test]
    fn invalid_json_is_rejected_not_overwritten() {
        assert!(parse_json_config("{ not json").is_err());
        let mut wrong_shape = json!({"hooks": "oops"});
        assert!(add_hook(&mut wrong_shape, "SessionStart", CMD, 5).is_err());
        assert_eq!(
            wrong_shape,
            json!({"hooks": "oops"}),
            "doc untouched on error"
        );
    }

    #[test]
    fn stop_and_session_end_hooks_sit_beside_a_users_own_stop_hook() {
        const END: &str = "/opt/bin/harness hook end";
        let mut doc = parse_json_config(
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"reindex"}]}]}}"#,
        )
        .unwrap();
        for event in ["Stop", "SessionEnd"] {
            assert!(add_hook(&mut doc, event, END, 2).unwrap());
            assert!(!add_hook(&mut doc, event, END, 2).unwrap());
        }
        assert_eq!(
            doc["hooks"],
            json!({
                "Stop": [
                    {"hooks": [{"type": "command", "command": "reindex"}]},
                    {"hooks": [{"type": "command", "command": END, "timeout": 2}]}
                ],
                "SessionEnd": [{"hooks": [{"type": "command", "command": END, "timeout": 2}]}]
            })
        );
        let mut wrong_shape = json!({"hooks": {"Stop": "oops"}});
        assert_eq!(
            add_hook(&mut wrong_shape, "Stop", END, 2).unwrap_err(),
            "`hooks.Stop` is not an array"
        );
    }

    #[test]
    fn a_session_start_hook_is_not_mistaken_for_an_end_hook() {
        let mut doc = parse_json_config("").unwrap();
        add_hook(&mut doc, "SessionStart", CMD, 5).unwrap();
        add_hook(&mut doc, "Stop", CMD, 5).unwrap();
        assert!(!has_hook(&doc, "Stop", "/x/harness hook end"));
        assert!(!has_hook(&doc, "SessionEnd", CMD));
        assert!(has_hook(&doc, "Stop", "/x/harness hook session-start"));
        assert!(add_hook(&mut doc, "Stop", "/x/harness hook end", 2).unwrap());
        assert_eq!(doc["hooks"]["Stop"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn another_tools_hook_with_the_same_words_is_not_ours() {
        const END: &str = "/opt/bin/harness hook end";
        let theirs = json!([
            {"hooks": [{"type": "command", "command": "othertool hook end"}]},
            {"hooks": [{"type": "command", "command": "/opt/bin/harness-lint hook end"}]}
        ]);
        let mut doc = json!({"hooks": {"Stop": theirs.clone()}});
        assert!(!has_hook(&doc, "Stop", END));
        assert!(add_hook(&mut doc, "Stop", END, 2).unwrap());
        assert_eq!(
            doc["hooks"]["Stop"].as_array().unwrap()[..2],
            theirs.as_array().unwrap()[..]
        );
        assert_eq!(doc["hooks"]["Stop"][2]["hooks"][0]["command"], END);
        assert!(has_hook(&doc, "Stop", "harness hook end"));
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
    fn a_stale_stdio_entry_is_replaced_not_merged() {
        let mut doc: toml_edit::DocumentMut =
            "[mcp_servers.harness]\ncommand = \"old\"\nargs = [\"x\"]\n\n[mcp_servers.other]\ncommand = \"keep\"\n"
                .parse()
                .unwrap();
        assert!(add_codex_mcp_server(&mut doc, "https://h.example/mcp").unwrap());
        assert_eq!(
            doc.to_string(),
            "[mcp_servers.harness]\nurl = \"https://h.example/mcp\"\nbearer_token_env_var = \"HARNESS_API_KEY\"\n\n[mcp_servers.other]\ncommand = \"keep\"\n"
        );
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
        add_hook(&mut doc, "SessionStart", CMD, 5).unwrap();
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

    #[test]
    fn a_damaged_shell_block_is_repaired_once_not_appended_to_on_every_run() {
        let body = "export HARNESS_API_KEY=new";
        for damaged in [
            format!("export A=1\n{SHELL_BLOCK_START}\nexport B=2\n"),
            format!("{SHELL_BLOCK_END}\nexport A=1\n{SHELL_BLOCK_START}\nexport B=2\n"),
        ] {
            let once = upsert_shell_block(&damaged, body);
            assert_eq!(once.matches(SHELL_BLOCK_START).count(), 1, "{once}");
            assert!(
                once.contains(&format!("{SHELL_BLOCK_START}\n{body}\n{SHELL_BLOCK_END}")),
                "{once}"
            );
            assert!(once.contains("export A=1\n") && once.contains("export B=2\n"));
            assert_eq!(
                upsert_shell_block(&once, body),
                once,
                "a re-run adds nothing"
            );
        }
    }
}

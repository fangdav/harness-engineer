//! Shrinks a raw Claude Code transcript (JSONL) to the text the fast-lane engine reads.
//! The format is internal to Claude Code and changes between versions, so this reads a few
//! fields from three entry types and skips everything else without complaint.

use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    str::FromStr,
};

const ARGS_CHARS: usize = 200;
const ERROR_CHARS: usize = 300;
const SKIP_FLAGS: [&str; 4] = [
    "isMeta",
    "isSidechain",
    "isCompactSummary",
    "isApiErrorMessage",
];

/// How much of an optional category to keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Keep {
    #[default]
    Off,
    Chars(usize),
    Full,
}

impl FromStr for Keep {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "off" => Ok(Keep::Off),
            "full" => Ok(Keep::Full),
            n => n
                .parse()
                .map(Keep::Chars)
                .map_err(|_| format!("expected off, full or a number of characters; got {n:?}")),
        }
    }
}

impl Keep {
    fn apply(self, text: &str) -> Option<String> {
        match self {
            Keep::Off => None,
            Keep::Chars(n) => Some(text.chars().take(n).collect()),
            Keep::Full => Some(text.to_string()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CondenserConfig {
    pub queue: bool,
    pub thinking: Keep,
    pub ok_output: Keep,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Condensed {
    pub text: String,
    /// Bytes of `raw` covered, ending at the last newline. The caller stores this as the next offset.
    pub consumed: usize,
    /// Prompts a person typed: not tool results, not hook text, not compaction summaries.
    pub user_prompts: usize,
}

enum Line {
    Plain(String),
    Tool {
        call: String,
        outcome: Option<String>,
    },
    Queued(String),
}

fn block_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

pub fn condense(raw: &[u8], cfg: &CondenserConfig) -> Condensed {
    let consumed = raw.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    let mut lines: Vec<Line> = Vec::new();
    let mut tool_line: HashMap<String, usize> = HashMap::new();
    let mut prompts: HashSet<String> = HashSet::new();
    let mut user_prompts = 0;
    let mut prompt = |lines: &mut Vec<Line>, text: &str| {
        prompts.insert(text.trim().to_string());
        user_prompts += 1;
        lines.push(Line::Plain(format!("[you] {text}")));
    };

    for entry in raw[..consumed]
        .split(|&b| b == b'\n')
        .filter_map(|l| serde_json::from_slice::<Value>(l).ok())
    {
        if SKIP_FLAGS.iter().any(|f| entry[*f] == true) {
            continue;
        }
        let content = &entry["message"]["content"];
        match entry["type"].as_str() {
            Some("user") => {
                if let Some(text) = content.as_str() {
                    prompt(&mut lines, text);
                }
                for block in content.as_array().into_iter().flatten() {
                    match block["type"].as_str() {
                        Some("text") => {
                            prompt(&mut lines, block["text"].as_str().unwrap_or_default())
                        }
                        Some("tool_result") => {
                            let text = block_text(&block["content"]);
                            let outcome = if block["is_error"] == true {
                                let cut: String = text.chars().take(ERROR_CHARS).collect();
                                format!("ERROR: {cut}")
                            } else {
                                cfg.ok_output
                                    .apply(&text)
                                    .map_or("ok".to_string(), |t| format!("ok: {t}"))
                            };
                            let at = block["tool_use_id"]
                                .as_str()
                                .and_then(|id| tool_line.get(id));
                            if let Some(Line::Tool { outcome: slot, .. }) =
                                at.and_then(|&i| lines.get_mut(i))
                            {
                                *slot = Some(outcome);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Some("assistant") => {
                for block in content.as_array().into_iter().flatten() {
                    match block["type"].as_str() {
                        Some("text") => lines.push(Line::Plain(format!(
                            "[claude] {}",
                            block["text"].as_str().unwrap_or_default()
                        ))),
                        Some("thinking") => {
                            let text = block["thinking"].as_str().unwrap_or_default();
                            if let Some(kept) = cfg.thinking.apply(text).filter(|t| !t.is_empty()) {
                                lines.push(Line::Plain(format!("[thinking] {kept}")));
                            }
                        }
                        Some("tool_use") => {
                            let args: String = block["input"]
                                .to_string()
                                .chars()
                                .take(ARGS_CHARS)
                                .collect();
                            if let Some(id) = block["id"].as_str() {
                                tool_line.insert(id.to_string(), lines.len());
                            }
                            lines.push(Line::Tool {
                                call: format!(
                                    "[tool] {} {args}",
                                    block["name"].as_str().unwrap_or("?")
                                ),
                                outcome: None,
                            });
                        }
                        _ => {}
                    }
                }
            }
            Some("queue-operation") if cfg.queue && entry["operation"] == "enqueue" => {
                if let Some(text) = entry["content"].as_str() {
                    lines.push(Line::Queued(text.to_string()));
                }
            }
            _ => {}
        }
    }

    let mut text = String::new();
    for line in &lines {
        match line {
            Line::Plain(s) => text.push_str(s),
            Line::Tool { call, outcome } => {
                text.push_str(call);
                text.push_str(" → ");
                text.push_str(outcome.as_deref().unwrap_or("(no result yet)"));
            }
            // A queued prompt that was later delivered already appears as a `[you]` line.
            Line::Queued(s) if prompts.contains(s.trim()) => continue,
            Line::Queued(s) => {
                text.push_str("[queued] ");
                text.push_str(s);
            }
        }
        text.push('\n');
    }
    Condensed {
        text,
        consumed,
        user_prompts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user(text: &str) -> String {
        json!({"type": "user", "sessionId": "s", "uuid": "u", "message": {"role": "user", "content": text}}).to_string()
    }
    fn says(text: &str) -> String {
        json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}}).to_string()
    }
    fn thinks(text: &str) -> String {
        json!({"type": "assistant", "message": {"content": [{"type": "thinking", "thinking": text, "signature": "c2ln"}]}}).to_string()
    }
    fn calls(id: &str, name: &str, input: serde_json::Value) -> String {
        json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}}).to_string()
    }
    fn result(id: &str, content: serde_json::Value, is_error: Option<bool>) -> String {
        let mut block = json!({"type": "tool_result", "tool_use_id": id, "content": content});
        if let Some(e) = is_error {
            block["is_error"] = json!(e);
        }
        json!({"type": "user", "toolUseResult": {"stdout": "ignored copy"}, "message": {"content": [block]}}).to_string()
    }
    fn queued(op: &str, text: &str) -> String {
        json!({"type": "queue-operation", "operation": op, "content": text}).to_string()
    }
    fn jsonl(lines: &[String]) -> Vec<u8> {
        (lines.join("\n") + "\n").into_bytes()
    }
    const BASE: CondenserConfig = CondenserConfig {
        queue: false,
        thinking: Keep::Off,
        ok_output: Keep::Off,
    };

    #[test]
    fn base_keeps_talk_tool_calls_and_errors() {
        let raw = jsonl(&[
            user("run the order tests"),
            says("Running them."),
            calls("t1", "Bash", json!({"command": "cargo test -p orders"})),
            result("t1", json!("error: no such feature `db`"), Some(true)),
            calls("t2", "Read", json!({"file_path": "shopkeep.toml"})),
            result("t2", json!("retry_budget = 7"), None),
        ]);
        let out = condense(&raw, &BASE);
        assert_eq!(
            out.text,
            "[you] run the order tests\n[claude] Running them.\n\
             [tool] Bash {\"command\":\"cargo test -p orders\"} → ERROR: error: no such feature `db`\n\
             [tool] Read {\"file_path\":\"shopkeep.toml\"} → ok\n"
        );
        assert_eq!((out.user_prompts, out.consumed), (1, raw.len()));
    }

    #[test]
    fn typed_text_blocks_count_as_prompts_and_tool_results_do_not() {
        let typed = json!({"type": "user", "message": {"content": [
            {"type": "text", "text": "use the staging bucket"},
            {"type": "image", "source": {"data": "aGk="}}
        ]}})
        .to_string();
        let raw = jsonl(&[
            typed,
            calls("t1", "Bash", json!({"command": "ls"})),
            result("t1", json!("a.txt"), Some(false)),
        ]);
        let out = condense(&raw, &BASE);
        assert_eq!(
            out.text,
            "[you] use the staging bucket\n[tool] Bash {\"command\":\"ls\"} → ok\n"
        );
        assert_eq!(out.user_prompts, 1);
    }

    #[test]
    fn ok_output_is_off_cut_or_full() {
        let long = "x".repeat(900);
        let raw = jsonl(&[
            calls("t1", "Read", json!({})),
            result("t1", json!([{"type": "text", "text": long}]), Some(false)),
        ]);
        let with = |keep| {
            condense(
                &raw,
                &CondenserConfig {
                    ok_output: keep,
                    ..BASE
                },
            )
            .text
        };
        assert_eq!(with(Keep::Off), "[tool] Read {} → ok\n");
        assert_eq!(
            with(Keep::Chars(500)),
            format!("[tool] Read {{}} → ok: {}\n", "x".repeat(500))
        );
        assert_eq!(
            with(Keep::Full),
            format!("[tool] Read {{}} → ok: {}\n", "x".repeat(900))
        );
    }

    #[test]
    fn thinking_appears_only_when_on_and_never_the_signature() {
        let raw = jsonl(&[thinks("the fixture uses port 5433"), thinks("")]);
        assert_eq!(condense(&raw, &BASE).text, "");
        let on = condense(
            &raw,
            &CondenserConfig {
                thinking: Keep::Full,
                ..BASE
            },
        )
        .text;
        assert_eq!(on, "[thinking] the fixture uses port 5433\n");
        let cut = condense(
            &raw,
            &CondenserConfig {
                thinking: Keep::Chars(11),
                ..BASE
            },
        )
        .text;
        assert_eq!(cut, "[thinking] the fixture\n");
    }

    #[test]
    fn queued_prompts_appear_once_and_only_if_never_delivered() {
        let raw = jsonl(&[
            queued("enqueue", "use the staging key"),
            queued("enqueue", "also bump the version"),
            queued("remove", "use the staging key"),
            queued("dequeue", "also bump the version"),
            user("also bump the version"),
        ]);
        let on = condense(
            &raw,
            &CondenserConfig {
                queue: true,
                ..BASE
            },
        );
        assert_eq!(
            on.text,
            "[queued] use the staging key\n[you] also bump the version\n"
        );
        assert_eq!(on.user_prompts, 1, "a queued line is not a prompt");
        assert_eq!(condense(&raw, &BASE).text, "[you] also bump the version\n");
    }

    #[test]
    fn unknown_types_and_fields_are_ignored() {
        let raw = jsonl(&[
            json!({"type": "atis-latch", "atis": {"x": 1}}).to_string(),
            json!({"type": "api-request-blob", "message": {"content": [{"type": "text", "text": "a copy"}]}}).to_string(),
            json!({"type": "attachment", "attachment": {"type": "hook_success"}}).to_string(),
            "not json at all".to_string(),
            json!({"type": "user", "brandNewField": [1, 2], "message": {"content": "hello"}}).to_string(),
            json!({"type": "assistant", "message": {"content": [{"type": "brand_new_block", "text": "x"}]}}).to_string(),
            json!({"no_type": true}).to_string(),
            json!([1, 2, 3]).to_string(),
        ]);
        assert_eq!(condense(&raw, &BASE).text, "[you] hello\n");
    }

    #[test]
    fn meta_sidechain_summary_and_api_error_entries_are_skipped() {
        let mut lines = Vec::new();
        for flag in ["isMeta", "isSidechain", "isCompactSummary"] {
            let mut e: serde_json::Value = serde_json::from_str(&user("skip me")).unwrap();
            e[flag] = json!(true);
            lines.push(e.to_string());
        }
        let mut api: serde_json::Value = serde_json::from_str(&says("API Error: 529")).unwrap();
        api["isApiErrorMessage"] = json!(true);
        lines.push(api.to_string());
        let mut kept: serde_json::Value = serde_json::from_str(&user("keep me")).unwrap();
        kept["isMeta"] = json!(false);
        lines.push(kept.to_string());
        let out = condense(&jsonl(&lines), &BASE);
        assert_eq!(
            (out.text.as_str(), out.user_prompts),
            ("[you] keep me\n", 1)
        );
    }

    #[test]
    fn a_partial_last_line_is_left_for_next_time() {
        let mut raw = jsonl(&[user("first")]);
        let whole = raw.len();
        raw.extend_from_slice(br#"{"type":"user","message":{"content":"half wr"#);
        let out = condense(&raw, &BASE);
        assert_eq!((out.text.as_str(), out.consumed), ("[you] first\n", whole));
        assert_eq!(condense(b"", &BASE).consumed, 0);
        assert_eq!(condense(br#"{"type":"user""#, &BASE).consumed, 0);
    }

    #[test]
    fn long_arguments_and_errors_are_cut_on_character_boundaries() {
        let raw = jsonl(&[
            calls("t1", "Write", json!({"content": "é".repeat(400)})),
            result("t1", json!("ü".repeat(400)), Some(true)),
        ]);
        let text = condense(&raw, &BASE).text;
        let (args, err) = text.trim_end().split_once(" → ERROR: ").unwrap();
        assert_eq!(
            args.strip_prefix("[tool] Write ").unwrap().chars().count(),
            200
        );
        assert_eq!(err, "ü".repeat(300));
    }

    #[test]
    fn a_call_whose_result_is_not_in_this_slice_says_so() {
        let raw = jsonl(&[calls("t1", "Bash", json!({"command": "sleep 99"}))]);
        assert_eq!(
            condense(&raw, &BASE).text,
            "[tool] Bash {\"command\":\"sleep 99\"} → (no result yet)\n"
        );
        let orphan = jsonl(&[result("t0", json!("from an earlier slice"), Some(true))]);
        assert_eq!(condense(&orphan, &BASE).text, "");
    }

    #[test]
    fn keep_parses_from_config_strings() {
        assert_eq!("off".parse::<Keep>(), Ok(Keep::Off));
        assert_eq!("full".parse::<Keep>(), Ok(Keep::Full));
        assert_eq!("500".parse::<Keep>(), Ok(Keep::Chars(500)));
        assert!("lots".parse::<Keep>().is_err());
    }

    /// The ablation's synthetic set means what `condenser-ablation.md` says only if this holds.
    /// The arms here are the ones in that file and in `evals/condenser/ablation.py`.
    #[test]
    fn synthetic_cases_expose_each_lesson_only_to_its_arms() {
        let arm = |queue, thinking, ok_output| CondenserConfig {
            queue,
            thinking,
            ok_output,
        };
        let arms = [
            ("a0", BASE),
            ("a1", arm(true, Keep::Off, Keep::Off)),
            ("a2", arm(false, Keep::Full, Keep::Off)),
            ("a3", arm(false, Keep::Off, Keep::Chars(500))),
            ("a4", arm(true, Keep::Full, Keep::Chars(500))),
            ("a5", arm(true, Keep::Full, Keep::Chars(2000))),
        ];
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../evals/condenser/cases");
        let mut seen = Vec::new();
        for entry in std::fs::read_dir(root).unwrap() {
            let dir = entry.unwrap().path();
            let raw = std::fs::read(dir.join("transcript.jsonl")).unwrap();
            let expected: Value =
                serde_json::from_slice(&std::fs::read(dir.join("expected.json")).unwrap()).unwrap();
            let slug = expected["slug"].as_str().unwrap();
            let lessons = expected["lessons"].as_array().unwrap();
            assert_eq!(lessons.len(), 6, "{slug}");
            for (name, cfg) in &arms {
                let out = condense(&raw, cfg);
                assert_eq!((out.user_prompts, out.consumed), (3, raw.len()), "{slug}");
                for lesson in lessons {
                    let token = lesson["token"].as_str().unwrap();
                    let visible = lesson["arms"].as_array().unwrap().iter().any(|a| a == name);
                    assert_eq!(
                        out.text.contains(token),
                        visible,
                        "{slug}: {} under {name}",
                        lesson["kind"]
                    );
                    seen.push(token.to_string());
                }
            }
        }
        seen.sort();
        seen.dedup();
        assert_eq!(
            seen.len(),
            36,
            "6 sessions of 6 lessons, every token unique"
        );
    }
}

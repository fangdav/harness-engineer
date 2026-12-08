use crate::{
    client::Client,
    settings::{self, Home},
};
use anyhow::Context;
use harness_core::text::strip_hidden;
use serde_json::Value;
use std::{path::Path, time::Duration};

fn resolve(home: &Home, project: Option<String>, cwd: &Path) -> anyhow::Result<(Client, String)> {
    let (cfg, key) = settings::load(home)?;
    let project = match project {
        Some(p) => p,
        None => settings::find_project(cwd)?
            .context("no project: pass --project or run `harness init`")?,
    };
    Ok((
        Client::new(&cfg.server_url, &key, Duration::from_secs(10))?,
        project,
    ))
}

pub async fn search(
    home: &Home,
    cwd: &Path,
    project: Option<String>,
    query: &str,
) -> anyhow::Result<()> {
    let (client, project) = resolve(home, project, cwd)?;
    print!("{}", render_results(&client.search(&project, query).await?));
    Ok(())
}

/// What `harness search` prints. Rows written before the server refused control characters can
/// still hold them, so none reaches the terminal.
fn render_results(out: &Value) -> String {
    let mut text = String::new();
    for hit in out["results"].as_array().into_iter().flatten() {
        text += &format!(
            "{} — {}\n    {}\n",
            hit["name"].as_str().unwrap_or(""),
            hit["description"].as_str().unwrap_or(""),
            // The server marks the matched words for agents; a terminal would show the tags.
            hit["snippet"]
                .as_str()
                .unwrap_or("")
                .replace("<b>", "")
                .replace("</b>", "")
        );
    }
    if let Some(note) = out["note"].as_str() {
        text += &format!("({note})\n");
    }
    strip_hidden(&text)
}

/// What `harness get` prints, with the same stripping.
fn render_memory(m: &Value) -> String {
    strip_hidden(&format!(
        "# {} (rev {}, by {}, written by {})\n{}\n\n{}\n",
        m["name"].as_str().unwrap_or(""),
        m["revision"],
        m["author"].as_str().unwrap_or(""),
        // Who wrote it: an agent in a session, a person, an import, or the engine after one.
        m["source"].as_str().unwrap_or("unknown"),
        m["description"].as_str().unwrap_or(""),
        m["body"].as_str().unwrap_or("")
    ))
}

pub async fn get(
    home: &Home,
    cwd: &Path,
    project: Option<String>,
    name: &str,
) -> anyhow::Result<()> {
    let (client, project) = resolve(home, project, cwd)?;
    print!("{}", render_memory(&client.get(&project, name).await?));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn search_output_never_carries_escape_or_bidi_characters() {
        let out = json!({
            "results": [{"name": "relaunch-rule", "description": "armed \u{1b}[2Jbut no orders",
                         "snippet": "relaunch \u{202e}the <b>engine</b>\r"}],
            "note": "keyword-only: embeddings unavailable"
        });
        assert_eq!(
            render_results(&out),
            "relaunch-rule — armed [2Jbut no orders\n    relaunch the engine\n(keyword-only: embeddings unavailable)\n"
        );
    }

    #[test]
    fn get_output_keeps_line_breaks_and_tabs_and_drops_the_rest() {
        let m = json!({"name": "relaunch-rule", "revision": 2, "author": "alice", "source": "engine",
            "description": "armed but no orders\u{7}",
            "body": "step one\n\tstep two\u{1b}]0;title\u{7}\u{2066}"});
        assert_eq!(
            render_memory(&m),
            "# relaunch-rule (rev 2, by alice, written by engine)\narmed but no orders\n\nstep one\n\tstep two]0;title\n"
        );
    }
}

use crate::{
    client::Client,
    settings::{self, Home},
};
use anyhow::Context;
use std::{path::Path, time::Duration};

fn resolve(home: &Home, project: Option<String>, cwd: &Path) -> anyhow::Result<(Client, String)> {
    let (cfg, key) = settings::load(home)?;
    let project = match project {
        Some(p) => p,
        None => settings::find_project(cwd)?
            .context("no project: pass --project or run `harness init`")?,
    };
    Ok((
        Client::new(&cfg.server_url, &key, Duration::from_secs(10)),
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
    let out = client.search(&project, query).await?;
    for hit in out["results"].as_array().into_iter().flatten() {
        println!(
            "{} — {}\n    {}",
            hit["name"].as_str().unwrap_or(""),
            hit["description"].as_str().unwrap_or(""),
            hit["snippet"].as_str().unwrap_or("")
        );
    }
    if let Some(note) = out["note"].as_str() {
        println!("({note})");
    }
    Ok(())
}

pub async fn get(
    home: &Home,
    cwd: &Path,
    project: Option<String>,
    name: &str,
) -> anyhow::Result<()> {
    let (client, project) = resolve(home, project, cwd)?;
    let m = client.get(&project, name).await?;
    println!(
        "# {} (rev {}, by {})\n{}\n\n{}",
        m["name"].as_str().unwrap_or(""),
        m["revision"],
        m["author"].as_str().unwrap_or(""),
        m["description"].as_str().unwrap_or(""),
        m["body"].as_str().unwrap_or("")
    );
    Ok(())
}

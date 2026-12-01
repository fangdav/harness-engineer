#![allow(dead_code)] // setup, doctor and import (next commits) use the rest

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
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .expect("the default TLS backend always initialises");
        Client {
            http,
            base: base_url.trim_end_matches('/').to_string(),
            key: key.to_string(),
        }
    }

    async fn json(&self, req: reqwest::RequestBuilder) -> anyhow::Result<Value> {
        let res = req.bearer_auth(&self.key).send().await?;
        let status = res.status();
        let body: Value = res.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            bail!(
                "{status}: {}",
                body["error"].as_str().unwrap_or("request failed")
            );
        }
        Ok(body)
    }

    pub async fn healthz(&self) -> anyhow::Result<()> {
        let res = self
            .http
            .get(format!("{}/healthz", self.base))
            .send()
            .await?;
        if res.status().is_success() {
            Ok(())
        } else {
            Err(anyhow!("healthz returned {}", res.status()))
        }
    }

    pub async fn me(&self) -> anyhow::Result<Me> {
        Ok(serde_json::from_value(
            self.json(self.http.get(format!("{}/v1/me", self.base)))
                .await?,
        )?)
    }

    pub async fn wakeup(&self, project: &str) -> anyhow::Result<String> {
        let v = self
            .json(
                self.http
                    .get(format!("{}/v1/wakeup", self.base))
                    .query(&[("project", project)]),
            )
            .await?;
        Ok(v["text"].as_str().unwrap_or_default().to_string())
    }

    pub async fn search(&self, project: &str, q: &str) -> anyhow::Result<Value> {
        self.json(
            self.http
                .get(format!("{}/v1/search", self.base))
                .query(&[("project", project), ("q", q)]),
        )
        .await
    }

    pub async fn get(&self, project: &str, name: &str) -> anyhow::Result<Value> {
        self.json(
            self.http
                .get(format!("{}/v1/memories/{project}/{name}", self.base)),
        )
        .await
    }

    pub async fn import(&self, project: &str, items: &[Value]) -> anyhow::Result<Value> {
        let body = serde_json::json!({"project": project, "memories": items});
        self.json(
            self.http
                .post(format!("{}/v1/import", self.base))
                .json(&body),
        )
        .await
    }
}

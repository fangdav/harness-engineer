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

/// The key rides in a header on every request, so only TLS may carry it off this machine.
/// The message never repeats the URL, which could hold a password.
pub fn check_server_url(url: &str) -> anyhow::Result<()> {
    let parsed = reqwest::Url::parse(url).ok();
    let ok = parsed.as_ref().is_some_and(|u| match u.scheme() {
        "https" => u.has_host(),
        "http" => matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")),
        _ => false,
    });
    anyhow::ensure!(
        ok,
        "server_url must start with https:// (plain http works only for localhost, 127.0.0.1 and ::1)"
    );
    // Messages name the server by this address, so it may hold nothing secret.
    let plain = parsed
        .is_some_and(|u| u.username().is_empty() && u.password().is_none() && u.query().is_none())
        && !url.contains('#');
    anyhow::ensure!(
        plain,
        "server_url must not hold a user name, a password, a query or a # part"
    );
    Ok(())
}

impl Client {
    pub fn new(base_url: &str, key: &str, timeout: Duration) -> anyhow::Result<Self> {
        check_server_url(base_url)?;
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .expect("the default TLS backend always initialises");
        Ok(Client {
            http,
            base: base_url.trim_end_matches('/').to_string(),
            key: key.to_string(),
        })
    }

    async fn json(&self, req: reqwest::RequestBuilder) -> anyhow::Result<Value> {
        // The address in reqwest's own message carries the whole query, so it is left out.
        let res = req.bearer_auth(&self.key).send().await.map_err(|e| {
            anyhow!(e.without_url()).context(format!("could not reach {}", self.base))
        })?;
        let status = res.status();
        let body = res.json::<Value>().await;
        if !status.is_success() {
            bail!(
                "{status}: {}",
                body.ok()
                    .as_ref()
                    .and_then(|body| body["error"].as_str())
                    .unwrap_or("request failed")
            );
        }
        body.map_err(|e| {
            anyhow!(e.without_url()).context(format!(
                "{} answered with something that is not JSON",
                self.base
            ))
        })
    }

    pub async fn healthz(&self) -> anyhow::Result<()> {
        let res = self
            .http
            .get(format!("{}/healthz", self.base))
            .send()
            .await
            .map_err(|e| {
                let e = anyhow!(e.without_url());
                anyhow!("could not be reached: {}", e.root_cause())
            })?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_or_this_machine_may_carry_the_key() {
        for ok in [
            "https://harness.example",
            "https://harness.example:8443/",
            "http://localhost:8080",
            "http://127.0.0.1:8080",
            "http://[::1]:8080",
        ] {
            assert!(check_server_url(ok).is_ok(), "{ok}");
            assert!(Client::new(ok, "hk_x", Duration::from_secs(1)).is_ok());
        }
        for bad in [
            "http://harness.example",
            "http://localhost.evil.example",
            "http://127.0.0.1.evil.example",
            "http://10.0.0.5:8080",
            "ftp://harness.example",
            "harness.example",
            "",
        ] {
            let err = check_server_url(bad).unwrap_err().to_string();
            assert_eq!(
                err,
                "server_url must start with https:// (plain http works only for localhost, 127.0.0.1 and ::1)",
                "{bad}"
            );
            assert!(Client::new(bad, "hk_x", Duration::from_secs(1)).is_err());
        }
        for secret in [
            "https://user:pw@harness.example",
            "https://user@harness.example",
            "https://harness.example/?token=abc",
            "https://harness.example/#token=abc",
        ] {
            assert_eq!(
                check_server_url(secret).unwrap_err().to_string(),
                "server_url must not hold a user name, a password, a query or a # part"
            );
        }
    }

    /// Answers one request with `body` as a 200, and gives the address to ask.
    async fn serve_once(body: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 2048];
            let _ = socket.read(&mut request).await;
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(reply.as_bytes()).await;
        });
        base
    }

    #[tokio::test]
    async fn a_success_that_is_not_json_is_an_error_naming_the_server() {
        let base = serve_once("<html>sign in</html>").await;
        let client = Client::new(&base, "hk_x", Duration::from_secs(5)).unwrap();
        let err = client.search("acme-shop", "anything").await.unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("{base} answered with something that is not JSON")
        );
    }
}

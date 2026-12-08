use serde::Deserialize;
use std::time::Duration;

pub const EMBED_DIM: usize = 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Document,
    Query,
}

#[derive(Debug, thiserror::Error)]
pub enum EmbedError {
    #[error("embeddings disabled (no VOYAGE_API_KEY)")]
    Disabled,
    /// Holds only a kind (timeout, http NNN, decode, ...), never request or response text.
    #[error("embedding request failed: {0}")]
    Request(String),
}

/// `Fake` is deterministic bag-of-words hashing for tests and local development.
/// `Disabled` makes search fall back to keyword-only.
#[derive(Clone)]
pub enum Embedder {
    Voyage {
        client: reqwest::Client,
        api_key: String,
        model: String,
        base_url: String,
    },
    Fake,
    Disabled,
}

#[derive(Deserialize)]
struct VoyageResponse {
    data: Vec<VoyageItem>,
}

#[derive(Deserialize)]
struct VoyageItem {
    embedding: Vec<f32>,
    index: usize,
}

fn request_kind(e: &reqwest::Error) -> EmbedError {
    let kind = if e.is_timeout() {
        "timeout".to_string()
    } else if let Some(status) = e.status() {
        format!("http {}", status.as_u16())
    } else if e.is_decode() {
        "decode".to_string()
    } else {
        "network".to_string()
    };
    EmbedError::Request(kind)
}

impl Embedder {
    pub fn voyage(api_key: String, model: String, base_url: String) -> Self {
        Embedder::Voyage {
            client: reqwest::Client::new(),
            api_key,
            model,
            base_url,
        }
    }

    pub fn from_env() -> Self {
        match std::env::var("VOYAGE_API_KEY") {
            Ok(key) if !key.is_empty() => Self::voyage(
                key,
                std::env::var("HARNESS_EMBED_MODEL").unwrap_or_else(|_| "voyage-4".into()),
                "https://api.voyageai.com".into(),
            ),
            _ => {
                tracing::warn!("VOYAGE_API_KEY not set: search is keyword-only");
                Embedder::Disabled
            }
        }
    }

    pub fn model(&self) -> &str {
        match self {
            Embedder::Voyage { model, .. } => model,
            Embedder::Fake => "fake-bow-1024",
            Embedder::Disabled => "disabled",
        }
    }

    pub async fn embed(&self, texts: &[String], kind: Kind) -> Result<Vec<Vec<f32>>, EmbedError> {
        match self {
            Embedder::Voyage {
                client,
                api_key,
                model,
                base_url,
            } => {
                let input_type = match kind {
                    Kind::Document => "document",
                    Kind::Query => "query",
                };
                let res = client
                    .post(format!("{base_url}/v1/embeddings"))
                    .timeout(REQUEST_TIMEOUT)
                    .bearer_auth(api_key)
                    .json(&serde_json::json!({"input": texts, "model": model, "input_type": input_type, "output_dimension": EMBED_DIM}))
                    .send()
                    .await
                    .map_err(|e| request_kind(&e))?
                    .error_for_status()
                    .map_err(|e| request_kind(&e))?;
                let mut body: VoyageResponse = res.json().await.map_err(|e| request_kind(&e))?;
                body.data.sort_by_key(|d| d.index);
                if body.data.len() != texts.len()
                    || body.data.iter().any(|d| d.embedding.len() != EMBED_DIM)
                {
                    return Err(EmbedError::Request("unexpected vector shape".into()));
                }
                Ok(body.data.into_iter().map(|d| d.embedding).collect())
            }
            Embedder::Fake => Ok(texts.iter().map(|t| fake_vector(t)).collect()),
            Embedder::Disabled => Err(EmbedError::Disabled),
        }
    }
}

fn fnv1a(word: &str) -> u64 {
    word.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

pub fn fake_vector(text: &str) -> Vec<f32> {
    let mut v = vec![0f32; EMBED_DIM];
    for word in text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        v[(fnv1a(&word.to_lowercase()) % EMBED_DIM as u64) as usize] += 1.0;
    }
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm == 0.0 {
        v[0] = 1.0;
    } else {
        v.iter_mut().for_each(|x| *x /= norm);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cos(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).map(|(x, y)| x * y).sum()
    }

    #[test]
    fn fake_vectors_are_unit_length_and_word_sensitive() {
        let a = fake_vector("armed but no orders");
        let b = fake_vector("why are orders not firing");
        let c = fake_vector("payments rsa signing");
        assert!((cos(&a, &a) - 1.0).abs() < 1e-5);
        assert!(
            cos(&a, &b) > cos(&a, &c),
            "shared word 'orders' makes a and b closer"
        );
        assert_eq!(a.len(), EMBED_DIM);
    }
}

#[cfg(test)]
mod voyage_tests {
    use super::*;
    use axum::{Json, Router, http::HeaderMap, http::StatusCode, routing::post};
    use serde_json::{Value, json};

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn voyage_sends_input_type_and_bearer_and_orders_by_index() {
        let app = Router::new().route(
            "/v1/embeddings",
            post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                assert_eq!(headers["authorization"], "Bearer test-key");
                assert_eq!(body["input_type"], "query");
                assert_eq!(body["model"], "voyage-4");
                assert_eq!(body["output_dimension"], 1024);
                let one = vec![0.5f32; EMBED_DIM];
                let two = vec![0.25f32; EMBED_DIM];
                Json(json!({"data": [{"embedding": two, "index": 1}, {"embedding": one, "index": 0}]}))
            }),
        );
        let e = Embedder::voyage("test-key".into(), "voyage-4".into(), serve(app).await);
        let v = e
            .embed(&["a".into(), "b".into()], Kind::Query)
            .await
            .unwrap();
        assert_eq!((v[0][0], v[1][0]), (0.5, 0.25));
    }

    #[tokio::test]
    async fn voyage_errors_name_the_kind_and_never_echo_the_response() {
        let app = Router::new()
            .route(
                "/v1/embeddings",
                post(|| async { (StatusCode::TOO_MANY_REQUESTS, "SECRET-BODY-TEXT") }),
            )
            .route(
                "/bad/v1/embeddings",
                post(|| async { Json(json!({"unexpected": "SECRET-BODY-TEXT"})) }),
            )
            .route(
                "/short/v1/embeddings",
                post(|| async { Json(json!({"data": []})) }),
            );
        let base = serve(app).await;
        let embed = |base: String| async move {
            Embedder::voyage("k".into(), "voyage-4".into(), base)
                .embed(&["a".into()], Kind::Document)
                .await
                .unwrap_err()
                .to_string()
        };
        assert_eq!(
            embed(base.clone()).await,
            "embedding request failed: http 429"
        );
        assert_eq!(
            embed(format!("{base}/bad")).await,
            "embedding request failed: decode"
        );
        assert_eq!(
            embed(format!("{base}/short")).await,
            "embedding request failed: unexpected vector shape"
        );
    }

    #[tokio::test]
    async fn unreachable_voyage_is_a_network_error() {
        let e = Embedder::voyage("k".into(), "voyage-4".into(), "http://127.0.0.1:1".into());
        let err = e.embed(&["a".into()], Kind::Document).await.unwrap_err();
        assert_eq!(err.to_string(), "embedding request failed: network");
    }

    #[tokio::test]
    #[ignore = "live Voyage call: VOYAGE_API_KEY=... cargo test -p harness-server -- --ignored voyage_live"]
    async fn voyage_live() {
        let key = std::env::var("VOYAGE_API_KEY").expect("VOYAGE_API_KEY");
        let e = Embedder::voyage(key, "voyage-4".into(), "https://api.voyageai.com".into());
        let v = e
            .embed(&["hello world".into()], Kind::Document)
            .await
            .unwrap();
        assert_eq!(v[0].len(), EMBED_DIM);
    }
}

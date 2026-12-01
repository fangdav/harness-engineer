pub const EMBED_DIM: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Document,
    Query,
}

#[derive(Debug, thiserror::Error)]
pub enum EmbedError {
    #[error("embeddings disabled (no VOYAGE_API_KEY)")]
    Disabled,
    #[error("embedding request failed: {0}")]
    Request(String),
}

/// `Fake` is deterministic bag-of-words hashing for tests and local development.
/// `Disabled` makes search fall back to keyword-only.
#[derive(Clone)]
pub enum Embedder {
    Fake,
    Disabled,
}

impl Embedder {
    pub fn model(&self) -> &str {
        match self {
            Embedder::Fake => "fake-bow-1024",
            Embedder::Disabled => "disabled",
        }
    }

    pub async fn embed(&self, texts: &[String], _kind: Kind) -> Result<Vec<Vec<f32>>, EmbedError> {
        match self {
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
        let c = fake_vector("kalshi rsa signing");
        assert!((cos(&a, &a) - 1.0).abs() < 1e-5);
        assert!(
            cos(&a, &b) > cos(&a, &c),
            "shared word 'orders' makes a and b closer"
        );
        assert_eq!(a.len(), EMBED_DIM);
    }
}

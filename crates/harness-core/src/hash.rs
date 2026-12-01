use sha2::{Digest, Sha256};

/// SHA-256 of `text` as 64 lowercase hex characters: the same on every laptop, which a
/// fingerprint and a branch name both need.
pub fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_shasum() {
        // printf '%s' 'bash:check.sh:error: unknown profile' | shasum -a 256
        assert_eq!(
            sha256_hex("bash:check.sh:error: unknown profile"),
            "22c7e144d73eb91fddd21b2d32f201249870f4da6a61b95686eefb0874a49ac5"
        );
    }
}

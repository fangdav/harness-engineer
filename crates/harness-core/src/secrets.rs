use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub kind: &'static str,
    pub line: usize,
}

const PEM: &str = "private key block";

// Order matters: the first matching pattern names the finding (Anthropic before generic sk-).
static PATTERNS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    [
        (PEM, r"-----BEGIN [A-Z ]*PRIVATE KEY-----"),
        ("Anthropic API key", r"sk-ant-[A-Za-z0-9_-]{20,}"),
        ("API key (sk-)", r"\bsk-[A-Za-z0-9_-]{20,}"),
        ("AWS access key id", r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b"),
        ("GitHub token", r"\b(?:ghp_|gho_|ghu_|ghs_|github_pat_)[A-Za-z0-9_]{20,}"),
        ("Slack token", r"\bxox[abprs]-[A-Za-z0-9-]{10,}"),
        ("Stripe key", r"\b[sr]k_(?:live|test)_[A-Za-z0-9]{20,}"),
        ("Google API key", r"\bAIza[0-9A-Za-z_-]{35}\b"),
        ("Voyage API key", r"\bpa-[A-Za-z0-9_-]{30,}"),
        ("JSON web token", r"\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{2,}\.[A-Za-z0-9_-]{10,}"),
        // No word break on either side: a key printed with no newline runs into its neighbours.
        ("harness API key", r"hk_[0-9a-f]{64}"),
        ("database URL with password", r"postgres(?:ql)?://[^:\s/]+:[^@\s]+@"),
        // The user name may be empty (`redis://:password@host`); a port is followed by `/`, `?` or `#`.
        ("URL with password", r"(?i)\b[a-z][a-z0-9+.-]*://[^:\s/@?#]*:[^@\s/?#]+@"),
        ("bearer token", r"(?i)\bauthorization\W{1,4}bearer\s+[A-Za-z0-9._~+/-]{16,}"),
        ("credential assignment", r#"(?i)(?:api[_-]?key|secret|token|passw(?:or)?d)[A-Za-z0-9_-]*['"]?\s*[:=]\s*['"]?[A-Za-z0-9/+_\-]{24,}"#),
    ]
    .into_iter()
    .map(|(kind, re)| (kind, Regex::new(re).expect("pattern literal is a valid regex")))
    .collect()
});

static HEX64: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b0x[0-9a-fA-F]{64}\b").expect("regex literal is valid"));
static KEY_WORDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)private|secret|key").expect("regex literal is valid"));

pub fn scan(text: &str) -> Vec<Finding> {
    text.lines()
        .enumerate()
        .filter_map(|(i, line)| {
            PATTERNS
                .iter()
                .find(|(kind, re)| match *kind {
                    // `pa-` also starts ordinary hyphenated names, which hold no capital or digit.
                    "Voyage API key" => re.find_iter(line).any(|key| {
                        key.as_str().contains(|c: char| c.is_ascii_digit())
                            && key.as_str().contains(|c: char| c.is_ascii_uppercase())
                    }),
                    _ => re.is_match(line),
                })
                .map(|(kind, _)| *kind)
                .or_else(|| {
                    (HEX64.is_match(line) && KEY_WORDS.is_match(line))
                        .then_some("private key (hex)")
                })
                .map(|kind| Finding { kind, line: i + 1 })
        })
        .collect()
}

/// `text` with each line that looks like a secret replaced by a note of what was there. A key
/// block goes whole, down to its END line, or to the end of the text when it has none.
pub fn redact(text: &str) -> String {
    let found = scan(text);
    if found.is_empty() {
        return text.to_string();
    }
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    for f in found {
        if f.kind == PEM {
            let closing = lines[f.line..].iter().position(|l| l.contains("-----END"));
            let end = closing.map_or(lines.len(), |i| f.line + i + 1);
            lines[f.line..end].fill(String::new());
        }
        lines[f.line - 1] = format!("[line removed: it looked like a {}]", f.kind);
    }
    let mut out = lines.join("\n");
    if text.ends_with('\n') {
        out.push('\n');
    }
    out
}

pub fn describe(findings: &[Finding], field: &str) -> String {
    findings
        .iter()
        .map(|f| {
            format!(
                "looks like a {} on line {} of {field}: redact and retry",
                f.kind, f.line
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<&'static str> {
        scan(text).into_iter().map(|f| f.kind).collect()
    }

    #[test]
    fn detects_each_pattern() {
        assert_eq!(
            kinds("-----BEGIN RSA PRIVATE KEY-----"),
            ["private key block"]
        );
        assert_eq!(
            kinds("key sk-ant-api03-ABCDEFGHIJKLMNOPQRSTUVWX"),
            ["Anthropic API key"]
        );
        assert_eq!(
            kinds("sk-ABCDEFGHIJKLMNOPQRSTUVWXYZ123456"),
            ["API key (sk-)"]
        );
        assert_eq!(kinds("AKIAABCDEFGHIJKLMNOP"), ["AWS access key id"]);
        assert_eq!(
            kinds("ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"),
            ["GitHub token"]
        );
        assert_eq!(kinds("xoxb-1234567890-abcdefghij"), ["Slack token"]);
        assert_eq!(
            kinds(&format!("hk_{}", "a".repeat(64))),
            ["harness API key"]
        );
        assert_eq!(
            kinds("postgres://user:hunter2@db.example.com/x"),
            ["database URL with password"]
        );
        assert_eq!(
            kinds("API_KEY = 'abcdefghijklmnopqrstuvwxyz012345'"),
            ["credential assignment"]
        );
    }

    // Built at run time, so that no line of this file looks like a key to a scanner of the repo.
    #[test]
    fn detects_the_patterns_added_after_the_first_nine() {
        let a = |n: usize| "a".repeat(n);
        for (text, kind) in [
            (format!("ASIA{}", "A".repeat(16)), "AWS access key id"),
            (format!("sk_live_{}", a(24)), "Stripe key"),
            (format!("rk_test_{}", a(24)), "Stripe key"),
            (format!("AIza{}", a(35)), "Google API key"),
            (format!("pa-{}7Q", a(40)), "Voyage API key"),
            (format!("eyJ{0}.eyJ{0}.{0}", a(20)), "JSON web token"),
            (format!("eyJ{0}.e30.{0}", a(20)), "JSON web token"),
            (
                format!("redis://:{}@10.0.0.5:6379", a(8)),
                "URL with password",
            ),
            (
                format!("HTTPS://deploy:{}@git.example.com", a(8)),
                "URL with password",
            ),
            (
                format!("\"Authorization\": \"Bearer {}\"", a(32)),
                "bearer token",
            ),
            (
                format!("redis://cache:{}@10.0.0.5:6379", a(8)),
                "URL with password",
            ),
            (
                format!("https://deploy:{}@git.example.com/x.git", a(8)),
                "URL with password",
            ),
            (format!("Authorization: Bearer {}", a(32)), "bearer token"),
        ] {
            assert_eq!(kinds(&text), [kind], "{kind}");
        }
        for fine in [
            "http://localhost:8080/v1/me",
            "git@github.com:acme/shop.git",
            "see https://example.com/a:b@c for the format",
            "the bearer token is read from HARNESS_API_KEY",
            "pa-rt of a longer word",
            "the eyJ prefix marks a JSON web token",
            "https://example.com:8443?email=a@b.example",
            "https://example.com:8443/users/a@b.example",
            "Use bearer authentication/authorization middleware",
            "branch pa-support-authorization-middleware is merged",
        ] {
            assert!(scan(fine).is_empty(), "{fine}");
        }
    }

    #[test]
    fn hex64_only_counts_near_key_words() {
        let hex = format!("0x{}", "ab".repeat(32));
        assert!(
            scan(&format!("tx hash {hex}")).is_empty(),
            "transaction hashes must pass"
        );
        assert_eq!(
            kinds(&format!("wallet private key {hex}")),
            ["private key (hex)"]
        );
    }

    #[test]
    fn hex64_context_words_match_inside_identifiers() {
        let hex = format!("0x{}", "ab".repeat(32));
        assert_eq!(kinds(&format!("signer_key = {hex}")), ["private key (hex)"]);
        assert!(scan(&hex).is_empty(), "bare hash passes");
        assert!(
            scan(&format!("0x{} private key", "a".repeat(65))).is_empty(),
            "65 hex digits is not a 64-digit key"
        );
    }

    #[test]
    fn sk_keys_with_hyphens_are_found() {
        assert_eq!(
            kinds("sk-proj-abcdefghijklmnopqrstuvwxyzABCDEFGH"),
            ["API key (sk-)"]
        );
        assert_eq!(
            kinds("sk-svcacct-abcdefghijklmnopqrstuvwxyzABCDEFGH"),
            ["API key (sk-)"]
        );
    }

    #[test]
    fn credential_assignments_in_real_formats() {
        let v = "Zx9Qw8Er7Ty6Ui5Op4As3Df2Gh1Jk0Lm";
        assert_eq!(v.len(), 32);
        for text in [
            format!("OPENAI_API_KEY={v}"),
            format!("GITHUB_TOKEN={v}"),
            format!("DB_PASSWORD={v}"),
            format!("secret_key={v}"),
            format!("client_secret: {v}"),
            format!("STRIPE_SECRET_KEY={v}"),
            format!(r#"{{"password": "{v}"}}"#),
            format!(r#"{{"api_key": "{v}"}}"#),
        ] {
            assert_eq!(
                scan(&format!("ok\n{text}")),
                vec![Finding {
                    kind: "credential assignment",
                    line: 2
                }],
                "{text}"
            );
        }
        assert!(scan("token=abc").is_empty(), "short values pass");
    }

    #[test]
    fn reports_line_numbers_and_never_the_value() {
        let text = "fine\nfine\nghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let f = scan(text);
        assert_eq!(
            f,
            vec![Finding {
                kind: "GitHub token",
                line: 3
            }]
        );
        let msg = describe(&f, "body");
        assert_eq!(
            msg,
            "looks like a GitHub token on line 3 of body: redact and retry"
        );
        assert!(!msg.contains("ghp_"));
    }

    #[test]
    fn ordinary_prose_is_clean() {
        assert!(
            scan("The join key is signal_intents.idempotency_key; see [[other-memory]].")
                .is_empty()
        );
        assert!(scan("Set the token budget to 5000 tokens per session.").is_empty());
    }

    #[test]
    fn redact_replaces_only_the_lines_that_look_like_a_secret() {
        let key = format!("hk_{}", "a".repeat(64));
        let text = format!("ran cat credentials\n{key}\nthen the tests passed\n");
        assert_eq!(
            redact(&text),
            "ran cat credentials\n[line removed: it looked like a harness API key]\nthen the tests passed\n"
        );
        assert!(scan(&redact(&text)).is_empty());
        assert_eq!(
            redact(&format!("{key}total 16")),
            "[line removed: it looked like a harness API key]"
        );
        assert_eq!(redact("nothing here\nor here"), "nothing here\nor here");
        assert_eq!(
            redact(
                "before\n-----BEGIN RSA PRIVATE KEY-----\nMIIEabc\ndef==\n-----END RSA PRIVATE KEY-----\nafter"
            ),
            "before\n[line removed: it looked like a private key block]\n\n\n\nafter"
        );
        assert_eq!(
            redact("-----BEGIN PRIVATE KEY-----\nMIIEabc\ncut off"),
            "[line removed: it looked like a private key block]\n\n"
        );
        let plain = format!("pa-{}", "a".repeat(40));
        assert_eq!(
            kinds(&format!("{plain} then {plain}7Q")),
            ["Voyage API key"],
            "a harmless match earlier on the line does not hide a key after it"
        );
        assert_eq!(kinds(&format!("x{key}")), ["harness API key"]);
    }
}

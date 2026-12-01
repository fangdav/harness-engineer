use regex::Regex;
use std::sync::LazyLock;

static LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[\[([A-Za-z0-9][A-Za-z0-9._-]{0,127})\]\]").expect("valid link pattern")
});

pub fn extract_links(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for cap in LINK.captures_iter(body) {
        let name = cap[1].to_string();
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_unique_links_in_order() {
        let body =
            "see [[b-memory]] and [[a-memory]], again [[b-memory]]; not [[bad name]] or [[]]";
        assert_eq!(extract_links(body), vec!["b-memory", "a-memory"]);
    }

    #[test]
    fn accepts_pool_style_names() {
        assert_eq!(
            extract_links("[[autotrade-v3-perSecond-depth-lift-spent]]"),
            vec!["autotrade-v3-perSecond-depth-lift-spent"]
        );
    }
}

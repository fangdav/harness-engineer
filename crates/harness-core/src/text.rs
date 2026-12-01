//! Text someone else wrote (a pull request title, a tool's error, a model's reply), made safe
//! to show on one line.

/// The first `chars` characters of `text`, each control character replaced by a space. So an
/// escape sequence never reaches a terminal, and a line break never splits a row.
pub fn cut(text: &str, chars: usize) -> String {
    text.chars()
        .take(chars)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_counts_characters_and_blanks_control_characters() {
        assert_eq!(cut("héllo", 2), "hé");
        assert_eq!(cut("a\u{1b}[31mb\r\nc\u{7}\u{9b}", 100), "a [31mb  c  ");
        assert_eq!(cut("short", 100), "short");
    }
}

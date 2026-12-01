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

/// A character a reader cannot see or that reorders what they see, which an agent reading the
/// text still gets: controls, zero-width and bidirectional marks, fillers and tag characters.
pub fn is_invisible(c: char) -> bool {
    (c.is_control() && c != '\t')
        || matches!(c,
            '\u{00AD}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{180E}' | '\u{3164}'
            | '\u{FEFF}' | '\u{FFA0}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E007F}'
            | '\u{E0100}'..='\u{E01EF}')
}

/// The first invisible character in text of several lines, where a line break is allowed.
pub fn first_hidden(text: &str) -> Option<char> {
    text.chars().find(|&c| c != '\n' && is_invisible(c))
}

/// `text` without its invisible characters; line breaks stay.
pub fn strip_hidden(text: &str) -> String {
    text.chars()
        .filter(|&c| c == '\n' || !is_invisible(c))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_characters_are_found_and_stripped_but_tabs_and_line_breaks_stay() {
        assert_eq!(first_hidden("plain text\n\tindented, café ✓"), None);
        for (bad, c) in [
            ("a\u{1b}[31m", '\u{1b}'),
            ("a\rb", '\r'),
            ("a\u{0}b", '\0'),
            ("c1 \u{9b}", '\u{9b}'),
            ("override \u{202e}", '\u{202e}'),
            ("isolate \u{2066}", '\u{2066}'),
            ("zero\u{200b}width", '\u{200b}'),
        ] {
            assert_eq!(first_hidden(bad), Some(c), "{bad:?}");
        }
        assert_eq!(
            strip_hidden("a\u{1b}[2J\u{202e}b\n\tc\u{2069}\r"),
            "a[2Jb\n\tc"
        );
    }

    #[test]
    fn cut_counts_characters_and_blanks_control_characters() {
        assert_eq!(cut("héllo", 2), "hé");
        assert_eq!(cut("a\u{1b}[31mb\r\nc\u{7}\u{9b}", 100), "a [31mb  c  ");
        assert_eq!(cut("short", 100), "short");
    }
}

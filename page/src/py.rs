//! The handful of Python string behaviours the recorded answers lean on, so that the same
//! text comes out here for every input and not only for tidy ones.

/// What Python's `str.isspace` and its regex `\s` call white space: Unicode's white space
/// and the four separator controls U+001C to U+001F.
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// The regex class for Python's `\s` (Rust's own `\s` leaves out U+001C to U+001F).
pub const SPACE: &str = r"[\s\x1c-\x1f]";
/// The regex class for Python's `\S`.
pub const NOT_SPACE: &str = r"[^\s\x1c-\x1f]";

/// `str.strip()`.
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `str.isalnum()` for one character: a letter of any script, or a character with a numeric
/// value (decimal digits, letter numbers such as Roman numerals, superscripts, fractions).
/// A combining mark is neither, though Unicode's own "alphabetic" counts some.
pub fn is_alnum(c: char) -> bool {
    static CLASS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    if c.is_ascii() {
        return c.is_ascii_alphanumeric();
    }
    let class = CLASS.get_or_init(|| regex::Regex::new(r"^[\p{L}\p{N}]$").expect("a class"));
    class.is_match(c.encode_utf8(&mut [0; 4]))
}

/// `str.splitlines()`: lines end at every line boundary Python knows, not only `\n`.
pub fn splitlines(s: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = s.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let boundary = matches!(
            c,
            '\n' | '\r'
                | '\u{0b}'
                | '\u{0c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if !boundary {
            continue;
        }
        lines.push(&s[start..at]);
        let mut end = at + c.len_utf8();
        if c == '\r' {
            if let Some(&(_, '\n')) = chars.peek() {
                chars.next();
                end += 1;
            }
        }
        start = end;
    }
    if start < s.len() {
        lines.push(&s[start..]);
    }
    lines
}

/// `len(s)`: Python counts code points.
pub fn len(s: &str) -> usize {
    s.chars().count()
}

/// `str.isdigit()` for the strings a page's option lists hold: every character a decimal
/// digit of any script, or a superscript or subscript digit. (Python also counts a few
/// rarer digit forms, such as circled digits; an option list made of those is read here as
/// text.)
pub fn is_digit(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|c| {
            c.is_ascii_digit()
                || matches!(c, '\u{b2}' | '\u{b3}' | '\u{b9}' | '\u{2070}' | '\u{2074}'..='\u{2079}' | '\u{2080}'..='\u{2089}')
                || (!c.is_ascii() && c.is_numeric() && decimal(c))
        })
}

/// Whether a non-ASCII numeric character is a decimal digit (general category Nd): those
/// come in runs of ten, each run starting at a code point whose digit value is zero.
fn decimal(c: char) -> bool {
    static ND: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let nd = ND.get_or_init(|| regex::Regex::new(r"^\p{Nd}$").expect("a fixed pattern"));
    nd.is_match(c.encode_utf8(&mut [0; 4]))
}

/// `json.dumps(s)` for one string, as the action language quotes literal text: ASCII only,
/// everything else as `\uXXXX`.
pub fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (' '..='~').contains(&c) => out.push(c),
            c => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_split_as_python_splits_them() {
        assert_eq!(
            splitlines("a\nb\r\nc\rd\u{2028}e\n"),
            ["a", "b", "c", "d", "e"]
        );
        assert_eq!(splitlines("\n\nx"), ["", "", "x"]);
        assert_eq!(splitlines(""), Vec::<&str>::new());
        assert_eq!(splitlines("a\u{0c}b\u{85}"), ["a", "b"]);
    }

    #[test]
    fn strip_knows_the_separator_controls() {
        assert_eq!(strip(" \u{1c}a\u{a0}\t"), "a");
    }

    #[test]
    fn digits() {
        assert!(is_digit("2029") && is_digit("٢٠٢٩") && is_digit("²"));
        assert!(!is_digit("") && !is_digit("20a") && !is_digit("½") && !is_digit("Ⅷ"));
    }

    #[test]
    fn json_strings_are_ascii() {
        assert_eq!(
            json_string("a \"b\" \\ é\n😀"),
            "\"a \\\"b\\\" \\\\ \\u00e9\\n\\ud83d\\ude00\""
        );
    }
}

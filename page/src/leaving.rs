//! What a request of the browser's takes along, and whether it may: the second hold on where a
//! value goes, after the look at the button ([`crate::rules`]). A program that drives the
//! browser itself asks this of every navigation of the page's after something was typed, before
//! the request goes, and stops the ones that are refused.
//!
//! It goes by what is in the request and by nothing the page says: whichever way of the page's
//! markup led to it, a form's fields are in its address or in its body, in one of the three
//! ways a browser writes them. A value is found where a field holds exactly it. Two of the ways do
//! not say where a field begins or in which alphabet it is written, and there it is found in every
//! reading there is: after each `=` of a line in plain text, whose names may have one, and in a form
//! that the page has sent in an old alphabet, by the characters that are the same in all of them.
//! A page's script can write a value in a way of its own, and send it by a request that is no
//! navigation: that is not found here (`rules.rs`, "What no rule can hold").

use regex::bytes::Regex;

/// What the fields of a request hold: in its address, and in its body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Carried {
    pub address: Vec<Written>,
    pub body: Vec<Written>,
}

/// What a field holds, as it was sent: the bytes, in whichever alphabet the page asked for.
#[derive(Clone, PartialEq, Eq)]
pub struct Written(Vec<u8>);

impl std::fmt::Debug for Written {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", String::from_utf8_lossy(&self.0))
    }
}

impl Written {
    /// Whether this is `value`: to the letter, or as an old alphabet writes it, with characters
    /// that it does not have by their numbers (`&#8364;`). The characters that every alphabet writes
    /// alike have to be the value's then, and between them stands something where the value has the
    /// others: which ones, nothing says. (Nor whether it is an old alphabet: its bytes may be good
    /// UTF-8 too. So another word that differs only there is taken for it.)
    pub fn is(&self, value: &str) -> bool {
        if self.0 == value.as_bytes() {
            return true;
        }
        if value.is_ascii() {
            return false;
        }
        let mut pattern = String::from("(?s-u)^");
        let mut others = false;
        for c in value.chars() {
            match c.is_ascii() {
                true => pattern.push_str(&regex::escape(c.encode_utf8(&mut [0; 4]))),
                false if !others => pattern.push_str(OTHERS),
                false => {}
            }
            others = !c.is_ascii();
        }
        pattern.push('$');
        Regex::new(&pattern).is_ok_and(|pattern| pattern.is_match(&self.0))
    }
}

/// What stands for characters that not every alphabet has: bytes, of which the second of two may
/// look like a letter; their numbers; or letters between the two signs by which one alphabet of
/// Japan goes over to others and back.
const OTHERS: &str = r"(?:[\x80-\xff][\x30-\xff]?|&#[0-9]+;|\x1b[$(][^\x1b]*\x1b\([BJ])+";

impl Written {
    /// Whether this is the number `value`, with whatever a page puts between its digits or nothing.
    pub fn is_number(&self, value: &str) -> bool {
        let digits = |text: &str| text.chars().filter(char::is_ascii_digit).collect::<String>();
        let wanted = digits(value);
        std::str::from_utf8(&self.0).is_ok_and(|text| wanted.len() >= 8 && digits(text) == wanted && !text.chars().any(char::is_alphabetic))
    }
}

impl Carried {
    /// `kind` is the request's `Content-Type`. A body in none of a form's ways is taken as one
    /// field.
    pub fn of(url: &str, kind: Option<&str>, body: Option<&[u8]>) -> Carried {
        let (rest, place) = url.split_once('#').unwrap_or((url, ""));
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let path = path.split_once("://").map_or(path, |(_, path)| path);
        let mut address: Vec<Written> = path.split('/').chain([place]).map(|part| decoded(part.as_bytes(), false)).collect();
        address.extend(pairs(query.as_bytes()));
        let body = body.unwrap_or_default();
        let kind = kind.unwrap_or_default();
        let named = kind.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
        let body = match named.as_str() {
            _ if body.is_empty() => Vec::new(),
            "application/x-www-form-urlencoded" => pairs(body),
            "text/plain" => lines(body).into_iter().flat_map(|line| after_each_equals(line)).map(|value| Written(value.to_vec())).collect(),
            "multipart/form-data" => parts(kind, body).unwrap_or_else(|| vec![Written(body.to_vec())]),
            _ => vec![Written(body.to_vec())],
        };
        Carried { address, body }
    }
}

/// The lines of a form in plain text.
fn lines(body: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let mut left = body;
    while let Some(at) = find(left, b"\r\n") {
        lines.push(&left[..at]);
        left = &left[at + 2..];
    }
    lines.push(left);
    lines
}

/// The readings of `name=value`, whose name may have an `=` in it as well as the value: what stands
/// after each, or all of it where there is none.
fn after_each_equals(written: &[u8]) -> Vec<&[u8]> {
    let values: Vec<&[u8]> = written.iter().enumerate().filter(|(_, byte)| **byte == b'=').map(|(at, _)| &written[at + 1..]).collect();
    if values.is_empty() {
        return vec![written];
    }
    values
}

/// The values of `name=value&name=value`, as a form writes them. (A form writes the `=` of a name
/// as `%3D`. An address that the page made itself may not.)
fn pairs(written: &[u8]) -> Vec<Written> {
    written.split(|byte| *byte == b'&').filter(|pair| !pair.is_empty()).flat_map(after_each_equals).map(|value| decoded(value, true)).collect()
}

/// Percent signs and, in a form's writing, plus signs taken back.
fn decoded(written: &[u8], plus: bool) -> Written {
    let digit = |at: usize| written.get(at).and_then(|byte| (*byte as char).to_digit(16)).map(|value| value as u8);
    let mut bytes = Vec::with_capacity(written.len());
    let mut at = 0;
    while at < written.len() {
        match (written[at], digit(at + 1), digit(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                bytes.push(high << 4 | low);
                at += 3;
                continue;
            }
            (b'+', ..) if plus => bytes.push(b' '),
            (byte, ..) => bytes.push(byte),
        }
        at += 1;
    }
    Written(bytes)
}

/// The values of a body in parts, or `None` where it is not one.
fn parts(kind: &str, body: &[u8]) -> Option<Vec<Written>> {
    let boundary = kind.split(';').skip(1).find_map(|said| said.trim().strip_prefix("boundary="))?.trim_matches('"');
    let between = format!("--{boundary}").into_bytes();
    let mut values = Vec::new();
    let mut left = &body[find(body, &between)? + between.len()..];
    while !left.starts_with(b"--") {
        let end = find(left, &between)?;
        let part = left[..end].strip_suffix(b"\r\n")?;
        values.push(Written(part[find(part, b"\r\n\r\n")? + 4..].to_vec()));
        left = &left[end + between.len()..];
    }
    Some(values)
}

fn find(all: &[u8], what: &[u8]) -> Option<usize> {
    all.windows(what.len()).position(|part| part == what)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// The same two fields in every way a browser sends a form, as real browsers wrote them
    /// (`tests/fixtures/form-bodies.py`): what was typed is found whole in each.
    #[test]
    fn what_a_form_holds_is_found_as_browsers_write_it() {
        let recorded: Value = serde_json::from_str(include_str!("../tests/fixtures/form-bodies.json")).unwrap();
        let recorded = recorded.as_array().unwrap();
        assert_eq!(recorded.len(), 32);
        for one in recorded {
            let said = |field: &str| one[field].as_str();
            let body: Option<Vec<u8>> = one["body"].as_array().map(|bytes| bytes.iter().map(|byte| byte.as_u64().unwrap() as u8).collect());
            let carried = Carried::of(said("url").unwrap(), said("kind"), body.as_deref());
            let there = if body.is_some() { &carried.body } else { &carried.address };
            assert!(there.iter().any(|value| value.is(said("typed").unwrap())), "{one}: {carried:?}");
            assert!(there.iter().any(|value| value.is("mayao")), "{one}: {carried:?}");
        }
    }

    #[test]
    fn a_value_is_found_where_a_field_holds_exactly_it() {
        let words = |all: Vec<Written>| -> Vec<String> { all.iter().map(|one| String::from_utf8_lossy(&one.0).into_owned()).collect() };
        let address = |url: &str| words(Carried::of(url, None, None).address);
        assert_eq!(address("https://a.example/in/R7%23k?x=1&y=a+b%2B&&z#p%20q"), ["a.example", "in", "R7#k", "p q", "1", "a b+", "z"]);
        assert_eq!(address("https://a.example"), ["a.example", ""]);
        // What is no writing of a percent sign stays as it is, and what is not UTF-8 breaks nothing.
        assert_eq!(address("https://a.example/%zz%2")[1], "%zz%2");
        assert_eq!(address("https://a.example/%ff")[1], "\u{fffd}");
        let body = |kind: Option<&str>, body: &str| words(Carried::of("https://a.example/", kind, Some(body.as_bytes())).body);
        assert_eq!(body(Some("Application/X-www-form-urlencoded; charset=UTF-8"), "u=a%26b&p="), ["a&b", ""]);
        // The name of a field may have a `=` in it, which plain text does not tell from the one after it.
        assert_eq!(body(Some("text/plain"), "u=a=b\r\np=c\r\nx"), ["a=b", "b", "c", "x"]);
        assert_eq!(body(Some("application/json"), "{\"p\":\"c\"}"), ["{\"p\":\"c\"}"]);
        assert_eq!(body(None, "c"), ["c"]);
        // One that says it is in parts and is not.
        for broken in ["", "--b", "--b\r\n", "--b\r\nx: y\r\n\r\nc", "nothing"] {
            let all = body(Some("multipart/form-data; boundary=b"), broken);
            assert!(all.len() == usize::from(!broken.is_empty()) && all.iter().all(|one| one == broken), "{broken:?}: {all:?}");
        }
        assert_eq!(body(Some("multipart/form-data"), "c"), ["c"]);
    }
    /// The same forms from pages in old alphabets, as real browsers wrote them, and with names that
    /// have a `=` in them (`tests/fixtures/form-alphabets.py`).
    #[test]
    fn a_value_is_found_in_every_alphabet_a_page_may_ask_for() {
        let recorded: Value = serde_json::from_str(include_str!("../tests/fixtures/form-alphabets.json")).unwrap();
        let recorded = recorded.as_array().unwrap();
        assert!(recorded.len() >= 100, "{}", recorded.len());
        for one in recorded {
            let said = |field: &str| one[field].as_str();
            let body: Option<Vec<u8>> = one["body"].as_array().map(|bytes| bytes.iter().map(|byte| byte.as_u64().unwrap() as u8).collect());
            let carried = Carried::of(said("url").unwrap(), said("kind"), body.as_deref());
            let there = if body.is_some() { &carried.body } else { &carried.address };
            assert!(there.iter().any(|value| value.is(said("typed").unwrap())), "{one}: {carried:?}");
            for other in ["z\u{fc}rich 48", "5\u{20ac} f\u{fc}r Zo", "\u{43f}2"] {
                assert!(!there.iter().any(|value| value.is(other)), "{one}: {carried:?}");
            }
        }
    }

    #[test]
    fn an_old_alphabet_is_read_by_what_every_alphabet_has() {
        let is = |bytes: &[u8], value: &str| Written(bytes.to_vec()).is(value);
        // The last two: bytes of KOI8-R that are good UTF-8, and an alphabet that has only letters.
        for (bytes, value) in [("\u{442}\u{442}1".as_bytes(), "\u{41f}\u{440}1"), (b"\x1b$B%Q%9\x1b(B1", "\u{30d1}\u{30b9}1"), (&b"z\xfcrich 47"[..], "z\u{fc}rich 47"), (b"\xfc", "\u{fc}"), (b"\xfcb\xfc", "\u{fc}b\u{e4}"), (b"a&#8364;b", "a\u{20ac}b"), (b"\x83p\x83X", "\u{30d1}\u{30b9}")] {
            assert!(is(bytes, value), "{value}");
        }
        for (bytes, value) in [(&b"z\xfcrich"[..], "z\u{fc}rich 47"), (b"47", "\u{fc}"), (b"ab", "a\u{fc}b"), (b"zurich", "z\u{fc}rich"), ("m\u{f6}ler".as_bytes(), "m\u{fc}ller"), (b"\xfcaab", "\u{fc}b"), (b"\xfc", "u")] {
            assert!(!is(bytes, value), "{value}");
        }
    }
}

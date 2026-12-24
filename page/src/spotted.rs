//! A saved secret found again in the words of a page that shows it, or of a task that somebody wrote
//! it into: it has its key's name put in its place (`$card.number`), before anything is made of the
//! text ([`crate::vault::Vault::hidden`]). It is looked for as it is, with its spaces run together,
//! and a card number with anything between its digits.
//!
//! **A secret that is an ordinary word or a short number** ([`is_ordinary`]: a security code, a
//! password that is a word) cannot be told from the page's own words everywhere: with `123` taken
//! out wherever it stands, "123 Main Street" would be broken, and a form's label with it. So on a
//! page it is taken out where a field holds just it, where it is the whole of a text, and as a word
//! of its own in a text that speaks of passwords, codes or cards. It stays in the name of a control
//! and in a list's choices.

/// Where on a page a text is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// A field's content, a paragraph, a heading, a message.
    Text,
    /// The name of something one presses or fills in, or a choice of a list.
    Label,
}

/// Whether a secret reads like any other word or number.
pub(crate) fn is_ordinary(secret: &str) -> bool {
    let long = secret.chars().count();
    long < 6 || long < 12 && secret.chars().all(char::is_alphabetic)
}

/// What a text speaks of that repeats a password or a code.
const SPEAKS: [&str; 17] = [
    "password", "passcode", "passphrase", "code", "cvc", "cvv", "csc", "security", "secret", "pin", "card", "passwort", "kennwort", "mot de passe", "contraseña", "senha", "wachtwoord",
];

fn is_card(key: &str) -> bool {
    key == "card.number"
}

/// Every place where `find` finds something, replaced.
fn replaced(text: &str, name: &str, mut find: impl FnMut(&str, usize) -> Option<(usize, usize)>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    while let Some((start, end)) = find(text, from) {
        out.push_str(&text[from..start]);
        out.push('$');
        out.push_str(name);
        from = end;
    }
    out.push_str(&text[from..]);
    out
}

/// The next `way` in the text; `alone`, only one that is no part of a longer word.
fn next(text: &str, mut from: usize, way: &str, alone: bool) -> Option<(usize, usize)> {
    loop {
        let start = from + text[from..].find(way)?;
        let end = start + way.len();
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        if !alone || !word(text[..start].chars().next_back()) && !word(text[end..].chars().next()) {
            return Some((start, end));
        }
        from = start + text[start..].chars().next().map_or(1, char::len_utf8);
    }
}

/// The next run of these digits, whatever a page puts between them: a card's number.
fn next_digits(text: &str, from: usize, digits: &[char]) -> Option<(usize, usize)> {
    let between = |c: char| c.is_whitespace() || matches!(c, '-' | '.' | '/' | '\u{2010}'..='\u{2015}' | '\u{200b}');
    let starts = text[from..].char_indices().filter(|(_, c)| c.is_ascii_digit()).map(|(at, _)| from + at);
    starts.filter(|start| !text[..*start].ends_with(|c: char| c.is_ascii_digit())).find_map(|start| {
        let mut left = digits.iter();
        let mut end = start;
        for (at, c) in text[start..].char_indices() {
            if c.is_ascii_digit() {
                match left.next() {
                    Some(digit) if *digit == c => end = start + at + 1,
                    _ => return None,
                }
            } else if left.as_slice().is_empty() || !between(c) {
                break;
            }
        }
        left.as_slice().is_empty().then_some((start, end))
    })
}

/// `text` without this value; `alone`, only where it is a word of its own.
fn without(text: &str, key: &str, name: &str, value: &str, alone: bool) -> String {
    let mut text = text.to_string();
    let digits: Vec<char> = value.chars().filter(char::is_ascii_digit).collect();
    if is_card(key) && digits.len() >= 8 {
        text = replaced(&text, name, |text, from| next_digits(text, from, &digits));
    }
    let together = value.split_whitespace().collect::<Vec<_>>().join(" ");
    for way in [value, &together] {
        if !way.is_empty() && text.contains(way) {
            text = replaced(&text, name, |text, from| next(text, from, way, alone));
        }
    }
    text
}

/// `text`, from this place of a page, without this secret.
pub(crate) fn without_secret(text: &str, place: Place, key: &str, name: &str, secret: &str) -> String {
    if text.is_empty() || secret.is_empty() {
        return text.to_string();
    }
    if !is_ordinary(secret) {
        return without(text, key, name, secret, false);
    }
    if place == Place::Label {
        return text.to_string();
    }
    if text.trim() == secret {
        return format!("${name}");
    }
    let lower = text.to_lowercase();
    match SPEAKS.iter().any(|word| lower.contains(word)) {
        true => without(text, key, name, secret, true),
        false => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_found_with_its_spaces_run_together() {
        assert_eq!(without("two  spaces: x y  z12 / x y z12", "k", "k", "x y  z12", false), "two  spaces: $k / $k");
    }

    #[test]
    fn a_card_number_is_found_whatever_stands_between_its_digits() {
        let card = |text: &str| without(text, "card.number", "card.number", "4111 1111 1111 1234", false);
        for text in ["4111111111111234", "4111 1111 1111 1234", "4111-1111-1111-1234", "4111\u{a0}1111\u{2009}1111 1234", "4111  1111  1111  1234", "4 1 1 1 1 1 1 1 1 1 1 1 1 2 3 4"] {
            assert_eq!(card(&format!("Card {text}, ends 1234.")), "Card $card.number, ends 1234.");
        }
        // Another number, and one that only has it in it.
        for text in ["4111 1111 1111 1235", "94111111111111234", "41111111111112349", "4111 1111 1111", "1234"] {
            assert_eq!(card(text), text);
        }
    }

    /// A security code or a password that is a word is taken out where the page says that it is one,
    /// and leaves the rest of the page as it was.
    #[test]
    fn an_ordinary_word_is_taken_out_where_it_is_the_secret() {
        for ordinary in ["123", "0042", "summer", "Password", "Hunterwood"] {
            assert!(is_ordinary(ordinary), "{ordinary}");
        }
        for not in ["123456", "summer1", "R7#kq2", "correcthorsebattery"] {
            assert!(!is_ordinary(not), "{not}");
        }
        let code = |text: &str, place| without_secret(text, place, "card.cvc", "card.cvc", "123");
        assert_eq!(code("123", Place::Text), "$card.cvc");
        assert_eq!(code("The security code 123 is not right.", Place::Text), "The security code $card.cvc is not right.");
        assert_eq!(code("Card 41112312341, code 1234", Place::Text), "Card 41112312341, code 1234");
        for stays in ["123 Main Street", "Order 123 of 200"] {
            assert_eq!(code(stays, Place::Text), stays);
        }
        assert_eq!((code("123", Place::Label), code("Code 123", Place::Label)), ("123".into(), "Code 123".into()));
        // One that is no ordinary word goes everywhere.
        assert_eq!(without_secret("Order R7#kq2!vLp9w", Place::Label, "login.acme.password", "login.password", "R7#kq2!vLp9w"), "Order $login.password");
    }
}

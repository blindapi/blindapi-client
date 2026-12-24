//! A date or a time as a browser's own field for it takes one.
//!
//! A field of `type=date` takes `1991-04-23` and nothing else, whatever the page shows a person;
//! `04/23/1991` leaves it empty. The same holds for `month` (`2029-07`), `week` (`2027-W05`),
//! `time` (`09:30`) and `datetime-local` (`1991-04-23T09:30`). So a value is turned into that form
//! before it is written, where it says plainly which date it is. One that could be read two ways
//! (`04/05/1991`) is left as it is, and the field says that it did not take it.

/// The kinds of field this is for.
pub const KINDS: [&str; 5] = ["date", "datetime-local", "month", "week", "time"];

/// Names of months in English, by their first three letters.
const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/// `text` in the form a field of `kind` takes, or `None` where it is in that form already, is no
/// date of that kind, or could be read two ways. `us` where the value is known to put the month
/// first (the vault's `dob.us`).
pub fn for_field(kind: &str, given: &str, us: bool) -> Option<String> {
    let text = given.trim();
    let made = match kind {
        "date" => date(text, us).map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}")),
        "month" => month(text).map(|(y, m)| format!("{y:04}-{m:02}")),
        "time" => time(text).map(|(h, m, s)| clock(h, m, s)),
        "datetime-local" => {
            let (day, hour) = text.split_once(['T', ' ', ',']).map(|(a, b)| (a.trim(), b.trim()))?;
            let ((y, mo, d), (h, mi, s)) = (date(day, us)?, time(hour)?);
            Some(format!("{y:04}-{mo:02}-{d:02}T{}", clock(h, mi, s)))
        }
        _ => None,
    }?;
    (made != given).then_some(made)
}

fn clock(hour: u32, minute: u32, second: Option<u32>) -> String {
    match second {
        Some(second) => format!("{hour:02}:{minute:02}:{second:02}"),
        None => format!("{hour:02}:{minute:02}"),
    }
}

fn days(year: u32, month: u32) -> u32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn real(year: u32, month: u32, day: u32) -> Option<(u32, u32, u32)> {
    ((1..=12).contains(&month) && (1..=days(year, month)).contains(&day) && year >= 1000).then_some((year, month, day))
}

fn number(part: &str) -> Option<u32> {
    (!part.is_empty() && part.len() <= 4 && part.bytes().all(|b| b.is_ascii_digit())).then(|| part.parse().ok())?
}

fn month_name(word: &str) -> Option<u32> {
    // (Names in English only; any other is no month here, and is left as it is.)
    if !word.is_ascii() {
        return None;
    }
    let word = word.trim_end_matches('.').to_ascii_lowercase();
    let at = MONTHS.iter().position(|name| word.len() >= 3 && name.starts_with(&word[..3.min(word.len())]))?;
    // (The whole name or its first letters, and nothing else.)
    let full = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"][at];
    (full.starts_with(&word) || word == "sept").then_some(at as u32 + 1)
}

/// Year, month and day.
fn date(text: &str, us: bool) -> Option<(u32, u32, u32)> {
    // With the month's name: `April 23, 1991`, `23 April 1991`, `Apr 23 1991`.
    let words: Vec<&str> = text.split([' ', ',']).filter(|word| !word.is_empty()).collect();
    if words.len() == 3 {
        if let Some(m) = month_name(words[0]) {
            return real(number(words[2])?, m, number(words[1].trim_end_matches(['s', 't', 'n', 'd', 'r', 'h']))?);
        }
        if let Some(m) = month_name(words[1]) {
            return real(number(words[2])?, m, number(words[0].trim_end_matches(['.', 's', 't', 'n', 'd', 'r', 'h']))?);
        }
        return None;
    }
    let sign = text.chars().find(|c| ['-', '/', '.'].contains(c))?;
    let parts: Vec<&str> = text.split(sign).collect();
    let [a, b, c] = parts[..] else { return None };
    let (na, nb, nc) = (number(a)?, number(b)?, number(c)?);
    // The year first, in four digits: `1991-04-23`, `1991/04/23`.
    if a.len() == 4 {
        return real(na, nb, nc);
    }
    // Two-digit years are left as they are: their century is not said.
    if c.len() != 4 {
        return None;
    }
    match sign {
        // Dots put the day first, as where they are used.
        '.' => real(nc, nb, na),
        // The month first where that is known, or where the other could be no month.
        _ if us || (nb > 12 && na <= 12) => real(nc, na, nb),
        _ if na > 12 && nb <= 12 => real(nc, nb, na),
        _ => None,
    }
}

/// Year and month: `07/2029`, `07/29` (a card's expiry), `2029-07`, `July 2029`.
fn month(text: &str) -> Option<(u32, u32)> {
    let words: Vec<&str> = text.split([' ', ',']).filter(|word| !word.is_empty()).collect();
    if let [name, year] = words[..] {
        let (m, y) = (month_name(name)?, number(year)?);
        return (year.len() == 4).then_some((y, m));
    }
    let sign = text.chars().find(|c| ['-', '/', '.'].contains(c))?;
    let [a, b] = text.split(sign).collect::<Vec<_>>()[..] else { return None };
    let (na, nb) = (number(a)?, number(b)?);
    let (year, month) = match (a.len(), b.len()) {
        (4, 1 | 2) => (na, nb),
        (1 | 2, 4) => (nb, na),
        // A card's expiry, which is in this century.
        (1 | 2, 2) if sign == '/' => (2000 + nb, na),
        _ => return None,
    };
    (1..=12).contains(&month).then_some((year, month))
}

/// Hour, minute and second: `9:30`, `9:30 AM`, `9:30pm`, `21:30:05`, `9am`.
fn time(text: &str) -> Option<(u32, u32, Option<u32>)> {
    let lower = text.to_ascii_lowercase();
    // The half of the day, with or without its dots (`p.m.`). (A dot anywhere else is no digit, and so no time.)
    let (clock, half) = ["a.m.", "a.m", "am", "p.m.", "p.m", "pm"]
        .iter()
        .find_map(|half| lower.trim_end().strip_suffix(half).map(|clock| (clock.trim(), Some(half.starts_with('p')))))
        .unwrap_or((lower.trim(), None));
    let parts: Vec<&str> = clock.split(':').collect();
    let (hour, minute, second) = match parts[..] {
        [h] if half.is_some() => (number(h)?, 0, None),
        [h, m] if m.len() == 2 => (number(h)?, number(m)?, None),
        [h, m, s] if m.len() == 2 && s.len() == 2 => (number(h)?, number(m)?, Some(number(s)?)),
        _ => return None,
    };
    if parts[0].len() > 2 || minute > 59 || second.is_some_and(|s| s > 59) {
        return None;
    }
    let hour = match half {
        Some(_) if !(1..=12).contains(&hour) => return None,
        Some(pm) => hour % 12 + if pm { 12 } else { 0 },
        None if hour > 23 => return None,
        None => hour,
    };
    Some((hour, minute, second))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each into its field's own form; what is there already, or could be read two ways, or is no
    /// date at all, stays.
    #[test]
    fn dates_and_times_go_into_their_fields_own_form() {
        for (kind, text, us, made) in [
            ("date", "04/23/1991", true, Some("1991-04-23")),
            ("date", "04/23/1991", false, Some("1991-04-23")),
            ("date", "23/04/1991", false, Some("1991-04-23")),
            ("date", "04/05/1991", true, Some("1991-04-05")),
            ("date", "04/05/1991", false, None),
            ("date", "23.04.1991", false, Some("1991-04-23")),
            ("date", "4/5/1991", true, Some("1991-04-05")),
            ("date", "1991/04/23", false, Some("1991-04-23")),
            ("date", "1991-04-23", false, None),
            ("date", " 1991-04-23 ", false, Some("1991-04-23")),
            ("date", "April 23, 1991", false, Some("1991-04-23")),
            ("date", "23 April 1991", false, Some("1991-04-23")),
            ("date", "Apr 3 1991", false, Some("1991-04-03")),
            ("date", "Sept 3, 1991", false, Some("1991-09-03")),
            ("date", "02/29/2023", true, None),
            ("date", "02/29/2024", true, Some("2024-02-29")),
            ("date", "13/13/1991", false, None),
            ("date", "04/23/91", true, None),
            ("date", "Maya", false, None),
            ("date", "Aprilfool 23 1991", false, None),
            ("month", "07/2029", false, Some("2029-07")),
            ("month", "07/29", false, Some("2029-07")),
            ("month", "7/29", false, Some("2029-07")),
            ("month", "2029-7", false, Some("2029-07")),
            ("month", "July 2029", false, Some("2029-07")),
            ("month", "2029-07", false, None),
            ("month", "13/2029", false, None),
            ("month", "07-29", false, None),
            ("time", "9:30", false, Some("09:30")),
            ("time", "9:30 AM", false, Some("09:30")),
            ("time", "9:30pm", false, Some("21:30")),
            ("time", "12:05 a.m.", false, Some("00:05")),
            ("time", "12:05 PM", false, Some("12:05")),
            ("time", "9am", false, Some("09:00")),
            ("time", "21:30:05", false, None),
            ("time", "09:30", false, None),
            ("time", "24:00", false, None),
            ("time", "13:00 pm", false, None),
            ("time", "9", false, None),
            ("time", "1.2pm", false, None),
            ("time", "9:3.0", false, None),
            ("time", "9:30 p.m", false, Some("21:30")),
            ("date", "2 août 1991", false, None),
            ("date", "août 2 1991", false, None),
            ("date", "2 \u{1F600}x 1991", false, None),
            ("month", "août 1991", false, None),
            ("month", "\u{1F600}\u{1F600}\u{1F600} 1991", false, None),
            ("time", "9:30\u{1F600}", false, None),
            ("datetime-local", "2 août 1991 9:30", false, None),
            ("datetime-local", "04/23/1991 9:30 AM", true, Some("1991-04-23T09:30")),
            ("datetime-local", "1991-04-23 09:30", false, Some("1991-04-23T09:30")),
            ("datetime-local", "1991-04-23T09:30", false, None),
            ("week", "2027-W05", false, None),
            ("text", "04/23/1991", true, None),
        ] {
            assert_eq!(for_field(kind, text, us).as_deref(), made, "{kind} {text:?} {us}");
        }
    }
}

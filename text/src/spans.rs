//! Spans from every token's tag scores, decided a word at a time.
//!
//! After them come a model's own decoding settings ([`decoded`]), for a model whose file has any.
//!
//! A model that reads a word in pieces often tags part of it, and the device has the scores,
//! so a word is in or out as a whole (the mean log odds of its tokens), a span's type is the
//! one its tokens' scores sum highest for, and two rules add the character a token cannot
//! give (a blood type's sign, a URL's last slash).

use blindapi_page::model::Decode;
use blindapi_page::py;

const OUTSIDE: &str = "O";

/// A stretch of the text that is personal information, and of which type. `start` and `end`
/// are bytes of the text (UTF-8), so `&text[start..end]` is the stretch;
/// [`crate::Found::json`] gives them in characters or UTF-16 units for another language.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub label: String,
}

/// The entity types of a model's tags (`O`, `B-type`, `I-type`), sorted by name, each with
/// the places of its two tags among the scores.
pub struct Types {
    outside: usize,
    types: Vec<(String, usize, usize)>,
    tags: usize,
}

impl Types {
    /// `None` unless the tags are `O` and a `B-` and an `I-` tag for every type.
    pub fn new(names: &[String]) -> Option<Types> {
        let place = |name: &str| names.iter().position(|n| n == name);
        let mut kinds: Vec<&str> = names
            .iter()
            .filter(|n| *n != OUTSIDE)
            .map(|n| n.get(2..).unwrap_or(""))
            .collect();
        kinds.sort_unstable();
        kinds.dedup();
        let types = kinds
            .into_iter()
            .map(|kind| {
                Some((
                    kind.to_string(),
                    place(&format!("B-{kind}"))?,
                    place(&format!("I-{kind}"))?,
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        (!types.is_empty() && names.len() == 1 + 2 * types.len()).then_some(Types {
            outside: place(OUTSIDE)?,
            types,
            tags: names.len(),
        })
    }

    /// The types' names, sorted.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.types.iter().map(|(name, _, _)| name.as_str())
    }
}

/// The number of the word each token is part of. Tokens are one word where a letter or digit
/// at the end of one touches a letter or digit at the start of the next; anything else (a
/// space, a hyphen, a bracket) ends the word.
fn words(text: &str, ranges: &[(usize, usize)]) -> Vec<usize> {
    let mut word = vec![0; ranges.len()];
    for i in 1..ranges.len() {
        let (end, start) = (ranges[i - 1].1, ranges[i].0);
        let joined = end == start
            && text[..end].chars().next_back().is_some_and(py::is_alnum)
            && text[end..].chars().next().is_some_and(py::is_alnum);
        word[i] = word[i - 1] + usize::from(!joined);
    }
    word
}

/// A span with the one character after it that belongs to it and that the tokenizer gives to
/// the next token: the sign of a blood type (`O+.` is `O` and `+.`) and the slash that ends
/// a URL (`/).`).
fn closed(text: &str, mut span: Span) -> Span {
    if let Some(after) = text[span.end..].chars().next() {
        let sign = span.label == "blood_type" && matches!(after, '+' | '-' | '\u{2212}');
        if sign || (span.label == "url" && after == '/') {
            span.end += after.len_utf8();
        }
    }
    span
}

fn log_add(a: f64, b: f64) -> f64 {
    a.max(b) + (-(a - b).abs()).exp().ln_1p()
}

/// Spans from the scores of a run of tokens that follow one another in the text: `ranges`
/// are the tokens' bytes of `text`, `scores` a row for each token with a score for each tag
/// (as the opened reply gives them). `threshold` is in log odds: above zero for
/// fewer and surer spans, below for more; zero is the usual one.
///
/// A span starts at a word that is inside when the word before it is not, or when the
/// word's first token scores a `B-` tag above every `I-` tag.
pub fn from_scores(
    text: &str,
    ranges: &[(usize, usize)],
    scores: &[&[f64]],
    types: &Types,
    threshold: f64,
) -> Vec<Span> {
    assert_eq!(ranges.len(), scores.len(), "a row of scores for each token");
    if ranges.is_empty() {
        return Vec::new();
    }
    // The scores are taken as 32-bit floats, and counted on from there.
    let rows: Vec<Vec<f64>> = scores
        .iter()
        .map(|row| {
            assert_eq!(row.len(), types.tags, "a score for each tag");
            let row: Vec<f64> = row.iter().map(|v| f64::from(*v as f32)).collect();
            let top = row.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let all = top + row.iter().map(|v| (v - top).exp()).sum::<f64>().ln();
            row.into_iter().map(|v| v - all).collect()
        })
        .collect();
    let word = words(text, ranges);
    let count = word[word.len() - 1] + 1;
    let (mut sum, mut size) = (vec![0.0; count], vec![0usize; count]);
    for (row, w) in rows.iter().zip(&word) {
        let outside = row[types.outside].min(f64::from(-1e-6f32));
        sum[*w] += (-outside.exp_m1()).ln() - outside;
        size[*w] += 1;
    }
    let inside = |i: usize| sum[word[i]] / size[word[i]] as f64 > threshold;
    let starts = |i: usize| {
        let top = |begin: bool| {
            let scores = types
                .types
                .iter()
                .map(|t| rows[i][if begin { t.1 } else { t.2 }]);
            scores.fold(f64::NEG_INFINITY, f64::max)
        };
        top(true) > top(false) && (i == 0 || word[i] != word[i - 1])
    };
    let mut runs: Vec<Vec<usize>> = Vec::new();
    for i in (0..ranges.len()).filter(|i| inside(*i)) {
        match runs.last_mut() {
            Some(run) if run[run.len() - 1] + 1 == i && !starts(i) => run.push(i),
            _ => runs.push(vec![i]),
        }
    }
    let mut out = Vec::new();
    for run in runs {
        // The type the run's scores sum highest for (the first of equals).
        let mut best = (0, f64::NEG_INFINITY);
        for (t, (_, begin, inner)) in types.types.iter().enumerate() {
            let total: f64 = run
                .iter()
                .map(|i| log_add(rows[*i][*begin], rows[*i][*inner]))
                .sum();
            if total > best.1 {
                best = (t, total);
            }
        }
        let (start, end) = (ranges[run[0]].0, ranges[run[run.len() - 1]].1);
        let piece = &text[start..end];
        let inner = py::strip(piece);
        if inner.is_empty() {
            continue;
        }
        let start = start + (piece.len() - piece.trim_start_matches(py::is_space).len());
        let span = Span {
            start,
            end: start + inner.len(),
            label: types.types[best.0].0.clone(),
        };
        out.push(closed(text, span));
    }
    out
}

/// The most characters that may stand between two pieces for them to be one span again.
pub const REJOIN_MOST: usize = 40;

/// `spans` with neighbours of one type made one span where nothing but an unbroken run of
/// characters stands between them: no white space, comma, semicolon or bar, and at most
/// `most` characters. A web address or an identifier is many words, and one word of it
/// scored low cuts it in pieces.
pub fn rejoined(text: &str, spans: Vec<Span>, most: usize) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        let unbroken = out.last().is_some_and(|last| {
            let gap = text.get(last.end..span.start).unwrap_or("");
            let count = gap.chars().count();
            last.label == span.label && 0 < count && count <= most && !gap.chars().any(|c| py::is_space(c) || matches!(c, ',' | ';' | '|'))
        });
        match out.last_mut() {
            Some(last) if unbroken => last.end = span.end,
            _ => out.push(span),
        }
    }
    out
}

/// `spans` after the two settings an entity model carries, in this order. With
/// `join_neighbours`, going left to right, a span with the label of the span before it and
/// exactly one space (U+0020) between them is made part of the earlier one. With
/// `min_letters` n, a span whose text has fewer than n letters and digits is dropped (the
/// `s` of `'s`, a lone initial, a currency sign): the count is of the characters Python's
/// `str.isalnum` is true for.
pub fn tidy(text: &str, spans: Vec<Span>, join_neighbours: bool, min_letters: usize) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        let beside = join_neighbours && out.last().is_some_and(|last| last.label == span.label && text.get(last.end..span.start) == Some(" "));
        match out.last_mut() {
            Some(last) if beside => last.end = span.end,
            _ => out.push(span),
        }
    }
    if min_letters > 0 {
        out.retain(|span| text[span.start..span.end].chars().filter(|c| py::is_alnum(*c)).count() >= min_letters);
    }
    out
}

/// `spans` (in order, not overlapping) after a model's decoding settings: the pieces of
/// one unbroken string rejoined first, then neighbours joined, then short spans dropped,
/// each only where the model's file asks for it.
pub fn decoded(text: &str, spans: Vec<Span>, settings: &Decode) -> Vec<Span> {
    let spans = if settings.rejoin_pieces { rejoined(text, spans, REJOIN_MOST) } else { spans };
    tidy(text, spans, settings.join_neighbours, settings.min_letters)
}

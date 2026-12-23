//! BlindAPI client, text half: from a text to the rows of numbers that get encrypted, and
//! from the model's tag scores to the stretches of the text that are personal information.
//! No encryption happens here; the crypto crate does that.
//!
//! A text, in the order the device takes it:
//!
//! 1. [`Reading::new`]: the text's tokens with the bytes each stands for, cut into
//!    [`windows`] of one ciphertext each.
//! 2. [`Reading::row`]: a window's row of numbers, to encrypt and send as a page of one
//!    ciphertext. Every window is sent, in order, whatever came back for the ones before.
//! 3. [`Reading::open`]: a window's decrypted reply as a row of tag scores for each token
//!    it tags, or `None` for a reply that is not one.
//! 4. [`Reading::finish`]: the windows' scores joined and read a word at a time into
//!    [`Span`]s ([`spans`]), and what was not checked.
//!
//! # A window that does not open
//!
//! A reply that does not decrypt to scores is dropped here: its window is never sent again
//! and nothing is reported: whether a decryption works depends on the secret key. The tokens that
//! window alone would have tagged are then tokens nobody looked at, and for this model
//! saying "no personal information" of text that was not checked is the dangerous mistake.
//! So [`Found::unchecked`] names those stretches, [`Found::complete`] is false, and
//! [`Found::redacted`] blanks them with the spans. A caller must treat an unchecked stretch
//! as it would treat personal information, or check it another way; it must not send the
//! text again because of it.
//!
//! `tests/reference.rs` holds this crate to recorded answers.

pub mod spans;
pub mod windows;

use blindapi_page::model::{ClientModel, Error, TextLayout};
use blindapi_page::py;

pub use spans::Span;
use spans::Types;
pub use windows::Window;

/// The kinds of span `model` can find, sorted by name: the 55 kinds of personal information
/// for Tacet, the eight entity types for Heron. A span's [`Span::label`] is always one of
/// them. Empty for a model that does not tag a text.
pub fn kinds(model: &ClientModel) -> Vec<String> {
    Types::new(&model.labels)
        .map(|types| types.names().map(str::to_string).collect())
        .unwrap_or_default()
}

/// One text, read for the model.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// Token ids, without the start token.
    pub ids: Vec<u32>,
    /// The bytes of the text each token stands for, white space at its edges left out.
    pub ranges: Vec<(usize, usize)>,
    /// The windows to send, in order: a page each, of one ciphertext, or of as many streams
    /// as the model's window is wide ([`Reading::streams`]).
    pub windows: Vec<Window>,
    layout: TextLayout,
    start_token: u32,
}

/// A window's tag scores: a row for each token it tags, from its first token on.
pub type Scores = Vec<Vec<f64>>;

impl Reading {
    /// Read `text` for `model`, which must be one that tags every token of a text.
    pub fn new(model: &ClientModel, text: &str) -> Result<Reading, Error> {
        let not_text =
            || Error::File("the model does not read a text (its file has no layout)".into());
        let layout = model.text.ok_or_else(not_text)?;
        let start_token = model.start_token.ok_or_else(not_text)?;
        if Types::new(&model.labels).is_none() {
            return Err(Error::File(
                "the model's labels are not a tag set (O, B- and I- tags)".into(),
            ));
        }
        let (ids, raw) = model.tokenize_ranges(text)?;
        let mut ranges = Vec::with_capacity(raw.len());
        for (mut start, mut end) in raw {
            let piece = text
                .get(start..end)
                .ok_or_else(|| Error::Text("a token's place is not in the text".into()))?;
            // The tokenizer counts the space before a word as part of the word's token; a
            // token that is only white space keeps its range.
            let inner = py::strip(piece);
            if !inner.is_empty() {
                start += piece.len() - piece.trim_start_matches(py::is_space).len();
                end = start + inner.len();
            }
            ranges.push((start, end));
        }
        let windows = windows::plan(ids.len(), &layout);
        Ok(Reading {
            ids,
            ranges,
            windows,
            layout,
            start_token,
        })
    }

    /// What the model reads for window `index`: the start token, the window's tokens, and
    /// filler where it runs past the text. For a model that looks both ways that is always
    /// a whole window: a short text is
    /// filled up with the model's filler, and the server cannot tell it
    /// from a full one.
    pub fn tokens(&self, index: usize) -> Vec<u32> {
        let window = self.windows[index];
        let inside = &self.ids[window.start..window.stop.min(self.ids.len())];
        let length = if self.layout.both_ways {
            self.layout.window
        } else {
            window.stop - window.start
        };
        let mut tokens = Vec::with_capacity(1 + length);
        tokens.push(self.start_token);
        tokens.extend_from_slice(inside);
        tokens.resize(1 + length, self.layout.filler);
        tokens
    }

    /// How many streams a window is: 1 where a window is one ciphertext's tokens, and 2 or 4 for a model with windows of 128 or 256 tokens
    /// (its file's `layout.window` over the model's lanes).
    pub fn streams(&self, model: &ClientModel) -> usize {
        self.layout.window / model.lanes
    }

    /// The contents of window `index`'s ciphertext ([`ClientModel::rows`]), for a window of
    /// one ciphertext's tokens.
    pub fn row(&self, model: &ClientModel, index: usize) -> Result<Vec<f64>, Error> {
        let mut rows = self.rows(model, index)?;
        match rows.len() {
            1 => Ok(rows.remove(0)),
            _ => Err(Error::Text("a window is not one ciphertext".into())),
        }
    }

    /// The contents of window `index`, a row a stream and in order: token `i` of the window
    /// (counting from 1, after the start token, which is the server's and is not sent) is
    /// in stream `(i - 1) div lanes` at lane `(i - 1) mod lanes`. One row for a window of
    /// one ciphertext's tokens; for a wider one as many as [`Reading::streams`], all of
    /// them one page to the service.
    pub fn rows(&self, model: &ClientModel, index: usize) -> Result<Vec<Vec<f64>>, Error> {
        let rows = model.rows(&self.tokens(index))?;
        let streams = self.streams(model);
        // A model that looks both ways is always sent whole streams; one that looks back
        // has windows of one stream, which may be short.
        if rows.len() > streams || (self.layout.both_ways && rows.len() != streams) {
            return Err(Error::Text("a window is not the streams its layout says".into()));
        }
        Ok(rows)
    }

    /// Window `index`'s decrypted reply (its scores short of their last normalisation, and
    /// the sums of squares that finish it) as tag scores for each token the window tags, or
    /// `None` when they are not scores: the reply did not decrypt, or the server did not
    /// compute what it was asked to. Which it was is not said, and nothing may be done with
    /// a `None` except leaving that window's tokens unchecked.
    pub fn open(
        &self,
        model: &ClientModel,
        index: usize,
        scores: &[f64],
        squares: &[f64],
    ) -> Option<Scores> {
        self.open_streams(model, index, &[scores.to_vec()], &[squares.to_vec()])
    }

    /// The same for a window of several streams ([`Reading::rows`]): the reply's rows of
    /// scores and of sums of squares, one a stream, in the order the streams were sent. A
    /// token's scores are read at its own stream and lane. `None` when a row is missing or
    /// the scores are not scores.
    pub fn open_streams(
        &self,
        model: &ClientModel,
        index: usize,
        scores: &[Vec<f64>],
        squares: &[Vec<f64>],
    ) -> Option<Scores> {
        let window = self.windows.get(index)?;
        // The tag of a window's token `i` is read `delay` tokens later (at its own token
        // by a model that looks both ways, whose delay is 0), and the start token comes
        // before them all: at token `1 + delay + i` of what the model read. The lanes past
        // the text, which hold filler, are not read.
        let positions: Vec<usize> = (0..window.tagged(&self.layout))
            .map(|i| 1 + self.layout.delay + i)
            .collect();
        model.open(scores, squares, &positions).ok()
    }

    /// The spans the windows' scores give, and the stretches no window's scores cover.
    /// `opened[i]` is what [`Reading::open`] gave for window `i`. `threshold` is in log
    /// odds ([`spans::from_scores`]); zero is the usual one.
    pub fn finish(
        &self,
        model: &ClientModel,
        text: &str,
        opened: &[Option<Scores>],
        threshold: f64,
    ) -> Found {
        assert_eq!(
            opened.len(),
            self.windows.len(),
            "an answer or none for every window"
        );
        let types = Types::new(&model.labels).expect("checked when the text was read");
        // Each token's scores, from the one window that tags it.
        let mut rows: Vec<Option<&[f64]>> = vec![None; self.ids.len()];
        for (window, scores) in self.windows.iter().zip(opened) {
            if let Some(scores) = scores {
                let skipped = window.first - window.start;
                for (row, scores) in rows[window.first..window.last]
                    .iter_mut()
                    .zip(scores.iter().skip(skipped))
                {
                    *row = Some(scores.as_slice());
                }
            }
        }
        let mut found = Found {
            spans: Vec::new(),
            unchecked: Vec::new(),
            parts: self.windows.len(),
            dropped: opened.iter().filter(|o| o.is_none()).count(),
        };
        let mut at = 0;
        while at < rows.len() {
            let known = rows[at].is_some();
            let mut end = at;
            while end < rows.len() && rows[end].is_some() == known {
                end += 1;
            }
            if known {
                let scores: Vec<&[f64]> = rows[at..end]
                    .iter()
                    .map(|row| row.expect("known"))
                    .collect();
                // The model's own decoding settings, within what was checked: nothing is
                // joined across a stretch nobody read.
                let read = spans::from_scores(text, &self.ranges[at..end], &scores, &types, threshold);
                found.spans.extend(spans::decoded(text, read, &model.decode));
            } else {
                // Everything between the tokens that were checked on either side.
                let from = if at == 0 { 0 } else { self.ranges[at - 1].1 };
                let to = if end == rows.len() {
                    text.len()
                } else {
                    self.ranges[end].0
                };
                found.unchecked.push((from, to.max(from)));
            }
            at = end;
        }
        found
    }
}

/// What was found in a text.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// The stretches that are personal information, in order.
    pub spans: Vec<Span>,
    /// Stretches of the text (bytes) that no window's scores cover: their window's reply
    /// did not open. Nothing is known about them; they are not "no personal information".
    pub unchecked: Vec<(usize, usize)>,
    /// How many parts the text was sent in: pages sent, and what it cost.
    pub parts: usize,
    /// How many of them came back as something that was not scores.
    pub dropped: usize,
}

/// What a place in the text is counted in, for a caller in another language.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Units {
    /// Bytes of UTF-8, as Rust slices a string.
    Bytes,
    /// Unicode characters (code points), as Python indexes a `str`.
    Chars,
    /// UTF-16 code units, as JavaScript indexes a string.
    Utf16,
}

impl Units {
    /// A byte offset of `text` in these units.
    pub fn of(self, text: &str, byte: usize) -> usize {
        match self {
            Units::Bytes => byte,
            Units::Chars => text[..byte].chars().count(),
            Units::Utf16 => text[..byte].encode_utf16().count(),
        }
    }
}

impl Found {
    /// Whether every part of the text was checked.
    pub fn complete(&self) -> bool {
        self.unchecked.is_empty()
    }

    /// The text with every span replaced by its type in brackets (`[email]`) and every
    /// unchecked stretch by `[unchecked]`: what is safe to pass on when nothing else is
    /// known. Where the two overlap the stretch is unchecked.
    pub fn redacted(&self, text: &str) -> String {
        let mut cuts: Vec<(usize, usize, &str)> = self
            .unchecked
            .iter()
            .map(|(start, end)| (*start, *end, "unchecked"))
            .collect();
        cuts.extend(
            self.spans
                .iter()
                .map(|s| (s.start, s.end, s.label.as_str())),
        );
        cuts.sort_by_key(|cut| (cut.0, cut.2 != "unchecked"));
        let (mut out, mut at) = (String::new(), 0);
        for (start, end, label) in cuts {
            if end <= at {
                continue;
            }
            out.push_str(&text[at..start.max(at)]);
            out.push_str(&format!("[{label}]"));
            at = end;
        }
        out.push_str(&text[at..]);
        out
    }

    /// The same as plain data, places counted in `units`:
    /// `{"spans": [{"start", "end", "label"}], "unchecked": [{"start", "end"}], "complete",
    /// "parts", "dropped"}`.
    pub fn json(&self, text: &str, units: Units) -> serde_json::Value {
        let place = |byte: usize| units.of(text, byte);
        serde_json::json!({
            "spans": self.spans.iter().map(|s| serde_json::json!({"start": place(s.start), "end": place(s.end), "label": s.label})).collect::<Vec<_>>(),
            "unchecked": self.unchecked.iter().map(|(start, end)| serde_json::json!({"start": place(*start), "end": place(*end)})).collect::<Vec<_>>(),
            "complete": self.complete(),
            "parts": self.parts,
            "dropped": self.dropped,
        })
    }
}

//! The client model file, and the arithmetic the client does with it: text to tokens,
//! tokens to the rows of numbers that get encrypted, and the server's decrypted rows to
//! label scores.
//!
//! # The file
//!
//! Everything the device needs of the model. All integers are little-endian.
//!
//! | Field | Type | Meaning |
//! |---|---|---|
//! | magic | 4 bytes | `BAPM` |
//! | version | u32 | 1, or 2 for a model that looks both ways ([`TextLayout::both_ways`]) |
//! | header length | u32 | bytes of header that follow |
//! | header | JSON | see below |
//! | sections | bytes | at the offsets the header gives, counted from the start of the file |
//!
//! The header names the model (`model`, `tagger`), says whether the tagger reads prompts
//! without the vault (`compact`), gives `width` (channels a token), `lanes` (tokens a
//! ciphertext), `start_token` (the token every page begins with, which the server handles
//! in the clear; `null` for none), `labels` (the label names in score order), for a model
//! that tags every token of a text `layout` (how a text is cut into windows: [`TextLayout`]), for such a model `decode` where it has
//! decoding settings ([`Decode`]), and `sections`:
//!
//! * `tokenizer` (`offset`, `bytes`): the model's `tokenizer.json`.
//! * `constants` (`offset`, `names`): 64-bit floats, in the order of `names`.
//!   `input_scale` is what every embedding is divided by before encryption; `eps_out` is the
//!   epsilon with which the device finishes the scores. What counts as a reply
//!   from this model is here too ([`ReplyLimits`]): `reply_root_low`, `reply_root_high`
//!   and `reply_score_bound`, the range a reply of this model lies in,
//!   and `reply_scores_place` and `reply_squares_place`, the places in the chain's list of
//!   scales that the reply's two kinds of ciphertext state.
//! * `bias` (`offset`, `count`): 32-bit floats, one a label, added to the scores.
//! * `embedding` (`offset`, `rows`, `cols`, `dtype`): the embedding table, a row a token, as `bf16` (the top half of a 32-bit float) or `f4`.
//! * `tokens` (`offset`, `count`), only in a file cut down for tests: the token ids the
//!   rows of `embedding` belong to, ascending, 32-bit. Without it row `i` is token `i`.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;
use tokenizers::Tokenizer;

use crate::snapshot::Page;

/// Slots in a ciphertext.
pub const SLOTS: usize = 32768;

/// A score this far from zero is not a score, whatever a model file says: the reply did
/// not decrypt, or the server did not compute what it was asked to. A model file narrows
/// this to what its model produces ([`ReplyLimits`]) and never widens it.
pub const SCORE_LIMIT: f64 = 1.0e3;

/// The same for the number a row of scores is divided by, the root of its mean square:
/// between 0.1 and 0.9 on the test pages. Far outside that it is not one. Without this a
/// sum of squares that opened to something huge would shrink every score to nothing and
/// leave the bias alone to pick the labels, and one that opened to zero would do as it
/// pleased with the scores' own noise; both would pass for an answer.
pub const ROOT_LIMITS: (f64, f64) = (1.0e-3, 1.0e3);

/// What counts as a reply from one model: the range from the model file's `constants`
/// (`reply_root_low`, `reply_root_high`, `reply_score_bound`). A band wide enough for any
/// model ([`ROOT_LIMITS`], [`SCORE_LIMIT`]: a thousand times wider than a model's own) lets
/// a server that returns what it likes have a thousand times more of it taken for an
/// answer. The file is the server's to send, so it can only narrow the widest band, and a
/// file that says nothing is held to that band.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReplyLimits {
    /// The root a row of scores is divided by lies strictly between these.
    pub root: (f64, f64),
    /// No score is this far from zero.
    pub score: f64,
    /// The places in the chain's list of scales (the line `scales` of `params.txt`) that
    /// the reply's scores and sums of squares state. `None` for a file that does not say; a
    /// reply is then held to the chain's list of scales and not to one entry of it.
    pub places: Option<(usize, usize)>,
}

impl Default for ReplyLimits {
    fn default() -> ReplyLimits {
        ReplyLimits { root: ROOT_LIMITS, score: SCORE_LIMIT, places: None }
    }
}

#[derive(Debug)]
pub enum Error {
    /// The model file is not one this code can read.
    File(String),
    /// A token the model file has no embedding for (a file cut down for tests).
    Token(u32),
    /// The text could not be tokenised, or a label's place in it was not found.
    Text(String),
    /// The reply has the wrong shape or values that are not scores. It is dropped: never
    /// retried automatically, and never reported to the server.
    Garbled,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::File(why) => write!(f, "client model file: {why}"),
            Error::Token(id) => write!(f, "token {id} is not in this client model file"),
            Error::Text(why) => write!(f, "prompt: {why}"),
            Error::Garbled => write!(f, "the reply is not a set of label scores"),
        }
    }
}

impl std::error::Error for Error {}

enum Table {
    Bf16(Vec<u16>),
    F4(Vec<f32>),
}

/// The most streams of a page, or of a window of a text: a page, or a
/// window of a text, of more is refused on the device before anything is sent.
pub const MAX_STREAMS: usize = 8;

/// How a text is cut into windows, for a model that tags every token of a text: the
/// header's `layout`. A window is one ciphertext's tokens, or, for a model that looks both
/// ways and says so, a whole number of them: 128 tokens are two streams of 64 and 256 are four.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextLayout {
    /// Tokens a window holds, the start token aside: a multiple of the model's lanes.
    pub window: usize,
    /// A token's tag is read this many tokens later, where the model has seen what follows.
    pub delay: usize,
    /// Tokens at the start of every window but a text's first that are read and not tagged.
    pub context: usize,
    /// The token that fills a window past the end of the text.
    pub filler: u32,
    /// The model looks both ways within a window: a tag is read at its own token (`delay` is
    /// 0), `context` is kept at both ends of a window, and every window is sent whole, a
    /// short text filled up with `filler`. Such a file is version 2.
    pub both_ways: bool,
}

impl TextLayout {
    /// Tokens at a window's end whose tags are left to the next window.
    pub fn right(&self) -> usize {
        if self.both_ways {
            self.context
        } else {
            self.delay
        }
    }

    /// How far apart the windows of a long text start.
    pub fn step(&self) -> usize {
        self.window - self.context - self.right()
    }
}

/// How a text model's spans are tidied once they are read from the scores: the header's
/// `decode`. A file without the entry has every setting off and is read as
/// before. The passes are applied in the order of the fields.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Decode {
    /// Neighbouring spans of one type become one where nothing but an unbroken run of
    /// characters stands between them (a web address cut in pieces by one low word).
    pub rejoin_pieces: bool,
    /// Two spans of one type with exactly one space between them become one.
    pub join_neighbours: bool,
    /// A span with fewer letters and digits than this is dropped.
    pub min_letters: usize,
}

/// The bytes of a text each of its tokens stands for.
pub type Ranges = Vec<(usize, usize)>;

pub struct ClientModel {
    pub model: String,
    pub tagger: String,
    pub width: usize,
    pub lanes: usize,
    pub start_token: Option<u32>,
    pub labels: Vec<String>,
    /// For a model that tags every token of a text; `None` for one that reads a page.
    pub text: Option<TextLayout>,
    /// How that model's spans are tidied after they are read.
    pub decode: Decode,
    pub input_scale: f64,
    pub eps_out: f64,
    /// What a ciphertext may carry beyond one row (the header's
    /// `carries`): bit 1, two rows; bit 2, a
    /// lone row's first normalisation. 0 for a file that does not say.
    pub carries: u32,
    /// What counts as a reply from this model.
    pub reply: ReplyLimits,
    /// `first_norm_eps` and `first_norm_scale`, for a row that brings its first normalisation.
    first_norm: Option<(f64, f64)>,
    bias: Vec<f32>,
    table: Table,
    /// Token id to row, for a file cut down to some tokens.
    rows: Option<HashMap<u32, usize>>,
    row_count: usize,
    tokenizer: Tokenizer,
}

/// A page's tokens and where its labels are read.
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    /// Token ids, the start token first.
    pub tokens: Vec<u32>,
    /// The token each label is read at: one a control, then one for the page.
    pub positions: Vec<usize>,
}

pub(crate) fn bad(why: impl Into<String>) -> Error {
    Error::File(why.into())
}

/// The largest number a row may hold. A ciphertext holds far more at the scale a fresh one has
/// (`crypto`'s encoder refuses at 1e36, and 2^20 at a scale of 2^54 is 2e22), so that no row
/// made from a file within it is refused when it is sealed.
pub const LARGEST: f64 = 1_048_576.0;

/// The largest magnitude among these, infinite where one of them is not a number.
pub(crate) fn largest(values: impl Iterator<Item = f32>) -> f64 {
    values.fold(0.0, |most, value| if value.is_finite() { most.max(f64::from(value.abs())) } else { f64::INFINITY })
}

pub(crate) fn sealable(most: f64) -> Result<(), Error> {
    match most <= LARGEST {
        true => Ok(()),
        false => Err(bad("a number in it is not one a ciphertext can hold")),
    }
}

pub(crate) struct Reader<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) sections: &'a Value,
}

impl<'a> Reader<'a> {
    pub(crate) fn entry(&self, name: &str) -> Result<&'a Value, Error> {
        self.sections
            .get(name)
            .ok_or_else(|| bad(format!("no section {name}")))
    }

    pub(crate) fn number(entry: &Value, field: &str) -> Result<usize, Error> {
        entry
            .get(field)
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .ok_or_else(|| bad(format!("a section has no {field}")))
    }

    pub(crate) fn slice(&self, entry: &Value, bytes: usize) -> Result<&'a [u8], Error> {
        let offset = Self::number(entry, "offset")?;
        offset
            .checked_add(bytes)
            .and_then(|end| self.bytes.get(offset..end))
            .ok_or_else(|| bad("a section runs past the end of the file"))
    }
}

pub(crate) fn words<const N: usize, T>(bytes: &[u8], make: impl Fn([u8; N]) -> T) -> Vec<T> {
    bytes
        .chunks_exact(N)
        .map(|c| make(c.try_into().expect("chunks of N")))
        .collect()
}

impl ClientModel {
    pub fn load(path: impl AsRef<Path>) -> Result<ClientModel, Error> {
        let bytes = std::fs::read(path).map_err(|e| bad(e.to_string()))?;
        ClientModel::from_bytes(&bytes)
    }

    /// The first normalisation of a row as it is sealed (64 tokens of `width` numbers): each
    /// token divided by its root mean square and a scale. `None` for a model file without the numbers for it.
    pub fn first_norm_of(&self, row: &[f64]) -> Option<Vec<f64>> {
        let (eps, scale) = self.first_norm?;
        let mut out = Vec::with_capacity(row.len());
        for token in row.chunks(self.width) {
            let mean = token.iter().map(|v| v * v).sum::<f64>() / self.width as f64;
            let factor = 1.0 / ((mean + eps).sqrt() * scale);
            out.extend(token.iter().map(|v| v * factor));
        }
        Some(out)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<ClientModel, Error> {
        if bytes.len() < 12 || &bytes[..4] != b"BAPM" {
            return Err(bad("not a client model file"));
        }
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
        // Version 2 is a model that looks both ways, and says so again in its layout.
        let version = word(4);
        if version != 1 && version != 2 {
            return Err(bad(format!("version {version} is not known")));
        }
        let header = bytes
            .get(12..12 + word(8) as usize)
            .ok_or_else(|| bad("the header runs past the end of the file"))?;
        let header: Value = serde_json::from_slice(header).map_err(|e| bad(e.to_string()))?;
        let text = |field: &str| {
            header
                .get(field)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let size = |field: &str| Reader::number(&header, field);
        let sections = header.get("sections").ok_or_else(|| bad("no sections"))?;
        let reader = Reader { bytes, sections };

        let entry = reader.entry("tokenizer")?;
        let tokenizer = reader.slice(entry, Reader::number(entry, "bytes")?)?;
        let tokenizer = Tokenizer::from_bytes(tokenizer).map_err(|e| bad(e.to_string()))?;

        let entry = reader.entry("constants")?;
        let names: Vec<&str> = entry
            .get("names")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let constants = words(reader.slice(entry, names.len() * 8)?, f64::from_le_bytes);
        let constant = |name: &str| {
            names
                .iter()
                .position(|n| *n == name)
                .map(|i| constants[i])
                .filter(|v| v.is_finite() && *v > 0.0)
                .ok_or_else(|| bad(format!("no usable constant {name}")))
        };

        let labels: Vec<String> = header
            .get("labels")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let entry = reader.entry("bias")?;
        let bias = words(reader.slice(entry, labels.len() * 4)?, f32::from_le_bytes);
        if labels.is_empty() || Reader::number(entry, "count")? != labels.len() {
            return Err(bad("the bias and the labels do not match"));
        }

        let (width, lanes) = (size("width")?, size("lanes")?);
        if width == 0 || width * lanes != SLOTS || labels.len() > width {
            return Err(bad("the layout does not fill a ciphertext"));
        }
        let entry = reader.entry("embedding")?;
        let row_count = Reader::number(entry, "rows")?;
        if Reader::number(entry, "cols")? != width {
            return Err(bad("the embedding is not as wide as the model"));
        }
        let cells = row_count
            .checked_mul(width)
            .ok_or_else(|| bad("the embedding is too large"))?;
        let table = match entry.get("dtype").and_then(Value::as_str) {
            Some("bf16") => Table::Bf16(words(reader.slice(entry, cells * 2)?, u16::from_le_bytes)),
            Some("f4") => Table::F4(words(reader.slice(entry, cells * 4)?, f32::from_le_bytes)),
            other => return Err(bad(format!("embedding type {other:?} is not known"))),
        };
        let rows = match sections.get("tokens") {
            None => None,
            Some(entry) => {
                let count = Reader::number(entry, "count")?;
                if count != row_count {
                    return Err(bad("the token list and the embedding do not match"));
                }
                let ids = words(reader.slice(entry, count * 4)?, u32::from_le_bytes);
                Some(
                    ids.into_iter()
                        .enumerate()
                        .map(|(row, id)| (id, row))
                        .collect(),
                )
            }
        };
        let start_token = match header.get("start_token") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_u64()
                    .ok_or_else(|| bad("start_token is not a token"))? as u32,
            ),
        };
        let first_norm = constant("first_norm_eps").ok().zip(constant("first_norm_scale").ok());
        // The model's own range for a reply, inside the widest one and never outside it.
        let mut reply = ReplyLimits::default();
        if let Ok(low) = constant("reply_root_low") {
            reply.root.0 = reply.root.0.max(low);
        }
        if let Ok(high) = constant("reply_root_high") {
            reply.root.1 = reply.root.1.min(high);
        }
        if let Ok(bound) = constant("reply_score_bound") {
            reply.score = reply.score.min(bound);
        }
        if reply.root.0 >= reply.root.1 {
            return Err(bad("the range the file gives for a reply is empty"));
        }
        let place = |name: &str| constant(name).ok().filter(|k| k.fract() == 0.0 && *k < 1024.0).map(|k| k as usize);
        reply.places = place("reply_scores_place").zip(place("reply_squares_place"));
        let layout = match header.get("layout") {
            None | Some(Value::Null) => None,
            Some(entry) => {
                let layout = TextLayout {
                    window: Reader::number(entry, "window")?,
                    delay: Reader::number(entry, "delay")?,
                    context: Reader::number(entry, "context")?,
                    filler: Reader::number(entry, "filler")? as u32,
                    both_ways: entry
                        .get("both_ways")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                };
                // A window is one ciphertext's tokens, or a whole number of them for a model
                // that looks both ways (at most [`MAX_STREAMS`]), and each one must tag at least one new token.
                let streams = layout.window / lanes.max(1);
                if layout.window == 0
                    || layout.window % lanes != 0
                    || streams > MAX_STREAMS
                    || (streams > 1 && !layout.both_ways)
                    || layout.context + layout.right() >= layout.window
                    || (layout.both_ways && layout.delay != 0)
                {
                    return Err(bad("the text layout does not fit a ciphertext"));
                }
                Some(layout)
            }
        };
        // A setting this code does not know would be one it does not apply, so a file that
        // has one is refused.
        let mut decode = Decode::default();
        match header.get("decode") {
            None | Some(Value::Null) => {}
            Some(Value::Object(settings)) => {
                for (name, value) in settings {
                    let flag = || value.as_bool().ok_or_else(|| bad(format!("the decoding setting {name} is not yes or no")));
                    match name.as_str() {
                        "rejoin_pieces" => decode.rejoin_pieces = flag()?,
                        "join_neighbours" => decode.join_neighbours = flag()?,
                        "min_letters" => decode.min_letters = value.as_u64().ok_or_else(|| bad("the decoding setting min_letters is not a count"))? as usize,
                        other => return Err(bad(format!("a decoding setting this client does not know ({other})"))),
                    }
                }
            }
            Some(_) => return Err(bad("the decoding settings are not a list of settings")),
        }
        // The file says which way its model looks twice, and the two must agree: cut the
        // other way, a text would be sent as windows the model does not read.
        if (version == 2) != layout.is_some_and(|layout| layout.both_ways) {
            return Err(bad(
                "the file's version and its layout do not agree on which way the model looks",
            ));
        }
        // Every page is read without the vault's values ([`crate::prompt::compact`]), so a page
        // model that asks for them is not one to read a page for.
        if layout.is_none() && header.get("compact").and_then(Value::as_bool) != Some(true) {
            return Err(bad("a page model that asks for the vault's values, which no prompt has"));
        }
        let read = ClientModel {
            model: text("model"),
            tagger: text("tagger"),
            width,
            lanes,
            start_token,
            labels,
            text: layout,
            decode,
            input_scale: constant("input_scale")?,
            eps_out: constant("eps_out")?,
            // A normalisation is only sent with the numbers that make it.
            carries: (header.get("carries").and_then(Value::as_u64).unwrap_or(0) as u32) & if first_norm.is_some() { 3 } else { 1 },
            reply,
            first_norm,
            bias,
            table,
            rows,
            row_count,
            tokenizer,
        };
        read.takes_every_text()?;
        Ok(read)
    }

    /// That no text can be one this file's model has no numbers for, or numbers that cannot be
    /// sealed. A device that found that out at the text would send nothing for it, and whoever
    /// made the file would learn what the text holds: so it is asked of the file, before there
    /// is a text. (A file cut down for tests has a list of its tokens and is held to the
    /// numbers alone; no such file is one a device takes for a user.)
    fn takes_every_text(&self) -> Result<(), Error> {
        let highest = self.tokenizer.get_vocab(true).into_values().max().unwrap_or(0) as usize;
        // (The start token is in no row: the server has it in the clear.)
        let filler = self.text.map(|layout| layout.filler);
        let missing = |token: u32| match &self.rows {
            Some(rows) => !rows.contains_key(&token),
            None => token as usize >= self.row_count,
        };
        if (self.rows.is_none() && highest >= self.row_count) || filler.is_some_and(missing) {
            return Err(bad("a token of its tokenizer has no row"));
        }
        let most = match &self.table {
            Table::Bf16(table) => largest(table.iter().map(|half| f32::from_bits(u32::from(*half) << 16))),
            Table::F4(table) => largest(table.iter().copied()),
        };
        sealable(most / self.input_scale)?;
        // A normalisation divides by at least the root of its epsilon, and by no less than the
        // token's own size over the root of the width.
        if let Some((_, scale)) = self.first_norm {
            sealable((self.width as f64).sqrt() / scale)?;
        }
        Ok(())
    }

    /// Token ids for any text, without the start token.
    pub fn tokenize(&self, text: &str) -> Result<Vec<u32>, Error> {
        let encoding = self
            .tokenizer
            .encode(text, false)
            .map_err(|e| Error::Text(e.to_string()))?;
        Ok(encoding.get_ids().to_vec())
    }

    /// Token ids for any text, without the start token, and for each token the bytes of the
    /// text it stands for, as the tokenizer gives them.
    pub fn tokenize_ranges(&self, text: &str) -> Result<(Vec<u32>, Ranges), Error> {
        let encoding = self
            .tokenizer
            .encode(text, false)
            .map_err(|e| Error::Text(e.to_string()))?;
        Ok((encoding.get_ids().to_vec(), encoding.get_offsets().to_vec()))
    }

    /// The tokens of a tagger prompt ([`crate::prompt::Prompt::text`]) and the token each
    /// label is read at: the last token of each control's id in the list that ends the
    /// prompt, and the prompt's last token for the page's own label.
    pub fn encode(&self, text: &str, page: &Page) -> Result<Input, Error> {
        let encoding = self
            .tokenizer
            .encode(text, false)
            .map_err(|e| Error::Text(e.to_string()))?;
        let ids = encoding.get_ids();
        if ids.is_empty() {
            return Err(Error::Text("no tokens".into()));
        }
        let ends: HashMap<usize, usize> = encoding
            .get_offsets()
            .iter()
            .enumerate()
            .map(|(i, (_, end))| (*end, i))
            .collect();
        let mark = "\n\nFIELDS:";
        let start = text
            .rfind(mark)
            .ok_or_else(|| Error::Text("no list of fields".into()))?;
        let lead = usize::from(self.start_token.is_some());
        let mut at = start + mark.len();
        let mut positions = Vec::new();
        for control in page.controls() {
            at += control.id.len() + 1;
            let token = ends
                .get(&at)
                .ok_or_else(|| Error::Text("no token ends at a field".into()))?;
            positions.push(token + lead);
        }
        positions.push(ids.len() - 1 + lead);
        let mut tokens: Vec<u32> = self.start_token.into_iter().collect();
        tokens.extend_from_slice(ids);
        Ok(Input { tokens, positions })
    }

    fn embedding(&self, token: u32, out: &mut [f64]) -> Result<(), Error> {
        let row = match &self.rows {
            Some(rows) => *rows.get(&token).ok_or(Error::Token(token))?,
            None => token as usize,
        };
        if row >= self.row_count {
            return Err(Error::Token(token));
        }
        let cells = row * self.width..(row + 1) * self.width;
        match &self.table {
            // bfloat16 is the top half of a 32-bit float.
            Table::Bf16(table) => {
                for (slot, half) in out.iter_mut().zip(&table[cells]) {
                    *slot = f32::from_bits(u32::from(*half) << 16) as f64 / self.input_scale;
                }
            }
            Table::F4(table) => {
                for (slot, value) in out.iter_mut().zip(&table[cells]) {
                    *slot = *value as f64 / self.input_scale;
                }
            }
        }
        Ok(())
    }

    /// The contents of a page's ciphertexts, in order: every token after the first,
    /// embedded and divided by the input scale, `lanes` tokens to a row of [`SLOTS`]
    /// numbers, the last row filled up with copies of the last token. The first token is
    /// the start token, which the server knows and handles in the clear.
    pub fn rows(&self, tokens: &[u32]) -> Result<Vec<Vec<f64>>, Error> {
        let ids = tokens
            .get(1..)
            .filter(|ids| !ids.is_empty())
            .ok_or(Error::Text("no tokens".into()))?;
        let last = ids[ids.len() - 1];
        let mut rows = Vec::new();
        for chunk in ids.chunks(self.lanes) {
            let mut row = vec![0.0; SLOTS];
            for lane in 0..self.lanes {
                let token = chunk.get(lane).copied().unwrap_or(last);
                self.embedding(token, &mut row[lane * self.width..(lane + 1) * self.width])?;
            }
            rows.push(row);
        }
        Ok(rows)
    }

    /// Label scores at `positions` from the decrypted reply: for every ciphertext sent,
    /// the scores short of their last normalisation and the sums of squares that finish
    /// it. One row of scores a position, a score a label.
    pub fn open(
        &self,
        scores: &[Vec<f64>],
        squares: &[Vec<f64>],
        positions: &[usize],
    ) -> Result<Vec<Vec<f64>>, Error> {
        let whole = |rows: &[Vec<f64>]| rows.iter().all(|r| r.len() == SLOTS);
        if scores.len() != squares.len() || !whole(scores) || !whole(squares) {
            return Err(Error::Garbled);
        }
        let mut out = Vec::with_capacity(positions.len());
        for &position in positions {
            let place = position.checked_sub(1).ok_or(Error::Garbled)?;
            let (chunk, lane) = (place / self.lanes, place % self.lanes);
            let start = lane * self.width;
            let (raw, square) = match (scores.get(chunk), squares.get(chunk)) {
                (Some(raw), Some(square)) => (raw, square[start]),
                _ => return Err(Error::Garbled),
            };
            let root = (square / self.width as f64 + self.eps_out).sqrt();
            let row: Vec<f64> = raw[start..start + self.labels.len()]
                .iter()
                .zip(&self.bias)
                .map(|(z, bias)| z / root + f64::from(*bias))
                .collect();
            let usable = root.is_finite()
                && root > self.reply.root.0
                && root < self.reply.root.1
                && row.iter().all(|v| v.is_finite() && v.abs() < self.reply.score);
            if !usable {
                return Err(Error::Garbled);
            }
            out.push(row);
        }
        Ok(out)
    }

    /// The label with the highest score in each row (the first of equals).
    pub fn labels(&self, scores: &[Vec<f64>]) -> Vec<&str> {
        scores
            .iter()
            .map(|row| {
                let mut best = 0;
                for (i, v) in row.iter().enumerate() {
                    if *v > row[best] {
                        best = i;
                    }
                }
                self.labels[best].as_str()
            })
            .collect()
    }
}

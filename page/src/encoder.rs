//! An encoder's client model file, and what a device does with it: a text to the rows of
//! numbers that get encrypted, the server's decrypted rows to the text's vector, and a
//! vector to a label.
//!
//! # What leaves this module
//!
//! A text's vector is 384 numbers computed from a decryption. CKKS decryptions carry the
//! encryption's error, which depends on the secret key, so a decrypted number that reaches
//! the server, or anyone who shares with it, says something about the key. The
//! rule: **no decrypted vector or score leaves a device as it was decrypted.** So [`Vector`] has no way out. It has
//! no public field and no accessor, it is not `Clone`, `Debug` prints its length and
//! nothing of it, and it is wiped when dropped. What can be done with one is what this
//! crate does with it: pool the windows of a long text ([`Vector::pooled`]), give it to a
//! set of labels as an example ([`crate::head::Examples::add`]), and ask a
//! [`crate::head::Head`] which label it is ([`crate::head::Head::nearest`]), which answers
//! with labels in order and no number.
//!
//! Held by a program outside this crate, a vector can be written out as its length and no
//! more:
//!
//! ```
//! fn shown(vector: &blindapi_page::encoder::Vector) -> String {
//!     format!("{vector:?}")
//! }
//! ```
//!
//! and neither of these compiles, there being no way to its numbers:
//!
//! ```compile_fail
//! fn first(vector: &blindapi_page::encoder::Vector) -> f64 {
//!     vector.0[0]
//! }
//! ```
//!
//! ```compile_fail
//! fn all(vector: &blindapi_page::encoder::Vector) -> Vec<f64> {
//!     vector.values().to_vec()
//! }
//! ```
//!
//! A head is fitted to the examples' vectors, so it is made of decrypted values too. It is
//! kept on the device as the secret key is ([`crate::head::Head::kept`], for the device's
//! own store) and is handed to no caller.
//!
//! # The file
//!
//! The outer form is a tagger's ([`crate::model`]): `BAPM`, a version, the header's length,
//! a JSON header whose `sections` give each part's offset. An encoder's is version 3 with
//! `kind: "encoder"`. Its header has `encoder` (the model's name), `width` (384,
//! a token's channels), `lane` (512, the slots a token takes in a row), `lanes` (the tokens
//! a text is padded to: 64, or 128 or 256 with `streams` 2 or 4), `first_token`,
//! `last_token`, `pad_token`, `pooling` (`cls`) and `carries` (1 where a ciphertext may
//! hold two). Its sections: `tokenizer`; `constants` (`input_scale`, `carried`, `out_scale`,
//! `eps`, and what counts as a reply: `reply_bound`, `reply_square_low`,
//! `reply_square_high`; and `reply_place`, where in the chain it rests); and five tables of 32-bit floats, `words`, `places`, `type`,
//! `first_norm` and `last_norm` (the gain, then the bias). A file cut down for tests has
//! `tokens` as a tagger's does: the token ids the rows of `words` belong to.

use std::collections::HashMap;

use serde_json::Value;
use tokenizers::Tokenizer;

use crate::model::{bad, largest, sealable, words, Error, Reader, MAX_STREAMS, SLOTS};

/// Tokens of one stream: a ciphertext's lanes for an encoder, whose lane is 512 slots.
pub const STREAM: usize = 64;
/// Windows a long text is cut into unless the caller asks for more.
pub const WINDOWS: usize = 4;
/// The most windows of one text, whatever is asked.
pub const MAX_WINDOWS: usize = 8;
/// No number of a reply is this large, whatever a model file says: the reply did not
/// decrypt, or the server did not compute what it was asked to. A file narrows this to
/// what its model produces and never widens it.
pub const BOUND_LIMIT: f64 = 1.0e3;
/// The mean square of a lane's numbers lies between these, whatever a model file says.
pub const SQUARE_LIMITS: (f64, f64) = (1.0e-6, 1.0e6);

/// The noise a released vector carries on every coordinate, as a standard deviation in the
/// units of the vector (whose length is 1), whatever a model file says: a file may ask for
/// more and never for less. See [`Vector::released`].
pub const RELEASE_NOISE: f64 = 1.0 / 128.0;
/// The grid a released vector is rounded to, likewise the finest a file can have.
pub const RELEASE_STEP: f64 = 1.0 / 64.0;
/// The largest a coordinate of a file's mean error vector may be: it is taken off a vector
/// before the noise, so a file does not get to move a vector far.
pub const RELEASE_MEAN_LIMIT: f64 = 0.02;
/// What the noise was sized for: the error of a device's vector against the model's own,
/// a coordinate, as a file must state it measured (root mean square, the 99.9th percentile,
/// the largest) over at least [`RELEASE_TEXTS`] texts. A file that states more error than
/// this, or no measurement, gets no vector released.
pub const RELEASE_ERROR: (f64, f64, f64) = (RELEASE_NOISE / 8.0, RELEASE_NOISE / 1.5, RELEASE_NOISE * 1.5);
pub const RELEASE_TEXTS: u64 = 1000;

/// The rule a model's vectors are released by, as its file and the library's floor give it.
#[derive(Clone, Debug, PartialEq)]
pub struct ReleaseRule {
    /// The noise's standard deviation: at least [`RELEASE_NOISE`].
    pub noise: f64,
    /// The grid: at least [`RELEASE_STEP`].
    pub step: f64,
    /// The mean error vector the file states, taken off before the noise; empty for none.
    /// It is public and the same for every device, so taking it off makes a vector truer
    /// and hides nothing.
    mean: Vec<f32>,
}

/// A vector as it leaves a device: [`Vector::released`]. `values[i] * step` is the i-th
/// number; the vector's length is near 1 and is not exactly 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Released {
    pub values: Vec<i8>,
    pub step: f64,
}

/// What counts as a reply from an encoder: every number the last
/// normalisation is given is finite and no larger than `bound`, and the mean of the squares
/// of each lane's numbers lies between the two of `square`. The file's own, inside the
/// widest band ([`BOUND_LIMIT`], [`SQUARE_LIMITS`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReplyLimits {
    pub bound: f64,
    pub square: (f64, f64),
}

/// A gain and a bias, a number a channel.
struct Norm {
    gain: Vec<f32>,
    bias: Vec<f32>,
}

pub struct EncoderModel {
    /// The model's name. Vectors of two models are not compared.
    pub name: String,
    /// Channels a token: 384.
    pub width: usize,
    /// Slots a token takes in a row: 512.
    pub lane: usize,
    /// Tokens a text is padded to: 64, 128 or 256.
    pub lanes: usize,
    /// Rows of 64 tokens a text is sent as: `lanes` over 64.
    pub streams: usize,
    /// Bit 1: a ciphertext may hold two rows (two texts of a 64-token model, or two streams
    /// of one longer text).
    pub carries: u32,
    pub reply: ReplyLimits,
    /// Where in the chain a reply rests, as a place in the chain's list of scales, when the
    /// file says it: a reply is then opened there and at no other of the chain's scales.
    pub reply_place: Option<usize>,
    /// The rule this model's vectors may be released by, or why none may be.
    release: Result<ReleaseRule, String>,
    first_token: u32,
    last_token: u32,
    pad_token: u32,
    input_scale: f64,
    carried: f64,
    out_scale: f64,
    eps: f64,
    words: Vec<f32>,
    /// Token id to row of `words`, for a file cut down to some tokens.
    word_rows: Option<HashMap<u32, usize>>,
    places: Vec<f32>,
    kind: Vec<f32>,
    first_norm: Norm,
    last_norm: Norm,
    tokenizer: Tokenizer,
}

/// One window of a text as the model reads it: its first token, the window's own tokens,
/// its last token.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub tokens: Vec<u32>,
    /// How many of them are the text's own: what the window weighs when a text's windows
    /// are pooled.
    pub own: usize,
}

/// A text cut for an encoder.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    pub windows: Vec<Window>,
    /// The text ran past the last window: what lies there was not read and is not sent.
    pub cut_short: bool,
}

/// A text's vector, or one window's: unit length, the model's width. See the module's
/// first comment for why nothing reads it from outside.
pub struct Vector(Vec<f64>);

impl std::fmt::Debug for Vector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Vector({} numbers that stay on the device)", self.0.len())
    }
}

impl Drop for Vector {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Decrypted numbers set to nothing, in a way the compiler does not take for dead code.
pub(crate) fn wipe(values: &mut [f64]) {
    for value in values.iter_mut() {
        // SAFETY: a valid, aligned, exclusive place for an f64.
        unsafe { std::ptr::write_volatile(value, 0.0) };
    }
}

pub(crate) fn unit(mut values: Vec<f64>) -> Option<Vector> {
    let norm = values.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !(norm.is_finite() && norm > 0.0) {
        wipe(&mut values);
        return None;
    }
    values.iter_mut().for_each(|v| *v /= norm);
    Some(Vector(values))
}

impl Vector {
    /// The numbers, for this crate's head and nothing outside the crate.
    pub(crate) fn values(&self) -> &[f64] {
        &self.0
    }

    /// The vector as it may leave a device, and nothing else of it does: every coordinate
    /// with the file's mean error taken off, plus fresh noise (a Gaussian of the rule's
    /// standard deviation), rounded to the rule's grid and held to -127 to 127 steps.
    ///
    /// What this is for, in the words a caller should have: it limits what a released
    /// vector can say of the device's secret key to a server that runs the protocol and
    /// only watches what is released, over one key's budget of releases (by the authors'
    /// own analysis). It is no protection against a server that returns wrong
    /// answers: such a server chooses what the vector is, and noise does not bound that.
    /// Which is why vectors that leave are under a key of their own, used for nothing else.
    ///
    /// `random` fills what it is given with random bytes: the system's own, fresh for
    /// every release. The same text is not released twice by a device that follows the
    /// rule (fresh noise on a repeat can be averaged away): it keeps what it released.
    pub fn released(&self, rule: &ReleaseRule, random: &mut dyn FnMut(&mut [u8])) -> Released {
        let mut values = Vec::with_capacity(self.0.len());
        let mut bytes = [0u8; 16];
        let mut pair = [0.0f64; 2];
        for (i, value) in self.0.iter().enumerate() {
            if i % 2 == 0 {
                // Two Gaussians from two numbers in (0, 1] and [0, 1): Box and Muller's way.
                random(&mut bytes);
                let word = |half: &[u8]| u64::from_le_bytes(half.try_into().expect("8 bytes")) >> 11;
                let (radius, angle) = ((word(&bytes[..8]) + 1) as f64 / (1u64 << 53) as f64, word(&bytes[8..]) as f64 / (1u64 << 53) as f64);
                let (radius, angle) = ((-2.0 * radius.ln()).sqrt(), std::f64::consts::TAU * angle);
                pair = [radius * angle.cos(), radius * angle.sin()];
            }
            let mean = rule.mean.get(i).map_or(0.0, |mean| f64::from(*mean));
            let noised = value - mean + rule.noise * pair[i % 2];
            values.push((noised / rule.step).round().clamp(-127.0, 127.0) as i8);
        }
        bytes.fill(0);
        wipe(&mut pair);
        Released { values, step: rule.step }
    }

    /// One vector for a text that was sent as several windows: the windows' unit vectors
    /// added up, each weighted by the number of the text's own tokens in its window (at
    /// least 1), scaled to unit length. `None` for no windows.
    pub fn pooled(windows: &[(Vector, usize)]) -> Option<Vector> {
        let width = windows.first()?.0 .0.len();
        let mut sum = vec![0.0; width];
        for (vector, own) in windows {
            if vector.0.len() != width {
                wipe(&mut sum);
                return None;
            }
            for (slot, value) in sum.iter_mut().zip(&vector.0) {
                *slot += (*own).max(1) as f64 * value;
            }
        }
        unit(sum)
    }
}

impl EncoderModel {
    pub fn from_bytes(bytes: &[u8]) -> Result<EncoderModel, Error> {
        if bytes.len() < 12 || &bytes[..4] != b"BAPM" {
            return Err(bad("not a client model file"));
        }
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
        let header = bytes
            .get(12..12 + word(8) as usize)
            .ok_or_else(|| bad("the header runs past the end of the file"))?;
        let header: Value = serde_json::from_slice(header).map_err(|e| bad(e.to_string()))?;
        // A tagger's file is version 1 or 2 and names no kind: it is not an encoder's.
        if word(4) != 3 || header.get("kind").and_then(Value::as_str) != Some("encoder") {
            return Err(bad("not an encoder's file (version 3, kind encoder)"));
        }
        let size = |field: &str| Reader::number(&header, field);
        let sections = header.get("sections").ok_or_else(|| bad("no sections"))?;
        let reader = Reader { bytes, sections };

        let (width, lane, lanes) = (size("width")?, size("lane")?, size("lanes")?);
        let streams = match header.get("streams") {
            None | Some(Value::Null) => 1,
            Some(_) => size("streams")?,
        };
        // A stream is 64 lanes of a ciphertext's slots, with room in a lane for the
        // token's mean beside its channels; a text is whole streams, at most [`MAX_STREAMS`].
        if lane * STREAM != SLOTS || width == 0 || width >= lane {
            return Err(bad("the layout does not fill a ciphertext"));
        }
        if streams == 0 || streams > MAX_STREAMS || lanes != streams * STREAM {
            return Err(bad("a text is not a whole number of streams"));
        }
        // The text's vector is its first lane's. Another pooling is another model's, and
        // reading it this way would give another vector than the model's.
        if header.get("pooling").and_then(Value::as_str) != Some("cls") {
            return Err(bad("a pooling this client does not know"));
        }
        let token = |field: &str| size(field).map(|id| id as u32);
        let (first_token, last_token, pad_token) = (token("first_token")?, token("last_token")?, token("pad_token")?);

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
        // The file is the server's to send, so what it says of a reply narrows the widest
        // band and cannot widen it.
        let reply = ReplyLimits {
            bound: constant("reply_bound")?.min(BOUND_LIMIT),
            square: (
                constant("reply_square_low")?.max(SQUARE_LIMITS.0),
                constant("reply_square_high")?.min(SQUARE_LIMITS.1),
            ),
        };
        if reply.square.0 >= reply.square.1 {
            return Err(bad("the range the file gives for a reply is empty"));
        }

        let table = |name: &str, rows: Option<usize>| -> Result<(Vec<f32>, usize), Error> {
            let entry = reader.entry(name)?;
            let count = Reader::number(entry, "rows")?;
            let fits = rows.is_none_or(|rows| rows == count);
            if !fits || Reader::number(entry, "cols")? != width {
                return Err(bad(format!("the table {name} is not the model's size")));
            }
            if entry.get("dtype").and_then(Value::as_str) != Some("f4") {
                return Err(bad(format!("the table {name} is of a number type this client does not know")));
            }
            let cells = count.checked_mul(width).ok_or_else(|| bad("a table is too large"))?;
            Ok((words(reader.slice(entry, cells * 4)?, f32::from_le_bytes), count))
        };
        let (word_table, word_count) = table("words", None)?;
        let word_rows = match sections.get("tokens") {
            None => None,
            Some(entry) => {
                let count = Reader::number(entry, "count")?;
                if count != word_count {
                    return Err(bad("the token list and the words do not match"));
                }
                let ids = words(reader.slice(entry, count * 4)?, u32::from_le_bytes);
                Some(ids.into_iter().enumerate().map(|(row, id)| (id, row)).collect())
            }
        };
        let norm = |name: &str| -> Result<Norm, Error> {
            let (mut both, _) = table(name, Some(2))?;
            let bias = both.split_off(width);
            Ok(Norm { gain: both, bias })
        };
        // The release rule: what the file states of its error, held to what the library's
        // noise was sized for; the file's own noise and grid where they are coarser.
        let release = (|| -> Result<ReleaseRule, String> {
            let stated = header.get("release").filter(|stated| stated.is_object()).ok_or("the model's file states no measurement of its vectors' error")?;
            let number = |name: &str| stated.get(name).and_then(Value::as_f64).filter(|v| v.is_finite() && *v >= 0.0);
            let measured = (number("error_rms"), number("error_p999"), number("error_max"), stated.get("texts").and_then(Value::as_u64));
            let (Some(rms), Some(p999), Some(largest), Some(texts)) = measured else {
                return Err("the model's file states no measurement of its vectors' error".into());
            };
            if texts < RELEASE_TEXTS {
                return Err(format!("the model's file measured its vectors' error on {texts} texts, and {RELEASE_TEXTS} are asked for"));
            }
            if rms > RELEASE_ERROR.0 || p999 > RELEASE_ERROR.1 || largest > RELEASE_ERROR.2 {
                return Err("the model's file states more error in its vectors than this library's noise was sized for".into());
            }
            let mean = match sections.get("release_mean") {
                None => Vec::new(),
                Some(_) => {
                    let entry = reader.entry("release_mean").map_err(|e| e.to_string())?;
                    let fits = Reader::number(entry, "rows").is_ok_and(|rows| rows == 1) && Reader::number(entry, "cols").is_ok_and(|cols| cols == width);
                    let cells = fits.then(|| reader.slice(entry, width * 4).ok()).flatten().ok_or("the mean error vector is not the model's size")?;
                    let mean = words(cells, f32::from_le_bytes);
                    if mean.iter().any(|v| !v.is_finite() || f64::from(v.abs()) > RELEASE_MEAN_LIMIT) {
                        return Err("the model's file gives a mean error vector larger than an error is".into());
                    }
                    mean
                }
            };
            // Coarser than the library's where the file asks, never finer; and never so
            // coarse that the answer is a refusal by another name.
            let at_least = |name: &str, floor: f64| number(name).map_or(floor, |asked| asked.max(floor));
            let (noise, step) = (at_least("noise", RELEASE_NOISE), at_least("step", RELEASE_STEP));
            if noise > 0.25 || step > 0.5 {
                return Err("the model's file asks for more noise than leaves a vector".into());
            }
            Ok(ReleaseRule { noise, step, mean })
        })();
        let read = EncoderModel {
            name: header.get("encoder").and_then(Value::as_str).unwrap_or("").to_string(),
            width,
            lane,
            lanes,
            streams,
            carries: (header.get("carries").and_then(Value::as_u64).unwrap_or(0) as u32) & 1,
            reply,
            reply_place: constant("reply_place").ok().filter(|place| place.fract() == 0.0 && *place < 1024.0).map(|place| place as usize),
            release,
            first_token,
            last_token,
            pad_token,
            input_scale: constant("input_scale")?,
            carried: constant("carried")?,
            out_scale: constant("out_scale")?,
            eps: constant("eps")?,
            words: word_table,
            word_rows,
            places: table("places", Some(lanes))?.0,
            kind: table("type", Some(1))?.0,
            first_norm: norm("first_norm")?,
            last_norm: norm("last_norm")?,
            tokenizer,
        };
        read.takes_every_text()?;
        Ok(read)
    }

    /// As a tagger's file is asked ([`crate::model::ClientModel`]): that no text can be one
    /// this file has no numbers for, or numbers that cannot be sealed. What is sealed of a
    /// token is a normalised row, so its size follows from the gain and the bias.
    fn takes_every_text(&self) -> Result<(), Error> {
        let highest = self.tokenizer.get_vocab(true).into_values().max().unwrap_or(0) as usize;
        let count = self.words.len() / self.width;
        let missing = |token: u32| match &self.word_rows {
            Some(rows) => !rows.contains_key(&token),
            None => token as usize >= count,
        };
        if (self.word_rows.is_none() && highest >= count) || [self.first_token, self.last_token, self.pad_token].into_iter().any(missing) {
            return Err(bad("a token of its tokenizer has no row"));
        }
        for table in [&self.words, &self.places, &self.kind] {
            sealable(largest(table.iter().copied()))?;
        }
        let norm = |norm: &Norm| (self.width as f64).sqrt() * largest(norm.gain.iter().copied()) + largest(norm.bias.iter().copied());
        sealable(2.0 * norm(&self.first_norm) / self.input_scale + self.carried)?;
        sealable(norm(&self.last_norm))
    }

    /// The rule this model's vectors are released by ([`Vector::released`]), or the reason
    /// none is: a file that states no measurement of its error, too few texts, more error
    /// than the library's noise was sized for, or a mean error vector that is not one.
    pub fn release_rule(&self) -> Result<&ReleaseRule, Error> {
        self.release.as_ref().map_err(|why| Error::Text(format!("{why}; no vector is released")))
    }

    /// A text's token ids, without the model's first and last tokens.
    pub fn tokenize(&self, text: &str) -> Result<Vec<u32>, Error> {
        let encoding = self.tokenizer.encode(text, false).map_err(|e| Error::Text(e.to_string()))?;
        Ok(encoding.get_ids().to_vec())
    }

    /// A text cut into the windows it is sent as: one up to `lanes - 2` of its tokens, and
    /// beyond that windows of `lanes - 2` with no overlap, `most` at the most and never more
    /// than [`MAX_WINDOWS`]. What lies past the last is not read. Each window gets the
    /// model's first and last tokens around it and is a text of its own to the server. A
    /// text with no tokens is one window of those two.
    pub fn cut(&self, text: &str, most: usize) -> Result<Cut, Error> {
        let ids = self.tokenize(text)?;
        let (own, most) = (self.lanes - 2, most.clamp(1, MAX_WINDOWS));
        let mut pieces: Vec<&[u32]> = ids.chunks(own).take(most).collect();
        if pieces.is_empty() {
            pieces.push(&[]);
        }
        let windows = pieces
            .into_iter()
            .map(|piece| {
                let mut tokens = Vec::with_capacity(piece.len() + 2);
                tokens.push(self.first_token);
                tokens.extend_from_slice(piece);
                tokens.push(self.last_token);
                Window { tokens, own: piece.len() }
            })
            .collect();
        Ok(Cut { windows, cut_short: ids.len() > own * most })
    }

    /// The model's normalisation on one token's channels, in place: the mean taken
    /// off, divided by the root of the mean square plus the model's epsilon, times the
    /// gain, plus the bias.
    fn normalise(&self, x: &mut [f64], norm: &Norm) {
        let mean = x.iter().sum::<f64>() / x.len() as f64;
        x.iter_mut().for_each(|v| *v -= mean);
        let root = (x.iter().map(|v| *v * *v).sum::<f64>() / x.len() as f64 + self.eps).sqrt();
        for (i, v) in x.iter_mut().enumerate() {
            *v = *v / root * f64::from(norm.gain[i]) + f64::from(norm.bias[i]);
        }
    }

    /// What a window's ciphertexts hold, a row a stream and in order. The device computes
    /// each token's vector itself: the word's row, plus the row of its place, plus the row
    /// of type 0, through the model's first normalisation. A lane is then 512 numbers:
    /// channels 0 to 383 that vector divided by `input_scale`, channel 384 its mean over
    /// those, and `carried` added to all 512. The tokens are padded to `lanes`, all of
    /// them sent, so the server learns nothing of a text's length within a window.
    pub fn rows(&self, tokens: &[u32]) -> Result<Vec<Vec<f64>>, Error> {
        if tokens.len() < 2 || tokens.len() > self.lanes {
            return Err(Error::Text("a window is its first token, at most lanes - 2 of the text's, and its last".into()));
        }
        let width = self.width;
        let mut rows = vec![vec![self.carried; SLOTS]; self.streams];
        let mut x = vec![0.0; width];
        for place in 0..self.lanes {
            let token = tokens.get(place).copied().unwrap_or(self.pad_token);
            let row = match &self.word_rows {
                Some(rows) => *rows.get(&token).ok_or(Error::Token(token))?,
                None => token as usize,
            };
            let word = self.words.get(row * width..(row + 1) * width).ok_or(Error::Token(token))?;
            let at = &self.places[place * width..(place + 1) * width];
            for i in 0..width {
                x[i] = f64::from(word[i]) + f64::from(at[i]) + f64::from(self.kind[i]);
            }
            self.normalise(&mut x, &self.first_norm);
            x.iter_mut().for_each(|v| *v /= self.input_scale);
            let mean = x.iter().sum::<f64>() / width as f64;
            let lane = &mut rows[place / STREAM][(place % STREAM) * self.lane..][..self.lane];
            for (slot, value) in lane.iter_mut().zip(&x) {
                *slot += value;
            }
            lane[width] += mean;
        }
        Ok(rows)
    }

    /// A window's vector from its reply as the device decrypts it, a row a stream in the
    /// order the streams were sent, or `None` when the rows are not a reply: a row missing
    /// or too many, a number that is not finite or is larger than the model's bound, a
    /// lane whose mean square is outside the model's range. Which of these it was is not
    /// said. Every stream of the text is held to them, the padded lanes with the rest.
    ///
    /// Channels 0 to 383 of a lane, times `out_scale`, are what the model's last
    /// normalisation is given; the device finishes: that normalisation, the first lane of
    /// the first stream as the vector, scaled to unit length.
    pub fn vector(&self, rows: &[Vec<f64>]) -> Option<Vector> {
        if rows.len() != self.streams || rows.iter().any(|row| row.len() != SLOTS) {
            return None;
        }
        let width = self.width;
        for row in rows {
            for lane in row.chunks_exact(self.lane) {
                let mut squares = 0.0;
                for value in &lane[..width] {
                    let given = value * self.out_scale;
                    if !(given.is_finite() && given.abs() <= self.reply.bound) {
                        return None;
                    }
                    squares += given * given;
                }
                let mean = squares / width as f64;
                if !(mean > self.reply.square.0 && mean < self.reply.square.1) {
                    return None;
                }
            }
        }
        let mut first: Vec<f64> = rows[0][..width].iter().map(|v| v * self.out_scale).collect();
        self.normalise(&mut first, &self.last_norm);
        unit(first)
    }
}

#[cfg(test)]
#[path = "../tests/support/encoder.rs"]
pub(crate) mod support;

#[cfg(test)]
#[path = "encoder_tests.rs"]
mod tests;

//! What the tests of the text half share, here and in the `sdk` crate (which includes this
//! file by its path): the fixture's files, and a window's reply as the device decrypts it.

#![allow(dead_code)]

use std::path::PathBuf;

use blindapi_page::model::{ClientModel, SLOTS};
use serde_json::Value;

pub fn fixture(name: &str) -> PathBuf {
    // From this crate and from the one beside it alike.
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../text/tests/fixtures")
        .join(name)
}

/// One model's fixture: its texts with what the reference makes of them, and its client
/// model file cut down to those texts' tokens. Each is a folder of `tests/fixtures`, but
/// for the first, which is the folder itself. The
/// models are made up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Set {
    /// A model that looks back only, each tag read 6 tokens later.
    Tacet,
    /// Tacet looking both ways.
    TacetBothWays,
    /// Heron, the entity model: eight types, looking both ways.
    HeronBothWays,
}

impl Set {
    pub const ALL: [Set; 3] = [
        Set::Tacet,
        Set::TacetBothWays,
        Set::HeronBothWays,
    ];

    pub const BOTH_WAYS: [Set; 2] = [
        Set::TacetBothWays,
        Set::HeronBothWays,
    ];

    pub fn both_ways(self) -> bool {
        self != Set::Tacet
    }

    pub fn file(self, name: &str) -> PathBuf {
        fixture(match self {
            Set::Tacet => "",
            Set::TacetBothWays => "tacet-both-ways",
            Set::HeronBothWays => "heron-both-ways",
        })
        .join(name)
    }

    /// The model file as it is filed: with its model's decoding settings, where it has any
    /// (the shipping Tacet pair's do).
    pub fn filed(self) -> Vec<u8> {
        std::fs::read(self.file("client-model.bin")).unwrap()
    }

    /// The model file for reading the fixture's own spans, which the reference wrote from
    /// the scores with no decoding pass after them: the file as filed, with no `decode`.
    /// Nothing else in it changes, and a file that has no such entry is given as it is.
    /// The decoding passes are held to their own references (`tests/reference.rs`).
    pub fn model_bytes(self) -> Vec<u8> {
        let filed = self.filed();
        let length = u32::from_le_bytes(filed[8..12].try_into().unwrap()) as usize;
        let header: Value = serde_json::from_slice(&filed[12..12 + length]).unwrap();
        match header.get("decode") {
            None => filed,
            Some(_) => with_decode(&filed, &Value::Null),
        }
    }

    pub fn model(self) -> ClientModel {
        ClientModel::from_bytes(&self.model_bytes()).unwrap()
    }

    /// The model a set is of, as its `texts.json` says.
    pub fn adapter(self) -> &'static str {
        match self {
            Set::Tacet => "tacet-for-tests-only-1",
            Set::TacetBothWays => "tacet-for-tests-only-looking-both-ways",
            Set::HeronBothWays => "heron-for-tests-only-both-ways-1",
        }
    }

    pub fn texts(self) -> Value {
        serde_json::from_slice(&std::fs::read(self.file("texts.json")).unwrap()).unwrap()
    }
}

/// The client model the tests load: the one cut down to the fixture's tokens, or, with
/// `BLINDAPI_TEXT_MODEL` set, a whole one (not in git), to check that file as well.
pub fn model() -> ClientModel {
    match std::env::var_os("BLINDAPI_TEXT_MODEL") {
        Some(path) => ClientModel::load(path).unwrap(),
        None => Set::Tacet.model(),
    }
}

pub fn texts() -> Value {
    Set::Tacet.texts()
}

/// The fixture's model file saying that a ciphertext may carry two rows
/// (`carries` in its header). The header is padded with spaces, so the
/// field goes in without moving anything after it.
pub fn allowing_two(mut file: Vec<u8>) -> Vec<u8> {
    let length = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
    let header = String::from_utf8(file[12..12 + length].to_vec()).unwrap();
    let (json, field) = (header.trim_end(), "\"carries\": 1, ");
    assert!(json.starts_with('{') && header.len() - json.len() >= field.len());
    let new = format!("{{{field}{}", &json[1..]);
    file[12..12 + length].copy_from_slice(format!("{new:<length$}").as_bytes());
    file
}

/// A model file whose layout says its window is `window` tokens wide: made
/// out of a fixture's file; nothing else in it changes.
pub fn with_window(file: &[u8], window: usize) -> Vec<u8> {
    with_header(file, |header| header["layout"]["window"] = serde_json::json!(window))
}

/// A model file with something else said in its header. The fixtures' header is padded
/// with spaces, so it is written again without moving anything after it.
pub fn with_header(file: &[u8], say: impl FnOnce(&mut Value)) -> Vec<u8> {
    let mut file = file.to_vec();
    let length = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
    let header = String::from_utf8(file[12..12 + length].to_vec()).unwrap();
    let mut said: Value = serde_json::from_str(header.trim_end()).unwrap();
    say(&mut said);
    let new = said.to_string();
    assert!(new.len() <= length, "the fixture's header has no room for it");
    file[12..12 + length].copy_from_slice(format!("{new:<length$}").as_bytes());
    file
}

/// A model file with `decode` in its header as given: how
/// a model's decoding settings reach a device. The fixtures' header is padded with spaces,
/// so the entry goes in without moving anything after it.
pub fn with_decode(file: &[u8], decode: &Value) -> Vec<u8> {
    with_header(file, |header| header["decode"] = decode.clone())
}

pub fn whole(value: &Value) -> usize {
    value.as_u64().unwrap() as usize
}

/// 32-bit floats written as base64, as the fixture holds a reply.
pub fn floats(value: &Value) -> Vec<f64> {
    let digit = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let text = value.as_str().unwrap().trim_end_matches('=').as_bytes();
    let mut bytes = Vec::with_capacity(text.len() * 3 / 4);
    for group in text.chunks(4) {
        let bits = group
            .iter()
            .fold(0u32, |acc, c| acc << 6 | u32::from(digit(*c)))
            << (6 * (4 - group.len()));
        bytes.extend_from_slice(&bits.to_be_bytes()[1..group.len()]);
    }
    bytes
        .chunks_exact(4)
        .map(|b| f64::from(f32::from_le_bytes(b.try_into().unwrap())))
        .collect()
}

pub fn near(got: &[f64], want: &Value, by: f64) -> bool {
    let want = want.as_array().unwrap();
    got.len() == want.len()
        && got
            .iter()
            .zip(want)
            .all(|(a, b)| (a - b.as_f64().unwrap()).abs() <= by)
}

/// The reply to a window as the device decrypts it: the fixture's numbers at the lanes the
/// client reads, nothing elsewhere.
pub fn reply(model: &ClientModel, window: &Value, delay: usize) -> (Vec<f64>, Vec<f64>) {
    reply_as(model, window, delay, false)
}

/// The same for a window sent alone with its first normalisation (`normed`), which
/// has a reply of its own.
pub fn reply_as(model: &ClientModel, window: &Value, delay: usize, normed: bool) -> (Vec<f64>, Vec<f64>) {
    let (scores, squares) = match normed {
        true => ("scores_norm", "squares_norm"),
        false => ("scores", "squares"),
    };
    let (raw, square) = (floats(&window[scores]), floats(&window[squares]));
    let labels = model.labels.len();
    let (mut scores, mut squares) = (vec![0.0; SLOTS], vec![0.0; SLOTS]);
    for (i, value) in square.iter().enumerate() {
        let start = (delay + i) * model.width;
        scores[start..start + labels].copy_from_slice(&raw[i * labels..(i + 1) * labels]);
        squares[start] = *value;
    }
    (scores, squares)
}

/// What a reading with a stretch unchecked may say, held against the spans of the whole
/// reading (both as [`blindapi_text::Found::json`] gives them, in the units `from` and `to`
/// are in): every span that lies outside the stretch, and beside those only pieces of the
/// spans the stretch cuts, since a span that runs into an unchecked stretch is still told
/// as far as it was read. How many of the whole reading's spans were kept, or what is wrong.
pub fn outside_agrees(
    found: &Value,
    whole: &Value,
    from: usize,
    to: usize,
) -> Result<usize, String> {
    let place = |span: &Value, field: &str| span[field].as_u64().unwrap() as usize;
    let outside = |span: &&Value| place(span, "end") <= from || place(span, "start") >= to;
    let (found, whole) = (found.as_array().unwrap(), whole.as_array().unwrap());
    let kept: Vec<&Value> = whole.iter().filter(outside).collect();
    let cut: Vec<&Value> = whole.iter().filter(|span| !outside(span)).collect();
    if cut.is_empty() {
        return Err("the stretch held no personal information".into());
    }
    if let Some(inside) = found.iter().find(|span| !outside(span)) {
        return Err(format!("{inside} is said of the unchecked stretch"));
    }
    if let Some(lost) = kept.iter().find(|span| !found.contains(span)) {
        return Err(format!("{lost} lies outside the stretch and was lost"));
    }
    let piece_of_a_cut_span = |span: &Value| {
        cut.iter().any(|whole| {
            place(whole, "start") <= place(span, "start")
                && place(span, "end") <= place(whole, "end")
        })
    };
    match found
        .iter()
        .find(|span| !kept.contains(span) && !piece_of_a_cut_span(span))
    {
        Some(new) => Err(format!(
            "{new} is in neither the whole reading nor a span the stretch cuts"
        )),
        None => Ok(kept.len()),
    }
}

//! The encoder fixtures (`tests/fixtures/encoder`), for this crate's tests and, by path, the sdk's.

#![allow(dead_code)]

use std::path::Path;

use blindapi_page::encoder::{EncoderModel, STREAM};
use blindapi_page::model::SLOTS;
use serde_json::Value;

/// Where a fixture set is: `p64`, `p128` or `p256`.
pub fn folder(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../page/tests/fixtures/encoder").join(name)
}

pub fn model_bytes(name: &str) -> Vec<u8> {
    std::fs::read(folder(name).join("client-model.bin")).unwrap()
}

/// A fixture set's cut-down model file read, and its texts.
pub fn set(name: &str) -> (EncoderModel, Value) {
    set_in(&folder(name))
}

pub fn set_in(folder: &Path) -> (EncoderModel, Value) {
    let model = EncoderModel::from_bytes(&std::fs::read(folder.join("client-model.bin")).unwrap()).unwrap();
    (model, serde_json::from_slice(&std::fs::read(folder.join("texts.json")).unwrap()).unwrap())
}

/// Bytes written as base64.
pub fn bytes(text: &str) -> Vec<u8> {
    let digit = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let text = text.trim_end_matches('=').as_bytes();
    let mut bytes = Vec::with_capacity(text.len() * 3 / 4);
    for group in text.chunks(4) {
        let bits = group.iter().fold(0u32, |acc, c| acc << 6 | u32::from(digit(*c))) << (6 * (4 - group.len()));
        bytes.extend_from_slice(&bits.to_be_bytes()[1..group.len()]);
    }
    bytes
}

/// 32-bit floats written as base64, as the fixtures hold a reply and a vector.
pub fn floats(text: &str) -> Vec<f32> {
    bytes(text).chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
}

/// The same as the 64-bit numbers they stand for.
pub fn wide(text: &str) -> Vec<f64> {
    floats(text).into_iter().map(f64::from).collect()
}

/// 64-bit floats written as base64.
pub fn doubles(text: &str) -> Vec<f64> {
    bytes(text).chunks_exact(8).map(|b| f64::from_le_bytes(b.try_into().unwrap())).collect()
}

/// The reply to a window as a device decrypts it, a row a stream, from the fixture's
/// numbers: channels 0 to 383 of every lane, nothing in the spare slots.
pub fn reply_rows(model: &EncoderModel, opened: &[f32]) -> Vec<Vec<f64>> {
    let mut rows = vec![vec![0.0; SLOTS]; model.streams];
    for (place, lane) in opened.chunks_exact(model.width).enumerate() {
        let at = (place % STREAM) * model.lane;
        for (slot, value) in rows[place / STREAM][at..at + model.width].iter_mut().zip(lane) {
            *slot = f64::from(*value);
        }
    }
    rows
}

/// An encoder's model file that states a release rule (`release` in its header, and a mean
/// error vector where one is given), which no fixture's file does: the same file with the
/// header written again and every section's place moved by what the header grew.
pub fn with_release(file: &[u8], release: Value, mean: Option<&[f32]>) -> Vec<u8> {
    let length = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
    let mut header: Value = serde_json::from_slice(&file[12..12 + length]).unwrap();
    header["release"] = release;
    let mut body = file[12 + length..].to_vec();
    if let Some(mean) = mean {
        // Its place is counted from the start of the file as it is now; it moves with the rest.
        header["sections"]["release_mean"] = serde_json::json!({"offset": file.len(), "rows": 1, "cols": mean.len(), "dtype": "f4"});
        body.extend(mean.iter().flat_map(|v| v.to_le_bytes()));
    }
    // The header's length depends on the offsets and the offsets on its length: settle it.
    let mut grown = 0i64;
    loop {
        let mut moved = header.clone();
        for (_, section) in moved["sections"].as_object_mut().unwrap() {
            let at = section["offset"].as_i64().unwrap();
            section["offset"] = (at + grown).into();
        }
        let text = moved.to_string();
        if text.len() as i64 - length as i64 == grown {
            let mut out = file[..8].to_vec();
            out.extend((text.len() as u32).to_le_bytes());
            out.extend(text.as_bytes());
            out.extend(&body);
            return out;
        }
        grown = text.len() as i64 - length as i64;
    }
}

/// What a file states of its vectors' error when it was measured as the library asks.
pub fn measured() -> Value {
    serde_json::json!({"error_rms": 0.00045, "error_p999": 0.0044, "error_max": 0.0056, "texts": 1000})
}

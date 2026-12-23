//! What tests of the crates that read a client model file share (the `sdk`'s tests include
//! this file by its path).

#![allow(dead_code)]

use serde_json::{json, Value};

/// A client model file with more said in it: `carries` in its header when one is given, and more numbers in its `constants`, which are written as a
/// new section at the file's end. A name the file already has gets the new number.
pub fn with_constants(file: &[u8], carried: Option<u32>, more: &[(&str, f64)]) -> Vec<u8> {
    amended(file, more, |header| {
        if let Some(carried) = carried {
            header["carries"] = json!(carried);
        }
    })
}

/// The same with anything said in the header: `say` is given the header to write in.
pub fn amended(file: &[u8], more: &[(&str, f64)], say: impl FnOnce(&mut Value)) -> Vec<u8> {
    let length = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
    let mut header: Value = serde_json::from_slice(&file[12..12 + length]).unwrap();
    // The header grows, so everything after it moves; offsets count from the file's start.
    let (grown, moved) = (length + 512, 512u64);
    let old = header["sections"]["constants"].clone();
    let mut names: Vec<String> = serde_json::from_value(old["names"].clone()).unwrap();
    let at = old["offset"].as_u64().unwrap() as usize;
    let mut values: Vec<f64> = file[at..at + 8 * names.len()].chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().unwrap())).collect();
    for (name, value) in more {
        match names.iter().position(|have| have == name) {
            Some(i) => values[i] = *value,
            None => {
                names.push(name.to_string());
                values.push(*value);
            }
        }
    }
    for (_, section) in header["sections"].as_object_mut().unwrap() {
        section["offset"] = json!(section["offset"].as_u64().unwrap() + moved);
    }
    header["sections"]["constants"] = json!({"offset": file.len() as u64 + moved, "names": names});
    say(&mut header);
    let text = format!("{:<grown$}", header.to_string());
    assert_eq!(text.len(), grown);
    let mut out = file[..8].to_vec();
    out.extend((grown as u32).to_le_bytes());
    out.extend(text.as_bytes());
    out.extend(&file[12 + length..]);
    out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
    out
}

/// A cut-down client model file with one more token in it, `like` for its embedding: for a
/// token the fixture's own pages never use.
pub fn with_token(file: &[u8], token: u32, like: u32) -> Vec<u8> {
    let length = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
    let header: Value = serde_json::from_slice(&file[12..12 + length]).unwrap();
    let (table, list) = (&header["sections"]["embedding"], &header["sections"]["tokens"]);
    let number = |entry: &Value, name: &str| entry[name].as_u64().unwrap() as usize;
    let (rows, row) = (number(table, "rows"), 2 * number(table, "cols"));
    assert_eq!(table["dtype"], "bf16");
    let at = number(list, "offset");
    let mut tokens: Vec<u32> = file[at..at + 4 * rows].chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
    let row_of = |index: usize| file[number(table, "offset") + index * row..][..row].to_vec();
    let mut embeddings: Vec<Vec<u8>> = (0..rows).map(row_of).collect();
    let copied = embeddings[tokens.iter().position(|&have| have == like).unwrap()].clone();
    let place = tokens.partition_point(|&have| have < token);
    tokens.insert(place, token);
    embeddings.insert(place, copied);
    let mut out = amended(file, &[], |header| {
        // Where `amended` leaves the end of the file: the header's growth and its constants.
        let names = header["sections"]["constants"]["names"].as_array().unwrap().len();
        let end = file.len() + 512 + 8 * names;
        header["sections"]["embedding"]["offset"] = json!(end);
        header["sections"]["embedding"]["rows"] = json!(rows + 1);
        header["sections"]["tokens"] = json!({"offset": end + (rows + 1) * row, "count": rows + 1});
    });
    out.extend(embeddings.into_iter().flatten());
    out.extend(tokens.iter().flat_map(|token| token.to_le_bytes()));
    out
}

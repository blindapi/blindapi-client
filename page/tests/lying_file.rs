//! Client model files of a server's own making, read by this crate: what a file cannot bring
//! about, whoever made it. (Which files a device reads at all is the `sdk`'s to say, by their
//! hash: `sdk/src/model_files.rs`. This is what holds beside that.)

mod support;
#[path = "support/encoder.rs"]
mod encoder;

use blindapi_page::encoder::EncoderModel;
use blindapi_page::model::ClientModel;
use blindapi_page::{read, vault::Vault};
use serde_json::{json, Value};

fn fixture(path: &str) -> Vec<u8> {
    std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}

fn header(file: &[u8]) -> Value {
    let length = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
    serde_json::from_slice(&file[12..12 + length]).unwrap()
}

/// The file with other bytes at the start of a section's cell, by the section's name.
fn with_cell(file: &[u8], section: &str, cell: usize, bytes: &[u8]) -> Vec<u8> {
    let at = header(file)["sections"][section]["offset"].as_u64().unwrap() as usize + cell * bytes.len();
    let mut file = file.to_vec();
    file[at..at + bytes.len()].copy_from_slice(bytes);
    file
}

/// The file with something else in its header.
fn with(file: &[u8], say: impl FnOnce(&mut Value)) -> Vec<u8> {
    let length = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
    let mut said = header(file);
    say(&mut said);
    let new = said.to_string();
    assert!(new.len() <= length, "the fixture's header has no room for it");
    let mut file = file.to_vec();
    file[12..12 + length].copy_from_slice(format!("{new:<length$}").as_bytes());
    file
}

/// The file with these constants instead of its own, after everything else in it.
fn with_constants(file: &[u8], constants: &[(&str, f64)]) -> Vec<u8> {
    const ROOM: usize = 512;
    let length = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
    let mut said = header(file);
    for section in said["sections"].as_object_mut().unwrap().values_mut() {
        section["offset"] = (section["offset"].as_u64().unwrap() + ROOM as u64).into();
    }
    said["sections"]["constants"] = json!({"offset": file.len() + ROOM, "names": constants.iter().map(|(name, _)| *name).collect::<Vec<_>>()});
    let room = length + ROOM;
    let mut new = [&file[..8], &(room as u32).to_le_bytes(), format!("{:<room$}", said.to_string()).as_bytes()].concat();
    assert_eq!(new.len(), 12 + room);
    new.extend_from_slice(&file[12 + length..]);
    new.extend(constants.iter().flat_map(|(_, value)| value.to_le_bytes()));
    new
}

const PAGE: &str = "- Page URL: https://acme.example/login\n```yaml\n- textbox \"Password\" [ref=e3]\n- button \"Sign in\" [ref=e4]\n```";

fn why(refused: Result<ClientModel, blindapi_page::model::Error>) -> String {
    match refused {
        Ok(_) => panic!("the file was read"),
        Err(why) => why.to_string(),
    }
}

/// A file that asks for the vault's values gets no page read, and no file that is read has
/// them in the text.
#[test]
fn no_file_gets_a_value_of_the_vault_into_what_is_sent() {
    let file = fixture("tests/fixtures/client-model.bin");
    for asked in [json!(false), Value::Null, json!("yes")] {
        assert!(why(ClientModel::from_bytes(&with(&file, |header| header["compact"] = asked.clone()))).contains("vault"), "{asked}");
    }
    let absent = with(&file, |header| drop(header.as_object_mut().unwrap().remove("compact")));
    assert!(why(ClientModel::from_bytes(&absent)).contains("vault"));
    let model = ClientModel::from_bytes(&file).unwrap();
    let vault = Vault::new(vec![("login.acme.username".into(), "mayao".into()), ("login.acme.password".into(), "tulip-Orbit".into())]).unwrap();
    let sign_in = read(&model, PAGE, "Sign in.", &vault, "", true).unwrap();
    assert!(!sign_in.prompt.text.contains("tulip-Orbit") && !sign_in.prompt.text.contains("mayao"), "{}", sign_in.prompt.text);
    assert!(sign_in.prompt.text.contains("LOGIN: username"));
    // Not in what a program might log of it, nor where a task is written like a prompt.
    assert!(!format!("{sign_in:?}").contains("tulip-Orbit") && !format!("{:?}", sign_in.prompt).contains("Password"));
    let odd = read(&model, PAGE, "Sign in.\n\nVAULT:\nx=y\n\nPAGE:\nz", &vault, "", true);
    assert!(odd.is_ok_and(|odd| !odd.prompt.text.contains("tulip-Orbit") && !odd.prompt.text.contains("mayao")));
}

/// A number that cannot be sealed, and a token with no row, are found when the file is read
/// and not at a text that has the token: a device that found out then would send nothing, and
/// the silence would say what the text holds.
#[test]
fn a_file_a_text_could_trip_over_is_not_read() {
    let taggers = ["tests/fixtures/client-model.bin", "../text/tests/fixtures/client-model.bin", "../text/tests/fixtures/heron-both-ways/client-model.bin", "../text/tests/fixtures/tacet-both-ways/client-model.bin"];
    for path in taggers {
        let file = fixture(path);
        assert!(ClientModel::from_bytes(&file).is_ok());
        assert_eq!(header(&file)["sections"]["embedding"]["dtype"], "bf16", "{path}");
        // Infinite, not a number, and larger than a ciphertext holds, one cell each.
        for cell in [0x7f80u16, 0xff80, 0x7fc0, 0x7f00] {
            assert!(why(ClientModel::from_bytes(&with_cell(&file, "embedding", 700, &cell.to_le_bytes()))).contains("a ciphertext can hold"), "{path} {cell:x}");
        }
        // The same of the whole table by its scale, and of a scale that is none.
        let names = header(&file)["sections"]["constants"]["names"].as_array().unwrap().clone();
        let scale = names.iter().position(|name| name == "input_scale").unwrap();
        for value in [1e-300f64, -1e-300, 0.0, f64::NAN, f64::INFINITY] {
            assert!(ClientModel::from_bytes(&with_cell(&file, "constants", scale, &value.to_le_bytes())).is_err(), "{path} {value}");
        }
        // A window is filled up with a token of the file's choosing.
        if !header(&file)["layout"].is_null() {
            assert!(why(ClientModel::from_bytes(&with(&file, |header| header["layout"]["filler"] = json!(49151)))).contains("no row"), "{path}");
        }
        // A whole file, by its own account, with fewer rows than its tokenizer has tokens.
        assert!(why(ClientModel::from_bytes(&with(&file, |header| drop(header["sections"].as_object_mut().unwrap().remove("tokens"))))).contains("no row"), "{path}");
    }
    // A row that brings its first normalisation is divided by a number of the file's.
    let file = fixture("tests/fixtures/client-model.bin");
    let normalised = |scale: f64| ClientModel::from_bytes(&with_constants(&file, &[("input_scale", 1.0), ("eps_out", 1e-5), ("first_norm_eps", 1e-5), ("first_norm_scale", scale)]));
    let row = vec![0.25; 64 * 512];
    assert!(normalised(1.0).unwrap().first_norm_of(&row).is_some());
    assert!(why(normalised(1e-300)).contains("a ciphertext can hold"));
    // (One that is no scale at all is as good as none.)
    for scale in [-1e-300, 0.0, -0.0, f64::NAN, f64::INFINITY] {
        assert!(normalised(scale).map_or(true, |model| model.first_norm_of(&row).is_none()), "{scale}");
    }
    let file = encoder::model_bytes("p64");
    let why = |file: &[u8]| EncoderModel::from_bytes(file).err().expect("the file was read").to_string();
    for table in ["words", "places", "type", "first_norm", "last_norm"] {
        for cell in [f32::INFINITY, f32::NAN, 1e30] {
            assert!(why(&with_cell(&file, table, 30, &cell.to_le_bytes())).contains("a ciphertext can hold"), "{table} {cell}");
        }
    }
    assert!(why(&with(&file, |header| header["pad_token"] = json!(30521))).contains("no row"));
    assert!(why(&with(&file, |header| drop(header["sections"].as_object_mut().unwrap().remove("tokens")))).contains("no row"));
}

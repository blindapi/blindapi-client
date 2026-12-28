//! What the tests share: the page half's fixtures, a made-up chain at the model's ring
//! size, and a service that lives in memory.

#![allow(dead_code)]

pub mod bench;
pub mod encoder;
pub mod faulty;
pub mod fake;
/// What the page half's tests and these share: a model file with more said in it.
#[path = "../../../page/tests/support/mod.rs"]
pub mod model_support;
pub mod screen;
pub mod shared;
pub mod texts;

use std::collections::HashMap;
use std::path::PathBuf;

use blindapi::page::vault::Vault;
use blindapi::AtTheirWord;
use serde_json::Value;

/// The page half's fixtures: pages with what the reference makes of them.
pub fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../page/tests/fixtures")
        .join(name)
}

pub fn pages() -> Vec<Value> {
    let all: Value =
        serde_json::from_slice(&std::fs::read(fixture("pages.json")).unwrap()).unwrap();
    all["pages"].as_array().unwrap().clone()
}

/// The pages of one generated form, in the order the oracle walked them.
pub fn form<'a>(pages: &'a [Value], name: &str) -> Vec<&'a Value> {
    let found: Vec<&Value> = pages
        .iter()
        .filter(|p| p["id"].as_str().unwrap().rsplit_once('-').unwrap().0 == name)
        .collect();
    assert!(!found.is_empty(), "no pages of {name}");
    found
}

pub fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field]
        .as_str()
        .unwrap_or_else(|| panic!("no {field}"))
}

pub fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

pub fn numbers(value: &Value) -> Vec<f64> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}

/// A fixture page's vault, with its saved login tied to the host the page came from.
pub fn vault(page: &Value) -> Vault {
    let pairs = page["vault"].as_array().unwrap().iter();
    let vault = Vault::new(
        pairs
            .map(|p| (p[0].as_str().unwrap().into(), p[1].as_str().unwrap().into()))
            .collect(),
    )
    .unwrap();
    let url = blindapi::page::snapshot::parse(text(page, "snapshot")).url;
    let host = blindapi::page::rules::scheme_and_host(&url).unwrap().1;
    vault.with_site(text(page, "site"), &[host.as_str()])
}

/// What the probe recorded of a fixture page's controls. (The pages were recorded before the probe said whether a control is a plain one,
/// which all of theirs are: they are the browser's own buttons and boxes.)
pub fn looked(page: &Value) -> AtTheirWord {
    let facts: HashMap<String, String> = page["facts"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, result)| (id.clone(), result.as_str().unwrap().replacen("\"visible\":", "\"plain\": true, \"visible\":", 1)))
        .collect();
    AtTheirWord(facts)
}

/// Where a control is, as an honest page's look says it: for the driver's word in a test.
pub fn there(look: &str) -> Option<Vec<String>> {
    let mut facts = blindapi::page::facts::Facts::none();
    facts.read("e1", look);
    Some(vec![facts.of("e1")?.origin.clone()])
}

/// A made-up chain at the ring the model's rows need, as small as a page allows: 27-bit
/// primes, a fresh ciphertext on three of them at scale 2^40. `more` is the lines that ask
/// for keys beyond the multiplication key.
///
/// A device reads only the chains the library carries, so the chain is let in by name here,
/// as a build for tests allows (`chain::allow_made_up`); [`chain_nobody_let_in`] is the same
/// text without that.
pub fn chain(q: usize, p: usize, digit: usize, more: &str) -> String {
    let text = chain_nobody_let_in(q, p, digit, more);
    blindapi::crypto::chain::allow_made_up(&text);
    text
}

/// A made-up chain as [`chain`] makes them, which no device has been told to take.
pub fn chain_nobody_let_in(q: usize, p: usize, digit: usize, more: &str) -> String {
    let text = blindapi::crypto::chain::made_up(65536, q, p, digit);
    let text = text.replace("full\n", "").replace("model 0\n", "");
    let more = if more.is_empty() {
        "full\nmodel 0\n"
    } else {
        more
    };
    format!("{text}{more}fresh 3 1099511627776\nslots 32768\n")
}

/// The name a device keeps the secret key of Scribe's class under for the parameters of
/// this `params.txt`: most tests here are of forms.
pub fn secret_name(params: &str) -> String {
    secret_name_in(blindapi::Class::Actions, params)
}

/// The same for a class of model.
pub fn secret_name_in(class: blindapi::Class, params: &str) -> String {
    let chain = blindapi::crypto::Chain::parse(params).unwrap();
    blindapi::store::secret_name(class, chain.secret_id())
}

/// Where a device keeps what it has counted under the secret key of Scribe's class that is
/// in `store` for the parameters of this `params.txt` (`sdk/src/tally.rs`).
pub fn count_name(store: &(impl blindapi::Store + ?Sized), params: &str) -> String {
    count_name_in(store, blindapi::Class::Actions, params)
}

/// The same for a class of model.
pub fn count_name_in(store: &(impl blindapi::Store + ?Sized), class: blindapi::Class, params: &str) -> String {
    let chain = blindapi::crypto::Chain::parse(params).unwrap();
    let secret = blindapi::Store::get(store, &secret_name_in(class, params)).unwrap().expect("a key to have a count");
    blindapi::store::count_name(class, chain.secret_id(), &blindapi::tally::key_id(&secret))
}

/// Where versions from before each key had a count of its own kept the one there was, and
/// this one leaves a mark for them.
pub fn earlier_count_name(params: &str) -> String {
    let chain = blindapi::crypto::Chain::parse(params).unwrap();
    blindapi::store::tally_name(blindapi::Class::Actions, chain.secret_id())
}

/// The root of the rest of the keys that a device's note of it has, while that is on its way.
pub fn rest_root(store: &impl blindapi::Store) -> Option<Vec<u8>> {
    let noted = store.get(&kept(blindapi::store::REST)).unwrap()?;
    let noted: serde_json::Value = serde_json::from_slice(&noted).ok()?;
    Some(noted["root"].as_array()?.iter().map(|byte| byte.as_u64().unwrap() as u8).collect())
}

/// The name a device keeps one of the things of Scribe's class under: the note and the root
/// of its bundle's upload, and of the rest's.
pub fn kept(name: &str) -> String {
    blindapi::store::of_class(blindapi::Class::Actions, name)
}

/// The same for a `params.txt` in a file.
pub fn secret_name_of(params: &std::path::Path) -> String {
    secret_name(&std::fs::read_to_string(params).unwrap())
}

/// The name of a class's secret key for a `params.txt` in a file.
pub fn secret_name_of_in(class: blindapi::Class, params: &std::path::Path) -> String {
    secret_name_in(class, &std::fs::read_to_string(params).unwrap())
}

/// The secret keys a device's folder holds, by their files' names.
pub fn secrets_in(home: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(home)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("secret-"))
        .collect();
    names.sort();
    names
}

/// A client model file saying what a ciphertext may carry: `carries` in its header, and for a row's first normalisation the two numbers
/// it is made with.
pub fn allowing(file: &[u8], carried: u32, eps: f64, scale: f64) -> Vec<u8> {
    let said = [("first_norm_eps", eps), ("first_norm_scale", scale)];
    model_support::with_constants(file, Some(carried), &said)
}

/// The reply rows the reference gave for a fixture page: its scores and
/// squares at the slots the client reads, zero elsewhere.
pub fn reference_reply(model: &blindapi::page::model::ClientModel, page: &Value) -> Vec<Vec<f64>> {
    use blindapi::page::model::SLOTS;
    let expect = &page["expect"];
    let positions = numbers(&expect["positions"]);
    let mut rows = vec![vec![0.0; SLOTS]; 2 * expect["rows"].as_array().unwrap().len()];
    for (position, at) in positions.iter().zip(expect["reply"].as_array().unwrap()) {
        let place = *position as usize - 1;
        let (chunk, start) = (place / model.lanes, (place % model.lanes) * model.width);
        let scores = numbers(&at["scores"]);
        rows[2 * chunk][start..start + scores.len()].copy_from_slice(&scores);
        rows[2 * chunk + 1][start] = at["square"].as_f64().unwrap();
    }
    rows
}


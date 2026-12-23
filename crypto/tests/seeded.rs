//! The second rule for a key's uniform half (`seeded.rs`), held to recorded values:
//! `fixtures/seeded-library.json` has three primes, two digits and the seed 1 to 8, with the
//! values and their coefficients. `seeded::expand` is held to the first and this crate's
//! transform to the second.

use blindapi_crypto::arith::Prime;
use blindapi_crypto::seeded;
use serde_json::Value;
use sha2::{Digest, Sha256};

fn digest(values: &[u32]) -> String {
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn the_values_and_the_transform_are_the_librarys() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/seeded-library.json");
    let fixture: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let n = fixture["n"].as_u64().unwrap() as usize;
    let seed: Vec<u32> = fixture["seed"].as_array().unwrap().iter().map(|w| w.as_u64().unwrap() as u32).collect();
    let seed: [u32; 8] = seed.try_into().unwrap();
    let (mut rows, mut transformed) = (0, 0);
    for row in fixture["rows"].as_array().unwrap() {
        let (p, digit) = (row["prime"].as_u64().unwrap(), row["digit"].as_u64().unwrap() as u32);
        let values = seeded::expand(&seed, digit, p as u32, n);
        let first: Vec<u64> = row["first"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
        assert_eq!(values[..first.len()].iter().map(|v| u64::from(*v)).collect::<Vec<_>>(), first, "{p} {digit}");
        assert_eq!(digest(&values), row["eval"].as_str().unwrap(), "{p} {digit}: the values");
        rows += 1;
        // The transform, for the primes this crate takes (below 2^31): the smallest root,
        // and the recorded coefficients, place for place.
        if p < 1 << 31 {
            let prime = Prime::new(p, n).unwrap();
            assert_eq!(u64::from(prime.root), row["root"].as_u64().unwrap(), "{p}: the root");
            let mut coefficients = values.clone();
            prime.intt(&mut coefficients);
            assert_eq!(digest(&coefficients), row["coefficients"].as_str().unwrap(), "{p} {digit}: the coefficients");
            prime.ntt(&mut coefficients);
            assert_eq!(coefficients, values);
            transformed += 1;
        }
    }
    assert!(rows == 6 && transformed == 4, "{rows} rows, {transformed} transformed");
}

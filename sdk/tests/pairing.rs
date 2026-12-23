//! Rows two to a ciphertext and a row alone with its first normalisation, as a model file
//! that allows them makes the library seal a page, on
//! real ciphertexts. The test stands where an answerer would: it opens what was sealed with
//! the device's secret, and seals a reply of the same shape.
//!
//! The rows are made up.

mod support;

use std::sync::Arc;

use blindapi::crypto::ct::carries;
use blindapi::crypto::{Chain, Ciphertext, Sealer, Secret};
use blindapi::page::model::SLOTS;
use blindapi::Keys;
use support::{chain, fixture};

const EPS: f64 = 1e-6;
const SCALE: f64 = 4.0;

/// The page fixture's model file saying what a release's answerer lets a ciphertext carry.
fn allowing(carried: u32) -> Vec<u8> {
    allowing_with(carried, EPS, SCALE)
}

/// The same with the two numbers given.
fn allowing_with(carried: u32, eps: f64, scale: f64) -> Vec<u8> {
    let file = std::fs::read(fixture("client-model.bin")).unwrap();
    support::allowing(&file, carried, eps, scale)
}

fn row(salt: usize) -> Vec<f64> {
    (0..SLOTS).map(|i| (((i + 31 * salt) * 7919 % 2003) as f64 - 1001.0) / 700.0).collect()
}

fn off(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max)
}

fn ciphertexts(mut body: &[u8]) -> Vec<Ciphertext> {
    let mut out = Vec::new();
    while let Some(ct) = Ciphertext::read(&mut body).unwrap() {
        out.push(ct);
    }
    out
}

#[test]
fn a_page_goes_two_rows_to_a_ciphertext_and_a_row_alone_with_its_normalisation() {
    let params = chain(4, 1, 2, "");
    let chain = Arc::new(Chain::parse(&params).unwrap());
    let secret = Secret::fresh(chain.n);
    let answerer = Sealer::new(chain.clone(), &secret).unwrap();
    let rows = [row(1), row(2), row(3)];
    let keys = Keys::new(blindapi::Class::Actions, &params, &allowing(3), &secret).unwrap();
    assert_eq!(keys.model.carries, 3);

    // Three rows are two ciphertexts: a pair, and the odd one with its normalisation.
    let sealed = keys.seal_rows(rows.to_vec()).unwrap();
    let sent = ciphertexts(&sealed.body);
    assert_eq!(sealed.ciphertexts, 2);
    assert_eq!((sent[0].carries, sent[1].carries), (carries::TWO, carries::NORMED));
    let (first, second) = answerer.open_both(&sent[0]).unwrap();
    assert!(off(&first, &rows[0]) < 1e-6 && off(&second, &rows[1]) < 1e-6);
    // The odd row and its normalisation come halved; the normalisation is the row with each
    // token divided by its root mean square and the scale.
    let (half, normed) = answerer.open_both(&sent[1]).unwrap();
    let doubled: Vec<f64> = half.iter().map(|v| 2.0 * v).collect();
    assert!(off(&doubled, &rows[2]) < 1e-6);
    for (token, got) in rows[2].chunks(keys.model.width).zip(normed.chunks(keys.model.width)) {
        let mean = token.iter().map(|v| v * v).sum::<f64>() / token.len() as f64;
        let want: Vec<f64> = token.iter().map(|v| v / ((mean + EPS).sqrt() * SCALE) / 2.0).collect();
        assert!(off(&want, got) < 1e-6);
    }

    // The reply has the request's shape: for each ciphertext sent its scores and then its
    // squares, two rows in each where two came and one where one did.
    let scores = [row(11), row(12), row(13)];
    let squares = [row(21), row(22), row(23)];
    let mut reply = Vec::new();
    for both in [&scores, &squares] {
        answerer.seal_both(&both[0], &both[1], carries::TWO).unwrap().write(&mut reply).unwrap();
    }
    for both in [&scores, &squares] {
        answerer.seal(&both[2]).unwrap().write(&mut reply).unwrap();
    }
    let (got_scores, got_squares) = keys.open_rows(blindapi::Class::Actions, 2, &reply).unwrap();
    assert_eq!((got_scores.len(), got_squares.len()), (3, 3));
    for at in 0..3 {
        assert!(off(&got_scores[at], &scores[at]) < 1e-6 && off(&got_squares[at], &squares[at]) < 1e-6);
    }

    // A file that allows two and not the normalisation leaves the odd row as it always was,
    // and one that says nothing seals a row a ciphertext, version 1.
    let two = Keys::new(blindapi::Class::Actions, &params, &allowing(1), &secret).unwrap();
    let words: Vec<u32> = ciphertexts(&two.seal_rows(rows.to_vec()).unwrap().body).iter().map(|ct| ct.carries).collect();
    assert_eq!(words, [carries::TWO, 0]);
    let plain = Keys::new(blindapi::Class::Actions, &params, &std::fs::read(fixture("client-model.bin")).unwrap(), &secret).unwrap();
    let words: Vec<u32> = ciphertexts(&plain.seal_rows(rows.to_vec()).unwrap().body).iter().map(|ct| ct.carries).collect();
    assert_eq!(words, [0, 0, 0]);
    // A reply that says it carries two is not one this device takes when its file allowed none.
    assert!(plain.open_rows(blindapi::Class::Actions, 2, &reply).is_none());
}

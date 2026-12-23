//! What a device takes for a reply: a reply is opened on the
//! chain's terms and judged by the model's own range, not by what the reply says of itself.
//! No service here: a fixture page is read and sealed, and the "server" is this test, with
//! and without the device's key.

mod support;

use std::sync::Arc;

use blindapi::crypto::encode::Encoder;
use blindapi::crypto::{Chain, Ciphertext, Sealer, Secret, Seeds};
use blindapi::page::model::ClientModel;
use blindapi::task::{Next, Seen};
use blindapi::{Keys, Task};
use serde_json::Value;
use support::{chain, fixture, pages, reference_reply, strings, text, vault};

fn model_bytes() -> Vec<u8> {
    std::fs::read(fixture("client-model.bin")).unwrap()
}

/// A fixture page read for the model with `keys`, and how many ciphertexts it was sent as.
fn seen(keys: &Keys, page: &Value) -> (Seen, usize) {
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    let Next::Send(seen) = task.read(&keys.model, text(page, "snapshot")).unwrap() else {
        panic!("the page goes to the model");
    };
    let sent = keys.seal(&seen).unwrap().ciphertexts;
    (seen, sent)
}

fn body(ciphertexts: &[Ciphertext]) -> Vec<u8> {
    let mut out = Vec::new();
    for ct in ciphertexts {
        ct.write(&mut out).unwrap();
    }
    out
}

/// A reply in the shape the chain implies is read; the same numbers in any other shape are
/// not, and neither is a reply written with no key at all, which every key would open to
/// the labels its writer chose.
#[test]
fn a_reply_is_read_only_in_the_shape_the_chain_implies() {
    let params = chain(4, 1, 2, "");
    let secret = Secret::fresh(65536);
    let keys = Keys::new(blindapi::Class::Actions, &params, &model_bytes(), &secret).unwrap();
    let all = pages();
    let page = support::form(&all, "signin-5")[0];
    let (read, sent) = seen(&keys, page);
    let rows = reference_reply(&keys.model, page);
    let labels = strings(&page["expect"]["labels"]);

    let chain = Arc::new(Chain::parse(&params).unwrap());
    let server = Sealer::new(chain.clone(), &secret).unwrap();
    let fresh = 2f64.powi(40);
    let sealed = |primes: usize, scale: f64| -> Vec<Ciphertext> {
        rows.iter().map(|row| server.seal_at(row, primes, scale, &Seeds::System, 0).unwrap()).collect()
    };
    // What an honest answerer sends on this chain: three primes, the fresh scale, degree 1.
    let honest = keys.open(&read, sent, &body(&sealed(3, fresh))).expect("an honest reply");
    assert_eq!(honest.labels, labels);

    // The same numbers on more primes than open them, and on fewer.
    for primes in [2, 4] {
        assert!(keys.open(&read, sent, &body(&sealed(primes, fresh))).is_none(), "{primes} primes");
    }
    // A header that states another scale: every number read twice as large.
    let mut doubled = sealed(3, fresh);
    doubled.iter_mut().for_each(|ct| ct.scale = fresh / 2.0);
    assert!(keys.open(&read, sent, &body(&doubled)).is_none());
    // A product that still owes its rescale.
    let mut owing = sealed(3, fresh);
    owing[0].degree = 2;
    assert!(keys.open(&read, sent, &body(&owing)).is_none());

    // A forgery: the reply the reference gave, written by someone who holds no
    // key. Nothing in the second polynomial, the numbers themselves in the first. Read on
    // its own terms it is an answer under this key and under any other, with the labels
    // its writer chose; on the chain's terms it is not a reply.
    let encoder = Encoder::new(chain.slots);
    let forged: Vec<Ciphertext> = rows
        .iter()
        .map(|row| {
            let message = encoder.encode_both(row, &[], fresh).unwrap();
            let c0 = chain.primes[..3].iter().map(|prime| message.iter().map(|&m| prime.signed(m as i64)).collect()).collect();
            let c1 = vec![vec![0u32; chain.n]; 3];
            Ciphertext { n: chain.n, slots: chain.slots, degree: 1, scale: fresh, parts: vec![c0, c1], carries: 0 }
        })
        .collect();
    for other in [&secret, &Secret::fresh(65536)] {
        let reader = Sealer::new(chain.clone(), other).unwrap();
        let opened: Vec<Vec<f64>> = forged.iter().map(|ct| reader.open(ct).unwrap()).collect();
        let (scores, squares): (Vec<_>, Vec<_>) = (opened.iter().step_by(2).cloned().collect(), opened.iter().skip(1).step_by(2).cloned().collect());
        let taken = read.reading.answer(&keys.model, read.vault(), &scores, &squares).expect("an answer, read on its own terms");
        assert_eq!(taken.labels, labels, "the forger's labels, under a key the forger never saw");
    }
    assert!(keys.open(&read, sent, &body(&forged)).is_none());
}

/// On the chains the library carries a reply's scores and sums of squares state two places in
/// the chain's list of scales. A model file that says
/// which places holds a reply to them; one that says nothing holds it to the chain's list.
#[test]
fn a_reply_states_the_scales_of_the_places_its_model_names() {
    let params = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../crypto/tests/fixtures/chains/params-shake-8-8.txt")).unwrap();
    let secret = Secret::fresh(65536);
    let said = [("reply_scores_place", 22.0), ("reply_squares_place", 23.0)];
    let placed = support::model_support::with_constants(&model_bytes(), None, &said);
    assert_eq!(ClientModel::from_bytes(&placed).unwrap().reply.places, Some((22, 23)));
    let all = pages();
    let page = support::form(&all, "signin-5")[0];
    let labels = strings(&page["expect"]["labels"]);

    let chain = Arc::new(Chain::pinned(&params).unwrap());
    let server = Sealer::new(chain.clone(), &secret).unwrap();
    // The reply as the answerer sends it: four primes each, the scores at the scale of place
    // 22 and the sums of squares at that of place 23; and the same with the two scales the
    // other way round, each row still encoded at the scale its header states.
    let reply = |keys: &Keys, places: [usize; 2]| -> Vec<u8> {
        let rows = reference_reply(&keys.model, page);
        let sealed: Vec<Ciphertext> = rows.iter().enumerate().map(|(i, row)| server.seal_at(row, 4, chain.scales[places[i % 2]], &Seeds::System, 0).unwrap()).collect();
        body(&sealed)
    };
    let with_places = Keys::new(blindapi::Class::Actions, &params, &placed, &secret).unwrap();
    let (read, sent) = seen(&with_places, page);
    assert_eq!(with_places.open(&read, sent, &reply(&with_places, [22, 23])).expect("the answerer's reply").labels, labels);
    assert!(with_places.open(&read, sent, &reply(&with_places, [23, 22])).is_none(), "scores from the squares' place");
    assert!(with_places.open(&read, sent, &reply(&with_places, [17, 17])).is_none(), "a fresh ciphertext's scale");

    // A model file that names no place: any of the chain's own scales, and no other.
    let without = Keys::new(blindapi::Class::Actions, &params, &model_bytes(), &secret).unwrap();
    let (read, sent) = seen(&without, page);
    assert_eq!(without.open(&read, sent, &reply(&without, [22, 23])).expect("the answerer's reply").labels, labels);
    let rows = reference_reply(&without.model, page);
    let mut off: Vec<Ciphertext> = rows.iter().map(|row| server.seal_at(row, 4, chain.scales[22], &Seeds::System, 0).unwrap()).collect();
    off.iter_mut().for_each(|ct| ct.scale = 2f64.powi(54));
    assert!(without.open(&read, sent, &body(&off)).is_none(), "a scale that is no place's");
}

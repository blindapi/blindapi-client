//! A service in memory with an answerer for tests of pages: it opens what arrives with the
//! device's own secret key, which no real answerer ever has, holds the rows against the
//! reference's and seals the scripted reply.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use blindapi::crypto::{Chain, Ciphertext, Sealer, Secret};
use blindapi::page::model::ClientModel;
use blindapi::store::Memory;
use blindapi::{Device, Store};
use serde_json::Value;

use super::fake::{self, Fake};
use super::{chain, fixture, numbers, reference_reply};

pub fn model_bytes() -> Vec<u8> {
    std::fs::read(fixture("client-model.bin")).unwrap()
}

/// What the test's answerer holds a page against and answers with.
#[derive(Default)]
pub struct Script {
    /// The reference's rows for the page, sampled as the fixture has them.
    pub rows: Option<Value>,
    /// The reply's rows: scores and sums of squares, a pair a ciphertext.
    pub reply: Vec<Vec<f64>>,
    /// Seal this ciphertext of the reply under a key the device does not have.
    pub garble: Option<usize>,
    pub pages: usize,
}

/// The test's answerer. It opens what arrived with the device's own secret key, which no
/// real answerer ever has, to hold the rows against the reference's; then it seals the
/// scripted reply.
#[allow(clippy::type_complexity)]
pub fn answerer(
    params: &str,
    secret: &[u8],
    script: Rc<RefCell<Script>>,
) -> Box<dyn FnMut(&[u8]) -> Vec<u8>> {
    let chain = Arc::new(Chain::parse(params).unwrap());
    let sealer = Sealer::new(chain.clone(), &Secret::from_bytes(secret, chain.n).unwrap()).unwrap();
    let other = Sealer::new(chain.clone(), &Secret::fresh(chain.n)).unwrap();
    Box::new(move |sent: &[u8]| {
        let mut script = script.borrow_mut();
        script.pages += 1;
        let mut input = sent;
        let mut arrived = Vec::new();
        while let Some(ct) = Ciphertext::read(&mut input).unwrap() {
            assert_eq!(
                (ct.primes(), ct.scale, ct.degree),
                (3, 2f64.powi(40), 1),
                "not a fresh ciphertext"
            );
            arrived.push(sealer.open(&ct).unwrap());
        }
        if let Some(rows) = script.rows.take() {
            let rows = rows.as_array().unwrap();
            assert_eq!(arrived.len(), rows.len(), "ciphertexts");
            for (row, want) in arrived.iter().zip(rows) {
                for (i, value) in numbers(&want["sample"]).iter().enumerate() {
                    let got = row[i * 1021];
                    assert!(
                        (got - value).abs() < 1e-6,
                        "slot {} holds {got}, the reference has {value}",
                        i * 1021
                    );
                }
            }
        }
        let mut out = Vec::new();
        for (index, row) in script.reply.iter().enumerate() {
            // A garbled reply: one of its ciphertexts opens to noise on the device.
            let ct = if script.garble == Some(index) {
                other.seal(row)
            } else {
                sealer.seal(row)
            };
            ct.unwrap().write(&mut out).unwrap();
        }
        out
    })
}

pub struct Bench {
    pub params: String,
    pub fake: Fake,
    pub script: Rc<RefCell<Script>>,
    pub model: ClientModel,
}

impl Bench {
    pub fn new() -> Bench {
        Bench::on(chain(4, 1, 2, ""))
    }

    /// A service whose release is on this `params.txt`.
    pub fn on(params: String) -> Bench {
        Bench {
            fake: Fake::new("scribe-1", &params, model_bytes()),
            params,
            script: Rc::default(),
            model: ClientModel::from_bytes(&model_bytes()).unwrap(),
        }
    }

    /// The same, with a release that takes its keys in two uploads: `first` is the file
    /// whose keys go first.
    pub fn in_two_parts(params: String, first: &str) -> Bench {
        let bench = Bench::on(params);
        Bench {
            fake: bench.fake.with_first(first),
            ..bench
        }
    }

    /// The test's answerer is given the device's secret key, as [`Bench::device`] does.
    pub fn give_answerer(&self, secret: &[u8]) {
        *self.fake.answerer.borrow_mut() = answerer(&self.params, secret, self.script.clone());
    }

    /// A device signed in and set up, with the test's answerer holding its secret.
    pub fn device<'a>(&'a self, store: &'a mut Memory) -> Device<&'a Fake, &'a mut Memory> {
        let mut device = Device::new(fake::BASE, &self.fake, store).unwrap();
        device.sign(blindapi::Token::new(fake::TOKEN));
        device.set_up(|_| {}).unwrap();
        let secret = device
            .store()
            .get(&super::secret_name(&self.params))
            .unwrap()
            .unwrap();
        *self.fake.answerer.borrow_mut() = answerer(&self.params, &secret, self.script.clone());
        device
    }

    pub fn expect(&self, page: &Value) {
        let mut script = self.script.borrow_mut();
        script.rows = Some(page["expect"]["rows"].clone());
        script.reply = reference_reply(&self.model, page);
    }
}

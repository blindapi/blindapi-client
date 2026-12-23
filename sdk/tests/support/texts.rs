//! A service in memory with an answerer for tests of a model that reads text: it opens each
//! window with the device's own key (which no real answerer has), finds it among the
//! reference's windows by its row of numbers, and seals the reference's reply. A test says
//! which it is to spoil.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use blindapi::crypto::ct::carries;
use blindapi::crypto::{Chain, Ciphertext, Sealer, Secret};
use blindapi::page::model::ClientModel;
use blindapi::store::Memory;
use blindapi::{Device, Store};
use serde_json::Value;

use super::chain;
use super::fake::{self, Fake};
#[path = "../../../text/tests/support/mod.rs"]
pub mod text_support;
use text_support::{allowing_two, fixture, reply_as, Set};

#[derive(Default)]
pub struct Script {
    /// The fixture's windows a page may be: their rows' samples and their replies.
    pub windows: Vec<Value>,
    /// Seal the reply to this page (counted from 0) under a key the device does not have.
    pub wrong_key: Option<usize>,
    /// Answer this page's second window, where it has two, with numbers that are not scores,
    /// and its first as it should be.
    pub garbled_second: Option<usize>,
    pub pages: usize,
    /// Ciphertexts that came as a window alone with its first normalisation.
    pub normed: usize,
}

/// The test's answerer: a window in, the reference's reply to that window out.
#[allow(clippy::type_complexity)]
pub fn answerer(
    params: &str,
    secret: &[u8],
    model: ClientModel,
    script: Rc<RefCell<Script>>,
) -> Box<dyn FnMut(&[u8]) -> Vec<u8>> {
    let chain = Arc::new(Chain::parse(params).unwrap());
    let sealer = Sealer::new(chain.clone(), &Secret::from_bytes(secret, chain.n).unwrap()).unwrap();
    let other = Sealer::new(chain.clone(), &Secret::fresh(chain.n)).unwrap();
    let delay = model.text.unwrap().delay;
    Box::new(move |sent: &[u8]| {
        let mut script = script.borrow_mut();
        let mut input = sent;
        let ct = Ciphertext::read(&mut input).unwrap().expect("a ciphertext");
        assert!(input.is_empty(), "a window is a page of one ciphertext");
        assert_eq!(
            (ct.primes(), ct.scale, ct.degree),
            (3, 2f64.powi(40), 1),
            "not a fresh ciphertext"
        );
        // One window in the real halves of the slots, or two: the second in the imaginary
        // halves, said by the ciphertext's word, each a page of its own.
        let (first, second) = sealer.open_both(&ct).unwrap();
        let two = ct.carries == carries::TWO | carries::APART;
        let normed = ct.carries == carries::NORMED;
        assert!(two || normed || ct.carries == 0, "a word the model file did not allow");
        // A window alone with its first normalisation: both halved, the normalisation in
        // the imaginary halves (the arithmetic itself is held to the answerer's reference in
        // `pairing.rs`).
        let first = if normed {
            script.normed += 1;
            let row: Vec<f64> = first.iter().map(|v| 2.0 * v).collect();
            let norm = model.first_norm_of(&row).expect("the file has the numbers for it");
            let off = |(got, want): (&f64, &f64)| (got - want / 2.0).abs();
            assert!(second.iter().zip(&norm).map(off).fold(0.0, f64::max) < 1e-6);
            row
        } else {
            first
        };
        // Which of the reference's windows a row is: the one whose row it holds. A window
        // that came alone with its first normalisation has a reply of its own.
        let answer = |row: &[f64]| {
            let holds = |window: &&Value| {
                let sample = window["row"]["sample"].as_array().unwrap();
                sample
                    .iter()
                    .enumerate()
                    .all(|(i, v)| (row[i * 1021] - v.as_f64().unwrap()).abs() < 2e-6)
            };
            let window = script
                .windows
                .iter()
                .find(holds)
                .expect("a window of the reference's");
            reply_as(&model, window, delay, normed)
        };
        let (scores, squares) = answer(&first);
        let mut others = two.then(|| answer(&second));
        if script.garbled_second == Some(script.pages) {
            // What an answerer that went wrong for one stream would send: no sizes in particular.
            let noise: Vec<f64> = (0..first.len()).map(|i| ((i * 7919 % 1009) as f64 - 504.0) * 1e4).collect();
            others = Some((noise.clone(), noise));
        }
        let with = if script.wrong_key == Some(script.pages) {
            &other
        } else {
            &sealer
        };
        script.pages += 1;
        let mut out = Vec::new();
        // The reply carries two where the request did: the second window's rows in the
        // imaginary halves of the two ciphertexts that answer it.
        match others {
            None => {
                for row in [scores, squares] {
                    with.seal(&row).unwrap().write(&mut out).unwrap();
                }
            }
            Some((more_scores, more_squares)) => {
                for (row, more) in [(scores, more_scores), (squares, more_squares)] {
                    with.seal_both(&row, &more, carries::TWO)
                        .unwrap()
                        .write(&mut out)
                        .unwrap();
                }
            }
        }
        out
    })
}

pub struct Bench {
    /// The model, as a device names it: without its number.
    pub name: &'static str,
    pub params: String,
    pub model: Vec<u8>,
    pub fake: Fake,
    pub script: Rc<RefCell<Script>>,
    pub texts: Vec<Value>,
}

impl Bench {
    pub fn new() -> Bench {
        Bench::with(std::fs::read(fixture("client-model.bin")).unwrap())
    }

    /// With `model` as the release's client model file.
    pub fn with(model: Vec<u8>) -> Bench {
        Bench::of(Set::Tacet, model)
    }

    /// One of the text half's fixtures, a ciphertext carrying two windows or one.
    pub fn set(set: Set, paired: bool) -> Bench {
        let model = set.model_bytes();
        Bench::of(set, if paired { allowing_two(model) } else { model })
    }

    /// The fixture `set` with `model` as the release's client model file.
    pub fn of(set: Set, model: Vec<u8>) -> Bench {
        let release = if set == Set::HeronBothWays { "heron-1" } else { "tacet-1" };
        let params = chain(4, 1, 2, "");
        let texts = set.texts()["texts"].as_array().unwrap().clone();
        let script = Script {
            windows: texts
                .iter()
                .flat_map(|t| t["windows"].as_array().unwrap().clone())
                .collect(),
            ..Script::default()
        };
        Bench {
            fake: Fake::new(release, &params, model.clone()),
            name: release.strip_suffix("-1").unwrap(),
            model,
            params,
            script: Rc::new(RefCell::new(script)),
            texts,
        }
    }

    /// A device signed in, on what `store` holds.
    pub fn signed_in<'a, S: Store>(&'a self, store: S) -> Device<&'a Fake, S> {
        let mut device = Device::new(fake::BASE, &self.fake, store).unwrap().for_model(self.name);
        device.sign(blindapi::Token::new(fake::TOKEN));
        device
    }

    /// The same, set up for the text model, with the test's answerer holding its secret.
    pub fn device<'a>(&'a self, store: &'a mut Memory) -> Device<&'a Fake, &'a mut Memory> {
        let mut device = self.signed_in(store);
        device.set_up(|_| {}).unwrap();
        self.give_answerer(device.store());
        device
    }

    /// The test's answerer with the secret `store` has now.
    pub fn give_answerer(&self, store: &impl Store) {
        let secret = store.get(&super::secret_name_in(blindapi::Class::Spans, &self.params)).unwrap().unwrap();
        let model = ClientModel::from_bytes(&self.model).unwrap();
        *self.fake.answerer.borrow_mut() = answerer(&self.params, &secret, model, self.script.clone());
    }

    /// The fixture's text of the most windows.
    pub fn longest(&self) -> &Value {
        self.texts
            .iter()
            .max_by_key(|t| t["windows"].as_array().unwrap().len())
            .unwrap()
    }
}

/// The requests of one window.
pub const ONE_WINDOW: [&str; 5] = [
    "POST /api/blindapi/sessions/*/pages/",
    "PUT /blobs/PUT/page/*/in",
    "POST /api/blindapi/pages/*/submit/",
    "GET /api/blindapi/pages/*/",
    "GET /blobs/GET/page/*/out",
];

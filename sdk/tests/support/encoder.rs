//! A service in memory with an answerer for tests of an encoder: it opens what arrives with
//! the device's own secret key, which no real answerer ever has, finds each text among the
//! fixture's by the rows the reference has for it, and seals the reference's reply. A test
//! says how it is to misbehave.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use blindapi::crypto::ct::carries;
use blindapi::crypto::{Chain, Ciphertext, Sealer, Secret};
use blindapi::page::encoder::EncoderModel;
use blindapi::store::Memory;
use blindapi::{Class, Device, Label, Store};
use serde_json::Value;

use super::fake::{self, Fake};
#[path = "../../../page/tests/support/encoder.rs"]
pub mod fixtures;
use super::{chain, numbers, secret_name_in};
use fixtures::{floats, reply_rows};

/// How the test's answerer answers a text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spoil {
    /// Sealed under a key the device does not have.
    OtherKey,
    /// The reference's reply with every number times this.
    Times(f64),
    /// The reference's reply with one number, in a padded lane of the text's last stream,
    /// far out of any model's range.
    OneHuge,
    /// A reply of nothing.
    Nothing,
}

/// How the test's answerer gets the shape of a reply wrong.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Two ciphertexts for each one sent, as a tagger's reply is.
    TwoEach,
    /// The last ciphertext left off.
    OneFewer,
    /// Every ciphertext said to carry two rows.
    SaidToCarryTwo,
    /// Every ciphertext said to hold pages apart, as a request's does.
    SaidApart,
}

#[derive(Default)]
pub struct Script {
    /// The texts, counted from the first the answerer ever saw, to spoil and how.
    pub spoil: Vec<(usize, Spoil)>,
    /// The shape every reply from now on gets wrong.
    pub shape: Option<Shape>,
    /// What arrived: for each request its ciphertexts' words and the texts they held, by
    /// their place in the fixture.
    pub requests: Vec<(Vec<u32>, Vec<usize>)>,
    pub texts: usize,
}

/// Every window of a fixture set: what its first stream's row samples to, each stream's
/// sample, and the reply.
struct Windows(Vec<(Vec<Vec<f64>>, Vec<f32>)>);

impl Windows {
    fn of(fixture: &Value) -> Windows {
        let mut all = Vec::new();
        for text in fixture["texts"].as_array().unwrap() {
            for window in text["windows"].as_array().unwrap() {
                let rows = window["rows"].as_array().unwrap();
                let samples = rows.iter().map(|row| numbers(&row["sample"])).collect();
                all.push((samples, floats(window["reply"].as_str().unwrap())));
            }
        }
        Windows(all)
    }

    /// Which window these rows are, by every stream's sample.
    fn find(&self, rows: &[Vec<f64>], sample: usize) -> usize {
        let near = |got: &Vec<f64>, want: &Vec<f64>| {
            got.iter().step_by(sample).zip(want).all(|(a, b)| (a - b).abs() < 1e-6)
        };
        let found = self.0.iter().position(|(samples, _)| {
            samples.len() == rows.len() && rows.iter().zip(samples).all(|(got, want)| near(got, want))
        });
        found.expect("rows that are no text of the reference's")
    }
}

#[allow(clippy::type_complexity)]
fn answerer(params: &str, secret: &[u8], set: &str, script: Rc<RefCell<Script>>) -> Box<dyn FnMut(&[u8]) -> Vec<u8>> {
    let chain = Arc::new(Chain::parse(params).unwrap());
    let sealer = Sealer::new(chain.clone(), &Secret::from_bytes(secret, chain.n).unwrap()).unwrap();
    let other = Sealer::new(chain.clone(), &Secret::fresh(chain.n)).unwrap();
    let (model, fixture) = fixtures::set(set);
    let windows = Windows::of(&fixture);
    let sample = fixture["sample"].as_u64().unwrap() as usize;
    Box::new(move |sent: &[u8]| {
        let mut script = script.borrow_mut();
        let (mut input, mut rows, mut words) = (sent, Vec::new(), Vec::new());
        while let Some(ct) = Ciphertext::read(&mut input).unwrap() {
            assert_eq!((ct.primes(), ct.scale, ct.degree), (3, 2f64.powi(40), 1), "not a fresh ciphertext");
            // Every ciphertext of an encoder's request says its rows are pages apart, and
            // none carries a first normalisation.
            assert_eq!(ct.carries & !carries::TWO, carries::APART, "an encoder's word");
            words.push(ct.carries);
            let (real, imaginary) = sealer.open_both(&ct).unwrap();
            rows.push(real);
            if ct.carries & carries::TWO != 0 {
                rows.push(imaginary);
            }
        }
        // Whole texts, each found among the reference's by its rows.
        assert_eq!(rows.len() % model.streams, 0, "a request that is not whole texts");
        let found: Vec<usize> = rows.chunks(model.streams).map(|text| windows.find(text, sample)).collect();
        let mut reply = Vec::new();
        let mut with = Vec::new();
        for (at, window) in found.iter().enumerate() {
            let spoil = script.spoil.iter().find(|(text, _)| *text == script.texts + at).map(|(_, how)| *how);
            let mut text = reply_rows(&model, &windows.0[*window].1);
            match spoil {
                Some(Spoil::Times(by)) => text.iter_mut().flatten().for_each(|v| *v *= by),
                Some(Spoil::OneHuge) => text[model.streams - 1][63 * model.lane + 7] = 1.0e4,
                Some(Spoil::Nothing) => text.iter_mut().flatten().for_each(|v| *v = 0.0),
                Some(Spoil::OtherKey) | None => {}
            }
            with.extend((0..model.streams).map(|_| spoil == Some(Spoil::OtherKey)));
            reply.extend(text);
        }
        script.texts += found.len();
        script.requests.push((words.clone(), found));
        // One ciphertext for each one in, carrying two rows where the request's did.
        let (mut out, mut at) = (Vec::new(), 0);
        for (index, word) in words.iter().enumerate() {
            let two = word & carries::TWO != 0;
            if script.shape == Some(Shape::OneFewer) && index + 1 == words.len() {
                break;
            }
            // Two rows of one ciphertext are sealed under one key: the other key if either
            // row's text is to come back under it.
            let sealer = if with[at] || (two && with[at + 1]) { &other } else { &sealer };
            let said = match script.shape {
                Some(Shape::SaidToCarryTwo) => carries::TWO,
                Some(Shape::SaidApart) => word & carries::TWO | carries::APART,
                _ => word & carries::TWO,
            };
            let nothing = vec![0.0; reply[at].len()];
            let ct = match (two, said & carries::TWO != 0) {
                (true, _) => sealer.seal_both(&reply[at], &reply[at + 1], said),
                (false, true) => sealer.seal_both(&reply[at], &nothing, said),
                (false, false) => sealer.seal_both(&reply[at], &[], said),
            };
            let ct = ct.unwrap();
            for _ in 0..1 + usize::from(script.shape == Some(Shape::TwoEach)) {
                ct.write(&mut out).unwrap();
            }
            at += if two { 2 } else { 1 };
        }
        out
    })
}

/// A service with one encoder in service as `cascade-1`, and the fixture set it answers
/// from.
pub struct Bench {
    pub params: String,
    pub fake: Fake,
    pub script: Rc<RefCell<Script>>,
    pub set: &'static str,
    pub model: EncoderModel,
    pub fixture: Value,
    /// The class of the model in service: `vectors` for Cascade, `embeddings` for Amber.
    pub class: Class,
}

impl Bench {
    pub fn new(set: &'static str) -> Bench {
        Bench::with(set, fixtures::model_bytes(set))
    }

    /// The same with another file in service as the model's.
    pub fn with(set: &'static str, file: Vec<u8>) -> Bench {
        let params = chain(4, 1, 2, "");
        let (model, fixture) = fixtures::set(set);
        Bench { fake: Fake::new("cascade-1", &params, file), params, script: Rc::default(), set, model, fixture, class: Class::Vectors }
    }

    /// A service with the same encoder in service as `amber-1`, the model whose vectors
    /// leave the device, with `file` as its client model file (one that states a release
    /// rule, or does not).
    pub fn amber(set: &'static str, file: Vec<u8>) -> Bench {
        let bench = Bench::with(set, Vec::new());
        Bench { fake: Fake::new("amber-1", &bench.params, file), class: Class::Embeddings, ..bench }
    }

    /// The name the device keeps its secret key for encoders under.
    pub fn key(&self) -> String {
        secret_name_in(self.class, &self.params)
    }

    pub fn count_name(&self, store: &impl Store) -> String {
        super::count_name_in(store, self.class, &self.params)
    }

    /// The test's answerer is given the secret key the store holds, as no real answerer is.
    pub fn give_answerer(&self, store: &impl Store) {
        let secret = store.get(&self.key()).unwrap().unwrap();
        *self.fake.answerer.borrow_mut() = answerer(&self.params, &secret, self.set, self.script.clone());
    }

    pub fn signed_in<'a>(&'a self, store: &'a mut Memory) -> Device<&'a Fake, &'a mut Memory> {
        let mut device = Device::new(fake::BASE, &self.fake, store).unwrap();
        device.sign(blindapi::Token::new(fake::TOKEN));
        device
    }

    /// A device signed in and set up, with the test's answerer holding its secret.
    pub fn device<'a>(&'a self, store: &'a mut Memory) -> Device<&'a Fake, &'a mut Memory> {
        let mut device = self.signed_in(store);
        device.set_up(|_| {}).unwrap();
        self.give_answerer(device.store());
        device
    }

    /// The fixture's labels as a caller gives them.
    pub fn labels(&self) -> Vec<Label> {
        let labels = self.fixture["labels"].as_array().unwrap();
        labels
            .iter()
            .map(|label| Label {
                label: label["label"].as_str().unwrap().to_string(),
                description: label["description"].as_str().unwrap().to_string(),
                examples: super::strings(&label["examples"]),
            })
            .collect()
    }

    /// The fixture's texts that are neither a description nor an example of a label: the
    /// text, the labels the reference sorts it into in order, and whether it is cut short.
    pub fn to_sort(&self) -> Vec<(String, Vec<String>, bool, usize)> {
        let taught: Vec<String> = self.labels().into_iter().flat_map(|l| [vec![l.description], l.examples].concat()).collect();
        let texts = self.fixture["texts"].as_array().unwrap();
        texts
            .iter()
            .filter(|text| !taught.iter().any(|known| text["text"] == known.as_str()))
            .map(|text| {
                let windows = text["windows"].as_array().unwrap().len();
                (text["text"].as_str().unwrap().to_string(), super::strings(&text["nearest"]), text["cut_short"].as_bool().unwrap(), windows)
            })
            .collect()
    }
}

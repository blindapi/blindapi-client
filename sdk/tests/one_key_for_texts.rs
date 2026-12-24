//! One key for the models that read a text and let out places in it or a label: Tacet, Heron
//! and Cascade, each with its fast one. One upload serves them all, their requests and their failures count under one
//! key, and nothing else about them is shared. And a device that has the key Cascade had of its
//! own before puts it away (`former.rs`).

mod support;

use std::sync::Arc;

use blindapi::crypto::{Chain, Sealer, Secret};
use blindapi::vectors::EncoderKeys;
use blindapi::rotation::{renew_from, Renewal};
use blindapi::transport::{Method, Request, Response, Transport};
use blindapi::{Class, Device, Error, Retired, Store, Tally, Work};
use support::encoder::{self, fixtures, Spoil};
use support::fake::Fake;
use support::shared::{program, Shared};
use support::texts::{self, text_support::{reply_as, Set}};
use support::{count_name_in, secret_name_in};

const EACH: [&str; 6] = ["tacet", "tacet-fast", "heron", "heron-fast", "cascade", "cascade-fast"];

/// A service with the six in service, one account and one device's store. The fast ones are
/// the accurate one's file under another name, which is all this needs of them.
struct Service {
    fake: Fake,
    store: Shared,
    texts: texts::Bench,
    labels: encoder::Bench,
}

impl Service {
    fn new() -> Service {
        let (texts, labels) = (texts::Bench::new(), encoder::Bench::new("p64"));
        assert_eq!(texts.params, labels.params);
        let (tagger, sorter) = (texts.model.clone(), fixtures::model_bytes("p64"));
        let mut fake = Fake::new("tacet-1", &texts.params, tagger.clone());
        for model in &EACH[1..] {
            let file = if Work::of(model) == Some(Work::Label) { &sorter } else { &tagger };
            fake = fake.also(&format!("{model}-1"), file.clone());
        }
        Service { fake, store: Shared::default(), texts, labels }
    }

    fn key(&self) -> Option<Vec<u8>> {
        self.store.get(&secret_name_in(Class::Spans, &self.texts.params)).unwrap()
    }

    fn count(&self) -> Tally {
        let name = count_name_in(&self.store, Class::Spans, &self.texts.params);
        Tally::read(self.store.get(&name).unwrap().as_deref())
    }

    /// The test's answerer for the model named, with the key of `spans`, as one machine would
    /// have it for all six.
    fn answerer_for(&self, model: &str) {
        let answerer = match Work::of(model) {
            Some(Work::Label) => {
                self.labels.give_answerer(&self.store);
                self.labels.fake.answerer.replace(Box::new(|_| panic!("taken")))
            }
            _ => {
                self.texts.give_answerer(&self.store);
                self.texts.fake.answerer.replace(Box::new(|_| panic!("taken")))
            }
        };
        *self.fake.answerer.borrow_mut() = answerer;
    }

    /// One request to the model named, answered right: Tacet's and Heron's finds are the
    /// reference's, and Cascade's label is, once it is taught. What it cost in requests.
    fn asks(&self, model: &str) -> u64 {
        self.answerer_for(model);
        let before = self.count().pages;
        let mut device = program(&self.fake, &self.store, Some(model));
        let session = device.session(|_| {}).unwrap();
        match Work::of(model) {
            Some(Work::Label) => {
                if device.labels("support").unwrap().is_none() {
                    assert!(device.teach(&session, "support", &self.labels.labels(), |_| {}).unwrap().kept);
                }
                let (text, order, ..) = &self.labels.to_sort()[0];
                assert_eq!(device.classify(&session, "support", text, 1).unwrap().unwrap().label, order[0]);
            }
            _ => {
                let text = self.texts.texts.iter().find(|text| text["windows"].as_array().unwrap().len() == 1).unwrap();
                let text = support::text(text, "text");
                assert_eq!(device.text(&session, text, |_| {}).unwrap().unchecked, []);
            }
        }
        device.end(&session).unwrap();
        self.count().pages - before
    }

    fn secrets(&self) -> Vec<String> {
        self.store.names().into_iter().filter(|name| name.starts_with("secret-")).collect()
    }

    /// The device as the library before 0.1.0a5 left it once Cascade was set up and taught: a
    /// key, a count, notes and a bundle of the class `vectors`. The bundle's id.
    fn as_it_was(&self) -> String {
        program(&self.fake, &self.store, Some("cascade")).set_up(|_| {}).unwrap();
        self.asks("cascade");
        self.now_of_vectors();
        let bundles = self.fake.bundles();
        assert!(matches!(&bundles[..], [(class, _)] if class == "vectors"), "{bundles:?}");
        bundles[0].1.clone()
    }

    fn now_of_vectors(&self) {
        let mut store = self.store.clone();
        for name in self.store.names().into_iter().filter(|name| name.contains("spans")) {
            let bytes = store.get(&name).unwrap().unwrap();
            store.remove(&name).unwrap();
            store.put(&name.replacen("spans", "vectors", 1), &bytes).unwrap();
        }
        self.fake.was_for_vectors("spans");
        assert!(self.key().is_none() && self.secrets().len() == 1);
    }

    fn old_key(&self) -> Vec<u8> {
        self.store.get(&secret_name_in(Class::Spans, &self.texts.params).replacen("spans", "vectors", 1)).unwrap().expect("the old key")
    }

    /// Tacet was set up on this device too, by that library: with nothing said or done about
    /// Cascade's key.
    fn tacet_was_set_up(&self) {
        let own = Shared::default();
        program(&self.fake, &own, Some("tacet")).set_up(|_| {}).unwrap();
        let mut store = self.store.clone();
        own.names().into_iter().for_each(|name| store.put(&name, &own.get(&name).unwrap().unwrap()).unwrap());
    }

    /// Nothing is left of the class `vectors` but the count of the key that is over.
    fn is_put_away(&self, key: &[u8]) {
        let left: Vec<String> = self.store.names().into_iter().filter(|name| name.contains("vectors")).collect();
        assert_eq!(left.len(), 2, "{left:?}");
        for name in left {
            assert!(name.starts_with("count-vectors-"), "{name}");
            let count = Tally::read(self.store.get(&name).unwrap().as_deref());
            assert!(count.retired.is_some(), "{name}: {count:?}");
        }
        assert!(!self.fake.bundles().iter().any(|(class, _)| class == "vectors"), "{:?}", self.fake.bundles());
        // And the key of `spans` is another than the one that was.
        assert!(self.key().is_none_or(|now| now != key));
    }
}

#[test]
fn one_upload_serves_every_model_that_reads_a_text() {
    let service = Service::new();
    for model in EACH {
        program(&service.fake, &service.store, Some(model)).set_up(|_| {}).unwrap();
    }
    let log = service.fake.log();
    let bundles = log.iter().filter(|call| *call == "POST /api/blindapi/bundles/").count();
    assert_eq!((bundles, service.fake.bundles().len(), service.secrets().len()), (1, 1, 1), "{log:?}");
    let key = service.key().unwrap();
    // Each does its own work with it, and every request counts under the one key.
    let sent: Vec<u64> = EACH.iter().map(|model| service.asks(model)).collect();
    assert!(sent.iter().all(|sent| *sent > 0));
    let count = service.count();
    assert_eq!((count.pages, count.failed, count.retired), (sent.iter().sum(), 0, None));
    assert_eq!(service.key().unwrap(), key);
    assert_eq!(service.fake.log().iter().filter(|call| *call == "POST /api/blindapi/bundles/").count(), 1);
    // Amber's vectors leave the device: a key of its own, as before.
    assert_ne!(Class::of("amber"), Class::of("cascade"));
}

/// Three failures are the key's, whichever models they came from.
#[test]
fn failures_of_different_models_count_together() {
    let service = Service::new();
    for model in ["tacet", "cascade"] {
        program(&service.fake, &service.store, Some(model)).set_up(|_| {}).unwrap();
    }
    service.asks("cascade");
    service.answerer_for("tacet");
    let mut tacet = program(&service.fake, &service.store, Some("tacet"));
    let session = tacet.session(|_| {}).unwrap();
    let texts: Vec<&str> = service.texts.texts.iter().filter(|text| text["windows"].as_array().unwrap().len() == 1).map(|text| support::text(text, "text")).collect();
    for text in &texts[..2] {
        let next = service.texts.script.borrow().pages;
        service.texts.script.borrow_mut().wrong_key = Some(next);
        assert!(!tacet.text(&session, text, |_| {}).unwrap().unchecked.is_empty());
    }
    tacet.end(&session).unwrap();
    assert_eq!((service.count().failed, service.count().retired), (2, None));
    service.answerer_for("cascade");
    let mut cascade = program(&service.fake, &service.store, Some("cascade"));
    let session = cascade.session(|_| {}).unwrap();
    let next = service.labels.script.borrow().texts;
    service.labels.script.borrow_mut().spoil = vec![(next, Spoil::OtherKey)];
    let (text, ..) = &service.labels.to_sort()[1];
    assert_eq!(cascade.classify(&session, "support", text, 1).unwrap(), None);
    assert_eq!((service.count().failed, service.count().retired), (3, Some(Retired::FailedReplies)));
}

/// Sharing a key is not doing each other's work. No text goes, and no session is needed to
/// find out.
#[test]
fn a_model_is_asked_for_its_own_work_only() {
    let service = Service::new();
    for model in ["tacet", "cascade"] {
        program(&service.fake, &service.store, Some(model)).set_up(|_| {}).unwrap();
    }
    let labels = service.labels.labels();
    let retire = |retired| {
        let name = count_name_in(&service.store, Class::Spans, &service.texts.params);
        service.store.clone().put(&name, &Tally { retired, ..Tally::default() }.to_bytes()).unwrap();
    };
    // With the key in use, and with one that is over, when the files alone say what a model is.
    for retired in [None, Some(Retired::PageBudget)] {
        retire(retired);
        let mark = service.fake.log().len();
        let mut tacet = program(&service.fake, &service.store, Some("tacet"));
        assert!(matches!(tacet.check_teach("support", &labels), Err(Error::Unusable(why)) if why.contains("no text a label")));
        assert!(tacet.check_text("Call Dana.").is_ok() && tacet.check_embed("Call Dana.").is_err());
        let mut cascade = program(&service.fake, &service.store, Some("cascade"));
        assert!(matches!(cascade.check_text("Call Dana."), Err(Error::Unusable(why)) if why.contains("label")));
        assert!(cascade.check_teach("support", &labels).is_ok());
        assert!(matches!(cascade.check_embed("Call Dana."), Err(Error::Unusable(why)) if why.contains("`embeddings`")));
        assert_eq!(service.fake.since(mark), Vec::<String>::new());
    }
    // Files of a model of the same class and of other work are not gone by, however whole.
    retire(None);
    let mut store = service.store.clone();
    for name in service.store.names().into_iter().filter(|name| name.starts_with("tacet-")) {
        let bytes = store.get(&name).unwrap().unwrap();
        store.put(&name.replacen("tacet", "cascade", 1), &bytes).unwrap();
    }
    assert!(matches!(program(&service.fake, &service.store, Some("cascade")).load(), Err(Error::NotSetUp(_))));
}

/// A server that hands Tacet's reply back as the reply to Cascade's request. It opens, since
/// the key is the same, and is no reply of Cascade's: the numbers are not in the range the
/// model's file gives. Every row the references have, with nothing in the header to tell it by.
///
/// (That stops a reply that is handed on. It does not stop a server that computes on one
/// first, which no check here can.)
#[test]
fn a_reply_of_a_tagger_is_no_reply_of_an_encoder() {
    let params = support::chain(4, 1, 2, "");
    blindapi::crypto::chain::allow_made_up(&params);
    let chain = Arc::new(Chain::parse(&params).unwrap());
    let secret = Secret::fresh(chain.n);
    let sealer = Sealer::new(chain, &secret).unwrap();
    let keys = EncoderKeys::new(Class::Spans, &params, &fixtures::model_bytes("p64"), &secret).unwrap();
    for set in Set::ALL {
        let mut rows = 0;
        let model = set.model();
        let delay = model.text.unwrap().delay;
        for (at, window) in set.texts()["texts"].as_array().unwrap().iter().flat_map(|text| text["windows"].as_array().unwrap()).enumerate() {
            let (scores, squares) = reply_as(&model, window, delay, false);
            for row in [&scores, &squares] {
                rows += 1;
                assert!(keys.model.vector(std::slice::from_ref(row)).is_none(), "{set:?} {at}");
            }
            if at > 0 {
                continue;
            }
            // Sealed, as it would come: the two ciphertexts as they are, and either alone.
            let sealed = |rows: &[&Vec<f64>]| {
                let mut reply = Vec::new();
                rows.iter().for_each(|row| sealer.seal(row).unwrap().write(&mut reply).unwrap());
                reply
            };
            for reply in [sealed(&[&scores, &squares]), sealed(&[&scores]), sealed(&[&squares])] {
                assert!(keys.open(1, &reply)[0].is_none(), "{set:?}");
            }
        }
        // (Both rows of every window the set has, however many there are.)
        let windows: usize = set.texts()["texts"].as_array().unwrap().iter().map(|text| text["windows"].as_array().unwrap().len()).sum();
        assert!(rows == 2 * windows && rows > 20, "{set:?}: {rows}");
    }
}

/// A device that has the key of `spans` too: Cascade goes on at once with that one, what it was
/// taught stays, nothing is uploaded, and the old key and its bundle are gone.
#[test]
fn the_key_cascade_had_is_put_away_where_there_is_another() {
    let service = Service::new();
    service.as_it_was();
    let was = service.old_key();
    service.tacet_was_set_up();
    let key = service.key().unwrap();
    let mark = service.fake.log().len();
    // The first request to any of the class does it, whichever model it is for; here Cascade's.
    assert_eq!(service.asks("cascade"), 1, "taught already");
    service.is_put_away(&was);
    assert_eq!(service.key().unwrap(), key);
    let calls = service.fake.since(mark);
    assert!(!calls.iter().any(|call| call.contains("PUT") && call.contains("part") || call == "POST /api/blindapi/bundles/"), "{calls:?}");
    assert_eq!(calls.iter().filter(|call| call.starts_with("DELETE")).count(), 1, "{calls:?}");
    // And it is done once.
    let mark = service.fake.log().len();
    service.asks("cascade");
    service.asks("tacet");
    assert!(!service.fake.since(mark).iter().any(|call| call.starts_with("DELETE")));
}

/// A device that has only the old key: the set-up makes one of `spans` and sends its keys,
/// once, and nothing of the old one goes into it.
#[test]
fn a_device_with_the_old_key_alone_makes_a_new_one() {
    let service = Service::new();
    let old = service.as_it_was();
    let was = service.old_key();
    let mut cascade = program(&service.fake, &service.store, Some("cascade"));
    assert!(matches!(cascade.load(), Err(Error::NotSetUp(_))));
    // (Nothing is thrown away by looking: the old key goes when there is one in its place.)
    assert_eq!(service.old_key(), was);
    let mark = service.fake.log().len();
    cascade.set_up(|_| {}).unwrap();
    assert_eq!(service.fake.since(mark).iter().filter(|call| *call == "POST /api/blindapi/bundles/").count(), 1);
    service.is_put_away(&was);
    assert_ne!(service.fake.bundles()[0].1, old);
    assert_eq!(service.asks("cascade"), 1, "taught already");
    // Tacet, set up after it, has its keys there.
    let mark = service.fake.log().len();
    program(&service.fake, &service.store, Some("tacet")).set_up(|_| {}).unwrap();
    assert!(!service.fake.since(mark).iter().any(|call| call.contains("bundles/ ") || call == "POST /api/blindapi/bundles/"));
    service.asks("tacet");
}

/// A program stopped at any write of it: the next one carries it to its end.
#[test]
fn putting_the_key_away_can_be_stopped_anywhere() {
    let mut stops = 0;
    for writes in 0.. {
        let service = Service::new();
        service.as_it_was();
        let was = service.old_key();
        service.tacet_was_set_up();
        service.answerer_for("cascade");
        service.store.writes_left.set(Some(writes));
        let mut cascade = program(&service.fake, &service.store, Some("cascade"));
        let session = cascade.session(|_| {}).unwrap();
        let (text, ..) = &service.labels.to_sort()[0];
        let ended = cascade.classify(&session, "support", text, 1);
        service.store.writes_left.set(None);
        if ended.is_err() {
            assert!(matches!(ended, Err(Error::Store(_))), "{ended:?}");
            stops += 1;
        }
        // A program that still holds the old key asks its count, which is over before the key
        // itself is gone.
        let old = service.store.names().into_iter().find(|name| name.starts_with("secret-vectors-"));
        if old.is_none() {
            let counts = service.store.names().into_iter().filter(|name| name.starts_with("count-vectors-"));
            assert!(counts.map(|name| Tally::read(service.store.get(&name).unwrap().as_deref())).all(|count| count.retired.is_some()));
        }
        service.asks("cascade");
        service.is_put_away(&was);
        if ended.is_ok() {
            break;
        }
    }
    assert!(stops >= 8, "{stops}");
}

/// The service cannot be reached for the removal, or says something else: the request it was
/// done beside is answered all the same, and the next program asks again.
#[test]
fn a_bundle_that_could_not_be_removed_is_asked_for_again() {
    let service = Service::new();
    service.as_it_was();
    let was = service.old_key();
    service.tacet_was_set_up();
    service.answerer_for("cascade");
    let mut cascade = Device::new(support::fake::BASE, NoRemoval(&service.fake), service.store.clone()).unwrap().for_model("cascade");
    cascade.sign(blindapi::Token::new(support::fake::TOKEN));
    let session = cascade.session(|_| {}).unwrap();
    let (text, order, ..) = &service.labels.to_sort()[0];
    assert_eq!(cascade.classify(&session, "support", text, 1).unwrap().unwrap().label, order[0]);
    cascade.end(&session).unwrap();
    drop(cascade);
    // The key is gone all the same; what is left is the note that names the bundle.
    let left: Vec<String> = service.store.names().into_iter().filter(|name| name.starts_with("vectors-") || name.starts_with("secret-vectors")).collect();
    assert_eq!(left, ["vectors-upload.json"]);
    service.asks("tacet");
    service.is_put_away(&was);
}

/// A renewal of the old key that was under way: the next key it had drawn and the bundle that
/// stood by for it go too.
#[test]
fn a_renewal_of_the_old_key_goes_with_it() {
    let service = Service::new();
    program(&service.fake, &service.store, Some("cascade")).set_up(|_| {}).unwrap();
    // Stopped while the next key's bundle stands by and the service gets it ready.
    let count = count_name_in(&service.store, Class::Spans, &service.texts.params);
    service.store.clone().put(&count, &Tally { pages: renew_from(Class::Spans), ..Tally::default() }.to_bytes()).unwrap();
    let ended = program(&service.fake, &service.store, Some("cascade")).renew(false, |renewal| {
        if matches!(renewal, Renewal::Preparing(_)) {
            service.store.writes_left.set(Some(0));
        }
    });
    service.store.writes_left.set(None);
    assert!(ended.is_err() && service.fake.standing_by().is_some(), "{ended:?}");
    service.now_of_vectors();
    let was = service.old_key();
    assert!(service.store.names().contains(&"vectors-rotation.json".to_string()));
    service.tacet_was_set_up();
    service.asks("tacet");
    service.is_put_away(&was);
    assert_eq!(service.fake.standing_by(), None);
}

/// The service in memory for a program whose removals get no answer.
struct NoRemoval<'a>(&'a Fake);

impl Transport for NoRemoval<'_> {
    fn send(&self, request: Request) -> Result<Response, String> {
        match request.method {
            Method::Delete => Err("no answer".into()),
            _ => self.0.send(request),
        }
    }
}

/// The same while the service does not answer: the next key that was being made and the root of its
/// bundle are gone at once, and what is kept says which bundle is still to be removed and no more.
#[test]
fn nothing_secret_waits_for_the_service_to_answer() {
    let service = Service::new();
    program(&service.fake, &service.store, Some("cascade")).set_up(|_| {}).unwrap();
    service.asks("cascade");
    let count = count_name_in(&service.store, Class::Spans, &service.texts.params);
    service.store.clone().put(&count, &Tally { pages: renew_from(Class::Spans), ..Tally::default() }.to_bytes()).unwrap();
    let ended = program(&service.fake, &service.store, Some("cascade")).renew(false, |renewal| {
        if matches!(renewal, Renewal::Preparing(_)) {
            service.store.writes_left.set(Some(0));
        }
    });
    service.store.writes_left.set(None);
    let bundle = service.fake.standing_by();
    assert!(ended.is_err() && bundle.is_some(), "{ended:?}");
    service.now_of_vectors();
    let noted = || service.store.get("vectors-rotation.json").unwrap().map(|kept| serde_json::from_slice::<serde_json::Value>(&kept).unwrap());
    let before = noted().unwrap();
    service.tacet_was_set_up();
    service.answerer_for("cascade");
    let mut cascade = Device::new(support::fake::BASE, NoRemoval(&service.fake), service.store.clone()).unwrap().for_model("cascade");
    cascade.sign(blindapi::Token::new(support::fake::TOKEN));
    cascade.set_up(|_| {}).unwrap();
    let left = noted().expect("which bundle is still to be removed");
    assert_eq!(left["upload"]["bundle"].as_str().map(str::to_string), bundle);
    let nothing = |value: &serde_json::Value| value.as_str() == Some("") || value.as_array().is_some_and(|root| root.iter().all(|byte| byte == 0));
    assert!(!nothing(&before["key"]) && !nothing(&before["root"]) && nothing(&left["key"]) && nothing(&left["root"]), "{left}");
    // Once it answers, nothing is.
    drop(cascade);
    program(&service.fake, &service.store, Some("cascade")).set_up(|_| {}).unwrap();
    assert_eq!((noted(), service.fake.standing_by()), (None, None));
}

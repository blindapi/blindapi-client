//! A text's vector handed to the caller (Amber; `sdk/src/embed.rs`), through real
//! ciphertexts against the service in memory, whose answerer answers with the reference's
//! reply. What leaves is the vector under the device's release rule and never the vector
//! itself; a text is released once under a key; the key is the class `embeddings`'s own,
//! with its own smaller budget. Each holds against a server that does otherwise.

mod support;

use blindapi::page::encoder::{RELEASE_NOISE, RELEASE_STEP};
use blindapi::store::{self, Memory};
use blindapi::{Class, Embedding, Error, Known, Retired, Store, Tally, RELEASE_BUDGET};
use support::encoder::fixtures::{measured, model_bytes, with_release};
use support::encoder::{Bench, Spoil};

/// Where the vectors released under the key in use are kept.
fn released_as(bench: &Bench, memory: &impl Store) -> String {
    let chain = blindapi::crypto::Chain::parse(&bench.params).unwrap();
    let key = memory.get(&bench.key()).unwrap().unwrap();
    store::released_name(chain.secret_id(), &blindapi::tally::key_id(&key))
}

fn counted(memory: &Memory, name: &str) -> Tally {
    // Whose count it is has tests of its own (`sdk/src/tally.rs`, `tests/rotation.rs`).
    Tally { key: None, ..Tally::read(memory.get(name).unwrap().as_deref()) }
}

/// Amber in service, its file stating a release rule measured as the library asks.
fn amber() -> Bench {
    Bench::amber("p64", with_release(&model_bytes("p64"), measured(), None))
}

/// The reference's vector for a text of the fixture.
fn exact(bench: &Bench, text: &str) -> Vec<f64> {
    let texts = bench.fixture["texts"].as_array().unwrap();
    let found = texts.iter().find(|t| t["text"] == text).unwrap();
    found["vector"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect()
}

/// How far a released vector is from the exact one, as the root of the mean square.
fn spread(released: &Embedding, exact: &[f64]) -> f64 {
    let squares: f64 = released.values.iter().zip(exact).map(|(q, v)| (f64::from(*q) * released.step - v).powi(2)).sum();
    (squares / exact.len() as f64).sqrt()
}

#[test]
fn a_texts_vector_leaves_noised_and_rounded_once_under_a_key_of_its_own() {
    let bench = amber();
    let mut memory = Memory::new();
    let texts = bench.to_sort();
    let (text, other, long) = (texts[0].0.clone(), texts[1].0.clone(), texts.iter().find(|t| t.3 == 4).unwrap().0.clone());
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let released = device.embed(&session, &text).unwrap().expect("a reply that opens");
    // 384 signed bytes on the library's grid, and the vector the model gives for the text
    // as near as the noise and the grid leave it: no nearer, no further.
    assert_eq!((released.values.len(), released.step, released.cut_short), (384, RELEASE_STEP, false));
    let wanted = (RELEASE_NOISE.powi(2) + RELEASE_STEP.powi(2) / 12.0).sqrt();
    let off = spread(&released, &exact(&bench, &text));
    assert!(off > 0.75 * wanted && off < 1.25 * wanted, "{off} from the exact vector, where the rule leaves {wanted}");
    // The same text again: the same bytes, and nothing is sent or counted for it.
    let (requests, mark) = (bench.script.borrow().requests.len(), bench.fake.log().len());
    for _ in 0..3 {
        assert_eq!(device.embed(&session, &text).unwrap().as_ref(), Some(&released));
    }
    assert_eq!((bench.script.borrow().requests.len(), bench.fake.log().len()), (requests, mark));
    // Another text is another vector; a long one is four windows, pooled, and says it was cut.
    let second = device.embed(&session, &other).unwrap().unwrap();
    assert_ne!(second.values, released.values);
    assert!(spread(&second, &exact(&bench, &other)) < 1.25 * wanted);
    let third = device.embed(&session, &long).unwrap().unwrap();
    assert!(third.cut_short && spread(&third, &exact(&bench, &long)) < 1.25 * wanted);
    assert_eq!(device.embed(&session, &long).unwrap(), Some(third));
    drop(device);

    // What the device keeps: the key of `embeddings` and no other class's, its count (a
    // window a page: 1 + 1 + 4), and the table of what it released, in which no text is.
    let names = memory.names();
    assert_eq!(names.iter().filter(|name| name.starts_with("secret-")).count(), 1);
    assert!(names.contains(&bench.key().as_str()) && bench.key().starts_with("secret-embeddings-"), "{names:?}");
    assert_eq!(counted(&memory, &bench.count_name(&memory)), Tally { pages: 6, ..Tally::default() });
    let table = memory.get(&released_as(&bench, &memory)).unwrap().unwrap();
    assert_eq!(table.len(), 32 + 3 * (32 + 1 + 384));
    for said in [&text, &other] {
        assert!(!table.windows(said.len()).any(|bytes| bytes == said.as_bytes()));
    }

    // Another run of the program finds the table: still the same bytes, still nothing sent.
    let mut device = bench.signed_in(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let requests = bench.script.borrow().requests.len();
    assert_eq!(device.embed(&session, &text).unwrap(), Some(released.clone()));
    assert_eq!(bench.script.borrow().requests.len(), requests);
    // Without its table (another device, a store that was cleared) the text is sent again
    // and released with noise of its own: a different vector, as near the exact one.
    let name = released_as(&bench, device.store());
    device.store_mut().remove(&name).unwrap();
    let again = device.embed(&session, &text).unwrap().unwrap();
    assert_ne!(again.values, released.values);
    assert!(spread(&again, &exact(&bench, &text)) < 1.25 * wanted);
}

/// The budget and the tripwire, for this class: 2,500 pages a key and not 10,000, and a
/// reply that does not open gives no vector, is counted, and is not kept as released.
#[test]
fn the_embeddings_key_has_the_smaller_budget_and_a_failed_reply_releases_nothing() {
    let bench = amber();
    let mut memory = Memory::new();
    let texts = bench.to_sort();
    let (text, long) = (texts[0].0.clone(), texts.iter().find(|t| t.3 == 4).unwrap().0.clone());
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    // A reply under another key, one scaled out of the model's range: no vector.
    // (Two texts: one whose reply failed is not sent again, `asked_again.rs`.)
    for (at, how, text) in [(0, Spoil::OtherKey, &text), (1, Spoil::Times(64.0), &texts[1].0)] {
        bench.script.borrow_mut().spoil = vec![(at, how)];
        assert_eq!(device.embed(&session, text).unwrap(), None, "{how:?}");
    }
    drop(device);
    let now = counted(&memory, &bench.count_name(&memory));
    assert_eq!((now.pages, now.failed, now.retired), (2, 2, None));
    // Nothing was released, so nothing is kept as released but the table's own salt.
    assert_eq!(memory.get(&released_as(&bench, &memory)).unwrap().unwrap().len(), 32);

    // Three pages from the end of the budget: a text of one window goes, a text of four
    // does not go in part, and the key is retired with the sentence for this class.
    let nearly = Tally { pages: RELEASE_BUDGET - 3, ..Tally::default() };
    memory.put(&bench.count_name(&memory), &nearly.to_bytes()).unwrap();
    let mut device = bench.signed_in(&mut memory);
    let session = device.session(|_| {}).unwrap();
    assert!(device.embed(&session, &text).unwrap().is_some());
    let mark = bench.fake.log().len();
    let refused = device.embed(&session, &long);
    assert!(matches!(&refused, Err(Error::KeyRetired(why)) if why.contains("2500 texts") && why.contains("next request renews it")), "{refused:?}");
    assert!(!bench.fake.since(mark).iter().any(|call| call.contains("pages") || call.contains("blobs")));
    // What was released before the key was retired is still given back, with nothing sent.
    // For any other text the key is renewed first; where the server takes no new keys
    // nothing is, and no text goes under the old one.
    bench.fake.state.borrow_mut().knobs.no_new_bundles = true;
    assert!(device.embed(&session, &text).unwrap().is_some());
    assert!(matches!(device.embed(&session, &texts[1].0), Err(Error::KeyRetired(_))));
    assert!(!bench.fake.since(mark).iter().any(|call| call.contains("pages") || call.contains("blobs")));
    bench.fake.state.borrow_mut().knobs.no_new_bundles = false;
    drop(device);
    let now = counted(&memory, &bench.count_name(&memory));
    assert_eq!((now.pages, now.retired), (RELEASE_BUDGET, Some(Retired::ReleaseBudget)));
    // The set-up draws a new key, and the old key's table goes with it.
    let mut device = bench.signed_in(&mut memory);
    let table = released_as(&bench, device.store());
    assert!(device.store().get(&table).unwrap().is_some());
    device.set_up(|_| {}).unwrap();
    assert!(!device.store().names().iter().any(|name| name.contains("released")), "{:?}", device.store().names());
    assert_ne!(released_as(&bench, device.store()), table);
}

/// The class and the rule, against a server and a caller that would have it otherwise.
#[test]
fn only_ambers_key_and_a_file_that_states_its_rule_release_a_vector() {
    // Cascade's device, whose vectors stay: no vector leaves it, and nothing is sent to
    // find that out. Its key is the class `spans`'s.
    let cascade = Bench::new("p64");
    let mut memory = Memory::new();
    let mut device = cascade.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let mark = cascade.fake.log().len();
    let refused = device.embed(&session, "a text");
    assert!(matches!(&refused, Err(Error::Unusable(why)) if why.contains("`embeddings`") && why.contains("`spans`")), "{refused:?}");
    assert!(!cascade.fake.since(mark).iter().any(|call| call.contains("pages")));
    drop(device);

    // Amber's device decides no label: that is the other class's work.
    let bench = amber();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    // (Known before a session is asked for.)
    assert!(matches!(device.check_teach("support", &bench.labels()), Err(Error::Unusable(why)) if why.contains("`spans`")));
    assert!(matches!(device.check_classify("support", "a text"), Err(Error::Unusable(why)) if why.contains("`spans`")));
    let session = device.session(|_| {}).unwrap();
    let mark = bench.fake.log().len();
    assert!(matches!(device.teach(&session, "support", &bench.labels(), |_| {}), Err(Error::Unusable(why)) if why.contains("`spans`")));
    assert!(!bench.fake.since(mark).iter().any(|call| call.contains("pages")));
    drop(device);

    // A server whose file for Amber states no rule, too few texts, or more error than the
    // library's noise was sized for releases nothing, and that costs nobody anything: it is
    // known from the file, so no key is made or sent and no session is asked for. One that
    // asks for less noise gets the library's.
    let plain = model_bytes("p64");
    let mut few = measured();
    few["texts"] = 20.into();
    let mut rough = measured();
    rough["error_p999"] = 0.02.into();
    for (file, said) in [(plain.clone(), "states no measurement"), (with_release(&plain, few, None), "on 20 texts"), (with_release(&plain, rough, None), "more error")] {
        let nothing_released = |refused: Result<(), Error>| {
            assert!(matches!(&refused, Err(Error::Unusable(why)) if why.contains(said) && why.contains("no vector is released")), "{refused:?}");
        };
        let bench = Bench::amber("p64", file.clone());
        let mut memory = Memory::new();
        let mut device = bench.signed_in(&mut memory);
        let mark = bench.fake.log().len();
        nothing_released(device.set_up(|_| {}));
        // The release and its two files, and nothing after them.
        assert_eq!(bench.fake.since(mark), ["GET /api/blindapi/release/", "GET /blobs/GET/params", "GET /blobs/GET/model"]);
        assert!(!device.store().names().iter().any(|name| name.contains("secret")), "{:?}", device.store().names());
        drop(device);

        // A device that is set up already, by a version that did not look or for a file that
        // has since become this one: refused before a session is asked for, whichever call
        // comes first, and its key is not renewed for it.
        let bench = amber();
        let mut memory = Memory::new();
        let device = bench.device(&mut memory);
        let session = device.session(|_| {}).unwrap();
        drop(device);
        let name = memory.names().into_iter().find(|name| name.contains("client-model")).unwrap().to_string();
        memory.put(&name, &file).unwrap();
        let note = memory.names().into_iter().find(|name| name.ends_with("release.json")).unwrap().to_string();
        let mut noted: serde_json::Value = serde_json::from_slice(&memory.get(&note).unwrap().unwrap()).unwrap();
        noted["client_model_sha256"] = support::fake::sha256(&file).into();
        memory.put(&note, noted.to_string().as_bytes()).unwrap();
        let spent = Tally { pages: RELEASE_BUDGET, retired: Some(Retired::ReleaseBudget), ..Tally::default() };
        memory.put(&bench.count_name(&memory), &spent.to_bytes()).unwrap();
        let mut device = bench.signed_in(&mut memory);
        let mark = bench.fake.log().len();
        nothing_released(device.open_session().map(|_| ()));
        nothing_released(device.session(|_| {}).map(|_| ()));
        nothing_released(device.embed(&session, "a text").map(|_| ()));
        nothing_released(device.renew(true, |_| {}).map(|_| ()));
        assert_eq!(bench.fake.since(mark), Vec::<String>::new());
    }
    let mut quiet = measured();
    quiet["noise"] = 0.0.into();
    quiet["step"] = 0.000001.into();
    let bench = Bench::amber("p64", with_release(&plain, quiet, None));
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let text = bench.to_sort()[0].0.clone();
    let released = device.embed(&session, &text).unwrap().unwrap();
    assert_eq!(released.step, RELEASE_STEP);
    assert!(spread(&released, &exact(&bench, &text)) > 0.75 * (RELEASE_NOISE.powi(2) + RELEASE_STEP.powi(2) / 12.0).sqrt());

    // What the call returns, field for field: the released bytes, the step, a flag.
    let Embedding { values, step, cut_short, .. } = released;
    let _: (Vec<i8>, f64, bool) = (values, step, cut_short);
    assert_eq!(Class::for_model("amber").unwrap(), Class::Embeddings);
}

/// Two programs that send the same new text at the same moment: both send it, and one
/// release is the text's. The second program's own release is dropped on the device.
/// (Played here by one device whose first look at the table sees it as it was before the
/// other program's release, which is what a program a moment behind sees.)
#[test]
fn a_text_two_programs_send_at_once_is_still_released_once() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use blindapi::store::AsyncStore;
    use blindapi::Core;

    /// A store two programs share, in which one of them reads a thing as it was a moment ago.
    struct Behind(Rc<RefCell<Memory>>, Rc<RefCell<Option<(String, Vec<u8>)>>>);
    impl AsyncStore for Behind {
        async fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
            if let Some((stale, as_it_was)) = self.1.borrow().as_ref() {
                if stale == name {
                    return Ok(Some(as_it_was.clone()));
                }
            }
            Store::get(&*self.0.borrow(), name)
        }
        async fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
            Store::put(&mut *self.0.borrow_mut(), name, bytes)
        }
        async fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
            Store::put_new(&mut *self.0.borrow_mut(), name, bytes)
        }
        async fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
            Store::append(&mut *self.0.borrow_mut(), name, bytes)
        }
        async fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
            Store::read_at(&*self.0.borrow(), name, offset, length)
        }
        async fn size(&self, name: &str) -> Result<Option<u64>, String> {
            Store::size(&*self.0.borrow(), name)
        }
        async fn remove(&mut self, name: &str) -> Result<(), String> {
            Store::remove(&mut *self.0.borrow_mut(), name)
        }
        // A change is one step on what the store really holds, whatever was read before.
        async fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
            Store::update(&mut *self.0.borrow_mut(), name, change)
        }
    }
    fn done<F: std::future::Future>(future: F) -> F::Output {
        use std::task::{Context, Poll, Waker};
        match std::pin::pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(value) => value,
            Poll::Pending => unreachable!("nothing here waits"),
        }
    }

    let bench = amber();
    let text = bench.to_sort()[0].0.clone();
    let (shared, behind) = (Rc::new(RefCell::new(Memory::new())), Rc::new(RefCell::new(None)));
    let mut device = Core::new(support::fake::BASE, &bench.fake, Behind(shared.clone(), behind.clone())).unwrap();
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    done(device.set_up(|_| {})).unwrap();
    bench.give_answerer(&*shared.borrow());
    let session = done(device.session(|_| {})).unwrap();
    let table = released_as(&bench, &*shared.borrow());
    // Another text first, so that the table is there; then the table as it is now is what
    // this program will go on seeing while "the other program" releases the text.
    let other = done(device.embed(&session, &bench.to_sort()[1].0)).unwrap().unwrap();
    let as_it_was = Store::get(&*shared.borrow(), &table).unwrap().unwrap();
    let first = done(device.embed(&session, &text)).unwrap().unwrap();
    *behind.borrow_mut() = Some((table.clone(), as_it_was));
    let requests = bench.script.borrow().requests.len();
    let second = done(device.embed(&session, &text)).unwrap().unwrap();
    // It was a moment behind, so it sent the text; what it hands on is the release the
    // table already had, and the table has the text once.
    assert_eq!(bench.script.borrow().requests.len(), requests + 1);
    assert_eq!(second, first);
    assert_ne!(first.values, other.values);
    assert_eq!(Store::get(&*shared.borrow(), &table).unwrap().unwrap().len(), 32 + 2 * (32 + 1 + 384));
}

/// A renewal of the key of `embeddings`: sooner than another class's, and what was released
/// under the old key is no table of the new one's.
#[test]
fn a_renewed_embeddings_key_begins_with_no_releases() {
    use blindapi::rotation::renew_from;
    let bench = amber();
    let mut memory = Memory::new();
    let text = bench.to_sort()[0].0.clone();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    device.embed(&session, &text).unwrap().unwrap();
    let old = released_as(&bench, device.store());
    let due = Tally { pages: renew_from(Class::Embeddings), ..Tally::default() };
    assert_eq!(due.pages, 1_875);
    let name = bench.count_name(device.store());
    device.store_mut().put(&name, &due.to_bytes()).unwrap();
    assert!(device.renewal_due().unwrap().is_some_and(|why| why.contains("1875 of the 2500")));
    assert_eq!(device.renew(true, |_| {}), Ok(blindapi::Renewed::Done));
    assert!(device.store().get(&old).unwrap().is_none());
    assert_ne!(released_as(&bench, device.store()), old);
    bench.give_answerer(device.store());
    // The session it has ended with the old key; the text goes again, under the new one.
    let session = device.session(|_| {}).unwrap();
    let requests = bench.script.borrow().requests.len();
    assert!(device.embed(&session, &text).unwrap().is_some());
    assert_eq!(bench.script.borrow().requests.len(), requests + 1);
}

/// A text on its way to be embedded when another program renews the key: the whole of it is
/// sent once more, and it is released once, under the new key and in the new key's table.
#[test]
fn a_text_caught_by_a_key_change_is_released_once_under_the_new_key() {
    use blindapi::Device;
    use support::shared::{program, renewed_by_another, Between, Shared};
    let bench = amber();
    let store = Shared::default();
    program(&bench.fake, &store, None).set_up(|_| {}).unwrap();
    bench.give_answerer(&store);
    let old = released_as(&bench, &store);
    let between = Between::new(&bench.fake, "/submit/", || {
        assert_eq!(renewed_by_another(&bench.fake, &store, None, &bench.count_name(&store)), Ok(blindapi::Renewed::Done));
        bench.give_answerer(&store);
    });
    let mut device = Device::new(support::fake::BASE, &between, store.clone()).unwrap();
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    let session = device.session(|_| {}).unwrap();
    let text = bench.to_sort()[0].0.clone();
    between.times.set(1);
    let released = device.embed(&session, &text).unwrap().unwrap();
    assert_eq!(bench.script.borrow().requests.len(), 1, "one sending reached the answerer");
    let table = released_as(&bench, &store);
    assert_ne!(table, old);
    assert_eq!(store.get(&table).unwrap().unwrap().len(), 32 + 32 + 1 + 384);
    assert!(store.get(&old).unwrap().is_none());
    assert_eq!(device.embed(&session, &text).unwrap(), Some(released));
    assert_eq!(bench.script.borrow().requests.len(), 1);
}

/// A text the device has released before is given back before a session is asked for, and
/// so before a machine is started; also while the key can be used no more, which is not
/// renewed for it.
#[test]
fn a_text_embedded_before_needs_no_session() {
    let bench = amber();
    let mut memory = Memory::new();
    let texts = bench.to_sort();
    let (text, other) = (texts[0].0.clone(), texts[1].0.clone());
    let mut device = bench.device(&mut memory);
    assert_eq!(device.known(&text), Ok(Known::New), "nothing was released yet");
    let session = device.session(|_| {}).unwrap();
    let released = device.embed(&session, &text).unwrap().unwrap();
    drop(device);
    let spent = Tally { pages: RELEASE_BUDGET, retired: Some(Retired::ReleaseBudget), ..Tally::default() };
    for retired in [false, true] {
        if retired {
            memory.put(&bench.count_name(&memory), &spent.to_bytes()).unwrap();
        }
        let mut device = bench.signed_in(&mut memory);
        let mark = bench.fake.log().len();
        assert_eq!(device.known(&text), Ok(Known::Vector(released.clone())));
        assert_eq!(device.known(&other), Ok(Known::New), "a text that was not");
        // The call itself does the same, whatever session it is given.
        assert_eq!(device.embed(&session, &text), Ok(Some(released.clone())));
        assert_eq!(bench.fake.since(mark), Vec::<String>::new());
    }
}

/// A text whose request gets no answer at all opened nothing that could fail: the request is taken off the
/// count with no failure, as on every other path. (It stayed, and an hour later counted as failed.)
#[test]
fn a_request_with_no_answer_leaves_nothing_on_the_count() {
    struct Silent<'a>(&'a support::fake::Fake, std::cell::Cell<bool>);
    impl blindapi::transport::Transport for Silent<'_> {
        fn send(&self, request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
            if request.url.contains("/pages/") && self.1.replace(false) {
                return Err("no answer".into());
            }
            self.0.send(request)
        }
    }
    let bench = amber();
    let mut memory = Memory::new();
    drop(bench.device(&mut memory));
    let text = bench.to_sort()[0].0.clone();
    let silent = Silent(&bench.fake, std::cell::Cell::new(true));
    let mut device = blindapi::Device::new(support::fake::BASE, &silent, &mut memory).unwrap();
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    let session = device.session(|_| {}).unwrap();
    assert!(device.embed(&session, &text).is_err());
    drop(device);
    let now = counted(&memory, &bench.count_name(&memory));
    assert_eq!((now.failed, now.opening.len()), (0, 0), "{now:?}");
}

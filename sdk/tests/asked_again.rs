//! A text whose reply could not be used is not sent again under the same key, whoever asks
//! and however often (`sdk/src/unanswered.rs`, and `unanswered.md` beside it): what a job
//! that runs every night sends says nothing of how the replies of the night before came
//! out. It goes again under the next key, or at a person's word. Through real ciphertexts
//! against the service in memory, whose answerer spoils the replies a test names.

mod support;

use std::sync::Mutex;
use std::thread::ThreadId;

use blindapi::store::Memory;
use blindapi::{Class, Device, Embedding, Error, Known, Renewed, Retired, Store, Tally, RELEASE_BUDGET};
use support::encoder::fixtures::{measured, model_bytes, with_release};
use support::encoder::{Bench, Spoil};
use support::fake::{self, Fake};
use support::shared::{program, Between, Hooked, Shared};

fn amber() -> Bench {
    Bench::amber("p64", with_release(&model_bytes("p64"), measured(), None))
}

/// Texts of one window each.
fn collection(bench: &Bench) -> Vec<String> {
    bench.to_sort().into_iter().filter(|text| text.3 == 1).map(|text| text.0).take(5).collect()
}

fn count(bench: &Bench, store: &impl Store) -> Tally {
    Tally::read(store.get(&bench.count_name(store)).unwrap().as_deref())
}

type Amber<'a> = Device<&'a Fake, &'a mut Memory>;

/// One night of a job that embeds whatever has no vector yet, in a run of the program of its
/// own, as the packages do it: a session is opened for the first text that has to go.
fn night(bench: &Bench, memory: &mut Memory, texts: &[String], vectors: &mut [Option<Embedding>]) {
    let mut device = bench.signed_in(memory);
    let mut session = None;
    for (text, vector) in texts.iter().zip(vectors.iter_mut()).filter(|(_, vector)| vector.is_none()) {
        *vector = match device.known(text).unwrap() {
            Known::Vector(vector) => Some(vector),
            Known::NoVector => None,
            Known::New => {
                let session = session.get_or_insert_with(|| device.session(|_| {}).unwrap());
                device.embed(session, text).unwrap()
            }
        };
    }
    if let Some(session) = session {
        device.end(&session).unwrap();
    }
}

/// What a server sees of three nights, where the answerer spoils the reply to the texts at
/// these places of the first; and which texts have a vector after them.
fn three_nights(spoil: &[usize], how: Spoil) -> (Vec<Vec<String>>, Vec<bool>) {
    let bench = amber();
    let mut memory = Memory::new();
    drop(bench.device(&mut memory));
    let texts = collection(&bench);
    let mut vectors = vec![None; texts.len()];
    bench.script.borrow_mut().spoil = spoil.iter().map(|at| (*at, how)).collect();
    let mut seen = Vec::new();
    for _ in 0..3 {
        let mark = bench.fake.log().len();
        night(&bench, &mut memory, &texts, &mut vectors);
        seen.push(bench.fake.since(mark));
    }
    let tally = count(&bench, &memory);
    assert_eq!((tally.pages, tally.failed), (texts.len() as u64, spoil.len() as u32), "each text was sent once, and each failure counted once");
    (seen, vectors.iter().map(Option::is_some).collect())
}

/// The point of it: a server that spoils a reply of its choice sees the same first night, and
/// the same nights after it, as one that answers every text rightly.
#[test]
fn a_nightly_job_shows_a_server_nothing_of_how_its_replies_came_out() {
    let (honest, all) = three_nights(&[], Spoil::Nothing);
    assert!(all.iter().all(|there| *there));
    assert!(!honest[0].is_empty() && honest[1].is_empty() && honest[2].is_empty(), "{honest:?}");
    for (spoil, how) in [(&[0][..], Spoil::OtherKey), (&[3], Spoil::Times(64.0)), (&[1, 4], Spoil::Nothing)] {
        let (seen, there) = three_nights(spoil, how);
        assert_eq!(seen, honest, "{spoil:?}");
        assert!(there.iter().enumerate().all(|(at, there)| *there != spoil.contains(&at)), "{spoil:?}: {there:?}");
    }
}

/// A caller that asks only `embed`, over and over, in one run and in the next.
#[test]
fn a_text_that_gave_nothing_is_answered_from_the_device() {
    let bench = amber();
    let mut memory = Memory::new();
    let (text, long) = (collection(&bench)[0].clone(), bench.to_sort().into_iter().find(|text| text.3 == 4).unwrap().0);
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    // One window of the long one's four is enough: it has no vector either.
    bench.script.borrow_mut().spoil = vec![(0, Spoil::OtherKey), (2, Spoil::Times(64.0))];
    assert_eq!((device.known(&text), device.known(&long)), (Ok(Known::New), Ok(Known::New)));
    assert_eq!(device.embed(&session, &text), Ok(None));
    assert_eq!(device.embed(&session, &long), Ok(None));
    drop(device);
    let after = count(&bench, &memory);
    assert_eq!((after.pages, after.failed, after.retired), (5, 2, None));
    let (mark, requests) = (bench.fake.log().len(), bench.script.borrow().requests.len());
    for _ in 0..2 {
        let mut device = bench.signed_in(&mut memory);
        for text in [&text, &long] {
            assert_eq!(device.known(text), Ok(Known::NoVector));
            assert_eq!(device.embed(&session, text), Ok(None));
        }
        // Another text, be it by a character, is another text.
        assert_eq!(device.known(&format!("{text}?")), Ok(Known::New));
    }
    assert_eq!((bench.fake.log().len(), bench.script.borrow().requests.len()), (mark, requests));
    assert_eq!(count(&bench, &memory), after, "and nothing is counted for it");
    // What is kept tells nobody a text.
    let kept = memory.get(&bench.count_name(&memory)).unwrap().unwrap();
    assert!(!kept.windows(text.len()).any(|bytes| bytes == text.as_bytes()));
}

/// Under the next key it goes again, once and by itself; what was noted for the old one is
/// gone with it.
#[test]
fn a_text_that_gave_nothing_goes_again_under_the_next_key() {
    let bench = amber();
    let mut memory = Memory::new();
    let text = collection(&bench)[0].clone();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    bench.script.borrow_mut().spoil = vec![(0, Spoil::OtherKey)];
    assert_eq!(device.embed(&session, &text), Ok(None));
    let old = bench.count_name(device.store());
    let noted = Tally::read(device.store().get(&old).unwrap().as_deref());
    assert!(!noted.unanswered.is_empty());
    let due = Tally { pages: blindapi::rotation::renew_from(Class::Embeddings), ..noted };
    device.store_mut().put(&old, &due.to_bytes()).unwrap();
    assert_eq!(device.known(&text), Ok(Known::NoVector), "a renewal that is due is not one that was made");
    assert_eq!(device.renew(true, |_| {}), Ok(Renewed::Done));
    bench.give_answerer(device.store());
    assert_eq!(device.known(&text), Ok(Known::New));
    let session = device.session(|_| {}).unwrap();
    assert!(device.embed(&session, &text).unwrap().is_some());
    let left = Tally::read(device.store().get(&old).unwrap().as_deref());
    assert!(left.unanswered.is_empty() && left.retired == Some(Retired::Replaced));
}

/// A key that is retired is changed by the next request. A text is not kept back by what was
/// noted under it, or a job with nothing else to send would never get to that request.
#[test]
fn a_retired_key_keeps_no_text_back() {
    let bench = amber();
    let store = Shared::default();
    program(&bench.fake, &store, None).set_up(|_| {}).unwrap();
    // The answerer has the key that is in use when a text comes.
    let between = Between::new(&bench.fake, "/submit/", || bench.give_answerer(&store));
    between.times.set(100);
    let mut device = Device::new(fake::BASE, &between, store.clone()).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    let texts = collection(&bench);
    let session = device.session(|_| {}).unwrap();
    bench.script.borrow_mut().spoil = (0..3).map(|at| (at, Spoil::OtherKey)).collect();
    for text in &texts[..3] {
        assert_eq!(device.embed(&session, text), Ok(None));
    }
    let tally = count(&bench, &store);
    assert_eq!((tally.pages, tally.failed, tally.retired), (3, 3, Some(Retired::FailedReplies)));
    let old = store.get(&bench.key()).unwrap();
    for text in &texts[..3] {
        assert_eq!(device.known(text), Ok(Known::New));
    }
    for text in &texts[..3] {
        assert!(device.embed(&session, text).unwrap().is_some());
    }
    assert_ne!(store.get(&bench.key()).unwrap(), old, "the first of them changed the key");
    let tally = count(&bench, &store);
    assert_eq!((tally.pages, tally.failed, tally.keys_before), (3, 0, 1));
}

/// The call for a person: one text that has no vector is sent once more, counted as any text
/// is; any other text is refused, so that it cannot stand in for the ordinary call.
#[test]
fn by_hand_a_text_that_gave_nothing_is_sent_once_more_and_no_other_is() {
    let bench = amber();
    let mut memory = Memory::new();
    let texts = collection(&bench);
    let mut device: Amber = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    // The first text fails, and the first time it is sent by hand it fails again.
    bench.script.borrow_mut().spoil = vec![(0, Spoil::OtherKey), (2, Spoil::OtherKey)];
    assert_eq!(device.embed(&session, &texts[0]), Ok(None));
    assert!(device.embed(&session, &texts[1]).unwrap().is_some());
    let mark = bench.fake.log().len();
    for other in [&texts[1], &texts[2]] {
        let refused = device.embed_again_by_hand(&session, other);
        assert_eq!(device.check_embed_again(other).err(), refused.clone().err(), "the check says what the call would");
        assert!(matches!(&refused, Err(Error::Unusable(why)) if why.contains("`embed` is the call for it")), "{refused:?}");
    }
    assert_eq!(device.check_embed_again(&texts[0]), Ok(()));
    assert_eq!(bench.fake.log().len(), mark, "refused before anything is sent");
    assert_eq!(device.embed_again_by_hand(&session, &texts[0]), Ok(None));
    let tally = count(&bench, device.store());
    assert_eq!((tally.pages, tally.failed), (3, 2), "a page and a failure like any other");
    assert_eq!(device.embed(&session, &texts[0]), Ok(None), "and it is kept back as before");
    assert_eq!(count(&bench, device.store()).pages, 3);
    let vector = device.embed_again_by_hand(&session, &texts[0]).unwrap().expect("a reply that opens");
    assert_eq!(device.embed(&session, &texts[0]), Ok(Some(vector.clone())));
    assert_eq!(device.known(&texts[0]), Ok(Known::Vector(vector)));
    assert!(device.embed_again_by_hand(&session, &texts[0]).is_err(), "it has a vector now");
    // The budget holds for it as for any.
    let tally = count(&bench, device.store());
    let spent = Tally { pages: RELEASE_BUDGET - 1, ..tally };
    let name = bench.count_name(device.store());
    device.store_mut().put(&name, &spent.to_bytes()).unwrap();
    bench.script.borrow_mut().spoil = vec![(4, Spoil::OtherKey)];
    assert_eq!(device.embed(&session, &texts[3]), Ok(None));
    let tally = count(&bench, device.store());
    assert_eq!((tally.pages, tally.failed, tally.retired), (RELEASE_BUDGET, 3, Some(Retired::FailedReplies)));
}

/// Two programs with the same collection at the same moment: the one that comes second finds,
/// at the last look before it sends, that the text gave nothing a moment ago.
#[test]
fn a_text_another_program_got_nothing_for_a_moment_ago_is_not_sent() {
    let bench = amber();
    let shared = Shared::default();
    program(&bench.fake, &shared, None).set_up(|_| {}).unwrap();
    bench.give_answerer(&shared);
    let text = collection(&bench)[0].clone();
    bench.script.borrow_mut().spoil = vec![(0, Spoil::OtherKey)];
    let store = Hooked::on(&shared, "released-", || {
        let mut other = program(&bench.fake, &shared, None);
        let session = other.session(|_| {}).unwrap();
        assert_eq!(other.embed(&session, &text), Ok(None));
    });
    let mut late = Device::new(fake::BASE, &bench.fake, store).unwrap();
    late.sign(blindapi::Token::new(fake::TOKEN));
    let session = late.session(|_| {}).unwrap();
    assert_eq!(late.embed(&session, &text), Ok(None));
    assert_eq!(bench.script.borrow().requests.len(), 1, "it was sent once, by the other");
    assert_eq!(count(&bench, &shared).failed, 1);
}

/// The same for a model that gives a text its label (Cascade), whichever labels the text is to
/// be sorted into: it is the text that is not sent again. A set of labels that is taught again
/// goes whole.
#[test]
fn a_text_that_got_no_label_is_not_sent_again() {
    let bench = Bench::new("p64");
    let mut memory = Memory::new();
    let text = collection(&bench)[0].clone();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let labels = bench.labels();
    device.teach(&session, "support", &labels, |_| {}).unwrap();
    device.teach(&session, "tickets", &labels, |_| {}).unwrap();
    let taught = bench.script.borrow().texts;
    bench.script.borrow_mut().spoil = vec![(taught, Spoil::OtherKey), (taught + 1, Spoil::Nothing)];
    assert_eq!(device.known_to_have_no_label("support", &text), Ok(false));
    let refused = device.classify_again_by_hand(&session, "support", &text, 1);
    assert!(matches!(&refused, Err(Error::Unusable(why)) if why.contains("`classify` is the call for it")), "{refused:?}");
    assert_eq!(device.check_classify_again("support", &text).err(), refused.err());
    assert_eq!(device.classify(&session, "support", &text, 1), Ok(None));
    let mark = bench.fake.log().len();
    let counted = count(&bench, device.store());
    for name in ["support", "tickets"] {
        assert_eq!(device.known_to_have_no_label(name, &text), Ok(true));
        assert_eq!(device.classify(&session, name, &text, 3), Ok(None));
        assert_eq!(device.check_classify_again(name, &text), Ok(()));
    }
    assert_eq!((bench.fake.log().len(), count(&bench, device.store())), (mark, counted));
    // By hand: no label again, and then one, after which it is a text like any other.
    assert_eq!(device.classify_again_by_hand(&session, "support", &text, 1), Ok(None));
    assert_eq!(count(&bench, device.store()).failed, 2);
    assert_eq!(device.known_to_have_no_label("support", &text), Ok(true));
    let sorted = device.classify_again_by_hand(&session, "support", &text, 1).unwrap().unwrap();
    assert_eq!(device.known_to_have_no_label("support", &text), Ok(false));
    assert_eq!(device.classify(&session, "support", &text, 1), Ok(Some(sorted)));
    // Texts that fail while labels are taught are not left out when the set is taught again.
    let before = bench.script.borrow().texts;
    bench.script.borrow_mut().spoil = Vec::new();
    device.teach(&session, "support", &labels, |_| {}).unwrap();
    assert_eq!(bench.script.borrow().texts, before + taught / 2);
}

/// A newer release of an encoder. With the same encoder in it the device goes on: vectors
/// stay what they were, and a text that gave nothing is not sent again. With another one a
/// caller's vectors, or the labels a device was taught, would be held to what they cannot be
/// compared with: that is said, and nothing is sent until the caller takes it.
#[test]
fn a_newer_release_of_an_encoder() {
    let renamed = |file: &[u8], name: &str| support::model_support::amended(file, &[], |header| header["encoder"] = name.into());
    let bench = amber();
    let mut memory = Memory::new();
    let texts = collection(&bench);
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    bench.script.borrow_mut().spoil = vec![(0, Spoil::OtherKey)];
    assert_eq!(device.embed(&session, &texts[0]), Ok(None));
    let vector = device.embed(&session, &texts[1]).unwrap().unwrap();
    device.end(&session).unwrap();
    {
        let mut state = bench.fake.state.borrow_mut();
        let said = support::model_support::amended(&state.model, &[], |header| header["said"] = "a newer file".into());
        (state.release, state.model) = ("amber-2".into(), said);
    }
    let session = device.session(|_| {}).unwrap();
    assert!(device.embed(&session, &texts[2]).unwrap().is_some());
    assert_eq!(device.release().unwrap(), "amber-2");
    assert_eq!((device.known(&texts[0]), device.known(&texts[1])), (Ok(Known::NoVector), Ok(Known::Vector(vector.clone()))));
    assert_eq!(bench.script.borrow().texts, 3);
    device.end(&session).unwrap();
    {
        let mut state = bench.fake.state.borrow_mut();
        (state.release, state.model) = ("amber-3".into(), renamed(&state.model, "another encoder"));
    }
    let session = device.session(|_| {}).unwrap();
    let mark = bench.fake.log().len();
    for _ in 0..2 {
        let refused = device.embed(&session, &texts[3]);
        assert!(matches!(&refused, Err(Error::Release(why)) if why.contains("cannot be compared") && why.contains("Run the set-up")), "{refused:?}");
    }
    let calls = bench.fake.since(mark);
    assert_eq!(calls.iter().filter(|call| call.contains("GET/model")).count(), 1, "{calls:?}");
    assert_eq!((bench.script.borrow().texts, device.release().unwrap()), (3, "amber-2"));
    device.set_up(|_| {}).unwrap();
    assert_eq!((device.known(&texts[0]), device.known(&texts[1])), (Ok(Known::NoVector), Ok(Known::New)));
    assert_ne!(device.embed(&session, &texts[1]).unwrap().unwrap(), vector);

    let bench = Bench::new("p64");
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    device.teach(&session, "support", &bench.labels(), |_| {}).unwrap();
    let next = bench.script.borrow().texts;
    bench.script.borrow_mut().spoil = vec![(next, Spoil::OtherKey)];
    assert_eq!(device.classify(&session, "support", &texts[1], 1), Ok(None));
    device.end(&session).unwrap();
    {
        let mut state = bench.fake.state.borrow_mut();
        (state.release, state.model) = ("cascade-2".into(), renamed(&state.model, "another encoder"));
    }
    let session = device.session(|_| {}).unwrap();
    let sent = bench.script.borrow().texts;
    // (By hand first: it finds the new release on its way, past its own check.)
    for refused in [device.classify_again_by_hand(&session, "support", &texts[1], 1), device.classify(&session, "support", &texts[0], 1)] {
        assert!(matches!(&refused, Err(Error::NotSetUp(why)) if why.contains("teach them again")), "{refused:?}");
    }
    assert_eq!(bench.script.borrow().texts, sent);
}

/// Two programs, for the label.
#[test]
fn a_text_another_program_got_no_label_for_a_moment_ago_is_not_sent() {
    let bench = Bench::new("p64");
    let shared = Shared::default();
    program(&bench.fake, &shared, None).set_up(|_| {}).unwrap();
    bench.give_answerer(&shared);
    let text = collection(&bench)[0].clone();
    let mut late = program(&bench.fake, &shared, None);
    let session = late.session(|_| {}).unwrap();
    late.teach(&session, "support", &bench.labels(), |_| {}).unwrap();
    let taught = bench.script.borrow().texts;
    bench.script.borrow_mut().spoil = vec![(taught, Spoil::OtherKey)];
    assert_eq!(program(&bench.fake, &shared, None).classify(&session, "support", &text, 1), Ok(None));
    let mark = bench.fake.log().len();
    assert_eq!(late.classify(&session, "support", &text, 1), Ok(None));
    assert_eq!(late.known_to_have_no_label("support", &text), Ok(true));
    assert_eq!(bench.fake.log().len(), mark);
    // And where the other program's failures retired the key this one holds ready, it has to go.
    let spent = Tally { failed: 3, retired: Some(Retired::FailedReplies), ..count(&bench, &shared) };
    shared.clone().put(&bench.count_name(&shared), &spent.to_bytes()).unwrap();
    assert_eq!(late.known_to_have_no_label("support", &text), Ok(false));
}

static LINES: Mutex<Vec<(ThreadId, log::Level, String)>> = Mutex::new(Vec::new());
struct Lines;
impl log::Log for Lines {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        if record.target().starts_with("blindapi") {
            LINES.lock().unwrap().push((std::thread::current().id(), record.level(), record.args().to_string()));
        }
    }
    fn flush(&self) {}
}

/// No line of the log says whether a reply could be used: a text answered from the device has
/// one line, the same with a vector and without. The call by hand has a line of its own.
#[test]
fn the_log_tells_no_text_that_gave_nothing_from_one_that_has_its_vector() {
    let _ = log::set_logger(&Lines);
    log::set_max_level(log::LevelFilter::Trace);
    let me = std::thread::current().id();
    let taken = || -> Vec<(log::Level, String)> {
        let mut lines = LINES.lock().unwrap();
        let mine = lines.iter().filter(|line| line.0 == me).map(|line| (line.1, line.2.clone())).collect();
        lines.retain(|line| line.0 != me);
        mine
    };
    let bench = amber();
    let mut memory = Memory::new();
    let texts = collection(&bench);
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    bench.script.borrow_mut().spoil = vec![(1, Spoil::OtherKey)];
    taken();
    let said: Vec<_> = [(&texts[0], true), (&texts[1], false)]
        .into_iter()
        .map(|(text, there)| {
            assert_eq!(device.embed(&session, text).unwrap().is_some(), there);
            let first: Vec<_> = taken().into_iter().filter(|line| line.0 <= log::Level::Info).collect();
            assert_eq!(device.embed(&session, text).unwrap().is_some(), there);
            (first, taken())
        })
        .collect();
    assert_eq!(said[0], said[1]);
    assert!(said[0].1.len() == 1 && said[0].1[0].1.contains("answered from the device"), "{said:?}");
    device.check_embed_again(&texts[1]).unwrap();
    assert!(taken().is_empty(), "the check says nothing");
    device.embed_again_by_hand(&session, &texts[1]).unwrap().unwrap();
    let lines = taken();
    assert_eq!(lines.iter().filter(|line| line.0 == log::Level::Warn && line.1.contains("sent again by hand")).count(), 1, "{lines:?}");
}

/// The count of a version before this one says nothing of what gave no reply, and reads as
/// it always did.
#[test]
fn a_count_from_before_is_read_as_it_was() {
    let before = br#"{"pages":7,"failed":1,"retired":null,"keys_before":2}"#;
    let tally = Tally::read(Some(before));
    assert_eq!(tally, Tally { pages: 7, failed: 1, keys_before: 2, ..Tally::default() });
    assert!(!String::from_utf8(tally.to_bytes()).unwrap().contains("unanswered"));
}

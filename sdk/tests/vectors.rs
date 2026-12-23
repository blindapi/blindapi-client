//! The device's side of an encoder (Cascade), through real ciphertexts and the calls a
//! developer makes: a set of labels is taught, texts are sorted into them, and only labels
//! come back. The models are the three of `page/tests/fixtures/encoder`: 64 tokens a text,
//! 128 in two streams, 256 in four. The service is in memory and its service answers with
//! the reference's reply for each text or misbehaves as a
//! test says.
//!
//! What is held here is the device's own: the class of key an encoder is served by, what
//! counts as a reply, what is counted under the key, and that nothing of a decrypted value
//! reaches the caller. Each holds against a server that does the opposite.

mod support;

use blindapi::page::encoder::Vector;
use blindapi::page::head::{Examples, Head};
use blindapi::store::Memory;
use blindapi::vectors::{encoder_words, Teaching};
use blindapi::{Class, Device, EncoderKeys, Error, Keys, Label, Progress, Retired, Sorted, Store, Tally, Taught, VectorTask};
use blindapi::{FAILED_REPLIES, PAGE_BUDGET};
use support::encoder::{fixtures, Bench, Shape, Spoil};
use support::fake::Fake;

fn counted(memory: &Memory, name: &str) -> Tally {
    // Whose count it is has tests of its own (`sdk/src/tally.rs`, `tests/rotation.rs`).
    Tally { key: None, ..Tally::read(memory.get(name).unwrap().as_deref()) }
}

/// Whether anything of a page was registered, sent or fetched since `mark`.
fn sent_since(fake: &Fake, mark: usize) -> bool {
    fake.since(mark).iter().any(|call| call.contains("pages") || call.contains("blobs"))
}

/// The whole of it on the 64-token model: three labels with a description and two examples
/// each, taught in one request; texts sorted as the reference sorts them; the head kept in
/// the device's store and used by a later run of the program; a long text sent as four
/// windows and pooled.
#[test]
fn labels_are_taught_and_texts_sorted_and_only_labels_come_back() {
    let bench = Bench::new("p64");
    let mut memory = Memory::new();
    let labels = bench.labels();
    let names: Vec<String> = labels.iter().map(|label| label.label.clone()).collect();
    let to_sort = bench.to_sort();
    {
        let mut device = bench.device(&mut memory);
        let session = device.session(|_| {}).unwrap();
        assert_eq!(device.labels("support").unwrap(), None);
        let mut told = Vec::new();
        let taught = device.teach(&session, "support", &labels, |progress| told.push((progress.answered, progress.parts))).unwrap();
        // Nine texts, each a page of its own, in one request: four ciphertexts of two and
        // one of one.
        assert_eq!(taught, Taught { labels: names.clone(), taught: vec![3, 3, 3], dropped: 0, cut_short: 0, kept: true });
        assert_eq!(told, [(0, 9), (9, 9)]);
        let script = bench.script.borrow();
        assert_eq!(script.requests.len(), 1);
        assert_eq!(script.requests[0].0, [5, 5, 5, 5, 4]);
        assert_eq!(script.requests[0].1.len(), 9);
        drop(script);
        assert_eq!(device.labels("support").unwrap(), Some(names.clone()));
    }
    // What the device keeps: the key of the class `vectors` and no other class's, its count
    // (nine pages: a text a page), and the head.
    let kept: Vec<&str> = memory.names();
    assert!(kept.contains(&"head-support.bin") && kept.contains(&bench.key().as_str()), "{kept:?}");
    assert_eq!(kept.iter().filter(|name| name.starts_with("secret-")).count(), 1);
    assert!(!kept.iter().any(|name| name.contains("actions") || name.contains("spans")), "{kept:?}");
    assert_eq!(counted(&memory, &bench.count_name(&memory)), Tally { pages: 9, ..Tally::default() });

    // Another run of the program: no teaching, the head is the store's.
    let mut device = bench.signed_in(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let mut pages = 9;
    let mut sorted_long = false;
    for (text, order, cut_short, windows) in &to_sort {
        let before = bench.script.borrow().requests.len();
        let sorted = device.classify(&session, "support", text, 3).unwrap().expect("a reply that opens");
        pages += windows;
        // Every place of the reference's order: no two scores in it are nearer than 0.03.
        assert_eq!(sorted, Sorted { label: order[0].clone(), next: order[1..3].to_vec(), cut_short: *cut_short }, "{text:?}");
        // One request for the text, all its windows in it.
        let script = bench.script.borrow();
        assert_eq!(script.requests.len(), before + 1);
        assert_eq!(script.requests[before].0, encoder_words(*windows, 1, 1));
        if *windows > 1 {
            assert_eq!((*windows, script.requests[before].0.as_slice(), *cut_short), (4, &[5, 5][..], true));
            sorted_long = true;
        }
    }
    assert!(sorted_long && to_sort.len() >= 8);
    // As many labels as were asked for, three at the very most, one at the least.
    let (text, order, ..) = &to_sort[0];
    for (most, named) in [(1, 1), (2, 2), (3, 3), (1000, 3), (0, 1)] {
        let sorted = device.classify(&session, "support", text, most).unwrap().unwrap();
        assert_eq!(1 + sorted.next.len(), named);
        assert_eq!(sorted.label, order[0]);
        pages += 1;
    }
    // Forgotten, the labels sort nothing, and nothing is sent to find that out.
    device.forget("support").unwrap();
    let mark = bench.fake.log().len();
    assert!(matches!(device.classify(&session, "support", text, 1), Err(Error::NotSetUp(why)) if why.contains("teach them first")));
    assert!(!sent_since(&bench.fake, mark));
    drop(device);
    assert_eq!(counted(&memory, &bench.count_name(&memory)), Tally { pages: pages as u64, ..Tally::default() });
}

/// A model of a longer reach: a text goes as two or four streams together, its
/// ciphertexts its own, and is one page of the key's budget and one reply, whatever number
/// of streams it went as. Both ways a ciphertext may carry them.
#[test]
fn a_text_of_several_streams_is_one_page_and_one_reply() {
    let mut said = Vec::new();
    for (set, streams) in [("p128", 2), ("p256", 4)] {
        for carried in [1u32, 0] {
            let file = with_carries(&fixtures::model_bytes(set), carried);
            let bench = Bench::with(set, file);
            let mut memory = Memory::new();
            let labels = bench.labels();
            let to_sort = bench.to_sort();
            let mut device = bench.device(&mut memory);
            let session = device.session(|_| {}).unwrap();
            // Two descriptions and no examples: the head is the descriptions' vectors.
            let taught = device.teach(&session, "two", &labels, |_| {}).unwrap();
            assert_eq!((taught.taught.as_slice(), taught.dropped, taught.kept), (&[1, 1][..], 0, true));
            let a_text = encoder_words(1, streams, carried);
            assert_eq!(a_text.len(), if carried == 1 { streams / 2 } else { streams });
            let mut pages = 2;
            for (text, order, cut_short, windows) in &to_sort {
                let before = bench.script.borrow().requests.len();
                let sorted = device.classify(&session, "two", text, 3).unwrap().expect("a reply that opens");
                assert_eq!(sorted, Sorted { label: order[0].clone(), next: order[1..].to_vec(), cut_short: *cut_short }, "{set}: {text:?}");
                let script = bench.script.borrow();
                // Every window a text of its own to the server: its streams together, and
                // no ciphertext shared between two.
                assert_eq!(script.requests[before].0, a_text.repeat(*windows), "{set}, carries {carried}");
                assert_eq!(script.requests[before].1.len(), *windows);
                pages += windows;
            }
            // One text whose reply does not open: one failed reply, not one a stream.
            let (text, ..) = &to_sort[0];
            let next = bench.script.borrow().texts;
            bench.script.borrow_mut().spoil = vec![(next, Spoil::OneHuge)];
            assert_eq!(device.classify(&session, "two", text, 3).unwrap(), None);
            pages += 1;
            drop(device);
            let now = counted(&memory, &bench.count_name(&memory));
            assert_eq!((now.pages, now.failed, now.retired), (pages as u64, 1, None), "{set}, carries {carried}");
            said.push(format!("{set}, carries {carried}: a text is {streams} streams in {} ciphertexts, one page, one reply", a_text.len()));
        }
    }
    println!("{}", said.join("\n"));
}

/// A client model file saying whether a ciphertext may carry two rows.
fn with_carries(file: &[u8], carried: u32) -> Vec<u8> {
    let length = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
    let mut header: serde_json::Value = serde_json::from_slice(&file[12..12 + length]).unwrap();
    header["carries"] = carried.into();
    let new = header.to_string();
    assert!(new.len() <= length);
    let mut out = file.to_vec();
    out[12..12 + length].copy_from_slice(format!("{new:<length$}").as_bytes());
    out
}

/// A server that returns something other than the reply. The text has no label, the caller
/// is told nothing more than that, the library sends nothing again, and the reply is
/// counted under the key. Every way the test's answerer has of getting a reply wrong.
#[test]
fn a_reply_that_is_not_one_gives_no_label_and_is_counted() {
    let ways: Vec<(Option<Spoil>, Option<Shape>)> = vec![
        (Some(Spoil::OtherKey), None),
        (Some(Spoil::Times(64.0)), None),
        (Some(Spoil::Times(1.0 / 64.0)), None),
        (Some(Spoil::Times(-1.0e6)), None),
        (Some(Spoil::OneHuge), None),
        (Some(Spoil::Nothing), None),
        (None, Some(Shape::TwoEach)),
        (None, Some(Shape::OneFewer)),
        (None, Some(Shape::SaidToCarryTwo)),
        (None, Some(Shape::SaidApart)),
    ];
    for (spoil, shape) in ways {
        let bench = Bench::new("p64");
        let mut memory = Memory::new();
        let mut device = bench.device(&mut memory);
        let session = device.session(|_| {}).unwrap();
        device.teach(&session, "support", &bench.labels(), |_| {}).unwrap();
        let (text, ..) = &bench.to_sort()[0];
        let next = bench.script.borrow().texts;
        bench.script.borrow_mut().spoil = spoil.map(|how| (next, how)).into_iter().collect();
        bench.script.borrow_mut().shape = shape;
        let mark = bench.fake.log().len();
        assert_eq!(device.classify(&session, "support", text, 3).unwrap(), None, "{spoil:?} {shape:?}");
        // One page went and its reply was fetched once: nothing was asked for again.
        let calls = bench.fake.since(mark);
        assert_eq!(calls.iter().filter(|call| call.starts_with("POST") && call.ends_with("/pages/")).count(), 1, "{calls:?}");
        assert_eq!(calls.iter().filter(|call| call.contains("/out")).count(), 1, "{calls:?}");
        assert_eq!(bench.script.borrow().requests.len(), 2);
        // An honest reply to another text sorts as ever: one failure spoils nothing else. (The
        // same text is not sent again, `asked_again.rs`.)
        bench.script.borrow_mut().shape = None;
        let (other, order, ..) = &bench.to_sort()[1];
        assert_eq!(device.classify(&session, "support", other, 1).unwrap().unwrap().label, order[0]);
        drop(device);
        let now = counted(&memory, &bench.count_name(&memory));
        assert_eq!((now.pages, now.failed, now.retired), (11, 1, None), "{spoil:?} {shape:?}");
    }
}

/// Texts that share a request, and two that share a ciphertext, are each judged by their
/// own part of the reply: one spoiled text teaches nothing, its neighbours teach as ever,
/// and the texts are sorted as before. A reply of the wrong shape is no text's.
#[test]
fn each_text_of_a_request_is_judged_by_its_own_part_of_the_reply() {
    let bench = Bench::new("p64");
    let mut memory = Memory::new();
    let labels = bench.labels();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    // The third label's first example: the fifth text (the examples go first, label by
    // label, then the descriptions), which shares a ciphertext with the sixth.
    bench.script.borrow_mut().spoil = vec![(4, Spoil::OneHuge)];
    let taught = device.teach(&session, "support", &labels, |_| {}).unwrap();
    assert_eq!((taught.taught.as_slice(), taught.dropped, taught.kept), (&[3, 3, 2][..], 1, true));
    for (text, order, ..) in bench.to_sort().iter().take(3) {
        assert_eq!(device.classify(&session, "support", text, 1).unwrap().unwrap().label, order[0]);
    }
    // A long text with one window of four that does not open has no label: it is not
    // sorted by the three that did.
    let (long, ..) = bench.to_sort().into_iter().find(|text| text.3 == 4).unwrap();
    let next = bench.script.borrow().texts;
    bench.script.borrow_mut().spoil = vec![(next + 2, Spoil::Times(64.0))];
    assert_eq!(device.classify(&session, "support", &long, 1).unwrap(), None);
    drop(device);
    let now = counted(&memory, &bench.count_name(&memory));
    assert_eq!((now.pages, now.failed, now.retired), (9 + 3 + 4, 2, None));

    // A reply one ciphertext short is no text's: every text of the request is a failed
    // reply, which retires the key at once here, and the labels are not kept.
    let bench = Bench::new("p64");
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    bench.script.borrow_mut().shape = Some(Shape::OneFewer);
    let taught = device.teach(&session, "support", &labels, |_| {}).unwrap();
    assert_eq!((taught.taught.as_slice(), taught.dropped, taught.kept), (&[0, 0, 0][..], 9, false));
    assert_eq!(device.labels("support").unwrap(), None);
    drop(device);
    let now = counted(&memory, &bench.count_name(&memory));
    assert_eq!((now.pages, now.failed, now.retired), (9, 9, Some(Retired::FailedReplies)));
    assert!(!memory.names().iter().any(|name| name.starts_with("head-")));
}

/// A label left with no text at all is a head that could never name it: nothing is kept,
/// and a set kept under the name before stays as it was.
#[test]
fn labels_are_kept_whole_or_not_at_all() {
    let bench = Bench::new("p64");
    let mut memory = Memory::new();
    let labels = bench.labels();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    // A first set of two labels, by their descriptions alone.
    let two: Vec<Label> = labels[..2].iter().map(|label| Label { examples: Vec::new(), ..label.clone() }).collect();
    assert!(device.teach(&session, "support", &two, |_| {}).unwrap().kept);
    let before = device.store().get("head-support.bin").unwrap().unwrap();
    // Then all three, with the third's one example and its description spoiled (the fifth
    // and the eighth text: examples first, then descriptions), and a third label that has
    // nothing else.
    let mut three = labels.clone();
    three[2].examples.truncate(1);
    let next = bench.script.borrow().texts;
    bench.script.borrow_mut().spoil = vec![(next + 4, Spoil::OneHuge), (next + 7, Spoil::Nothing)];
    let taught = device.teach(&session, "support", &three, |_| {}).unwrap();
    assert_eq!((taught.taught.as_slice(), taught.dropped, taught.kept), (&[3, 3, 0][..], 2, false));
    assert_eq!(device.store().get("head-support.bin").unwrap().unwrap(), before);
    assert_eq!(device.labels("support").unwrap().unwrap().len(), 2);

    // What is not a set of labels is refused before anything is sent.
    let mark = bench.fake.log().len();
    let label = |name: &str, description: &str| Label { label: name.into(), description: description.into(), examples: Vec::new() };
    let refused: Vec<Vec<Label>> = vec![
        vec![],
        vec![label("only", "One label is nothing to choose between.")],
        vec![label("twice", "A label."), label("twice", "The same label again.")],
        vec![label("", "A label with no name."), label("named", "A label.")],
        vec![label("bare", "  "), label("named", "A label.")],
    ];
    for labels in &refused {
        assert!(matches!(device.teach(&session, "support", labels, |_| {}), Err(Error::Unusable(_))), "{labels:?}");
    }
    // A name that could be something else's in the store.
    for name in ["", "../secret", "Support", "a b", "head.bin", &"x".repeat(65)] {
        assert!(matches!(device.teach(&session, name, &labels, |_| {}), Err(Error::Unusable(_))), "{name:?}");
        assert!(matches!(device.classify(&session, name, "a text", 1), Err(Error::Unusable(_))), "{name:?}");
        assert!(device.labels(name).is_err() && device.forget(name).is_err());
    }
    assert!(!sent_since(&bench.fake, mark));
    assert_eq!(device.store().get("head-support.bin").unwrap().unwrap(), before);
}

/// The tripwire and the budget, for this class as for the others. Three replies that do not
/// open retire the key of `vectors`: nothing is sealed or sent under it again, the set-up
/// draws another, and the labels the device was taught are still its own. And a request is
/// counted a text a page before it goes, so a key near its budget sends no request it
/// cannot count whole.
#[test]
fn three_failed_replies_or_the_budget_retire_the_key_and_nothing_more_is_sent() {
    let bench = Bench::new("p64");
    let mut memory = Memory::new();
    let (text, order, ..) = bench.to_sort()[0].clone();
    let (long, ..) = bench.to_sort().into_iter().find(|text| text.3 == 4).unwrap();
    let first_key = {
        let mut device = bench.device(&mut memory);
        let session = device.session(|_| {}).unwrap();
        device.teach(&session, "support", &bench.labels(), |_| {}).unwrap();
        device.store().get(&bench.key()).unwrap().unwrap()
    };
    // Each failure in a run of the program of its own, and of a text of its own: the count is
    // the store's.
    let short: Vec<String> = bench.to_sort().into_iter().filter(|text| text.3 == 1).map(|text| text.0).collect();
    for failed in 1..=FAILED_REPLIES {
        let mut device = bench.signed_in(&mut memory);
        let session = device.session(|_| {}).unwrap();
        let next = bench.script.borrow().texts;
        bench.script.borrow_mut().spoil = vec![(next, Spoil::OtherKey)];
        // The caller is told what it is told of any reply that does not open, whether or
        // not this one retired the key.
        assert_eq!(device.classify(&session, "support", &short[failed as usize - 1], 1).unwrap(), None);
        drop(device);
        let now = counted(&memory, &bench.count_name(&memory));
        assert_eq!((now.pages, now.failed), (9 + failed as u64, failed));
        assert_eq!(now.retired, (failed == FAILED_REPLIES).then_some(Retired::FailedReplies));
    }
    let mut device = bench.signed_in(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let mark = bench.fake.log().len();
    // (A server that takes no new keys, so that nothing renews this one.)
    bench.fake.state.borrow_mut().knobs.no_new_bundles = true;
    let refused = device.classify(&session, "support", &text, 1);
    assert!(matches!(&refused, Err(Error::KeyRetired(why)) if why.contains("3 replies") && why.contains("could not be renewed just now")), "{refused:?}");
    assert!(matches!(device.teach(&session, "more", &bench.labels(), |_| {}), Err(Error::KeyRetired(_))));
    assert!(!sent_since(&bench.fake, mark));
    bench.fake.state.borrow_mut().knobs.no_new_bundles = false;
    // The set-up: a new key for the class, and the head is still there.
    let mut told = Vec::new();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert!(told.iter().any(|p| matches!(p, Progress::KeyRetired(_))) && told.contains(&Progress::SecretMade), "{told:?}");
    assert_ne!(device.store().get(&bench.key()).unwrap().unwrap(), first_key);
    bench.give_answerer(device.store());
    let session = device.session(|_| {}).unwrap();
    assert_eq!(device.classify(&session, "support", &text, 1).unwrap().unwrap().label, order[0]);
    drop(device);
    assert_eq!(counted(&memory, &bench.count_name(&memory)), Tally { pages: 1, keys_before: 1, ..Tally::default() });

    // The budget. A key three pages from its end sorts a text of one window, and does not
    // send a text of four: the request is not sent in part, and the key is retired.
    let nearly = Tally { pages: PAGE_BUDGET - 3, keys_before: 1, ..Tally::default() };
    memory.put(&bench.count_name(&memory), &nearly.to_bytes()).unwrap();
    let mut device = bench.signed_in(&mut memory);
    let session = device.session(|_| {}).unwrap();
    assert!(device.classify(&session, "support", &text, 1).unwrap().is_some());
    let mark = bench.fake.log().len();
    let refused = device.classify(&session, "support", &long, 1);
    assert!(matches!(&refused, Err(Error::KeyRetired(why)) if why.contains("10000 pages")), "{refused:?}");
    assert!(!sent_since(&bench.fake, mark));
    drop(device);
    let now = counted(&memory, &bench.count_name(&memory));
    assert_eq!((now.pages, now.retired), (PAGE_BUDGET, Some(Retired::PageBudget)));
}

/// The class. An encoder's texts go under the key of `vectors` and no other class's, an
/// encoder's device does no other class's work and no other class's device does an
/// encoder's, and what a server calls a model's file does not change which it is.
#[test]
fn an_encoder_is_served_by_the_key_of_its_class_and_does_no_other_work() {
    let bench = Bench::new("p64");
    let chain = blindapi::crypto::Chain::parse(&bench.params).unwrap();
    let secret = blindapi::crypto::Secret::fresh(chain.n);
    let encoder = fixtures::model_bytes("p64");
    let tagger = support::bench::model_bytes();
    // Keys: an encoder's only for the class `vectors`, and only from an encoder's file.
    assert!(EncoderKeys::new(Class::Vectors, &bench.params, &encoder, &secret).is_ok());
    for class in [Class::Actions, Class::Spans] {
        let refused = EncoderKeys::new(class, &bench.params, &encoder, &secret).err().expect("keys of another class");
        assert!(refused.to_string().contains("`vectors`"), "{refused}");
    }
    assert!(EncoderKeys::new(Class::Vectors, &bench.params, &tagger, &secret).is_err());
    for class in Class::ALL {
        assert!(Keys::new(class, &bench.params, &encoder, &secret).is_err());
    }

    // An encoder's device reads no page and marks nothing in a text, and sends nothing to
    // say so.
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let mark = bench.fake.log().len();
    assert!(matches!(device.text(&session, "Maya Okafor lives in Leeds.", |_| {}), Err(Error::Unusable(why)) if why.contains("label")));
    let mut task = blindapi::Task::new("Sign in", Default::default());
    let mut look = blindapi::SnapshotAlone;
    assert!(matches!(device.step(&session, &mut task, "- textbox \"Email\" [ref=e1]", &mut look), Err(Error::Unusable(_))));
    assert!(!sent_since(&bench.fake, mark));
    drop(device);

    // A text model's device gives no text a label.
    let tacet = support::bench::Bench { fake: Fake::new("tacet-1", &bench.params, tagger.clone()), ..support::bench::Bench::new() };
    let mut memory = Memory::new();
    let mut device = Device::new(support::fake::BASE, &tacet.fake, &mut memory).unwrap();
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    device.set_up(|_| {}).unwrap();
    let session = device.session(|_| {}).unwrap();
    let mark = tacet.fake.log().len();
    assert!(matches!(device.teach(&session, "support", &bench.labels(), |_| {}), Err(Error::Unusable(why)) if why.contains("no text a label")));
    assert!(matches!(device.classify(&session, "support", "a text", 1), Err(Error::Unusable(_))));
    assert!(!sent_since(&tacet.fake, mark));
    drop(device);

    // A server that hands a tagger's file out as the encoder's, and an encoder's as the
    // text model's: the device is set up for neither, and seals nothing.
    for (release, file) in [("cascade-1", tagger), ("tacet-1", encoder)] {
        let fake = Fake::new(release, &bench.params, file);
        let mut memory = Memory::new();
        let mut device = Device::new(support::fake::BASE, &fake, &mut memory).unwrap();
        device.sign(blindapi::Token::new(support::fake::TOKEN));
        device.set_up(|_| {}).unwrap();
        let session = device.session(|_| {}).unwrap();
        let mark = fake.log().len();
        assert!(matches!(device.load(), Err(Error::Unusable(_))), "{release}");
        assert!(device.classify(&session, "support", "a text", 1).is_err());
        assert!(device.text(&session, "a text", |_| {}).is_err());
        assert!(!sent_since(&fake, mark));
    }

    // Labels taught with one model sort nothing for another: a head of the 128-token
    // model's, in the place of this device's.
    let other = {
        let longer = Bench::new("p128");
        let mut memory = Memory::new();
        let mut device = longer.device(&mut memory);
        let session = device.session(|_| {}).unwrap();
        assert!(device.teach(&session, "two", &longer.labels(), |_| {}).unwrap().kept);
        device.store().get("head-two.bin").unwrap().unwrap()
    };
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    device.store_mut().put("head-support.bin", &other).unwrap();
    let mark = bench.fake.log().len();
    assert!(matches!(device.classify(&session, "support", "a text", 1), Err(Error::NotSetUp(why)) if why.contains("another model")));
    device.store_mut().put("head-support.bin", b"not a head").unwrap();
    assert!(matches!(device.classify(&session, "support", "a text", 1), Err(Error::Store(_))));
    assert!(!sent_since(&bench.fake, mark));
}

/// Fails to compile if `$type` has any of the traits: each would be a way for the numbers of
/// a decryption to be read, copied, compared or written out.
macro_rules! has_none_of {
    ($type:ty: $($name:path),+ $(,)?) => {{
        $({
            trait Ambiguous<A> {
                fn it() {}
            }
            impl<T: ?Sized> Ambiguous<()> for T {}
            impl<T: ?Sized + $name> Ambiguous<u8> for T {}
            let _ = <$type as Ambiguous<_>>::it;
        })+
    }};
}

/// A caller trying to get the vector out. What the calls return is labels, counts and
/// flags, and the types a decryption lives in give no number to whoever holds one.
#[test]
fn nothing_of_a_vector_reaches_the_caller() {
    // The two things the calls return, field for field: adding one is a change to this
    // test. Words, counts of texts, and whether something happened.
    let bench = Bench::new("p64");
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let Taught { labels, taught, dropped, cut_short, kept } = device.teach(&session, "support", &bench.labels(), |_| {}).unwrap();
    let _: (Vec<String>, Vec<u32>, usize, usize, bool) = (labels, taught, dropped, cut_short, kept);
    let (text, ..) = &bench.to_sort()[0];
    let sorted = device.classify(&session, "support", text, 3).unwrap().unwrap();
    // Written out, a sorted text has no digit in it at all.
    let shown = format!("{sorted:?}");
    assert!(!shown.chars().any(|c| c.is_ascii_digit()), "{shown}");
    let Sorted { label, next, cut_short } = sorted;
    let _: (String, Vec<String>, bool) = (label, next, cut_short);
    // Sorted again, the text gets the same labels: the answer is the labels' order and
    // holds nothing of one decryption's own error.
    for _ in 0..2 {
        let again = device.classify(&session, "support", text, 3).unwrap().unwrap();
        assert_eq!(format!("{again:?}"), shown);
    }
    drop(device);

    // A vector and a head: not copied, compared, ordered, hashed, written out, serialised,
    // or read as the numbers they are.
    has_none_of!(Vector: Clone, PartialEq, PartialOrd, std::hash::Hash, std::fmt::Display, serde::Serialize,
        AsRef<[f64]>, std::borrow::Borrow<[f64]>, std::ops::Deref, std::ops::Index<usize>, IntoIterator, Into<Vec<f64>>, Default);
    has_none_of!(&'static Vector: IntoIterator, Into<Vec<f64>>);
    has_none_of!(Head: Clone, PartialEq, std::fmt::Display, serde::Serialize, AsRef<[f64]>, std::ops::Deref);
    has_none_of!(Examples: Clone, PartialEq, std::fmt::Debug, serde::Serialize, AsRef<[f64]>, std::ops::Deref);
    has_none_of!(VectorTask: Clone, serde::Serialize, std::fmt::Debug);
    has_none_of!(Teaching: Clone, serde::Serialize, std::fmt::Debug);
    has_none_of!(EncoderKeys: Clone, serde::Serialize, std::fmt::Debug);

    // Held by a caller who goes below the device's calls, a vector still says only how long
    // it is, and a head only its labels.
    let chain = blindapi::crypto::Chain::parse(&bench.params).unwrap();
    let secret = blindapi::crypto::Secret::from_bytes(&memory.get(&bench.key()).unwrap().unwrap(), chain.n).unwrap();
    let keys = EncoderKeys::new(Class::Vectors, &bench.params, &fixtures::model_bytes("p64"), &secret).unwrap();
    let mut task = VectorTask::new(&keys.model, &[text.as_str()]).unwrap();
    let (sealed, texts) = task.next(&keys, 8).unwrap().unwrap();
    let reply = (bench.fake.answerer.borrow_mut())(&sealed.body);
    let vectors = keys.open(texts, &reply);
    let shown = format!("{vectors:?}");
    assert_eq!(shown, "[Some(Vector(384 numbers that stay on the device))]");
    let head = Head::from_kept(&memory.get("head-support.bin").unwrap().unwrap()).unwrap();
    assert_eq!(format!("{head:?}"), format!("Head(3 labels for {})", keys.model.name));
    assert_eq!(head.nearest(vectors[0].as_ref().unwrap(), 99).len(), 3);
    // No error a caller can be given has a number of a decryption in it: the ones this
    // module makes are fixed words.
    let refused = task.next(&keys, 8).map(|_| ()).err();
    assert_eq!(refused, None);
}

/// Texts on their way when another program renews the key: the request that was caught is
/// sent once more under the new key, whole, and the ones answered before it are not. The
/// labels come out as they would have.
#[test]
fn a_request_of_texts_caught_by_a_key_change_is_sent_once_more() {
    use std::cell::Cell;
    use support::shared::{program, renewed_by_another, Between, Shared};
    let bench = Bench::new("p64");
    let store = Shared::default();
    program(&bench.fake, &store, None).set_up(|_| {}).unwrap();
    bench.give_answerer(&store);
    let submitted = Cell::new(0);
    let between = Between::new(&bench.fake, "/submit/", || {
        submitted.set(submitted.get() + 1);
        // While the last of the teaching's requests is on its way, and then a text's.
        if submitted.get() >= 2 {
            assert_eq!(renewed_by_another(&bench.fake, &store, None, &bench.count_name(&store)), Ok(blindapi::Renewed::Done));
            bench.give_answerer(&store);
        }
    });
    let mut device = Device::new(support::fake::BASE, &between, store.clone()).unwrap();
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    let session = device.session(|_| {}).unwrap();
    // Examples enough, by saying each of them many times, that they go in two requests.
    let mut labels = bench.labels();
    let sent = |labels: &[Label]| labels.iter().map(|label| label.examples.len() + 1).sum::<usize>();
    let texts = 16 + 5; // (the service takes 16 a request)
    while sent(&labels) < texts {
        let again = labels[0].examples[0].clone();
        labels[0].examples.push(again);
    }
    between.times.set(2);
    let taught = device.teach(&session, "support", &labels, |_| {}).unwrap();
    assert!(taught.kept && taught.dropped == 0);
    // Every text reached the answerer once: the first request under the old key, the second
    // under the new one (its first sending was ended before the answerer had it).
    let requests: Vec<usize> = bench.script.borrow().requests.iter().map(|(_, texts)| texts.len()).collect();
    assert_eq!((requests.len(), requests.iter().sum::<usize>()), (2, texts));
    let counted = || Tally { key: None, ..Tally::read(store.get(&bench.count_name(&store)).unwrap().as_deref()) };
    assert_eq!(counted(), Tally { pages: requests[1] as u64, keys_before: 1, ..Tally::default() });

    let (text, order, ..) = bench.to_sort()[0].clone();
    between.times.set(1);
    assert_eq!(device.classify(&session, "support", &text, 1).unwrap().unwrap().label, order[0]);
    assert_eq!(counted(), Tally { pages: 1, keys_before: 2, ..Tally::default() });
}

/// What a call can refuse by itself it refuses before anything is asked of the service, so
/// that nobody opens a session for it: the checks, and the calls that begin with them.
#[test]
fn what_a_call_refuses_by_itself_is_known_without_a_session() {
    let bench = Bench::new("p64");
    let mut memory = Memory::new();
    // Not set up, and not signed in.
    let mut device = Device::new(support::fake::BASE, &bench.fake, &mut memory).unwrap();
    assert!(matches!(device.check_text("a text"), Err(Error::NotSetUp(_))));
    assert!(matches!(device.check_classify("support", "a text"), Err(Error::NotSetUp(why)) if why.contains("no labels were taught as `support`")));
    assert_eq!(device.session(|_| {}).err(), Some(Error::NotSignedIn));
    assert_eq!(device.open_session().err(), Some(Error::NotSignedIn));
    assert!(bench.fake.log().is_empty());
    drop(device);
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    device.teach(&session, "support", &bench.labels(), |_| {}).unwrap();
    // With the key in use, and with a key that can be used no more: what a caller gave is
    // read all the same, and the key is not renewed for it.
    for retired in [false, true] {
        if retired {
            let spent = Tally { pages: PAGE_BUDGET, retired: Some(Retired::PageBudget), ..Tally::default() };
            let name = bench.count_name(device.store());
            device.store_mut().put(&name, &spent.to_bytes()).unwrap();
        }
        let mut device = bench.signed_in(device.store_mut());
        let mark = bench.fake.log().len();
        assert_eq!(device.check_teach("support", &bench.labels()), Ok(()));
        assert_eq!(device.check_classify("support", "a text"), Ok(()));
        let one = &bench.labels()[..1];
        let empty = [bench.labels()[0].clone(), Label { label: "other".into(), description: " ".into(), examples: vec![] }];
        let refused = [
            (device.check_teach("a name", &bench.labels()), device.teach(&session, "a name", &bench.labels(), |_| {}).err(), "cannot name a set"),
            (device.check_teach("support", one), device.teach(&session, "support", one, |_| {}).err(), "2 to 1024 labels"),
            (device.check_teach("support", &empty), device.teach(&session, "support", &empty, |_| {}).err(), "neither a description nor an example"),
            (device.check_classify("another", "a text"), device.classify(&session, "another", "a text", 1).err(), "no labels were taught as `another`"),
            (device.check_text("a text"), device.text(&session, "a text", |_| {}).err(), "marks nothing in a text"),
            (device.check_embed("a text"), device.embed(&session, "a text").err(), "`embeddings`"),
        ];
        for (check, call, said) in refused {
            let why = check.expect_err(said);
            assert!(why.to_string().contains(said), "{why}");
            assert_eq!(call, Some(why));
        }
        assert_eq!(bench.fake.since(mark), Vec::<String>::new());
    }
}

/// Where the model's file says at which place in the chain its reply rests, a reply at
/// another of the chain's scales is none, though the numbers in it are right.
#[test]
fn a_reply_is_opened_at_the_place_the_file_names() {
    let scale = 1_099_511_627_776u64;
    // A chain with a list of scales, the second of which is a fresh ciphertext's.
    let params = support::chain(4, 1, 2, "") + &format!("scales {} {scale} {}\n", scale + 50_000, scale + 90_000);
    blindapi::crypto::chain::allow_made_up(&params);
    let chain = blindapi::crypto::Chain::parse(&params).unwrap();
    let secret = blindapi::crypto::Secret::fresh(chain.n);
    let sealer = blindapi::crypto::Sealer::new(std::sync::Arc::new(chain), &secret).unwrap();
    let (model, fixture) = fixtures::set("p64");
    let window = &fixture["texts"][0]["windows"][0];
    let row = fixtures::reply_rows(&model, &fixtures::floats(window["reply"].as_str().unwrap())).remove(0);
    let mut reply = Vec::new();
    sealer.seal(&row).unwrap().write(&mut reply).unwrap();
    for (place, opens) in [(None, true), (Some(1.0), true), (Some(2.0), false), (Some(40.0), false)] {
        let said: Vec<(&str, f64)> = place.map(|place| ("reply_place", place)).into_iter().collect();
        let file = support::model_support::with_constants(&fixtures::model_bytes("p64"), None, &said);
        let keys = EncoderKeys::new(Class::Vectors, &params, &file, &secret).unwrap();
        assert_eq!(keys.model.reply_place, place.map(|place| place as usize));
        assert_eq!(keys.open(1, &reply)[0].is_some(), opens, "{place:?}");
    }
}

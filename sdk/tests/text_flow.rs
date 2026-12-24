//! A text through the library with no network: the service in memory of `flow.rs`, a model
//! that reads text, and real ciphertexts. The test's answerer opens each window with the
//! device's own key (which no real answerer has), finds it among the reference's windows by
//! its row of numbers, and seals the reference's reply. What comes back has to be the
//! spans the reference has for the text (the text half's fixture).

mod support;

use blindapi::page::model::ClientModel;
use blindapi::store::Memory;
use blindapi::{Device, Error, Progress, Store, TextProgress, TextTask, Units};
use support::fake::{self, Fake};
use support::texts::text_support::{allowing_two, fixture, outside_agrees, Set};
use support::texts::{answerer, Bench, ONE_WINDOW};

#[test]
fn texts_come_back_as_the_spans_the_reference_has() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let (mut windows, mut spans) = (0, 0);
    for case in &bench.texts {
        let text = case["text"].as_str().unwrap();
        let wanted = case["windows"].as_array().unwrap().len();
        let mark = bench.fake.log().len();
        let mut heard = Vec::new();
        let found = device
            .text(&session, text, |progress| heard.push(progress))
            .unwrap();
        assert_eq!(
            found.json(text, Units::Chars)["spans"],
            case["spans"],
            "{text:?}"
        );
        assert!(found.complete() && found.dropped == 0 && found.parts == wanted);
        // A page of one ciphertext a window, in order, and nothing else.
        assert_eq!(
            bench.fake.since(mark),
            ONE_WINDOW.repeat(wanted),
            "{text:?}"
        );
        let told: Vec<TextProgress> = (0..=wanted)
            .map(|answered| TextProgress {
                answered,
                parts: wanted,
            })
            .collect();
        assert_eq!(heard, told);
        windows += wanted;
        spans += found.spans.len();
    }
    assert_eq!(bench.script.borrow().pages, windows);
    println!("{} texts, {windows} windows through real ciphertexts, {spans} spans as the reference has them", bench.texts.len());
}

/// A model file that lets a ciphertext carry two rows: a text's windows go two to a page, the
/// last alone when their number is odd, and the spans are the ones the reference has.
#[test]
fn two_windows_share_a_ciphertext_where_the_model_file_allows() {
    let bench = Bench::with(allowing_two(
        std::fs::read(fixture("client-model.bin")).unwrap(),
    ));
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let (mut windows, mut pages, mut spans) = (0, 0, 0);
    for case in &bench.texts {
        let text = case["text"].as_str().unwrap();
        let wanted = case["windows"].as_array().unwrap().len();
        let mark = bench.fake.log().len();
        let mut heard = Vec::new();
        let found = device
            .text(&session, text, |progress| heard.push(progress))
            .unwrap();
        assert_eq!(
            found.json(text, Units::Chars)["spans"],
            case["spans"],
            "{text:?}"
        );
        assert!(found.complete() && found.dropped == 0 && found.parts == wanted);
        // Half the pages, each still one ciphertext, in order, and nothing else.
        assert_eq!(
            bench.fake.since(mark),
            ONE_WINDOW.repeat(wanted.div_ceil(2)),
            "{text:?}"
        );
        assert_eq!(heard.last().unwrap().answered, wanted);
        windows += wanted;
        pages += wanted.div_ceil(2);
        spans += found.spans.len();
    }
    assert_eq!(bench.script.borrow().pages, pages);
    assert!(pages < windows);
    println!("{windows} windows in {pages} ciphertexts, {spans} spans as the reference has them");
}

#[test]
fn a_window_answered_under_another_key_is_unchecked_and_nothing_on_the_wire_differs() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let case = bench.longest();
    let text = case["text"].as_str().unwrap();
    let wanted = case["windows"].as_array().unwrap().len();

    // The text as it should come back, for what its requests look like.
    let mark = bench.fake.log().len();
    let whole = device.text(&session, text, |_| {}).unwrap();
    let good_wire = bench.fake.since(mark);
    assert_eq!(good_wire, ONE_WINDOW.repeat(wanted));
    assert!(whole.complete());

    // The same text, with the fourth window's reply made under a key that is not the device's.
    let (mark, before) = (bench.fake.log().len(), bench.script.borrow().pages);
    bench.script.borrow_mut().wrong_key = Some(before + 3);
    let mut heard = Vec::new();
    let found = device
        .text(&session, text, |progress| heard.push(progress))
        .unwrap();
    // Every window was still sent, once, and the requests are those of any text this long:
    // no second try, no report, nothing left out after it.
    assert_eq!(bench.fake.since(mark), good_wire);
    assert_eq!(bench.script.borrow().pages, before + wanted);
    assert_eq!(
        heard.len(),
        wanted + 1,
        "progress says nothing of what opened"
    );
    // What the caller sees: one stretch that nobody checked, and everything outside it.
    assert!(!found.complete());
    assert_eq!(
        (found.dropped, found.parts, found.unchecked.len()),
        (1, wanted, 1)
    );
    let (from, to) = found.unchecked[0];
    assert!(
        to - from > 50 && from > 0 && to < text.len(),
        "the stretch is {from}..{to}"
    );
    let chars = |byte: usize| Units::Chars.of(text, byte);
    let said = found.json(text, Units::Chars);
    let all = whole.json(text, Units::Chars);
    outside_agrees(&said["spans"], &all["spans"], chars(from), chars(to)).unwrap();
    let redacted = found.redacted(text);
    assert!(redacted.contains("[unchecked]") && !redacted.contains(&text[from..to]));
    let plain = found.json(text, Units::Chars);
    assert_eq!(
        (plain["complete"].clone(), plain["dropped"].clone()),
        (false.into(), 1.into())
    );
    // And a text after it goes through as any other. (The same one comes back as it was, and
    // is not sent: `asked_again_texts.rs`.)
    bench.script.borrow_mut().wrong_key = None;
    let other = bench.texts.iter().find(|other| other["text"] != case["text"]).unwrap()["text"].as_str().unwrap();
    assert!(device.text(&session, other, |_| {}).unwrap().complete());
}

/// The models that look both ways, Heron (the entity model) among them, each with one window
/// a ciphertext and with two: every text of its fixture through real ciphertexts comes back
/// as the spans the reference has, and every window is sent whole.
#[test]
fn models_that_look_both_ways_come_back_as_the_spans_the_reference_has() {
    // (Tests at the full ring are kept few: one window a ciphertext for the entity model alone.)
    for (set, paired) in [
        (Set::TacetBothWays, true),
        (Set::HeronBothWays, false),
        (Set::HeronBothWays, true),
    ] {
        {
            let bench = Bench::set(set, paired);
            let mut memory = Memory::new();
            let mut device = bench.device(&mut memory);
            assert_eq!(device.release().unwrap(), format!("{}-1", bench.name));
            let session = device.session(|_| {}).unwrap();
            let (mut windows, mut pages, mut spans) = (0, 0, 0);
            for case in &bench.texts {
                let text = case["text"].as_str().unwrap();
                let wanted = case["windows"].as_array().unwrap().len();
                let mark = bench.fake.log().len();
                let found = device.text(&session, text, |_| {}).unwrap();
                assert_eq!(
                    found.json(text, Units::Chars)["spans"],
                    case["spans"],
                    "{set:?}: {text:?}"
                );
                assert!(found.complete() && found.dropped == 0 && found.parts == wanted);
                let sent = if paired { wanted.div_ceil(2) } else { wanted };
                assert_eq!(bench.fake.since(mark), ONE_WINDOW.repeat(sent), "{text:?}");
                windows += wanted;
                pages += sent;
                spans += found.spans.len();
            }
            assert_eq!(bench.script.borrow().pages, pages);
            assert!(windows >= 24 && spans >= 35 && (pages < windows) == paired);
            println!("{set:?}: {windows} windows in {pages} ciphertexts, {spans} spans as the reference has them");
        }
    }
}

/// Heron's guarantee is Tacet's: a stretch whose reply did not open is told as unchecked,
/// never as text with no entity in it, and the requests are those of any text that long.
/// With two windows a ciphertext a reply under another key leaves both of its windows
/// unchecked, as one stretch.
#[test]
fn a_reply_under_another_key_leaves_an_entity_text_unchecked_there() {
    for paired in [false, true] {
        let bench = Bench::set(Set::HeronBothWays, paired);
        let mut memory = Memory::new();
        let mut device = bench.device(&mut memory);
        let session = device.session(|_| {}).unwrap();
        // The fixture's text of the most entities that takes several windows.
        let case = bench
            .texts
            .iter()
            .filter(|t| t["windows"].as_array().unwrap().len() >= 3)
            .max_by_key(|t| t["spans"].as_array().unwrap().len())
            .unwrap();
        let text = case["text"].as_str().unwrap();
        let wanted = case["windows"].as_array().unwrap().len();
        let mark = bench.fake.log().len();
        let whole = device.text(&session, text, |_| {}).unwrap();
        let good_wire = bench.fake.since(mark);
        assert!(whole.complete() && !whole.spans.is_empty());

        let (mark, before) = (bench.fake.log().len(), bench.script.borrow().pages);
        bench.script.borrow_mut().wrong_key = Some(before);
        let found = device.text(&session, text, |_| {}).unwrap();
        bench.script.borrow_mut().wrong_key = None;
        assert_eq!(bench.fake.since(mark), good_wire, "no second try, no report");
        let lost = if paired { 2 } else { 1 };
        assert_eq!((found.dropped, found.parts, found.unchecked.len()), (lost, wanted, 1));
        assert!(!found.complete());
        let (from, to) = found.unchecked[0];
        assert!(from == 0 && to > 50 && to < text.len(), "the stretch is {from}..{to}");
        // Nothing is said of the stretch, and what is said outside it is the whole reading's.
        let chars = |byte: usize| Units::Chars.of(text, byte);
        let (said, all) = (found.json(text, Units::Chars), whole.json(text, Units::Chars));
        let kept = outside_agrees(&said["spans"], &all["spans"], chars(from), chars(to)).unwrap();
        assert!(kept < whole.spans.len());
        assert!(found.redacted(text).starts_with("[unchecked]"));
        assert_eq!(said["complete"], false);
    }
}

/// A reply is held to the answer of the layout it was asked in (the fixtures say
/// what each layout is answered with). A model file that allows both (`carries` 3): the windows go two to a ciphertext, and a last odd one, or a text's
/// only one, goes alone with its first normalisation and is answered as that request is. A
/// file that allows the normalisation alone (`carries` 2): every window goes alone with its
/// own. For every model, every text's spans are the reference's for that layout.
#[test]
fn a_window_alone_goes_with_its_normalisation_where_the_model_file_allows() {
    for set in Set::ALL {
        for (carried, spans) in [(3, "spans_norm_last"), (2, "spans_norm")] {
            // The two numbers of the normalisation are made up here: the test
            // checks that the half it was sent is the device's own.
            let bench = Bench::of(set, support::allowing(&set.model_bytes(), carried, 1e-6, 4.0));
            let mut memory = Memory::new();
            let mut device = bench.device(&mut memory);
            let session = device.session(|_| {}).unwrap();
            let (mut windows, mut pages, mut alone, mut others) = (0, 0, 0, 0);
            // A text of each number of windows the fixture has, and every text this layout
            // is answered otherwise for (the text crate's own test reads all of them).
            let mut seen = std::collections::BTreeSet::new();
            for case in &bench.texts {
                let wanted = case["windows"].as_array().unwrap().len();
                if wanted == 0 || (!seen.insert(wanted) && case[spans] == case["spans"]) {
                    continue;
                }
                let text = case["text"].as_str().unwrap();
                let mark = bench.fake.log().len();
                let found = device.text(&session, text, |_| {}).unwrap();
                assert_eq!(found.json(text, Units::Chars)["spans"], case[spans], "{set:?}, carries {carried}: {text:?}");
                assert!(found.complete() && found.parts == wanted);
                let (sent, normed) = match carried {
                    3 => (wanted.div_ceil(2), wanted % 2),
                    _ => (wanted, wanted),
                };
                assert_eq!(bench.fake.since(mark), ONE_WINDOW.repeat(sent));
                windows += wanted;
                pages += sent;
                alone += normed;
                others += usize::from(case[spans] != case["spans"]);
            }
            assert!(seen.len() >= 3 && alone >= 1, "{set:?}: {seen:?}, {alone} alone");
            assert_eq!((bench.script.borrow().pages, bench.script.borrow().normed), (pages, alone));
            println!("{set:?}, carries {carried}: {windows} windows in {pages} ciphertexts, {alone} of them a window alone with its normalisation; {others} texts' spans are others than with none sent");
        }
    }
}

/// A text's pages and its windows that did not open are counted under the text models' key
/// (`sdk/src/tally.rs`): a page for each ciphertext sent, a failed reply for each window
/// that did not open and none for the window that shared its ciphertext and did. At the
/// third the key is retired: the text in hand stops there with an error that says why, and
/// no window of any text goes out under that key again.
#[test]
fn a_texts_windows_that_do_not_open_are_counted_and_the_third_retires_the_key() {
    let bench = Bench::set(Set::Tacet, true);
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let case = bench.longest();
    let text = case["text"].as_str().unwrap();
    let pages = case["windows"].as_array().unwrap().len().div_ceil(2) as u64;
    let name = support::count_name_in(device.store(), blindapi::Class::Spans, &bench.params);
    let counted = |device: &Device<&Fake, &mut Memory>| {
        blindapi::Tally::read(device.store().get(&name).unwrap().as_deref())
    };
    assert!(device.text(&session, text, |_| {}).unwrap().complete());
    assert_eq!((counted(&device).pages, counted(&device).failed), (pages, 0));
    // Two texts with one window each that does not open: the text comes back with that
    // stretch unchecked, as before, and the key has two against it.
    for failed in 1..=2 {
        let before = bench.script.borrow().pages;
        bench.script.borrow_mut().garbled_second = Some(before + 1);
        // (The second time by hand: a text that came back incomplete is not sent again.)
        let found = match failed {
            1 => device.text(&session, text, |_| {}),
            _ => device.text_again_by_hand(&session, text, |_| {}),
        }
        .unwrap();
        assert_eq!(found.dropped, 1);
        let now = counted(&device);
        assert_eq!((now.pages, now.failed, now.retired), ((1 + failed) * pages, failed as u32, None));
    }
    // The third: the text stops at the page after it, and says why.
    let (mark, before) = (bench.fake.log().len(), bench.script.borrow().pages);
    bench.script.borrow_mut().garbled_second = Some(before);
    let stopped = device.text_again_by_hand(&session, text, |_| {});
    bench.script.borrow_mut().garbled_second = None;
    assert!(matches!(&stopped, Err(Error::KeyRetired(why)) if why.contains("3 replies")), "{stopped:?}");
    assert_eq!(bench.script.borrow().pages, before + 1, "one page went, and none after it");
    assert_eq!(bench.fake.since(mark).iter().filter(|call| call.ends_with("/pages/")).count(), 1);
    assert_eq!(counted(&device).retired, Some(blindapi::Retired::FailedReplies));
    // Nothing of a text goes out under that key again.
    let mark = bench.fake.log().len();
    bench.fake.state.borrow_mut().knobs.no_new_bundles = true;
    assert!(matches!(device.text(&session, text, |_| {}), Err(Error::KeyRetired(_))));
    assert_eq!(bench.fake.since(mark), ["GET /api/blindapi/release/", "POST /api/blindapi/bundles/"], "the next key's bundle was asked for and refused; nothing else");
}

/// Two windows that shared a ciphertext are judged each by its own rows of the reply: when
/// the second's are not scores, the first is read as it came and only the second's stretch
/// is unchecked. Nothing is sent again and the requests are those of any text that long.
#[test]
fn of_two_windows_in_a_ciphertext_one_may_open_and_the_other_not() {
    for set in [Set::Tacet, Set::TacetBothWays, Set::HeronBothWays] {
        let bench = Bench::set(set, true);
        let mut memory = Memory::new();
        let mut device = bench.device(&mut memory);
        let session = device.session(|_| {}).unwrap();
        let case = bench.longest();
        let text = case["text"].as_str().unwrap();
        let wanted = case["windows"].as_array().unwrap().len();
        let mark = bench.fake.log().len();
        let whole = device.text(&session, text, |_| {}).unwrap();
        let good_wire = bench.fake.since(mark);
        assert!(whole.complete());

        // The second page holds the text's third and fourth windows.
        let (mark, before) = (bench.fake.log().len(), bench.script.borrow().pages);
        bench.script.borrow_mut().garbled_second = Some(before + 1);
        let found = device.text(&session, text, |_| {}).unwrap();
        bench.script.borrow_mut().garbled_second = None;
        assert_eq!(bench.fake.since(mark), good_wire, "{set:?}");
        assert_eq!((found.dropped, found.parts, found.unchecked.len()), (1, wanted, 1));
        // The stretch is the fourth window's own tokens and no more.
        let model = ClientModel::from_bytes(&bench.model).unwrap();
        let reading = blindapi::text::Reading::new(&model, text).unwrap();
        let fourth = reading.windows[3];
        assert_eq!(
            found.unchecked[0],
            (reading.ranges[fourth.first - 1].1, reading.ranges[fourth.last].0),
            "{set:?}"
        );
        let (from, to) = found.unchecked[0];
        let chars = |byte: usize| Units::Chars.of(text, byte);
        let (said, all) = (found.json(text, Units::Chars), whole.json(text, Units::Chars));
        match outside_agrees(&said["spans"], &all["spans"], chars(from), chars(to)) {
            Ok(_) => {}
            // (The letter is of personal details: the entity model may find none there.)
            Err(why) => assert!(why.contains("held no personal information") && set == Set::HeronBothWays, "{set:?}: {why}"),
        }
    }
}

#[test]
fn a_text_too_long_is_refused_before_anything_is_sent() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let text = bench.longest()["text"].as_str().unwrap();
    let model = ClientModel::load(fixture("client-model.bin")).unwrap();
    let mark = bench.fake.log().len();
    let refused = TextTask::with_limit(&model, text, 8)
        .err()
        .expect("nine parts are more than eight");
    assert!(
        matches!(&refused, Error::Unusable(why) if why.contains("9 parts") && !why.contains("Marguerite")),
        "{refused}"
    );
    // A limit it fits goes through, with the task in the caller's hands.
    let mut task = TextTask::with_limit(&model, text, 9).unwrap();
    assert_eq!(task.parts(), 9);
    assert!(bench.fake.since(mark).is_empty());
    assert!(device
        .text_task(&session, &mut task, |_| {})
        .unwrap()
        .complete());
    // A text with nothing in it sends nothing.
    let mark = bench.fake.log().len();
    let found = device.text(&session, "", |_| {}).unwrap();
    assert!(found.complete() && found.parts == 0 && bench.fake.since(mark).is_empty());
}

#[test]
fn a_model_that_reads_pages_does_not_take_a_text() {
    let form = std::fs::read(support::fixture("client-model.bin")).unwrap();
    let model = ClientModel::from_bytes(&form).unwrap();
    let refused = TextTask::new(&model, "Hi, I'm Dana Whitfield.")
        .err()
        .expect("a form model");
    assert!(
        matches!(&refused, Error::Unusable(why) if !why.contains("Dana")),
        "{refused}"
    );
}

/// One secret key for a class of model. A device set up for the
/// form model has that class's key and bundle. The text model is another class: it gets a
/// secret key of its own, drawn anew, and a bundle of its own beside the first, which
/// stays. The entity model is the text model's class: no key is made or sent for it.
#[test]
fn a_model_of_another_class_has_a_key_and_a_bundle_of_its_own_and_one_of_the_same_class_shares() {
    // The service has the form model, the text model and the entity model in service, on
    // one chain; the device is first set up for the form model.
    let bench = Bench::new();
    let form = std::fs::read(support::fixture("client-model.bin")).unwrap();
    let text_model = std::mem::replace(&mut bench.fake.state.borrow_mut().model, form);
    bench.fake.state.borrow_mut().release = "scribe-1".into();
    let entities = Set::HeronBothWays.model_bytes();
    let others = [("tacet", ("tacet-1", text_model)), ("heron", ("heron-1", entities))];
    for (name, (release, model)) in others {
        let also = (release.to_string(), model);
        bench.fake.state.borrow_mut().others.insert(name.into(), also);
    }
    bench.fake.turn_to("actions");
    let mut memory = Memory::new();
    {
        let mut device = Device::new(fake::BASE, &bench.fake, &mut memory).unwrap();
        device.sign(blindapi::Token::new(fake::TOKEN));
        device.set_up(|_| {}).unwrap();
        assert_eq!(device.release().unwrap(), "scribe-1");
    }
    let sent = bench.fake.state.borrow().parts_received.clone();
    let forms_bundle = bench.fake.current_id().unwrap();
    assert!(!sent.is_empty());
    let forms_secret = memory
        .get(&support::secret_name(&bench.params))
        .unwrap()
        .unwrap();

    // Then the text model, on the same chain, the same store, the same account: another
    // class. A key is made and a bundle sent, and nothing is replaced.
    let mut device = Device::new(fake::BASE, &bench.fake, &mut memory)
        .unwrap()
        .for_model("tacet");
    device.sign(blindapi::Token::new(fake::TOKEN));
    let mut told = Vec::new();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert!(told.contains(&Progress::Release("tacet-1".into())));
    assert!(told.contains(&Progress::SecretMade), "{told:?}");
    assert!(told.iter().any(|p| matches!(p, Progress::Uploading { sent, of } if sent == of)));
    assert!(!told.iter().any(|p| matches!(p, Progress::Replaces(_))), "{told:?}");
    let spans_name = support::secret_name_in(blindapi::Class::Spans, &bench.params);
    let secret = device.store().get(&spans_name).unwrap().unwrap();
    assert_ne!(secret, forms_secret, "a class's key is its own, not another's under a new name");
    assert_eq!(
        device.store().get(&support::secret_name(&bench.params)).unwrap().unwrap(),
        forms_secret
    );
    // The account has a bundle a class, each made from its class's key.
    let spans_bundle = bench.fake.current_id().unwrap();
    assert_ne!(spans_bundle, forms_bundle);
    let spans_keys = bench.fake.bundle().unwrap();
    bench.fake.turn_to("actions");
    assert_eq!(bench.fake.current_id().unwrap(), forms_bundle);
    assert_ne!(bench.fake.bundle().unwrap(), spans_keys);
    bench.fake.turn_to("spans");
    // Each model's own files are kept apart, and each class's note of its bundle.
    for name in [
        "client-model.bin",
        "release.json",
        "tacet-client-model.bin",
        "tacet-release.json",
        "tacet-params.txt",
        "actions-upload.json",
        "spans-upload.json",
    ] {
        assert!(
            device.store().get(name).unwrap().is_some(),
            "{name} is not kept"
        );
    }
    assert_eq!(device.release().unwrap(), "tacet-1");

    // A text goes through on the keys of its class.
    let model = ClientModel::load(fixture("client-model.bin")).unwrap();
    *bench.fake.answerer.borrow_mut() = answerer(&bench.params, &secret, model, bench.script.clone());
    let session = device.session(|_| {}).unwrap();
    let case = &bench.texts[2];
    let text = case["text"].as_str().unwrap();
    let found = device.text(&session, text, |_| {}).unwrap();
    assert_eq!(found.json(text, Units::Chars)["spans"], case["spans"]);
    device.end(&session).unwrap();

    // The entity model is the text model's class: its files are fetched, and no key is
    // made or sent.
    let sent = bench.fake.state.borrow().parts_received.clone();
    let mut device = Device::new(fake::BASE, &bench.fake, &mut memory)
        .unwrap()
        .for_model("heron");
    device.sign(blindapi::Token::new(fake::TOKEN));
    told.clear();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert!(told.contains(&Progress::Release("heron-1".into())));
    let made = |p: &Progress| {
        matches!(
            p,
            Progress::MakingKeys { .. }
                | Progress::Uploading { .. }
                | Progress::SecretMade
                | Progress::Replaces(_)
        )
    };
    assert!(
        !told.iter().any(made),
        "no key is made or sent for a second model of the class: {told:?}"
    );
    assert_eq!(bench.fake.state.borrow().parts_received, sent);
    assert_eq!(bench.fake.current_id().unwrap(), spans_bundle);
    assert_eq!(device.store().get(&spans_name).unwrap().unwrap(), secret);
    let secrets = |memory: &Memory| memory.names().iter().filter(|name| name.starts_with("secret-")).count();
    assert_eq!(secrets(device.store()), 2, "one key a class, and two classes");

    // A model the service does not have is not there, and nothing is made for it; a model
    // the library does not know has no class, so nothing is so much as asked.
    let mut other = Device::new(fake::BASE, &bench.fake, &mut memory)
        .unwrap()
        .for_model("cascade");
    other.sign(blindapi::Token::new(fake::TOKEN));
    assert_eq!(other.set_up(|_| {}).err(), Some(Error::NotFound));
    let mark = bench.fake.log().len();
    let mut unknown = other.for_model("skim");
    assert!(matches!(unknown.set_up(|_| {}), Err(Error::Unusable(why)) if why.contains("skim")));
    assert_eq!(bench.fake.since(mark), Vec::<String>::new());
    assert_eq!(bench.fake.state.borrow().parts_received, sent);
    assert_eq!(secrets(&memory), 2);
}

/// A long text with another program's key renewal in the middle of it: the page that was
/// caught is sent once more under the new key, the pages before it are not, and the text
/// comes back whole, as the spans the reference has.
#[test]
fn a_page_of_a_text_caught_by_a_key_change_is_sent_once_more() {
    use std::cell::Cell;
    use support::shared::{program, renewed_by_another, Between, Shared};
    let bench = Bench::set(Set::Tacet, true);
    let store = Shared::default();
    let model = Some(bench.name);
    program(&bench.fake, &store, model).set_up(|_| {}).unwrap();
    let give_answerer = || {
        let secret = store.get(&support::secret_name_in(blindapi::Class::Spans, &bench.params)).unwrap().unwrap();
        *bench.fake.answerer.borrow_mut() = answerer(&bench.params, &secret, ClientModel::from_bytes(&bench.model).unwrap(), bench.script.clone());
    };
    give_answerer();
    let count = || support::count_name_in(&store, blindapi::Class::Spans, &bench.params);
    let case = bench.longest();
    let pages = case["windows"].as_array().unwrap().len().div_ceil(2);
    assert!(pages >= 2);
    let submitted = Cell::new(0);
    let between = Between::new(&bench.fake, "/submit/", || {
        submitted.set(submitted.get() + 1);
        if submitted.get() == 2 {
            assert_eq!(renewed_by_another(&bench.fake, &store, model, &count()), Ok(blindapi::Renewed::Done));
            give_answerer();
        }
    });
    let mut device = Device::new(fake::BASE, &between, store.clone()).unwrap().for_model(bench.name);
    device.sign(blindapi::Token::new(fake::TOKEN));
    let session = device.session(|_| {}).unwrap();
    between.times.set(2);
    let text = case["text"].as_str().unwrap();
    let found = device.text(&session, text, |_| {}).unwrap();
    assert!(found.complete() && found.dropped == 0);
    assert_eq!(found.json(text, Units::Chars)["spans"], case["spans"]);
    assert_eq!(bench.script.borrow().pages, pages, "each page reached the answerer once");
    let counted = blindapi::Tally::read(store.get(&count()).unwrap().as_deref());
    assert_eq!((counted.pages, counted.failed, counted.keys_before), (pages as u64 - 1, 0, 1));
}

/// A page of a text may carry two windows, and each may fail: while it is on its way, the count holds
/// two failures for it that are not settled yet, so that a reply lost on the way (the program stopped)
/// counts as both once it is old, and requests sent beside it are held to them.
#[test]
fn a_page_of_a_text_on_its_way_holds_two_failures_on_the_count() {
    struct Spy<'a> {
        fake: &'a Fake,
        store: support::shared::Shared,
        name: String,
        seen: std::cell::RefCell<Vec<u32>>,
    }
    impl blindapi::transport::Transport for Spy<'_> {
        fn send(&self, request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
            if request.url.ends_with("/pages/") {
                let now = blindapi::Tally::read(self.store.get(&self.name).unwrap().as_deref());
                self.seen.borrow_mut().push(now.opening.iter().map(|one| one.of).sum());
            }
            self.fake.send(request)
        }
    }
    let bench = Bench::set(Set::Tacet, true);
    let mut memory = Memory::new();
    drop(bench.device(&mut memory));
    let mut shared = support::shared::Shared::default();
    for name in memory.names() {
        shared.put(name, &memory.get(name).unwrap().unwrap()).unwrap();
    }
    let name = support::count_name_in(&shared, blindapi::Class::Spans, &bench.params);
    let spy = Spy { fake: &bench.fake, store: shared.clone(), name: name.clone(), seen: Default::default() };
    let mut device = Device::new(fake::BASE, &spy, shared.clone()).unwrap().for_model(bench.name);
    device.sign(blindapi::Token::new(fake::TOKEN));
    let session = device.session(|_| {}).unwrap();
    let text = bench.longest()["text"].as_str().unwrap();
    assert!(device.text(&session, text, |_| {}).unwrap().complete());
    let seen = spy.seen.borrow().clone();
    assert!(!seen.is_empty() && seen.iter().all(|&of| of == 2), "{seen:?}");
    let after = blindapi::Tally::read(shared.get(&name).unwrap().as_deref());
    assert_eq!((after.failed, after.opening.len()), (0, 0), "{after:?}");
}

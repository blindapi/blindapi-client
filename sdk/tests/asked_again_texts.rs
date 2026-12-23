//! A text whose result came back incomplete is not sent again under the same key: asked
//! again, the device gives the result it had, unchecked stretches and all, and never one
//! that reads as "nothing found" (`sdk/src/incomplete.rs`; `unanswered.md` has the reasons).
//! For the models that mark what they find in a text, Tacet and Heron, through real
//! ciphertexts against the service in memory. `asked_again.rs` has the same for the models
//! that give a text a vector or a label.

mod support;

use std::sync::Mutex;
use std::thread::ThreadId;

use blindapi::page::model::ClientModel;
use blindapi::rotation::renew_from;
use blindapi::store::Memory;
use blindapi::{Class, Error, Found, Renewed, Retired, Store, Tally, TextTask, Units};
use support::shared::Shared;
use support::texts::text_support::Set;
use support::texts::Bench;

fn count(bench: &Bench, store: &impl Store) -> Tally {
    Tally::read(store.get(&support::count_name_in(store, Class::Spans, &bench.params)).unwrap().as_deref())
}

fn incomplete(store: &Memory) -> Vec<String> {
    store.names().into_iter().filter(|name| name.starts_with("incomplete-")).map(str::to_string).collect()
}

/// The fixture's texts of two windows or more, and one of one.
fn documents(bench: &Bench) -> Vec<String> {
    let windows = |text: &serde_json::Value| text["windows"].as_array().unwrap().len();
    let mut texts: Vec<_> = bench.texts.iter().filter(|text| windows(text) > 1).take(2).collect();
    texts.extend(bench.texts.iter().find(|text| windows(text) == 1));
    texts.iter().map(|text| text["text"].as_str().unwrap().to_string()).collect()
}

/// What a server sees of three nights of a job that reads whatever has no whole result yet,
/// where the answerer spoils the reply to this page of the first.
fn three_nights(set: Set, spoil: Option<usize>) -> (Vec<Vec<String>>, usize) {
    let bench = Bench::set(set, false);
    let mut memory = Memory::new();
    drop(bench.device(&mut memory));
    let texts = documents(&bench);
    let mut results: Vec<Option<Found>> = vec![None; texts.len()];
    bench.script.borrow_mut().wrong_key = spoil;
    let mut seen = Vec::new();
    for night in 0..3 {
        let mark = bench.fake.log().len();
        let mut device = bench.signed_in(&mut memory);
        let mut session = None;
        for (text, result) in texts.iter().zip(&mut results).filter(|(_, result)| result.as_ref().is_none_or(|found| !found.complete())) {
            let known = device.known_text(text).unwrap();
            assert_eq!(known.is_some(), night > 0, "only what came back incomplete is known");
            *result = Some(match known {
                Some(found) => found,
                None => {
                    let session = session.get_or_insert_with(|| device.session(|_| {}).unwrap());
                    device.text(session, text, |_| {}).unwrap()
                }
            });
        }
        if let Some(session) = session {
            device.end(&session).unwrap();
        }
        seen.push(bench.fake.since(mark));
    }
    (seen, results.iter().flatten().filter(|found| !found.complete()).count())
}

#[test]
fn a_nightly_job_over_documents_shows_a_server_nothing_of_how_its_replies_came_out() {
    for set in [Set::Tacet, Set::HeronBothWays] {
        let (honest, left) = three_nights(set, None);
        assert_eq!(left, 0);
        assert!(!honest[0].is_empty() && honest[1].is_empty() && honest[2].is_empty());
        for spoil in [0, 1, 3] {
            let (seen, left) = three_nights(set, Some(spoil));
            assert_eq!(left, 1, "{set:?}: one text is incomplete, and stays so");
            assert_eq!(seen, honest, "{set:?}, page {spoil}");
        }
    }
}

static LINES: Mutex<Vec<(ThreadId, String)>> = Mutex::new(Vec::new());
struct Lines;
impl log::Log for Lines {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        if record.target().starts_with("blindapi") {
            LINES.lock().unwrap().push((std::thread::current().id(), record.args().to_string()));
        }
    }
    fn flush(&self) {}
}

fn lines() -> Vec<String> {
    let me = std::thread::current().id();
    let mut lines = LINES.lock().unwrap();
    let mine = lines.iter().filter(|line| line.0 == me).map(|line| line.1.clone()).collect();
    lines.retain(|line| line.0 != me);
    mine
}

/// The same result, byte for byte, in this run and in the next; nothing is sent, counted or
/// said in the log, where a line would tell that a reply could not be used.
#[test]
fn an_incomplete_result_is_given_again_as_it_was() {
    let _ = log::set_logger(&Lines);
    log::set_max_level(log::LevelFilter::Trace);
    let bench = Bench::set(Set::Tacet, true);
    let mut memory = Memory::new();
    let text = bench.longest()["text"].as_str().unwrap();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    assert_eq!(device.known_text(text), Ok(None));
    bench.script.borrow_mut().garbled_second = Some(1);
    let first = device.text(&session, text, |_| {}).unwrap();
    assert!(!first.complete() && first.dropped == 1 && !first.spans.is_empty());
    drop(device);
    let after = count(&bench, &memory);
    let (mark, pages) = (bench.fake.log().len(), bench.script.borrow().pages);
    for _ in 0..2 {
        let mut device = bench.signed_in(&mut memory);
        lines();
        assert_eq!(device.known_text(text), Ok(Some(first.clone())));
        assert_eq!(device.text(&session, text, |_| panic!("nothing is on its way")), Ok(first.clone()));
        let mut task = TextTask::new(&ClientModel::from_bytes(&bench.model).unwrap(), text).unwrap();
        assert_eq!(device.text_task(&session, &mut task, |_| {}), Ok(first.clone()), "nor for a caller's own task");
        assert_eq!(lines(), Vec::<String>::new());
        // A text that differs by a space is another one: places in it are elsewhere.
        assert_eq!(device.known_text(&format!(" {text}")), Ok(None));
    }
    assert_eq!((bench.fake.log().len(), bench.script.borrow().pages), (mark, pages));
    assert_eq!(count(&bench, &memory), after);
    // What is kept is numbers and kinds, under a name that is a hash: no word of the text.
    let kept: serde_json::Value = serde_json::from_slice(&memory.get(&incomplete(&memory)[0]).unwrap().unwrap()).unwrap();
    let (name, result) = kept.as_object().unwrap().iter().next().unwrap();
    assert!(name.len() == 64 && name.bytes().all(|digit| digit.is_ascii_hexdigit()));
    let mut parts: Vec<&str> = result.as_object().unwrap().keys().map(String::as_str).collect();
    parts.sort_unstable();
    assert_eq!(parts, ["dropped", "parts", "spans", "unchecked"]);
    let kinds: Vec<String> = first.spans.iter().map(|span| span.label.clone()).collect();
    for span in result["spans"].as_array().unwrap() {
        assert!(span[0].is_u64() && span[1].is_u64() && kinds.iter().any(|kind| span[2] == kind.as_str()), "{span}");
    }
}

/// Where the result was not kept (the program was stopped before the text's end), or what is
/// kept is not a result of this text, nothing is known of it, and that is what is said.
#[test]
fn a_result_that_is_not_there_never_reads_as_nothing_found() {
    let bench = Bench::set(Set::Tacet, false);
    let mut memory = Memory::new();
    let text = bench.longest()["text"].as_str().unwrap();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    bench.script.borrow_mut().wrong_key = Some(1);
    let first = device.text(&session, text, |_| {}).unwrap();
    drop(device);
    let name = incomplete(&memory)[0].clone();
    let kept = String::from_utf8(memory.get(&name).unwrap().unwrap()).unwrap();
    let far = kept.replacen("\"unchecked\":[[", "\"unchecked\":[[999999,", 1).replacen("999999,", "0,999999],[", 1);
    assert_ne!(far, kept);
    let none = format!("{}[]{}", kept.split("\"unchecked\":").next().unwrap().to_string() + "\"unchecked\":", ",\"parts\":3,\"dropped\":1}}");
    for left in [None, Some("{"), Some(far.as_str()), Some(none.as_str())] {
        match left {
            None => memory.remove(&name).unwrap(),
            Some(left) => memory.put(&name, left.as_bytes()).unwrap(),
        }
        let mut device = bench.signed_in(&mut memory);
        let mark = bench.fake.log().len();
        let found = device.text(&session, text, |_| {}).unwrap();
        assert_eq!(bench.fake.log().len(), mark, "{left:?}");
        assert!(!found.complete() && found.spans.is_empty() && found.dropped == first.parts, "{left:?}");
        assert_eq!(found.unchecked, [(0, text.len())], "{left:?}");
        assert_eq!(found.redacted(text), "[unchecked]");
    }
}

/// A newer release of the model is no reason to send the text again: a service could name one
/// each night, and count.
#[test]
fn a_newer_release_sends_no_incomplete_text_again() {
    let bench = Bench::set(Set::Tacet, false);
    let mut memory = Memory::new();
    let texts = documents(&bench);
    let (text, other) = (bench.longest()["text"].as_str().unwrap(), texts.last().unwrap());
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    bench.script.borrow_mut().wrong_key = Some(1);
    let first = device.text(&session, text, |_| {}).unwrap();
    assert!(!first.complete());
    device.end(&session).unwrap();
    {
        let mut state = bench.fake.state.borrow_mut();
        state.model = support::texts::text_support::with_header(&bench.model, |header| header["said"] = "a newer one".into());
        state.release = "tacet-2".into();
    }
    let session = device.session(|_| {}).unwrap();
    assert!(device.text(&session, other, |_| {}).unwrap().complete());
    assert_eq!(device.release().unwrap(), "tacet-2");
    let pages = bench.script.borrow().pages;
    assert_eq!(device.known_text(text), Ok(Some(first.clone())));
    assert_eq!(device.text(&session, text, |_| {}), Ok(first));
    assert_eq!(bench.script.borrow().pages, pages);
}

/// Under the next key the text goes again by itself, and what was kept for the old one is gone.
#[test]
fn an_incomplete_text_goes_again_under_the_next_key() {
    let bench = Bench::set(Set::Tacet, false);
    let mut memory = Memory::new();
    let text = bench.longest()["text"].as_str().unwrap();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    bench.script.borrow_mut().wrong_key = Some(1);
    assert!(!device.text(&session, text, |_| {}).unwrap().complete());
    let old = support::count_name_in(device.store(), Class::Spans, &bench.params);
    let due = Tally { pages: renew_from(Class::Spans), ..count(&bench, device.store()) };
    device.store_mut().put(&old, &due.to_bytes()).unwrap();
    assert_eq!(device.renew(true, |_| {}), Ok(Renewed::Done));
    bench.give_answerer(device.store());
    assert_eq!(device.known_text(text), Ok(None));
    let session = device.session(|_| {}).unwrap();
    let whole = device.text(&session, text, |_| {}).unwrap();
    assert!(whole.complete());
    let left = Tally::read(device.store().get(&old).unwrap().as_deref());
    assert!(left.unanswered.is_empty() && left.retired == Some(Retired::Replaced));
    drop(device);
    assert_eq!(incomplete(&memory), Vec::<String>::new());
}

/// The call for a person: the whole text once more, and no text that is not incomplete.
#[test]
fn by_hand_an_incomplete_text_is_sent_once_more_and_no_other_is() {
    let bench = Bench::set(Set::Tacet, false);
    let mut memory = Memory::new();
    let texts = documents(&bench);
    let (text, other) = (bench.longest()["text"].as_str().unwrap(), texts.last().unwrap());
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    bench.script.borrow_mut().wrong_key = Some(1);
    let first = device.text(&session, text, |_| {}).unwrap();
    assert!(device.text(&session, other, |_| {}).unwrap().complete());
    let mark = bench.fake.log().len();
    let refused = device.text_again_by_hand(&session, other, |_| {});
    assert!(matches!(&refused, Err(Error::Unusable(why)) if why.contains("`text` is the call for it")), "{refused:?}");
    assert_eq!((device.check_text_again(other).err(), device.check_text_again(text)), (refused.err(), Ok(())));
    assert_eq!(bench.fake.log().len(), mark);
    // Again incomplete, elsewhere: that is the result now.
    let pages = bench.script.borrow().pages;
    bench.script.borrow_mut().wrong_key = Some(pages + 2);
    let second = device.text_again_by_hand(&session, text, |_| {}).unwrap();
    assert_eq!(bench.script.borrow().pages, pages + first.parts, "every part of it");
    assert!(second.dropped == 1 && second.unchecked != first.unchecked);
    assert_eq!(device.text(&session, text, |_| {}), Ok(second));
    assert_eq!(count(&bench, device.store()).failed, 2);
    // Whole at last: a text like any other from then on.
    let whole = device.text_again_by_hand(&session, text, |_| {}).unwrap();
    assert!(whole.complete());
    assert_eq!(whole.json(text, Units::Chars)["spans"], bench.longest()["spans"]);
    assert_eq!(device.known_text(text), Ok(None));
    assert!(count(&bench, device.store()).unanswered.is_empty());
    let table = device.store().names().into_iter().find(|name| name.starts_with("incomplete-")).unwrap().to_string();
    assert_eq!(device.store().get(&table).unwrap().unwrap(), b"{}", "nothing is kept of a text that is whole");
    assert!(device.text_again_by_hand(&session, text, |_| {}).is_err());
    let pages = bench.script.borrow().pages;
    assert!(device.text(&session, text, |_| {}).unwrap().complete());
    assert_eq!(bench.script.borrow().pages, pages + first.parts);
}

/// Another program sent the text, and got an incomplete result, after this one had read it for
/// sending: it is not sent by this one too.
#[test]
fn a_text_another_program_has_an_incomplete_result_of_is_not_sent() {
    let bench = Bench::set(Set::Tacet, false);
    let shared = Shared::default();
    let text = bench.longest()["text"].as_str().unwrap();
    let mut late = bench.signed_in(shared.clone());
    late.set_up(|_| {}).unwrap();
    bench.give_answerer(&shared);
    let session = late.session(|_| {}).unwrap();
    let mut task = TextTask::new(&ClientModel::from_bytes(&bench.model).unwrap(), text).unwrap();
    bench.script.borrow_mut().wrong_key = Some(1);
    let first = bench.signed_in(shared.clone()).text(&session, text, |_| {}).unwrap();
    assert!(!first.complete());
    let mark = bench.fake.log().len();
    assert_eq!(late.text_task(&session, &mut task, |_| {}), Ok(first.clone()));
    assert_eq!(late.known_text(text), Ok(Some(first)));
    assert_eq!(bench.fake.log().len(), mark);
    // The other program had two more failures, which retired the key this one holds ready: the
    // text has to go, and goes under the next key.
    let spent = Tally { failed: 3, retired: Some(Retired::FailedReplies), ..count(&bench, &shared) };
    let name = support::count_name_in(&shared, Class::Spans, &bench.params);
    shared.clone().put(&name, &spent.to_bytes()).unwrap();
    assert_eq!(late.known_text(text), Ok(None));
}

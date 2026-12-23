//! What is said while a request is on its way: which page or text it is, that it was sent,
//! and that its answer has arrived. The lines are the same, in the same order among the
//! requests, whether the answer opens or not: a log says nothing of a decryption.

mod support;

use std::sync::Mutex;

use blindapi::store::Memory;
use blindapi::Task;
use support::bench::Bench;
use support::encoder::{self, Spoil};
use support::{form, looked, pages, text, vault};

/// The lines about requests, and between them the requests themselves.
struct Kept(Mutex<Vec<String>>);

static KEPT: Kept = Kept(Mutex::new(Vec::new()));

impl log::Log for Kept {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        let line = record.args().to_string();
        match record.target() {
            blindapi::logs::REQUEST => {
                assert_eq!(record.level(), log::Level::Info);
                self.0.lock().unwrap().push(line);
            }
            // By method alone: ids and times differ from run to run.
            blindapi::logs::HTTP => self.0.lock().unwrap().push(line.split(' ').next().unwrap().to_string()),
            _ => {}
        }
    }

    fn flush(&self) {}
}

fn said() -> Vec<String> {
    std::mem::take(&mut *KEPT.0.lock().unwrap())
}

#[test]
fn a_request_is_said_to_go_and_to_be_answered_whatever_the_answer_was() {
    log::set_logger(&KEPT).unwrap();
    log::set_max_level(log::LevelFilter::Debug);

    // A form: a page that opens and one that does not.
    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let mut step = |garbled: bool| {
        bench.expect(page);
        bench.script.borrow_mut().garble = garbled.then_some(2);
        let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
        said();
        device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page)).unwrap();
        assert_eq!(task.stopped().is_some(), garbled);
        said()
    };
    let (opened, dropped) = (step(false), step(true));
    assert_eq!(opened, dropped);
    // Said when the page has been handed in, and when its answer has been fetched.
    assert_eq!(opened, ["POST", "PUT", "POST", "page 1 sent, waiting for the answer (usually under a minute)", "GET", "GET", "page 1 answered"]);

    // Labels taught and a text sorted, with answers that open and with ones that do not.
    let bench = encoder::Bench::new("p64");
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    // As many texts as go in two requests.
    let mut labels = bench.labels();
    while labels.iter().map(|label| label.examples.len() + 1).sum::<usize>() < 21 {
        let again = labels[0].examples[0].clone();
        labels[0].examples.push(again);
    }
    let (one, long) = (bench.to_sort()[0].0.clone(), bench.to_sort().into_iter().find(|text| text.3 == 4).unwrap().0);
    let mut lines = |spoil: Vec<(usize, Spoil)>| {
        let from = bench.script.borrow().texts;
        said();
        device.teach(&session, "support", &labels, |_| {}).unwrap();
        bench.script.borrow_mut().spoil = spoil.into_iter().map(|(at, how)| (from + 21 + at, how)).collect();
        device.classify(&session, "support", &one, 1).unwrap();
        device.classify(&session, "support", &long, 1).unwrap();
        said().into_iter().filter(|line| line.contains(' ')).collect::<Vec<_>>()
    };
    let honest = lines(vec![]);
    assert_eq!(honest, lines(vec![(0, Spoil::OtherKey), (2, Spoil::Nothing)]));
    let waiting = "waiting for the answer (usually under a minute)";
    assert_eq!(
        honest,
        [
            format!("teaching: texts 1 to 16 of 21 sent, {waiting}"),
            "teaching: texts 1 to 16 of 21 answered".into(),
            format!("teaching: texts 17 to 21 of 21 sent, {waiting}"),
            "teaching: texts 17 to 21 of 21 answered".into(),
            format!("the text sent, {waiting}"),
            "the text answered".into(),
            format!("parts 1 to 4 of 4 sent, {waiting}"),
            "parts 1 to 4 of 4 answered".into(),
        ]
    );
}

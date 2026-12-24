//! What a session's wait looks like in a log: every line of its news is a record of its
//! own, so that a log which puts something before each record (Python's does) puts it before
//! each line. And what it says of the wait after a change of key, which is not a machine's
//! start where the machine is there. And no line twice in a row.

mod support;

use std::sync::Mutex;

use blindapi::rotation::renew_from;
use blindapi::store::Memory;
use blindapi::{Class, Renewed, Store, Tally, Task};
use support::bench::{answerer, Bench};
use support::shared::{program, Shared};
use support::{count_name, form, looked, pages, secret_name, text, vault};

struct Kept(Mutex<Vec<String>>);

static KEPT: Kept = Kept(Mutex::new(Vec::new()));

impl log::Log for Kept {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.target() == blindapi::logs::SESSION
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            self.0.lock().unwrap().push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

#[test]
fn each_line_of_a_sessions_news_is_a_record_of_its_own() {
    log::set_logger(&KEPT).unwrap();
    log::set_max_level(log::LevelFilter::Info);
    let bench = Bench::new();
    let mut memory = Memory::new();
    let device = bench.device(&mut memory);
    let mut told = Vec::new();
    device.session(|session| told.push(session.describe())).unwrap();
    // The news that a machine is started says what the wait is, on lines of its own.
    assert!(told.iter().any(|news| news.lines().count() > 1), "{told:?}");
    let lines: Vec<String> = told.iter().flat_map(|news| news.lines()).map(str::to_string).collect();
    assert_eq!(std::mem::take(&mut *KEPT.0.lock().unwrap()), lines);
    drop(device);

    // News that reads as the last did: whoever asked to be told hears each, and the log has a line
    // where the words change.
    let bench = Bench::new();
    let mut memory = Memory::new();
    let device = bench.device(&mut memory);
    let news = [15, 15, 15, 40, 45, 10, 10];
    let at = std::cell::Cell::new(0);
    *bench.fake.state.borrow_mut().rewrite.borrow_mut() = Some(Box::new(move |body| {
        if body.get("estimate").is_some() && body.get("revision").is_some() {
            let now = at.replace(at.get() + 1);
            let state = if now < news.len() { "a_step_of_its_own" } else { "ready" };
            body.as_object_mut().unwrap().extend(serde_json::json!({"state": state, "revision": now + 1, "estimate": news.get(now)}).as_object().unwrap().clone());
        }
    }));
    let mut told = 0;
    device.session(|_| told += 1).unwrap();
    assert_eq!(told, 8);
    let step = "getting your session ready";
    assert_eq!(std::mem::take(&mut *KEPT.0.lock().unwrap()), [format!("{step}, about 15 s to go"), format!("{step}, slower than usual"), format!("{step}, about 10 s to go"), "ready".into()]);
    drop(device);

    // Another program changes the key. The next request finds its session ended, and waits for
    // the one in its place: for the new key, and not for a machine that is started.
    let bench = Bench::new();
    let (fake, shared) = (&bench.fake, Shared::default());
    let mut device = program(fake, &shared, None);
    device.set_up(|_| {}).unwrap();
    let session = device.session(|_| {}).unwrap();
    let key = || shared.get(&secret_name(&bench.params)).unwrap().unwrap();
    let mut asks = |session: &blindapi::Session| {
        *fake.answerer.borrow_mut() = answerer(&bench.params, &key(), bench.script.clone());
        let all = pages();
        let page = form(&all, "signin-5")[0];
        bench.expect(page);
        let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
        device.step(session, &mut task, text(page, "snapshot"), &mut looked(page)).unwrap();
        std::mem::take(&mut *KEPT.0.lock().unwrap())
    };
    asks(&session);
    let due = Tally { pages: renew_from(Class::Actions), ..Tally::default() };
    shared.clone().put(&count_name(&shared, &bench.params), &due.to_bytes()).unwrap();
    assert_eq!(program(fake, &shared, None).renew(true, |_| {}), Ok(Renewed::Done));
    KEPT.0.lock().unwrap().clear();
    let said = asks(&session);
    assert_eq!(said.iter().filter(|line| line.starts_with("Switching to this device's new key")).count(), 1, "{said:?}");
    assert_eq!(said.last().map(String::as_str), Some("ready"));
    assert!(!said.iter().any(|line| line.to_lowercase().contains("starting a machine") || line.contains("plan")), "{said:?}");
    // And that once: the next request waits for nothing.
    assert_eq!(asks(&session), Vec::<String>::new());
}

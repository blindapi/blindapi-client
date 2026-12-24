//! The library's calls are written once, as futures ([`blindapi::Core`]), and the blocking
//! [`blindapi::Device`] runs them to their end. Here the same calls are driven as a browser
//! drives them: over a transport and a store that do not answer where one stands, each
//! request and each read or write suspending before it is done. What comes out is what the
//! blocking device gets, call for call, and the order that protects a key holds when every
//! step of it has to be waited for: a page is counted, and the count kept, before the page
//! goes.
//!
//! So a binding for a place that cannot block writes the two traits and nothing of the
//! sequence, and cannot leave a count or a check out.

mod support;

use std::cell::RefCell;
use std::future::Future;
use std::pin::{pin, Pin};
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

use blindapi::store::{AsyncStore, Memory};
use blindapi::transport::{AsyncTransport, Request, Response, Transport};
use blindapi::{Core, Device, Error, Stop, Store, Tally, Task};
use support::bench::Bench;
use support::fake::{self, Fake};
use support::{count_name, form, looked, pages, secret_name, text, vault};

/// Not ready the first time it is asked, ready the second: a wait.
struct Wait(bool);

impl Future for Wait {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if std::mem::replace(&mut self.0, true) {
            return Poll::Ready(());
        }
        context.waker().wake_by_ref();
        Poll::Pending
    }
}

type Log = Rc<RefCell<Vec<String>>>;

/// The service in memory, reached as a browser reaches one: the answer comes later.
struct Later<'a>(&'a Fake, Log);

impl AsyncTransport for Later<'_> {
    async fn send(&self, request: Request) -> Result<Response, String> {
        let path = request.url.split_once("://").map_or("", |(_, rest)| rest.split_once('/').map_or("", |(_, path)| path));
        self.1.borrow_mut().push(format!("asked {} {path}", request.method.name()));
        Wait(false).await;
        Transport::send(self.0, request)
    }
}

/// A store whose reads and writes are done only once they have been waited for.
struct Slow(Memory, Log);

impl AsyncStore for Slow {
    async fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        Wait(false).await;
        Store::get(&self.0, name)
    }

    async fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        Wait(false).await;
        Store::put(&mut self.0, name, bytes)?;
        self.1.borrow_mut().push(format!("kept {name}"));
        Ok(())
    }

    async fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        Wait(false).await;
        Store::put_new(&mut self.0, name, bytes)
    }

    async fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        Wait(false).await;
        Store::append(&mut self.0, name, bytes)
    }

    async fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        Wait(false).await;
        Store::read_at(&self.0, name, offset, length)
    }

    async fn size(&self, name: &str) -> Result<Option<u64>, String> {
        Wait(false).await;
        Store::size(&self.0, name)
    }

    async fn remove(&mut self, name: &str) -> Result<(), String> {
        Wait(false).await;
        Store::remove(&mut self.0, name)
    }
}

/// A look at the page that has to be waited for, as a browser's probe does: what the
/// saved probe results say, after a wait, and which controls were looked at, in order.
struct Probe(blindapi::AtTheirWord, Log);

impl blindapi::AsyncLook for Probe {
    async fn at(&mut self, control: &blindapi::page::snapshot::Element) -> Option<String> {
        Wait(false).await;
        self.1.borrow_mut().push(format!("looked at {}", control.id));
        blindapi::Look::at(&mut self.0, control)
    }

    fn frames(&mut self, control: &blindapi::page::snapshot::Element) -> Option<Vec<String>> {
        blindapi::Look::frames(&mut self.0, control)
    }
}

/// A future asked again and again until it is done, as an event loop does: its value, and
/// how many times it was not ready.
fn driven<F: Future>(future: F) -> (F::Output, usize) {
    let mut future = pin!(future);
    let mut waits = 0;
    loop {
        match future.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(value) => return (value, waits),
            Poll::Pending => waits += 1,
        }
    }
}

/// A count without the name of its key: two devices have two keys.
fn of_any_key(kept: Option<&[u8]>) -> Tally {
    Tally { key: None, ..Tally::read(kept) }
}

/// A thing's name without the name of a key in it: two devices have two keys.
fn without_a_key(name: &str) -> String {
    match name.rsplit_once('-') {
        Some((before, key)) if key.len() == 37 && key.ends_with(".json") => format!("{before}-KEY.json"),
        _ => name.to_string(),
    }
}

/// What a device did, for holding one way of driving it to the other.
#[derive(Debug, PartialEq)]
struct Did {
    first: serde_json::Value,
    dropped: Option<Stop>,
    refused_after: bool,
    kept: Vec<String>,
    count: Tally,
}

#[test]
fn the_calls_driven_as_futures_do_what_the_blocking_device_does_and_count_before_they_send() {
    let all = pages();
    let page = form(&all, "signin-5")[0];

    // The blocking device.
    let blocking = {
        let bench = Bench::new();
        let mut memory = Memory::new();
        let mut device = bench.device(&mut memory);
        let session = device.session(|_| {}).unwrap();
        let step = |device: &mut Device<&Fake, &mut Memory>, garbled: bool| {
            bench.expect(page);
            bench.script.borrow_mut().garble = garbled.then_some(2);
            let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
            let step = device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page));
            (step.map(|step| step.json()), task.stopped().cloned())
        };
        let first = step(&mut device, false).0.unwrap();
        let dropped = (0..3).map(|_| step(&mut device, true).1).last().unwrap();
        // (A server that takes no new keys, so that the retired one is not renewed.)
        bench.fake.state.borrow_mut().knobs.no_new_bundles = true;
        let refused_after = matches!(step(&mut device, false).0, Err(Error::KeyRetired(_)));
        drop(device);
        let count = of_any_key(Store::get(&memory, &count_name(&memory, &bench.params)).unwrap().as_deref());
        Did { first, dropped, refused_after, kept: memory.names().iter().map(|name| without_a_key(name)).collect(), count }
    };
    assert_eq!((blocking.count.pages, blocking.count.failed, blocking.refused_after), (4, 3, true));

    // The same calls as futures, over a service and a store that have to be waited for.
    let bench = Bench::new();
    let log: Log = Rc::default();
    let mut device = Core::new(fake::BASE, Later(&bench.fake, log.clone()), Slow(Memory::new(), log.clone())).unwrap();
    let mut waits = 0;
    let mut wait = |count: usize| waits += count;
    device.sign(blindapi::Token::new(fake::TOKEN));
    let (set_up, count) = driven(device.set_up(|_| {}));
    set_up.unwrap();
    wait(count);
    bench.give_answerer(&Store::get(&device.store().0, &secret_name(&bench.params)).unwrap().unwrap());
    let (session, count) = driven(device.session(|_| {}));
    let session = session.unwrap();
    wait(count);
    let step = |device: &mut Core<Later, Slow>, garbled: bool| {
        bench.expect(page);
        bench.script.borrow_mut().garble = garbled.then_some(2);
        let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
        let (step, count) = driven(device.step(&session, &mut task, text(page, "snapshot"), &mut Probe(looked(page), log.clone())));
        // A step waits many times: for its count, for each request, for the reply's count.
        assert!(count >= 6 || step.is_err(), "a step that waited {count} times");
        (step.map(|step| step.json()), task.stopped().cloned())
    };
    let mark = log.borrow().len();
    let first = step(&mut device, false).0.unwrap();
    // The order that protects the key, with every part of it waited for: the count is kept,
    // and only then is anything of the page asked of the service.
    let after: Vec<String> = log.borrow()[mark..].to_vec();
    let counted = after.iter().position(|line| *line == format!("kept {}", count_name(&device.store().0, &bench.params))).expect("the page was counted");
    let asked = after.iter().position(|line| line.starts_with("asked POST") && line.ends_with("/pages/")).expect("the page was sent");
    assert!(counted < asked, "{after:?}");
    assert!(!after[..counted].iter().any(|line| line.starts_with("asked")), "{after:?}");
    // Every control of the page was looked at, in the page's order, each look waited for,
    // and only after the reply had come.
    let looks: Vec<&String> = after.iter().filter(|line| line.starts_with("looked at")).collect();
    let fetched = after.iter().rposition(|line| line.starts_with("asked GET")).unwrap();
    let first_look = after.iter().position(|line| line.starts_with("looked at")).unwrap();
    let controls = blindapi::page::snapshot::parse(text(page, "snapshot"));
    let ids: Vec<String> = controls.controls().map(|control| format!("looked at {}", control.id)).collect();
    assert!(!ids.is_empty() && looks.iter().map(|line| line.as_str()).eq(ids.iter().map(String::as_str)), "{looks:?}");
    assert!(fetched < first_look, "{after:?}");
    // A reply that does not open: the page is looked at all the same.
    let mark_dropped = log.borrow().len();
    let dropped = (0..3).map(|_| step(&mut device, true).1).last().unwrap();
    assert_eq!(log.borrow()[mark_dropped..].iter().filter(|line| line.starts_with("looked at")).count(), 3 * ids.len());
    // Retired at the third failed reply: the next page is refused, and of the server only
    // the next key's bundle is asked, which it does not take.
    let mark = log.borrow().len();
    bench.fake.state.borrow_mut().knobs.no_new_bundles = true;
    let refused_after = matches!(step(&mut device, false).0, Err(Error::KeyRetired(_)));
    let asked: Vec<String> = log.borrow()[mark..].iter().filter(|line| line.starts_with("asked")).cloned().collect();
    assert_eq!(asked, ["asked GET api/blindapi/release/?model=scribe&class=actions", "asked POST api/blindapi/bundles/"], "the next key's bundle, refused, and no page");
    let memory = &device.store().0;
    let count = of_any_key(Store::get(memory, &count_name(memory, &bench.params)).unwrap().as_deref());
    let as_futures = Did { first, dropped, refused_after, kept: memory.names().iter().map(|name| without_a_key(name)).collect(), count };
    assert_eq!(as_futures, blocking);
    assert!(waits > 40, "the set-up and the session waited {waits} times");
    println!("driven as futures: {waits} waits before the first page, {} things asked and kept in all; the same as the blocking device", log.borrow().len());
}

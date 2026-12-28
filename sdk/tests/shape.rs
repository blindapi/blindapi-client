//! A form task in one shape (`sdk/src/shape.rs`), against the service in memory: whatever
//! the replies said, the service receives the same number of pages, of the same size, by the
//! same requests at the same pace. The server here keeps everything it receives and tries to
//! tell a real page from padding, and one task from another, by all of it.

mod support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use blindapi::crypto::{Chain, Ciphertext, Sealer, Secret};
use blindapi::pace::Keeper;
use blindapi::page::model::ClientModel;
use blindapi::rotation::renew_from;
use blindapi::shape::{Pace, Shape, BY_DEFAULT, EVERY, FILLER, PADDING_PAGE};
use blindapi::transport::{Method, Request, Response, Transport};
use blindapi::{Class, Device, Error, Retired, Session, Step, Stop, Store, Tally, Task, PAGE_BUDGET};
use serde_json::Value;
use support::bench::Bench;
use support::fake::{self, Fake};
use support::shared::Shared;
use support::{count_name, form, looked, pages, secret_name, text, vault};

/// What a server has of one request: when it came (in the pace's own time), what was asked,
/// and how many bytes came with it and went back.
type Seen = (u64, String, usize, usize);

/// The service in memory, with everything it receives written down.
#[derive(Clone)]
struct Watching<'a> {
    fake: &'a Fake,
    now: Rc<Cell<u64>>,
    seen: Rc<RefCell<Vec<Seen>>>,
    /// The ciphertexts of every page that arrived.
    bodies: Rc<RefCell<Vec<Vec<u8>>>>,
}

impl Transport for Watching<'_> {
    fn send(&self, request: Request) -> Result<Response, String> {
        let what = format!("{} {}", request.method.name(), support::fake::shape(request.url.strip_prefix(fake::BASE).unwrap()));
        let sent = request.body.as_ref().map_or(0, Vec::len);
        if request.method == Method::Put && what.contains("/page/") {
            self.bodies.borrow_mut().push(request.body.clone().unwrap());
        }
        let answer = self.fake.send(request)?;
        self.seen.borrow_mut().push((self.now.get(), what, sent, answer.body.len()));
        Ok(answer)
    }
}

/// A pace for tests: time is a number, and every page's reply takes three of it.
#[derive(Clone)]
struct Counting {
    every: u64,
    now: Rc<Cell<u64>>,
    next: u64,
}

impl Pace for Counting {
    async fn turn(&mut self, _: bool) -> bool {
        self.now.set(self.now.get().max(self.next));
        true
    }

    fn over(&mut self) {
        self.now.set(self.now.get() + 3);
        self.next = self.now.get() + self.every;
    }
}

struct Site {
    bench: Bench,
    store: Shared,
}

/// How a form's task goes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Goes {
    /// As the reference has it, to its end.
    Well,
    /// The reply to this page of it does not open.
    DroppedAt(usize),
    /// The caller walks away after this page.
    LeftAt(usize),
    /// Its first page is longer than the shape.
    TooLong,
}

impl Site {
    fn new() -> Site {
        // (The fixture's model file is cut down to the tokens its pages use, and the filler is
        // none of them: it gets a row of its own.)
        let bench = Bench::new();
        let file = support::model_support::with_token(&support::bench::model_bytes(), FILLER, 198);
        let bench = Bench { fake: Fake::new("scribe-1", &bench.params, file.clone()), model: ClientModel::from_bytes(&file).unwrap(), ..bench };
        let site = Site { bench, store: Shared::default() };
        site.program(&site.bench.fake).set_up(|_| {}).unwrap();
        site.answerer();
        site
    }

    fn program<T: Transport>(&self, transport: T) -> Device<T, Shared> {
        let mut device = Device::new(fake::BASE, transport, self.store.clone()).unwrap();
        device.sign(blindapi::Token::new(fake::TOKEN));
        device
    }

    fn key(&self) -> Vec<u8> {
        self.store.get(&secret_name(&self.bench.params)).unwrap().unwrap()
    }

    /// An answerer that answers any page: the scripted reply's rows where there are any, and
    /// as many rows of nothing as the page has besides.
    fn answerer(&self) {
        let chain = Arc::new(Chain::parse(&self.bench.params).unwrap());
        let sealer = Sealer::new(chain.clone(), &Secret::from_bytes(&self.key(), chain.n).unwrap()).unwrap();
        let other = Sealer::new(chain.clone(), &Secret::fresh(chain.n)).unwrap();
        let script = self.bench.script.clone();
        *self.bench.fake.answerer.borrow_mut() = Box::new(move |sent: &[u8]| {
            let mut script = script.borrow_mut();
            let (mut input, mut count) = (sent, 0);
            while Ciphertext::read(&mut input).unwrap().is_some() {
                count += 1;
            }
            let mut out = Vec::new();
            for at in 0..2 * count {
                let row = script.reply.get(at).cloned().unwrap_or_else(|| vec![0.0; 32_768]);
                let with = if script.garble == Some(at) { &other } else { &sealer };
                with.seal(&row).unwrap().write(&mut out).unwrap();
            }
            script.reply.clear();
            script.garble = None;
            out
        });
    }

    /// The same, under whatever key the store holds when a page comes: for one renewed on the way.
    fn answerer_after_the_key_change(&self) {
        let (params, store, script) = (self.bench.params.clone(), self.store.clone(), self.bench.script.clone());
        let name = secret_name(&self.bench.params);
        *self.bench.fake.answerer.borrow_mut() = Box::new(move |sent: &[u8]| {
            let chain = Arc::new(Chain::parse(&params).unwrap());
            let key = store.get(&name).unwrap().unwrap();
            let sealer = Sealer::new(chain.clone(), &Secret::from_bytes(&key, chain.n).unwrap()).unwrap();
            let mut script = script.borrow_mut();
            let (mut input, mut count) = (sent, 0);
            while Ciphertext::read(&mut input).unwrap().is_some() {
                count += 1;
            }
            let mut out = Vec::new();
            for at in 0..2 * count {
                let row = script.reply.get(at).cloned().unwrap_or_else(|| vec![0.0; 32_768]);
                sealer.seal(&row).unwrap().write(&mut out).unwrap();
            }
            script.reply.clear();
            out
        });
    }

    fn count(&self) -> Tally {
        Tally::read(self.store.get(&count_name(&self.store, &self.bench.params)).unwrap().as_deref())
    }

    /// One task of a fixture form in this shape: what the caller got, and everything the
    /// server saw from its first page to its last.
    fn task(&self, name: &str, shape: Shape, goes: Goes) -> (Option<Stop>, Vec<Seen>, Vec<Vec<u8>>) {
        let now = Rc::new(Cell::new(0));
        let watching = Watching { fake: &self.bench.fake, now: now.clone(), seen: Rc::default(), bodies: Rc::default() };
        let mut device = self.program(watching.clone());
        let session = device.session(|_| {}).unwrap();
        watching.seen.borrow_mut().clear();
        let all = pages();
        let form = form(&all, name);
        let mut task = Task::new(text(form[0], "task"), vault(form[0])).whole_page().in_shape(shape);
        let mut pace = Counting { every: shape.every.into(), now, next: 0 };
        for (at, page) in form.iter().enumerate() {
            self.bench.expect(page);
            self.bench.script.borrow_mut().rows = None;
            // (The part of the reply that the page's own label is read from.)
            let last = support::numbers(&page["expect"]["positions"]).last().unwrap() - 1.0;
            self.bench.script.borrow_mut().garble = (goes == Goes::DroppedAt(at)).then_some(2 * (last as usize / 64));
            let step = done(device.core().step_in_shape(&session, &mut task, text(page, "snapshot"), &mut looked(page), &mut pace)).unwrap();
            if matches!(step, Step::Stop(_)) || goes == Goes::LeftAt(at) {
                break;
            }
        }
        let stopped = task.stopped().cloned();
        while done(device.core().pad(&session, &mut pace)).unwrap() {}
        let seen = watching.seen.borrow().clone();
        let bodies = watching.bodies.borrow().clone();
        (stopped, seen, bodies)
    }
}

fn done<F: std::future::Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    match std::pin::pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => unreachable!("nothing here waits"),
    }
}

/// The server tries to tell. Tasks of two pages, three and four, one dropped at its first
/// reply and one at its second, one the caller left, one whose page did not fit: what the
/// server receives is the same list of requests with the same sizes at the same moments,
/// every time. And inside a task no page differs from another by anything but bytes that are
/// as good as random.
#[test]
fn a_server_sees_the_same_task_whatever_came_back() {
    let site = Site::new();
    let shape = Shape { every: 5, ..Shape::default() };
    let mut views = Vec::new();
    for (name, goes, stop) in [
        ("signin-5", Goes::Well, None),
        ("phonefmt-2", Goes::Well, None),
        ("checkout-0", Goes::Well, None),
        ("signin-5", Goes::DroppedAt(0), Some(Stop::Dropped)),
        ("phonefmt-2", Goes::DroppedAt(1), Some(Stop::Dropped)),
        ("checkout-0", Goes::LeftAt(0), None),
    ] {
        let (stopped, seen, bodies) = site.task(name, shape, goes);
        if stop.is_some() {
            assert_eq!(stopped, stop, "{name} {goes:?}");
        }
        assert_eq!(bodies.len(), 4, "{name} {goes:?}: every task is four pages");
        views.push((format!("{name} {goes:?}"), seen, bodies));
    }
    let (first, seen, _) = &views[0];
    for (name, other, _) in &views[1..] {
        assert_eq!(seen, other, "{first} and {name}");
    }
    // By a page: the same five requests, the same sizes, eight moments apart.
    let page: Vec<(String, usize, usize)> = seen[..5].iter().map(|(_, what, sent, came)| (what.clone(), *sent, *came)).collect();
    for (at, chunk) in seen.chunks(5).enumerate() {
        let here: Vec<_> = chunk.iter().map(|(_, what, sent, came)| (what.clone(), *sent, *came)).collect();
        assert_eq!(here, page, "page {at}");
        assert!(chunk.iter().all(|(when, ..)| *when == 8 * at as u64), "{chunk:?}");
    }
    // By what a ciphertext says of itself, and by its bytes: the header of every one is the
    // same, no two bodies share a stretch, and the bytes of real pages and of padding are
    // spread alike.
    let bodies: Vec<(usize, &Vec<u8>)> = views.iter().flat_map(|(_, _, bodies)| bodies.iter().enumerate()).collect();
    let said = |body: &[u8]| -> Vec<(usize, u64, u32, u32)> {
        let (mut input, mut all) = (body, Vec::new());
        while let Some(ct) = Ciphertext::read(&mut input).unwrap() {
            all.push((ct.primes(), ct.scale.to_bits(), ct.degree, ct.carries));
        }
        all
    };
    let one = said(bodies[0].1);
    assert_eq!(one.len(), 4, "a ciphertext a stream, for this model file");
    let mut stretches = std::collections::HashSet::new();
    for (_, body) in &bodies {
        assert_eq!(said(body), one);
        let bytes = body.len() / 4;
        for quarter in 0..4 {
            // (Past the header of each ciphertext.)
            let at = quarter * bytes + bytes / 2;
            assert!(stretches.insert(body[at..at + 64].to_vec()), "two pages share bytes");
        }
    }
    // How often each byte comes in the pages of the task's own and in the padding: a task's
    // first page is always its own, and its last is padding but for the one of four pages.
    let own: Vec<&Vec<u8>> = views.iter().map(|(_, _, bodies)| &bodies[0]).collect();
    let padding: Vec<&Vec<u8>> = views.iter().filter(|(name, ..)| name != "checkout-0 Well").map(|(_, _, bodies)| &bodies[3]).collect();
    let spread = |bodies: &[&Vec<u8>]| {
        let mut seen = [0f64; 256];
        bodies.iter().for_each(|body| body.iter().for_each(|&byte| seen[usize::from(byte)] += 1.0));
        let all: f64 = seen.iter().sum();
        (seen.map(|count| count / all), all)
    };
    let ((own, some), (padding, more)) = (spread(&own), spread(&padding));
    for (byte, (a, b)) in own.iter().zip(padding).enumerate() {
        // Six standard deviations of what chance makes of two samples this large.
        let chance = (a * (1.0 - a) * (1.0 / some + 1.0 / more)).sqrt();
        assert!((a - b).abs() < 6.0 * chance, "byte {byte}: {a} of the task's own, {b} of the padding");
    }
}

/// The answers are what they are without a shape: a page filled with whole streams of filler
/// has the same rows of its own, and its labels come out the same.
#[test]
fn a_filled_page_says_what_the_page_says() {
    let site = Site::new();
    let model = &site.bench.model;
    let filler = model.rows(&[FILLER, FILLER]).unwrap().remove(0);
    // The padding page is one stream and not more, so that it fits every shape.
    let mut padding = vec![FILLER];
    padding.extend(model.tokenize(PADDING_PAGE).unwrap());
    assert_eq!(model.rows(&padding).unwrap().len(), 1);
    let all = pages();
    let mut widths = std::collections::BTreeSet::new();
    // The first page of every form: what a later one says of the step before it is another
    // test's business.
    for page in all.iter().filter(|page| page["last"] == "" && page["expect"]["rows"].as_array().unwrap().len() <= 4).step_by(3) {
        let name = page["id"].as_str().unwrap();
        let fake = &site.bench.fake;
        let opened: Rc<RefCell<Vec<Vec<f64>>>> = Rc::default();
        // An answerer that keeps the rows it was sent, and answers as the reference does.
        let chain = Arc::new(Chain::parse(&site.bench.params).unwrap());
        let sealer = Sealer::new(chain.clone(), &Secret::from_bytes(&site.key(), chain.n).unwrap()).unwrap();
        let (kept, reply) = (opened.clone(), support::reference_reply(model, page));
        *fake.answerer.borrow_mut() = Box::new(move |sent: &[u8]| {
            let (mut input, mut out) = (sent, Vec::new());
            while let Some(ct) = Ciphertext::read(&mut input).unwrap() {
                let at = 2 * kept.borrow().len();
                kept.borrow_mut().push(sealer.open(&ct).unwrap());
                for row in at..at + 2 {
                    let row = reply.get(row).cloned().unwrap_or_else(|| vec![0.0; 32_768]);
                    sealer.seal(&row).unwrap().write(&mut out).unwrap();
                }
            }
            out
        });
        let mut device = site.program(fake);
        let session = device.session(|_| {}).unwrap();
        let mut task = Task::new(text(page, "task"), vault(page)).whole_page().in_shape(Shape { every: 0, ..Shape::default() });
        device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page)).unwrap();
        let labels: Vec<String> = support::strings(&page["expect"]["labels"]);
        assert_eq!(task.said().unwrap().labels, labels, "{name}");
        // Its own rows first, as without a shape, then the filler's and nothing else.
        let own = page["expect"]["rows"].as_array().unwrap().len();
        widths.insert(own);
        let rows = opened.borrow();
        assert_eq!(rows.len(), 4);
        for (at, row) in rows.iter().enumerate() {
            let near = |want: f64, slot: usize| (row[slot] - want).abs() < 1e-6;
            match at < own {
                true => assert!(support::numbers(&page["expect"]["rows"][at]["sample"]).iter().enumerate().all(|(i, want)| near(*want, i * 1021))),
                false => assert!(filler.iter().enumerate().step_by(997).all(|(slot, want)| near(*want, slot))),
            }
        }
        drop(rows);
        // What it still owes is nobody's business here.
        site.store.clone().remove(&support::kept("owed.json")).unwrap();
    }
    assert!(widths.len() >= 3, "pages of several lengths: {widths:?}");
}

/// The debt. It is written before the task's first page; a program that stops leaves it in
/// the store, and the next one pays it before a page of any other task, before a page
/// outside any shape, and before it ends the session.
#[test]
fn what_a_task_owes_is_paid_before_anything_else_is_sent() {
    let shape = Shape { every: 0, ..Shape::default() };
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let start = |site: &Site| {
        let mut device = site.program(&site.bench.fake);
        let session = device.session(|_| {}).unwrap();
        site.bench.expect(page);
        site.bench.script.borrow_mut().rows = None;
        let mut task = Task::new(text(page, "task"), vault(page)).whole_page().in_shape(shape);
        device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page)).unwrap();
        session
    };
    let sent = |site: &Site, mark: usize| site.bench.fake.since(mark).iter().filter(|call| call.ends_with("/sessions/*/pages/")).count();

    // Written before the first page: a program stopped at the write after it has sent
    // nothing, and owes four.
    let site = Site::new();
    let mark = site.bench.fake.log().len();
    let mut device = site.program(&site.bench.fake);
    let session = device.session(|_| {}).unwrap();
    site.store.writes_left.set(Some(1));
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page().in_shape(shape);
    assert!(matches!(device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page)), Err(Error::Store(_))));
    site.store.writes_left.set(None);
    assert_eq!((sent(&site, mark), done(device.core().padding_owed())), (0, Ok(4)));

    // Another task: the three that are owed go first, then its own page.
    let site = Site::new();
    start(&site);
    assert_eq!(done(site.program(&site.bench.fake).core().padding_owed()), Ok(3));
    let mark = site.bench.fake.log().len();
    start(&site);
    assert_eq!(sent(&site, mark), 4);
    // A task outside any shape.
    let mark = site.bench.fake.log().len();
    let mut device = site.program(&site.bench.fake);
    let session = device.session(|_| {}).unwrap();
    site.bench.expect(page);
    site.bench.script.borrow_mut().rows = None;
    let mut plain = Task::new(text(page, "task"), vault(page)).whole_page();
    // (The futures alone have no clock to pay by, and refuse.)
    let refused = done(device.core().step(&session, &mut plain, text(page, "snapshot"), &mut looked(page)));
    assert!(matches!(&refused, Err(Error::Unusable(why)) if why.contains("still owes padding")), "{refused:?}");
    assert_eq!(sent(&site, mark), 0);
    device.step(&session, &mut plain, text(page, "snapshot"), &mut looked(page)).unwrap();
    assert_eq!(sent(&site, mark), 4);
    // The end of the session.
    let session = start(&site);
    let mark = site.bench.fake.log().len();
    assert!(matches!(done(device.core().end(&session)), Err(Error::Unusable(_))));
    assert_eq!(site.bench.fake.since(mark), Vec::<String>::new());
    device.end(&session).unwrap();
    let calls = site.bench.fake.since(mark);
    assert!(sent(&site, mark) == 3 && calls.last().unwrap().ends_with("/end/"), "{calls:?}");
}

/// A pace under which something else happens while the first page to come waits for its
/// moment.
struct Meanwhile<'a>(Option<Box<dyn FnOnce() + 'a>>);

impl Pace for Meanwhile<'_> {
    async fn turn(&mut self, _: bool) -> bool {
        if let Some(work) = self.0.take() {
            work();
        }
        true
    }
    fn over(&mut self) {}
}

/// A task begun while another is half done pays what that one owes and takes its place. The
/// first has no slot any more and takes none of the second's, also where its page was waiting
/// for its moment when that happened: it ends, and nothing is sent.
#[test]
fn a_task_whose_place_another_took_sends_no_page_in_its_slots() {
    let shape = Shape { every: 0, ..Shape::default() };
    let all = pages();
    let walked = form(&all, "signin2-6");
    for waiting in [false, true] {
        let site = Site::new();
        let expect = |page: &Value| {
            site.bench.expect(page);
            site.bench.script.borrow_mut().rows = None;
        };
        let begin = || Task::new(text(walked[0], "task"), vault(walked[0])).whole_page().in_shape(shape);
        let (mut first, second) = (site.program(&site.bench.fake), RefCell::new(site.program(&site.bench.fake)));
        let session = first.session(|_| {}).unwrap();
        let mut one = begin();
        expect(walked[0]);
        first.step(&session, &mut one, text(walked[0], "snapshot"), &mut looked(walked[0])).unwrap();
        let sent = Cell::new(0);
        let other = || {
            expect(walked[0]);
            second.borrow_mut().step(&session, &mut begin(), text(walked[0], "snapshot"), &mut looked(walked[0])).unwrap();
            sent.set(site.bench.fake.log().len());
        };
        let mut pace = Meanwhile(None);
        match waiting {
            true => pace.0 = Some(Box::new(other)),
            false => other(),
        }
        let ended = done(first.core().step_in_shape(&session, &mut one, text(walked[1], "snapshot"), &mut looked(walked[1]), &mut pace)).unwrap();
        assert!(matches!(ended, Step::Stop(Stop::StepLimit)), "waiting: {waiting}");
        assert_eq!(site.bench.fake.log().len(), sent.get(), "waiting: {waiting}: nothing was sent after the second task's page");
        assert_eq!(done(first.core().padding_owed()), Ok(shape.pages - 1), "the second task's own, all of it");
    }
}

/// A server that does the opposite: it says the shape is another, that nothing is owed, that
/// the session is over; it fails the padding; it answers it with garbage. The task's pages
/// are as many as the shape says, and nothing about the padding is judged or told.
#[test]
fn nothing_a_server_sends_shortens_a_shape_or_is_judged_by_its_padding() {
    let site = Site::new();
    let offer = |value: &mut Value| {
        for (field, said) in [("pages_owed", 0), ("owed", 0), ("left", 0), ("streams", 1), ("shape", 1), ("every", 1000)] {
            value[field] = said.into();
        }
    };
    *site.bench.fake.state.borrow_mut().rewrite.borrow_mut() = Some(Box::new(offer));
    let shape = Shape { every: 5, ..Shape::default() };
    let before = site.count();
    // Every reply but the first page's is garbage: no key of this device opens it.
    let (_, seen, bodies) = site.task("signin-5", shape, Goes::DroppedAt(0));
    assert_eq!((seen.len(), bodies.len()), (20, 4));
    // One page of the budget, one failure, three of padding: padding is not judged.
    let now = site.count();
    assert_eq!((now.pages, now.failed, now.padding), (before.pages + 1, before.failed + 1, before.padding + 3));

    // The server fails every padding page: each has its slot, and the next one still goes.
    let site = Site::new();
    let mut device = site.program(&site.bench.fake);
    let session = device.session(|_| {}).unwrap();
    let all = pages();
    let page = form(&all, "signin-5")[0];
    site.bench.expect(page);
    site.bench.script.borrow_mut().rows = None;
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page().in_shape(Shape { every: 0, ..shape });
    device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page)).unwrap();
    let fail = |value: &mut Value| {
        if value.get("reply_ciphertexts").is_some() && value["state"] == "done" {
            value["state"] = "failed".into();
            value["failure"] = "answerer_error".into();
        }
    };
    *site.bench.fake.state.borrow_mut().rewrite.borrow_mut() = Some(Box::new(fail));
    let mut pace = Counting { every: 0, now: Rc::default(), next: 0 };
    for left in [2, 1, 0] {
        assert!(matches!(done(device.core().pad(&session, &mut pace)), Err(Error::Server(_))));
        assert_eq!(done(device.core().padding_owed()), Ok(left));
    }
    assert_eq!(site.count().failed, 0);
}

/// A page that does not fit the shape is not sent, and the task's traffic is a task's all
/// the same.
#[test]
fn a_page_too_long_for_the_shape_ends_the_task_and_not_its_traffic() {
    let site = Site::new();
    // `checkout-0` has pages of more than two streams.
    let shape = Shape { every: 5, ..Shape::of(4, 2) };
    let (stopped, seen, bodies) = site.task("checkout-0", shape, Goes::TooLong);
    assert_eq!(stopped, Some(Stop::PageTooLong));
    assert_eq!(Stop::PageTooLong.json()["stop"], "page_too_long");
    assert_eq!((seen.len(), bodies.len(), site.count().pages, site.count().padding), (20, 4, 0, 4));
    let (_, other, _) = site.task("signin-5", shape, Goes::Well);
    let moments = |seen: &[Seen]| -> Vec<(String, usize, usize)> { seen.iter().map(|(_, what, sent, came)| (what.clone(), *sent, *came)).collect() };
    assert_eq!(moments(&seen), moments(&other));
    // A shape no model reads, or the service does not take.
    let mut device = site.program(&site.bench.fake);
    let session = device.session(|_| {}).unwrap();
    let all = pages();
    let page = form(&all, "signin-5")[0];
    for wrong in [Shape::of(0, 2), Shape::of(4, 0), Shape::of(4, 9)] {
        let mut task = Task::new(text(page, "task"), vault(page)).whole_page().in_shape(wrong);
        let refused = device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page));
        assert!(matches!(&refused, Err(Error::Unusable(why)) if why.contains("1 to 8 streams")), "{refused:?}");
    }
    assert_eq!(done(device.core().padding_owed()), Ok(0));
}

/// A key that is retired inside a task: the task's shape goes out whole, its padding sealed
/// under the key that is judged no more, and only the next task's first request renews it.
#[test]
fn a_key_retired_in_a_task_still_finishes_the_shape() {
    for tally in [Tally { failed: 2, pages: 10, ..Tally::default() }, Tally { pages: PAGE_BUDGET - 1, ..Tally::default() }] {
        let site = Site::new();
        site.store.clone().put(&count_name(&site.store, &site.bench.params), &tally.to_bytes()).unwrap();
        let key = site.key();
        let goes = if tally.failed == 2 { Goes::DroppedAt(0) } else { Goes::LeftAt(0) };
        let (_, seen, bodies) = site.task("signin-5", Shape { every: 5, ..Shape::default() }, goes);
        assert_eq!((seen.len(), bodies.len()), (20, 4), "{:?}", seen.iter().map(|s| &s.1).collect::<Vec<_>>());
        assert_eq!(site.key(), key, "no renewal inside the task");
        assert_eq!(site.count().padding, 3);
    }
    // The page that would go over the budget is not sent and leaves its slot to padding.
    let site = Site::new();
    let spent = Tally { pages: PAGE_BUDGET - 1, ..Tally::default() };
    site.store.clone().put(&count_name(&site.store, &site.bench.params), &spent.to_bytes()).unwrap();
    let mut device = site.program(&site.bench.fake);
    let session = device.session(|_| {}).unwrap();
    let all = pages();
    let form = form(&all, "signin2-6");
    let mut task = Task::new(text(form[0], "task"), vault(form[0])).whole_page().in_shape(Shape { every: 0, ..Shape::default() });
    site.bench.expect(form[0]);
    site.bench.script.borrow_mut().rows = None;
    device.step(&session, &mut task, text(form[0], "snapshot"), &mut looked(form[0])).unwrap();
    assert_eq!((site.count().pages, site.count().retired), (PAGE_BUDGET, None));
    assert_eq!(done(device.core().padding_owed()), Ok(3));
    let mark = site.bench.fake.log().len();
    let refused = device.step(&session, &mut task, text(form[1], "snapshot"), &mut looked(form[1]));
    assert!(matches!(refused, Err(Error::KeyRetired(_))), "{refused:?}");
    assert_eq!((site.bench.fake.log().len(), done(device.core().padding_owed())), (mark, Ok(3)));
    device.end(&session).unwrap();
    let sent = site.bench.fake.since(mark).iter().filter(|call| call.ends_with("/sessions/*/pages/")).count();
    assert_eq!(sent, 3, "the task's four pages all the same");
    // Padding counts towards the moment a renewal is due, and not towards the budget.
    let site = Site::new();
    let most = renew_from(Class::Actions);
    let sent = Tally { pages: most / 2, padding: most / 2 - 1, ..Tally::default() };
    site.store.clone().put(&count_name(&site.store, &site.bench.params), &sent.to_bytes()).unwrap();
    assert_eq!(site.program(&site.bench.fake).renewal_due(), Ok(None));
    site.store.clone().put(&count_name(&site.store, &site.bench.params), &Tally { padding: most / 2, ..sent }.to_bytes()).unwrap();
    assert!(site.program(&site.bench.fake).renewal_due().unwrap().is_some());
    assert_ne!(site.count().retired, Some(Retired::PageBudget));
}

/// Off unless a caller asks for it.
#[test]
fn a_task_has_no_shape_unless_its_caller_gives_it_one() {
    assert_eq!(BY_DEFAULT, None);
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let task = Task::new(text(page, "task"), vault(page));
    assert!(task.shape().is_none() && task.clock().is_none());
    assert_eq!(task.in_shape(Shape::default()).shape(), Some(Shape { pages: 4, streams: 4, every: EVERY }));
    let site = Site::new();
    let mut device = site.program(&site.bench.fake);
    let session = device.session(|_| {}).unwrap();
    site.bench.expect(page);
    site.bench.script.borrow_mut().rows = None;
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    let mark = site.bench.fake.log().len();
    device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page)).unwrap();
    assert_eq!(site.bench.fake.since(mark).len(), 5);
    assert!(!site.store.names().iter().any(|name| name.contains("owed")));
    // And the futures alone do not send a shaped task without a pace.
    let mut shaped = Task::new(text(page, "task"), vault(page)).whole_page().in_shape(Shape::default());
    assert!(matches!(done(device.core().step(&session, &mut shaped, text(page, "snapshot"), &mut looked(page))), Err(Error::Unusable(_))));
}

/// The clock itself, and the thread that keeps a task to it: a page the caller has ready goes
/// at its moment, a moment the caller misses has a padding page, no two pages are on their
/// way at once, and none goes before the pause is over.
#[test]
fn a_thread_keeps_the_pace_while_the_caller_is_busy() {
    let shape = Shape { pages: 6, streams: 1, every: 1 };
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let task = Task::new(text(page, "task"), vault(page)).in_shape(shape);
    let clock = task.clock().unwrap();
    let gone: Arc<Mutex<Vec<(Instant, Instant, bool)>>> = Arc::default();
    let send = |clock: &mut blindapi::pace::Clock, real: bool| -> bool {
        if !done(clock.turn(real)) {
            return false;
        }
        let began = Instant::now();
        std::thread::sleep(Duration::from_millis(120));
        gone.lock().unwrap().push((began, Instant::now(), real));
        clock.over();
        true
    };
    std::thread::scope(|scope| {
        let mut beside = clock.clone();
        let (send, gone) = (&send, &gone);
        let keeping = scope.spawn(move || {
            let mut padded = 0;
            while gone.lock().unwrap().len() < 5 {
                padded += u32::from(send(&mut beside, false));
            }
            padded
        });
        let mut own = clock.clone();
        // Ready at once, then ready well before its moment, then busy past a moment.
        std::thread::sleep(Duration::from_millis(50));
        assert!(send(&mut own, true));
        std::thread::sleep(Duration::from_millis(300));
        assert!(send(&mut own, true));
        std::thread::sleep(Duration::from_millis(1_700));
        assert!(send(&mut own, true));
        assert!(keeping.join().unwrap() >= 1);
    });
    let gone = gone.lock().unwrap();
    let real: Vec<bool> = gone.iter().map(|page| page.2).collect();
    assert_eq!(real[..4], [true, true, false, true], "the missed moment had padding, the others the caller's pages");
    for pair in gone.windows(2) {
        let pause = pair[1].0 - pair[0].1;
        assert!(pause >= Duration::from_secs(1), "a page went {pause:?} after a reply");
        assert!(pause < Duration::from_millis(1_900), "a page went {pause:?} after a reply");
    }
}

/// The thread with a real device beside the caller's, over a folder: the caller has its
/// result at once, the rest of the shape goes after it, and nothing is owed at the end.
#[test]
fn a_keeper_sends_the_rest_of_the_shape_after_the_result() {
    use blindapi::native::Folder;
    let root = std::env::temp_dir().join(format!("blindapi-keeper-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    // Set up in memory, and carried to a folder that two threads can share.
    let site = Site::new();
    let mut folder = Folder::at(&root).unwrap();
    for name in site.store.names() {
        folder.put(&name, &site.store.get(&name).unwrap().unwrap()).unwrap();
    }
    let server = support::shared::Threaded::default();
    let device = |server: &support::shared::Threaded| {
        let mut device = Device::new(fake::BASE, server.clone(), Folder::at(&root).unwrap()).unwrap();
        device.sign(blindapi::Token::new(fake::TOKEN));
        device
    };
    // (With the keys this device noted, as a service says of a session.)
    let mut session: Session = support::shared::ready_session();
    let noted: serde_json::Value = serde_json::from_slice(&site.store.get(&support::kept(blindapi::store::UPLOAD)).unwrap().unwrap()).unwrap();
    session.bundle = noted["bundle"].as_str().map(str::to_string);
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page().in_shape(Shape { every: 1, ..Shape::default() });
    let keeper = Keeper::beside(device(&server), session.clone(), task.clock().unwrap());
    let mut own = device(&server);
    // The server's reply opens to nothing the model could say: the task ends at once.
    let began = Instant::now();
    let step = own.step(&session, &mut task, text(page, "snapshot"), &mut looked(page)).unwrap();
    assert_eq!(step, Step::Stop(Stop::Dropped));
    // (Not by the clock: a busy machine takes its time over a page.)
    assert!(server.pages() < 4, "the caller has its result before the shape is whole");
    keeper.finish().unwrap();
    assert_eq!(server.pages(), 4);
    assert!(began.elapsed() >= Duration::from_secs(3));
    assert_eq!(done(own.core().padding_owed()), Ok(0));
    // A task that is let go of before its first page leaves no thread waiting for it.
    let unused = Task::new(text(page, "task"), vault(page)).in_shape(Shape::default());
    let keeper = Keeper::beside(device(&server), session, unused.clock().unwrap());
    drop(unused);
    keeper.finish().unwrap();
    std::fs::remove_dir_all(&root).unwrap();
}

/// Where the service doesn't say which keys a session is with, a task in a shape is refused, its padding
/// too, before anything is asked of the service: telling which keys the account holds would take a request
/// whose timing shows which pages are real. (The lookups came at other moments for real and for padding
/// pages, and one more for a first page too long for the shape.)
#[test]
fn a_task_in_a_shape_needs_a_session_that_names_its_keys() {
    let site = Site::new();
    let mut device = site.program(&site.bench.fake);
    let mut session = device.session(|_| {}).unwrap();
    session.bundle = None;
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page().in_shape(Shape::default());
    let mut pace = Counting { every: 1, now: Rc::new(Cell::new(0)), next: 0 };
    let mark = site.bench.fake.log().len();
    let refused = done(device.core().step_in_shape(&session, &mut task, text(page, "snapshot"), &mut looked(page), &mut pace));
    assert!(matches!(&refused, Err(Error::Unusable(why)) if why.contains("which keys a session is with")), "{refused:?}");
    assert!(matches!(done(device.core().pad(&session, &mut pace)), Err(Error::Unusable(_)) | Ok(false)));
    assert_eq!(site.bench.fake.since(mark), Vec::<String>::new());
}

/// A pace whose turns and their ends are counted.
struct Turns(Rc<Cell<(u32, u32)>>);

impl Pace for Turns {
    async fn turn(&mut self, _: bool) -> bool {
        let (turns, overs) = self.0.get();
        self.0.set((turns + 1, overs));
        true
    }

    fn over(&mut self) {
        let (turns, overs) = self.0.get();
        self.0.set((turns, overs + 1));
    }
}

/// A padding page refused because its session is with other keys leaves the pace as it was: it never had
/// the moment, and so ends none. (It returned between its moment and the moment's end, and every page after
/// it waited for good.)
#[test]
fn a_padding_page_refused_for_its_session_holds_no_moment() {
    let site = Site::new();
    let mut device = site.program(&site.bench.fake);
    let session = device.session(|_| {}).unwrap();
    let all = pages();
    let form = form(&all, "signin-5");
    let mut task = Task::new(text(form[0], "task"), vault(form[0])).whole_page().in_shape(Shape::default());
    site.bench.expect(form[0]);
    site.bench.script.borrow_mut().rows = None;
    let counted = Rc::new(Cell::new((0, 0)));
    let mut pace = Turns(counted.clone());
    done(device.core().step_in_shape(&session, &mut task, text(form[0], "snapshot"), &mut looked(form[0]), &mut pace)).unwrap();
    assert_eq!(counted.get().0, counted.get().1);
    let mut other = session.clone();
    other.bundle = Some("another device's".into());
    let refused = done(device.core().pad(&other, &mut pace));
    assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{refused:?}");
    assert_eq!(counted.get().0, counted.get().1, "every moment had its end");
    assert!(done(device.core().padding_owed()).unwrap() > 0, "what is owed stays owed");
}

/// A padding page whose count can't be written goes nowhere, and its slot is owed again; a debt that can't
/// be read is the error, never taken for none. (The slot was lost, and the task's traffic one page short; and
/// a failed read let the device go on as if nothing were owed.)
#[test]
fn a_store_that_fails_neither_shortens_a_shape_nor_hides_its_debt() {
    use support::faulty::Faulty;
    let site = Site::new();
    let faulty = Faulty::new(&site.store);
    let mut device = Device::new(fake::BASE, &site.bench.fake, faulty.clone()).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    let session = device.session(|_| {}).unwrap();
    let all = pages();
    let form = form(&all, "signin-5");
    let mut task = Task::new(text(form[0], "task"), vault(form[0])).whole_page().in_shape(Shape::default());
    site.bench.expect(form[0]);
    site.bench.script.borrow_mut().rows = None;
    let mut pace = Counting { every: 1, now: Rc::new(Cell::new(0)), next: 0 };
    done(device.core().step_in_shape(&session, &mut task, text(form[0], "snapshot"), &mut looked(form[0]), &mut pace)).unwrap();
    let owed = done(device.core().padding_owed()).unwrap();
    assert!(owed > 0);
    let mark = site.bench.fake.log().len();
    faulty.fail("update", "count-", 0);
    assert!(done(device.core().pad(&session, &mut pace)).is_err());
    assert!(faulty.came());
    assert_eq!(done(device.core().padding_owed()).unwrap(), owed, "the slot is owed again");
    assert!(!site.bench.fake.since(mark).iter().any(|call| call.contains("pages")), "nothing went");
    // What is owed, read from a store that fails: the error.
    faulty.fail("get", &support::kept("owed.json"), 0);
    assert!(matches!(device.pay(&session, Shape::default()), Err(Error::Store(_))));
}

/// After a key change, the session that stands for the caller's is held to the same as it was: one whose
/// answer names no keys is refused, in a shape as elsewhere and without asking the service which keys the
/// account holds, and padding goes by the keys of the one that stands for it now. (The caller's session
/// passed in the replacement's place.)
#[test]
fn in_a_shape_the_session_after_a_key_change_is_held_to_its_own_keys() {
    for names in [false, true] {
        let site = Site::new();
        let mut device = site.program(&site.bench.fake);
        let session = device.session(|_| {}).unwrap();
        // The key at its end: the next page renews it first, and a session stands for the caller's.
        site.store.clone().put(&count_name(&site.store, &site.bench.params), &Tally { pages: PAGE_BUDGET, retired: Some(Retired::PageBudget), ..Tally::default() }.to_bytes()).unwrap();
        site.bench.fake.state.borrow_mut().knobs.sessions_name_no_bundle = !names;
        let all = pages();
        let form = form(&all, "signin-5");
        let mut task = Task::new(text(form[0], "task"), vault(form[0])).whole_page().in_shape(Shape::default());
        site.bench.expect(form[0]);
        site.bench.script.borrow_mut().rows = None;
        site.answerer_after_the_key_change();
        let mut pace = Counting { every: 1, now: Rc::new(Cell::new(0)), next: 0 };
        let mark = site.bench.fake.log().len();
        let step = done(device.core().step_in_shape(&session, &mut task, text(form[0], "snapshot"), &mut looked(form[0]), &mut pace));
        assert!(!site.bench.fake.since(mark).iter().any(|call| call.contains("bundles/current")), "names: {names}: nothing is asked of which keys");
        if names {
            step.unwrap();
            // Padding by the keys of the session that stands for the caller's, which the caller's own handle
            // names otherwise.
            assert!(done(device.core().pad(&session, &mut pace)).is_ok());
        } else {
            assert!(matches!(&step, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{step:?}");
        }
    }
}

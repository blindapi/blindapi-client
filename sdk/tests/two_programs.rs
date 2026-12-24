//! Two programs on one store, and a server that chooses when each of them hears back: the
//! sequences in which `sdk/src/rotation.rs` has to keep what it says, with a store and a
//! transport that let one program work in the middle of another's step.

mod support;

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

use blindapi::rotation::renew_from;
use blindapi::store;
use blindapi::tally::key_id;
use blindapi::transport::{AsyncTransport, Request, Response, Transport};
use blindapi::{Class, Core, Device, Error, Renewed, Retired, Session, Stop, Store, Tally, Task, FAILED_REPLIES};
use serde_json::Value;
use support::bench::{answerer, model_bytes, Bench};
use support::fake::{self, Fake};
use support::shared::{program, renewed_by_another, Between, Hooked, Shared, GOING};
use support::{count_name, earlier_count_name, form, looked, pages, secret_name, text, vault};

const NOTE: &str = "actions-rotation.json";

fn later() -> String {
    let text = support::chain(5, 1, 2, "");
    blindapi::crypto::chain::allow_made_up_at(&text, 1);
    text
}

fn id_of(params: &str) -> String {
    blindapi::crypto::chain::id_of(params)
}

/// The service, reached by a program one of whose answers the server holds back.
struct Held<'a> {
    fake: &'a Fake,
    at: &'static str,
    held: Rc<Cell<bool>>,
}

impl AsyncTransport for Held<'_> {
    async fn send(&self, request: Request) -> Result<Response, String> {
        let holds = request.url.contains(self.at);
        let answer = Transport::send(&self.fake, request);
        if holds {
            std::future::poll_fn(|_| if self.held.get() { Poll::Pending } else { Poll::Ready(()) }).await;
        }
        answer
    }
}

/// The server has done what was asked, and holds its answer back while other programs work.
struct After<'a> {
    fake: &'a Fake,
    at: &'static str,
    times: Cell<u32>,
    meanwhile: RefCell<Box<dyn FnMut() + 'a>>,
}

impl Transport for &After<'_> {
    fn send(&self, request: Request) -> Result<Response, String> {
        let holds = self.times.get() > 0 && request.url.contains(self.at);
        let answer = Transport::send(&self.fake, request);
        if holds {
            self.times.set(self.times.get() - 1);
            (self.meanwhile.borrow_mut())();
        }
        answer
    }
}

/// The connection is lost at a request, so many times.
struct Loses<'a> {
    fake: &'a Fake,
    at: &'static str,
    times: Cell<u32>,
}

impl Transport for &Loses<'_> {
    fn send(&self, request: Request) -> Result<Response, String> {
        if self.times.get() > 0 && request.url.contains(self.at) {
            self.times.set(self.times.get() - 1);
            return Err("the connection was lost".into());
        }
        Transport::send(&self.fake, request)
    }
}

fn poll<F: Future + ?Sized>(future: &mut Pin<Box<F>>) -> Poll<F::Output> {
    future.as_mut().poll(&mut Context::from_waker(Waker::noop()))
}

fn a_page<T: Transport, S: Store>(bench: &Bench, device: &mut Device<T, S>, session: &Session, garbled: bool) -> Result<Option<Stop>, Error> {
    let all = pages();
    let page = form(&all, "signin-5")[0];
    bench.expect(page);
    bench.script.borrow_mut().rows = None;
    bench.script.borrow_mut().garble = garbled.then_some(2);
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    device.step(session, &mut task, text(page, "snapshot"), &mut looked(page))?;
    Ok(task.stopped().cloned())
}

fn key(store: &Shared, params: &str) -> Option<Vec<u8>> {
    store.get(&secret_name(params)).unwrap()
}

/// The count of this key, whether or not it is the one in use.
fn count_of(store: &Shared, params: &str, key: &[u8]) -> (String, Tally) {
    let chain = blindapi::crypto::Chain::parse(params).unwrap();
    let name = store::count_name(Class::Actions, chain.secret_id(), &key_id(key));
    let kept = store.get(&name).unwrap().expect("a key has a count from before it is kept to after it is gone");
    (name, Tally::read(Some(&kept)))
}

/// The key in use has sent as many pages as make its renewal due.
fn due(store: &Shared, params: &str) {
    let name = count_name(store, params);
    let count = Tally::read(store.get(&name).unwrap().as_deref());
    store.clone().put(&name, &Tally { pages: renew_from(Class::Actions), ..count }.to_bytes()).unwrap();
}

fn note(store: &Shared) -> Option<Value> {
    serde_json::from_slice(&store.get(NOTE).unwrap()?).ok()
}

/// An answerer that answers under whatever key the store has when a page comes.
fn answerer_by_the_store(bench: &Bench, shared: &Shared) {
    let (params, store, script) = (bench.params.clone(), shared.clone(), bench.script.clone());
    *bench.fake.answerer.borrow_mut() = Box::new(move |sent: &[u8]| {
        let secret = store.get(&secret_name(&params)).unwrap().unwrap();
        answerer(&params, &secret, script.clone())(sent)
    });
}

/// 1. A server names the earlier release to one program, holds back a file that program
/// fetches, and moves the device on with another program meanwhile. The first finds, in the
/// step in which it would write its own, that the class has gone further.
#[test]
fn a_device_is_not_taken_back_by_a_file_that_was_held_back() {
    // A program that keeps the files under the model's name, and one like the other with a
    // new model file to fetch.
    for named in [true, false] {
        let bench = Bench::new();
        let (before, after) = (bench.params.clone(), later());
        let fake = &bench.fake;
        let shared = Shared::default();
        program(fake, &shared, None).set_up(|_| {}).unwrap();
        let was = fake.state.borrow().model.clone();
        let other = if named { was.clone() } else { [was.clone(), vec![0]].concat() };
        let moves_to = |release: &str, params: &str, model: &[u8]| {
            let mut state = fake.state.borrow_mut();
            let still = id_of(&String::from_utf8(state.params.clone()).unwrap());
            state.release = release.into();
            state.params = params.as_bytes().to_vec();
            state.model = model.to_vec();
            state.knobs.still_serves = vec![still];
        };
        moves_to("scribe-3", &before, &other);
        let between = Between::new(fake, "blobs/GET/model", || {
            moves_to("scribe-2", &after, &was);
            assert_eq!(program(fake, &shared, None).renew(true, |_| {}), Ok(Renewed::Done));
            moves_to("scribe-3", &before, &other);
        });
        between.times.set(1);
        let mut stale = Device::new(fake::BASE, &between, shared.clone()).unwrap();
        stale.sign(blindapi::Token::new(fake::TOKEN));
        let mut stale = if named { stale.for_model("scribe") } else { stale };
        let refused = stale.set_up(|_| {});
        assert!(matches!(&refused, Err(Error::Release(why)) if why.contains("does not go back")), "{refused:?}");
        // The device is where it went: no key on the earlier parameters, and its bundle, its
        // files and its requests are the later ones'.
        assert!(key(&shared, &before).is_none() && key(&shared, &after).is_some());
        assert_eq!(fake.current_chain(), Some(id_of(&after)));
        assert_eq!(program(fake, &shared, None).release().unwrap(), "scribe-2");
        moves_to("scribe-2", &after, &was);
        *fake.answerer.borrow_mut() = answerer(&after, &key(&shared, &after).unwrap(), bench.script.clone());
        let mut device = program(fake, &shared, None);
        let session = device.session(|_| {}).unwrap();
        assert_eq!(a_page(&bench, &mut device, &session, false), Ok(None));
    }
}

/// The same held up later still, after it was let through and before it writes: whatever it
/// puts back, nothing is sealed under the parameters the class has left.
#[test]
fn what_a_late_program_puts_back_of_earlier_parameters_is_not_used() {
    for at in ["release.json", "secret-", "count-"] {
        let bench = Bench::new();
        let (before, after) = (bench.params.clone(), later());
        let fake = &bench.fake;
        let shared = Shared::default();
        program(fake, &shared, None).set_up(|_| {}).unwrap();
        let moves_to = |release: &str, params: &str| {
            let mut state = fake.state.borrow_mut();
            let still = id_of(&String::from_utf8(state.params.clone()).unwrap());
            state.release = release.into();
            state.params = params.as_bytes().to_vec();
            state.knobs.still_serves = vec![still];
        };
        // For the last two the late program has a key to draw: the one there was is gone.
        if at != "release.json" {
            shared.clone().remove(&secret_name(&before)).unwrap();
        }
        let store = Hooked::on(&shared, at, || {
            // (Another program, which has a key: set up again, and moved on.)
            program(fake, &shared, None).set_up(|_| {}).unwrap();
            moves_to("scribe-2", &after);
            assert_eq!(program(fake, &shared, None).renew(true, |_| {}), Ok(Renewed::Done));
            moves_to("scribe-3", &before);
        });
        moves_to("scribe-3", &before);
        let mut late = Device::new(fake::BASE, fake, store).unwrap();
        late.sign(blindapi::Token::new(fake::TOKEN));
        let ended = late.set_up(|_| {});
        assert!(ended.is_err(), "{at}: {ended:?}");
        assert!(key(&shared, &before).is_none(), "{at}: no key is left on the earlier parameters");
        // A request goes under the later parameters or not at all; a set-up mends it.
        moves_to("scribe-2", &after);
        *fake.answerer.borrow_mut() = answerer(&after, &key(&shared, &after).unwrap(), bench.script.clone());
        let mut device = program(fake, &shared, None);
        // (A note of a release that never came to be is one the session's is earlier than.)
        let ended = device.load().and_then(|()| {
            let session = device.session(|_| {})?;
            a_page(&bench, &mut device, &session, false)
        });
        if let Err(refused) = ended {
            assert!(matches!(&refused, Error::NotSetUp(_) | Error::Release(_)), "{at}: {refused:?}");
            let mark = fake.log().len();
            device.set_up(|_| {}).unwrap();
            assert!(!fake.since(mark).iter().any(|call| call.contains("PUT")), "{at}: with nothing to send");
        }
        let session = device.session(|_| {}).unwrap();
        assert_eq!(a_page(&bench, &mut device, &session, false), Ok(None), "{at}");
    }
}

/// 2. The switch of a stale renewal, finished beside a newer one. The key between the two was
/// retired by three failed replies, and stays so: its count is its own and is begun once.
#[test]
fn a_retired_key_never_gets_a_fresh_count() {
    let bench = Bench::new();
    let fake = &bench.fake;
    let shared = Shared::default();
    program(fake, &shared, None).set_up(|_| {}).unwrap();
    answerer_by_the_store(&bench, &shared);
    let first = key(&shared, &bench.params).unwrap();
    due(&shared, &bench.params);
    // The third program's renewal, of the second key, held at the server's answer.
    let held = Rc::new(Cell::new(true));
    let mut third: Core<Held, Shared> = Core::new(fake::BASE, Held { fake, at: "/promote/", held: held.clone() }, shared.clone()).unwrap();
    third.sign(blindapi::Token::new(fake::TOKEN));
    #[allow(clippy::type_complexity)]
    let renewal: RefCell<Option<Pin<Box<dyn Future<Output = Result<Renewed, Error>> + '_>>>> = RefCell::default();
    let third = RefCell::new(Some(&mut third));
    let holder = RefCell::new(program(fake, &shared, None));
    let second = RefCell::new(Vec::new());
    // What happens while the first program waits for the answer to its `promote`.
    let after = After { fake, at: "/promote/", times: Cell::new(1), meanwhile: RefCell::new(Box::new(|| {
        assert_eq!(program(fake, &shared, None).renew(true, |_| {}), Ok(Renewed::Done));
        *second.borrow_mut() = key(&shared, &bench.params).unwrap();
        assert_ne!(*second.borrow(), first);
        let mut holder = holder.borrow_mut();
        let session = holder.session(|_| {}).unwrap();
        for _ in 0..FAILED_REPLIES {
            assert_eq!(a_page(&bench, &mut holder, &session, true), Ok(Some(Stop::Dropped)));
        }
        let core = third.borrow_mut().take().unwrap();
        let mut future: Pin<Box<dyn Future<Output = Result<Renewed, Error>>>> = Box::pin(core.renew(true, async |_| {}, |_| {}));
        assert!(poll(&mut future).is_pending());
        *renewal.borrow_mut() = Some(future);
    })) };
    let mut stale = Device::new(fake::BASE, &after, shared.clone()).unwrap();
    stale.sign(blindapi::Token::new(fake::TOKEN));
    let ended = stale.renew(true, |_| {});
    held.set(false);
    assert_eq!(poll(renewal.borrow_mut().as_mut().unwrap()), Poll::Ready(Ok(Renewed::Done)));
    assert_eq!(ended, Ok(Renewed::Done), "its key was renewed, whoever finished it");
    let now = key(&shared, &bench.params).unwrap();
    assert!(now != *second.borrow() && now != first);
    let count = count_of(&shared, &bench.params, &second.borrow()).1;
    assert_eq!((count.pages, count.failed, count.retired), (3, FAILED_REPLIES, Some(Retired::FailedReplies)));
    // The program that held that key goes on under the third.
    let mut holder = holder.borrow_mut();
    let session = holder.session(|_| {}).unwrap();
    assert_eq!(a_page(&bench, &mut holder, &session, false), Ok(None));
    assert_eq!(count_of(&shared, &bench.params, &second.borrow()).1.pages, 3);
    assert_eq!(count_of(&shared, &bench.params, &now).1, Tally { pages: 1, keys_before: 2, ..Tally::default() });
}

/// 3. A set-up that waits for one answer while another program renews the key: it gives way,
/// and the bundle in service stays the new key's.
#[test]
fn a_set_up_beside_a_renewal_gives_way_to_it() {
    // At the question which bundle is current, at the registration, and at the completion of
    // a bundle that has to be sent again (the account's was taken away).
    for at in ["bundles/current", "/bundles/", "/complete/"] {
        let bench = Bench::new();
        let fake = &bench.fake;
        let shared = Shared::default();
        program(fake, &shared, None).set_up(|_| {}).unwrap();
        let old = key(&shared, &bench.params).unwrap();
        if at != "bundles/current" {
            fake.replace_bundle();
        }
        let bundle = RefCell::new(None);
        let between = Between::new(fake, at, || {
            assert_eq!(renewed_by_another(fake, &shared, None, &count_name(&shared, &bench.params)), Ok(Renewed::Done));
            *bundle.borrow_mut() = fake.current_id();
        });
        between.times.set(1);
        let mut other = Device::new(fake::BASE, &between, shared.clone()).unwrap();
        other.sign(blindapi::Token::new(fake::TOKEN));
        let ended = other.set_up(|_| {});
        assert_ne!(key(&shared, &bench.params).unwrap(), old);
        assert_eq!(fake.current_id(), *bundle.borrow(), "{at}: {ended:?}");
        if at == "bundles/current" {
            // It had not registered a bundle yet, and registers none: that would abandon an
            // upload of the other's.
            let registered = fake.log().iter().filter(|call| call.as_str() == "POST /api/blindapi/bundles/").count();
            assert_eq!(registered, 2, "the first set-up's and the renewal's: {ended:?}");
        }
        // The next set-up finds what is in service or puts it right, and requests go.
        program(fake, &shared, None).set_up(|_| {}).unwrap();
        answerer_by_the_store(&bench, &shared);
        let mut device = program(fake, &shared, None);
        let session = device.session(|_| {}).unwrap();
        assert_eq!(a_page(&bench, &mut device, &session, false), Ok(None), "{at}");
        assert!(device.keys_held().unwrap().unwrap().mine, "{at}");
    }
}

/// The same where the key is renewed just after the set-up's last part has arrived: the set-up
/// does not ask for its bundle to be completed, which would put a bundle of the old key in the
/// place of the new one's.
#[test]
fn a_set_up_does_not_complete_a_bundle_of_a_key_that_is_gone() {
    let bench = Bench::new();
    let fake = &bench.fake;
    let shared = Shared::default();
    program(fake, &shared, None).set_up(|_| {}).unwrap();
    let parts = fake.state.borrow().parts_received.len() as u32;
    fake.replace_bundle();
    let (arrived, bundle) = (Cell::new(0), RefCell::new(None));
    let after = After {
        fake,
        at: "PUT/part",
        times: Cell::new(parts),
        meanwhile: RefCell::new(Box::new(|| {
            arrived.set(arrived.get() + 1);
            if arrived.get() == parts {
                assert_eq!(renewed_by_another(fake, &shared, None, &count_name(&shared, &bench.params)), Ok(Renewed::Done));
                *bundle.borrow_mut() = fake.current_id();
            }
        })),
    };
    let mut late = Device::new(fake::BASE, &after, shared.clone()).unwrap();
    late.sign(blindapi::Token::new(fake::TOKEN));
    let ended = late.set_up(|_| {});
    assert!(bundle.borrow().is_some(), "the renewal came where it was to come");
    assert!(matches!(&ended, Err(Error::Server(why)) if why.contains("another program")), "{ended:?}");
    let completed = fake.log().iter().filter(|call| call.ends_with("/complete/")).count();
    assert_eq!(completed, 2, "the first set-up's bundle and the renewal's");
    assert_eq!(fake.current_id(), *bundle.borrow());
}

/// 4. The second model of a class moves to later parameters by a set-up whose connection is
/// lost: the key on the earlier ones is let go all the same.
#[test]
fn a_key_left_behind_goes_though_an_answer_is_lost() {
    let before = support::chain(4, 1, 2, "");
    let after = later();
    for at in ["bundles/current", "blobs/GET"] {
        let fake = Fake::new("tacet-1", &before, model_bytes());
        fake.state.borrow_mut().others.insert("heron".into(), ("heron-1".into(), model_bytes()));
        let shared = Shared::default();
        program(&fake, &shared, Some("tacet")).set_up(|_| {}).unwrap();
        fake.state.borrow_mut().params = after.as_bytes().to_vec();
        program(&fake, &shared, Some("heron")).set_up(|_| {}).unwrap();
        let (old, new) = (support::secret_name_in(Class::Spans, &before), support::secret_name_in(Class::Spans, &after));
        assert!(shared.names().contains(&old) && shared.names().contains(&new));
        let loses = Loses { fake: &fake, at, times: Cell::new(1) };
        let mut tacet = Device::new(fake::BASE, &loses, shared.clone()).unwrap().for_model("tacet");
        tacet.sign(blindapi::Token::new(fake::TOKEN));
        assert!(matches!(tacet.set_up(|_| {}), Err(Error::Unreachable(_))));
        tacet.set_up(|_| {}).unwrap();
        assert!(!shared.names().contains(&old), "{at}: the key on the parameters it left is gone");
        assert_eq!(program(&fake, &shared, Some("tacet")).release().unwrap(), "tacet-1");
    }
}

/// 5. A first set-up stopped at any of its writes: a key that is there has its count there
/// already, so no program ever counts pages that a later step sets back.
#[test]
fn a_key_is_never_there_without_its_count() {
    for writes in 0.. {
        let bench = Bench::new();
        let shared = Shared::default();
        shared.writes_left.set(Some(writes));
        let ended = program(&bench.fake, &shared, None).set_up(|_| {});
        shared.writes_left.set(None);
        if let Some(key) = key(&shared, &bench.params) {
            let (name, _) = count_of(&shared, &bench.params, &key);
            // Pages another program counts from here on stay counted.
            let used = Tally { pages: 40, failed: 2, ..Tally::default() };
            shared.clone().put(&name, &used.to_bytes()).unwrap();
            program(&bench.fake, &shared, None).set_up(|_| {}).unwrap();
            assert_eq!(count_of(&shared, &bench.params, &key).1, used, "after {writes} writes");
        }
        if ended.is_ok() {
            assert!(writes > 8, "{writes}");
            break;
        }
    }
}

/// 6. An answer to `promote` that the server holds back until the key it made is itself being
/// renewed: the late program leaves the new renewal alone, and that goes through.
#[test]
fn a_late_answer_leaves_a_renewal_under_way_alone() {
    let bench = Bench::new();
    let fake = &bench.fake;
    let shared = Shared::default();
    program(fake, &shared, None).set_up(|_| {}).unwrap();
    due(&shared, &bench.params);
    let held = Rc::new(Cell::new(true));
    let mut third: Core<Held, Shared> = Core::new(fake::BASE, Held { fake, at: "blobs/PUT/part", held: held.clone() }, shared.clone()).unwrap();
    third.sign(blindapi::Token::new(fake::TOKEN));
    #[allow(clippy::type_complexity)]
    let renewal: RefCell<Option<Pin<Box<dyn Future<Output = Result<Renewed, Error>> + '_>>>> = RefCell::default();
    let third = RefCell::new(Some(&mut third));
    let under_way = RefCell::new(None);
    let after = After { fake, at: "/promote/", times: Cell::new(1), meanwhile: RefCell::new(Box::new(|| {
        assert_eq!(program(fake, &shared, None).renew(true, |_| {}), Ok(Renewed::Done));
        due(&shared, &bench.params);
        let mut future: Pin<Box<dyn Future<Output = Result<Renewed, Error>>>> = Box::pin(third.borrow_mut().take().unwrap().renew(true, async |_| {}, |_| {}));
        assert!(poll(&mut future).is_pending());
        *renewal.borrow_mut() = Some(future);
        *under_way.borrow_mut() = note(&shared);
    })) };
    let mut stale = Device::new(fake::BASE, &after, shared.clone()).unwrap();
    stale.sign(blindapi::Token::new(fake::TOKEN));
    assert_eq!(stale.renew(true, |_| {}), Ok(Renewed::Done), "its key was renewed");
    assert!(under_way.borrow().is_some());
    assert_eq!(note(&shared), *under_way.borrow(), "the new renewal's note is as it was");
    held.set(false);
    assert_eq!(poll(renewal.borrow_mut().as_mut().unwrap()), Poll::Ready(Ok(Renewed::Done)));
    assert_eq!(note(&shared), None);
    answerer_by_the_store(&bench, &shared);
    let mut device = program(fake, &shared, None);
    let session = device.session(|_| {}).unwrap();
    assert_eq!(a_page(&bench, &mut device, &session, false), Ok(None));
    let now = key(&shared, &bench.params).unwrap();
    assert_eq!(count_of(&shared, &bench.params, &now).1, Tally { pages: 1, keys_before: 2, ..Tally::default() });
}

/// 7. A program of a version from before each key had its own count, still running beside this
/// one: from the first use of the key by this version it finds its one count retired, which
/// it goes by, and what it writes there touches no key's count.
#[test]
fn a_program_of_an_earlier_version_stops_and_spends_no_other_keys_budget() {
    let bench = Bench::new();
    let fake = &bench.fake;
    let shared = Shared::default();
    program(fake, &shared, None).set_up(|_| {}).unwrap();
    let first = key(&shared, &bench.params).unwrap();
    let earlier = earlier_count_name(&bench.params);
    // The device as such a version left it: one count, with numbers in it.
    shared.clone().remove(&count_name(&shared, &bench.params)).unwrap();
    shared.clone().put(&earlier, br#"{"pages":9990,"failed":1,"retired":null,"keys_before":3}"#).unwrap();
    program(fake, &shared, None).load().unwrap();
    assert_eq!(count_of(&shared, &bench.params, &first).1, Tally { pages: 9_990, failed: 1, keys_before: 3, ..Tally::default() });
    // What such a program does at a page: it reads, sends nothing where the count says the
    // key is retired, and writes the count back with the fields it knows.
    let of_that_version = || {
        let mut count: Value = serde_json::from_slice(&shared.get(&earlier).unwrap().unwrap()).unwrap();
        // (It knows three reasons; one it cannot read is a count that cannot be read, which
        // retires its key.)
        assert!(count["retired"].is_string(), "it would send a page: {count}");
        count = serde_json::json!({"pages": 0, "failed": 0, "retired": "count_unreadable", "keys_before": 0});
        shared.clone().put(&earlier, count.to_string().as_bytes()).unwrap();
    };
    of_that_version();
    // Also after a renewal, and what it wrote is nothing to the next key.
    due(&shared, &bench.params);
    assert_eq!(program(fake, &shared, None).renew(true, |_| {}), Ok(Renewed::Done));
    of_that_version();
    let second = key(&shared, &bench.params).unwrap();
    answerer_by_the_store(&bench, &shared);
    let mut device = program(fake, &shared, None);
    let session = device.session(|_| {}).unwrap();
    assert_eq!(a_page(&bench, &mut device, &session, false), Ok(None));
    assert_eq!(count_of(&shared, &bench.params, &second).1, Tally { pages: 1, keys_before: 4, ..Tally::default() });
    assert_eq!(count_of(&shared, &bench.params, &first).1.retired, Some(Retired::Replaced));
}

/// 8. Two models of a class whose releases move at different times: once one has moved, the
/// other, whose release is where it was, neither works nor is set up. That is the rule that
/// a class goes forward only, and why the models of a class are moved together.
#[test]
fn a_model_whose_release_did_not_move_waits_for_it() {
    let before = support::chain(4, 1, 2, "");
    let after = later();
    let fake = Fake::new("tacet-1", &before, model_bytes());
    fake.state.borrow_mut().others.insert("heron".into(), ("heron-1".into(), model_bytes()));
    let shared = Shared::default();
    program(&fake, &shared, Some("tacet")).set_up(|_| {}).unwrap();
    program(&fake, &shared, Some("heron")).set_up(|_| {}).unwrap();
    fake.state.borrow_mut().params = after.as_bytes().to_vec();
    assert_eq!(program(&fake, &shared, Some("tacet")).renew(true, |_| {}), Ok(Renewed::Done));
    fake.state.borrow_mut().params = before.as_bytes().to_vec();
    assert!(matches!(program(&fake, &shared, Some("heron")).load(), Err(Error::NotSetUp(_))));
    assert!(matches!(program(&fake, &shared, Some("heron")).set_up(|_| {}), Err(Error::Release(_))));
    fake.state.borrow_mut().params = after.as_bytes().to_vec();
    program(&fake, &shared, Some("heron")).set_up(|_| {}).unwrap();
    program(&fake, &shared, Some("heron")).load().unwrap();
}

/// The server answers the question which bundle is current late, and with a bundle that is
/// still going up.
struct Says<'a> {
    fake: &'a Fake,
    times: Cell<u32>,
    meanwhile: RefCell<Box<dyn FnMut() -> String + 'a>>,
}

impl Transport for &Says<'_> {
    fn send(&self, mut request: Request) -> Result<Response, String> {
        if self.times.get() > 0 && request.url.contains("bundles/current") {
            self.times.set(self.times.get() - 1);
            let bundle = (self.meanwhile.borrow_mut())();
            request.url = format!("{}/api/blindapi/bundles/{bundle}/", fake::BASE);
        }
        Transport::send(&self.fake, request)
    }
}

/// 9. The question which bundle is current is asked for one renewal, and its answer is
/// nothing to the next one.
#[test]
fn an_answer_about_one_renewal_switches_no_other() {
    let bench = Bench::new();
    let fake = &bench.fake;
    let shared = Shared::default();
    program(fake, &shared, None).set_up(|_| {}).unwrap();
    answerer_by_the_store(&bench, &shared);
    due(&shared, &bench.params);
    // A renewal stopped after it asked for the switch.
    shared.writes_left.set(Some(GOING + 2));
    assert!(program(fake, &shared, None).renew(true, |_| {}).is_err());
    shared.writes_left.set(None);
    assert_eq!(note(&shared).unwrap()["asked"], true);

    let held = Rc::new(Cell::new(true));
    let mut third: Core<Held, Shared> = Core::new(fake::BASE, Held { fake, at: "blobs/PUT/part", held: held.clone() }, shared.clone()).unwrap();
    third.sign(blindapi::Token::new(fake::TOKEN));
    #[allow(clippy::type_complexity)]
    let renewal: RefCell<Option<Pin<Box<dyn Future<Output = Result<Renewed, Error>> + '_>>>> = RefCell::default();
    let third = RefCell::new(Some(&mut third));
    let second = RefCell::new(Vec::new());
    let says = Says { fake, times: Cell::new(1), meanwhile: RefCell::new(Box::new(|| {
        assert_eq!(program(fake, &shared, None).renew(true, |_| {}), Ok(Renewed::Done));
        *second.borrow_mut() = key(&shared, &bench.params).unwrap();
        due(&shared, &bench.params);
        let mut future: Pin<Box<dyn Future<Output = Result<Renewed, Error>>>> = Box::pin(third.borrow_mut().take().unwrap().renew(true, async |_| {}, |_| {}));
        assert!(poll(&mut future).is_pending());
        *renewal.borrow_mut() = Some(future);
        fake.arrived().unwrap().0
    })) };
    let mut asks = Device::new(fake::BASE, &says, shared.clone()).unwrap();
    asks.sign(blindapi::Token::new(fake::TOKEN));
    let session = program(fake, &shared, None).session(|_| {}).unwrap();
    let _ = a_page(&bench, &mut asks, &session, false);
    assert_eq!(key(&shared, &bench.params).unwrap(), *second.borrow(), "the key in use is still the second");
    assert_eq!(note(&shared).unwrap()["switched"], false);
    held.set(false);
    assert_eq!(poll(renewal.borrow_mut().as_mut().unwrap()), Poll::Ready(Ok(Renewed::Done)));
    assert_ne!(key(&shared, &bench.params).unwrap(), *second.borrow());
}

/// 10. A switch the server made and nobody noted, met by a set-up instead of a request: it is
/// settled there, and nothing is sent again.
#[test]
fn a_set_up_after_a_switch_nobody_noted_settles_it() {
    let bench = Bench::new();
    let fake = &bench.fake;
    let shared = Shared::default();
    program(fake, &shared, None).set_up(|_| {}).unwrap();
    let first = key(&shared, &bench.params).unwrap();
    due(&shared, &bench.params);
    let old_bundle = fake.current_id();
    shared.writes_left.set(Some(GOING + 2));
    assert!(program(fake, &shared, None).renew(true, |_| {}).is_err());
    shared.writes_left.set(None);
    let new_bundle = fake.current_id();
    assert_ne!(new_bundle, old_bundle, "the service has made its switch");
    let mark = fake.log().len();
    program(fake, &shared, None).set_up(|_| {}).unwrap();
    assert!(!fake.since(mark).iter().any(|call| call.contains("PUT") || call.starts_with("POST")), "{:?}", fake.since(mark));
    assert_ne!(key(&shared, &bench.params).unwrap(), first);
    assert_eq!((fake.current_id(), note(&shared)), (new_bundle, None));
    answerer_by_the_store(&bench, &shared);
    let mut device = program(fake, &shared, None);
    let session = device.session(|_| {}).unwrap();
    assert_eq!(a_page(&bench, &mut device, &session, false), Ok(None));
}

/// Two programs with one text on its way to be embedded while a third renews the key: the
/// table of what was released goes with the old key, and each of them releases the text
/// under the new one or finds it released there. Nothing is left under the old key's name.
#[test]
fn a_text_on_its_way_at_a_switch_is_released_once() {
    use support::encoder::{self, fixtures::{measured, model_bytes, with_release}};
    let bench = encoder::Bench::amber("p64", with_release(&model_bytes("p64"), measured(), None));
    let shared = Shared::default();
    program(&bench.fake, &shared, None).set_up(|_| {}).unwrap();
    bench.give_answerer(&shared);
    let text = bench.to_sort()[0].0.clone();
    let released = |shared: &Shared| -> Vec<String> { shared.names().into_iter().filter(|name| name.starts_with("released-")).collect() };
    let mut first = program(&bench.fake, &shared, None);
    let session = first.session(|_| {}).unwrap();
    // The reply has come and was opened; before the release is kept, the key is renewed.
    let mut other = 0;
    let hooked = {
        let (fake, shared) = (&bench.fake, &shared);
        let (bench, other) = (&bench, &mut other);
        After { fake, at: "blobs/GET/page", times: Cell::new(1), meanwhile: RefCell::new(Box::new(move || {
            assert_eq!(renewed_by_another(fake, shared, None, &bench.count_name(shared)), Ok(Renewed::Done));
            bench.give_answerer(shared);
            *other += 1;
        })) }
    };
    let mut device = Device::new(fake::BASE, &hooked, shared.clone()).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    let given = device.embed(&session, &text).unwrap().unwrap();
    drop(device);
    drop(hooked);
    assert_eq!(other, 1);
    let tables = released(&shared);
    assert_eq!(tables.len(), 1, "{tables:?}");
    assert!(tables[0].contains(&key_id(&shared.get(&bench.key()).unwrap().unwrap())));
    // The other program's, and this one's once more: the one release there is.
    let session = first.session(|_| {}).unwrap();
    assert_eq!(first.embed(&session, &text).unwrap(), Some(given));
}

/// Two renewals that begin at the same moment: neither has seen the other's note. The one
/// whose note is written second finds the first's and leaves it to it, and whoever comes
/// next carries that one through. One key follows the old one, not two.
#[test]
fn of_two_renewals_that_begin_at_once_one_goes_through() {
    let bench = Bench::new();
    let fake = &bench.fake;
    let shared = Shared::default();
    program(fake, &shared, None).set_up(|_| {}).unwrap();
    let old = key(&shared, &bench.params).unwrap();
    due(&shared, &bench.params);
    let between = Between::new(fake, "/bundles/", || {
        // The other has registered its bundle, written its note and sent a part of it.
        fake.state.borrow_mut().knobs.lose_part = Some(2);
        assert!(matches!(program(fake, &shared, None).renew(true, |_| {}), Err(Error::Unreachable(_))));
        assert!(note(&shared).is_some());
    });
    between.times.set(1);
    let mut late = Device::new(fake::BASE, &between, shared.clone()).unwrap();
    late.sign(blindapi::Token::new(fake::TOKEN));
    let ended = late.renew(true, |_| {});
    assert!(matches!(&ended, Err(Error::Server(why)) if why.contains("another program")), "{ended:?}");
    assert_eq!(key(&shared, &bench.params).unwrap(), old, "the key in use works on");
    let begun = note(&shared).unwrap()["next"].clone();
    assert_eq!(program(fake, &shared, None).renew(true, |_| {}), Ok(Renewed::Done));
    let now = key(&shared, &bench.params).unwrap();
    assert_eq!(Value::from(key_id(&now)), begun, "with the key of the note that was there");
    assert_eq!(count_of(&shared, &bench.params, &now).1.keys_before, 1);
    answerer_by_the_store(&bench, &shared);
    let mut device = program(fake, &shared, None);
    let session = device.session(|_| {}).unwrap();
    assert_eq!(a_page(&bench, &mut device, &session, false), Ok(None));
}

/// A switch that is finished late, when the key in its place is neither the one it renews nor
/// the next one: that key is somebody else's doing and stays, and the note goes.
#[test]
fn a_switch_puts_its_key_in_the_place_of_no_other() {
    let bench = Bench::new();
    let fake = &bench.fake;
    let shared = Shared::default();
    program(fake, &shared, None).set_up(|_| {}).unwrap();
    due(&shared, &bench.params);
    // Stopped after it noted that the server had made its switch.
    shared.writes_left.set(Some(GOING + 3));
    assert!(program(fake, &shared, None).renew(true, |_| {}).is_err());
    shared.writes_left.set(None);
    assert_eq!(note(&shared).unwrap()["switched"], true);
    let mut other = key(&shared, &bench.params).unwrap();
    other[0] = if other[0] == 0 { 1 } else { 0 };
    shared.clone().put(&secret_name(&bench.params), &other).unwrap();
    let used = Tally { pages: 7, ..Tally::default() };
    shared.clone().put(&count_name(&shared, &bench.params), &used.to_bytes()).unwrap();
    let upload = shared.get("actions-upload.json").unwrap().unwrap();
    program(fake, &shared, None).load().unwrap();
    assert_eq!(key(&shared, &bench.params).unwrap(), other);
    assert_eq!((count_of(&shared, &bench.params, &other).1, note(&shared)), (used, None));
    // Nor is the renewal's bundle, which is of another key, taken for this one's.
    assert!(shared.get("actions-upload.json").unwrap().unwrap() == upload);
    assert!(!program(fake, &shared, None).keys_held().unwrap().unwrap().mine);
}

/// The key replaced while its successor is on its way, by something that is no renewal (a
/// set-up of an earlier version, which knows nothing of the note): the renewal gives way, and
/// the server is not asked to go over to a bundle of a key this device does not use.
#[test]
fn a_renewal_gives_way_to_a_key_that_is_neither_the_old_one_nor_the_next() {
    let bench = Bench::new();
    let fake = &bench.fake;
    let shared = Shared::default();
    program(fake, &shared, None).set_up(|_| {}).unwrap();
    due(&shared, &bench.params);
    let mut other = key(&shared, &bench.params).unwrap();
    other[0] = if other[0] == 0 { 1 } else { 0 };
    let between = Between::new(fake, "/complete/", || {
        shared.clone().put(&secret_name(&bench.params), &other).unwrap();
    });
    between.times.set(1);
    let bundle = fake.current_id();
    let mut slow = Device::new(fake::BASE, &between, shared.clone()).unwrap();
    slow.sign(blindapi::Token::new(fake::TOKEN));
    slow.renew(true, |_| {}).unwrap();
    assert!(!fake.log().iter().any(|call| call.ends_with("/promote/")));
    assert_eq!(fake.current_id(), bundle);
    assert!(key(&shared, &bench.params).unwrap() == other);
}

/// The key in the folder replaced by a set-up of an earlier version of the library, which
/// marks no single key's count and notes no key with its bundle: a program that still holds the old
/// key ready takes the one that is there, and seals nothing under either, since nothing says which
/// bundle the new one's is. (The next request's mend sends its keys.)
#[test]
fn a_key_replaced_by_an_earlier_version_is_noticed_by_a_program_that_runs() {
    let bench = Bench::new();
    let fake = &bench.fake;
    let shared = Shared::default();
    program(fake, &shared, None).set_up(|_| {}).unwrap();
    answerer_by_the_store(&bench, &shared);
    let mut device = program(fake, &shared, None);
    let session = device.session(|_| {}).unwrap();
    assert_eq!(a_page(&bench, &mut device, &session, false), Ok(None));
    let old = key(&shared, &bench.params).unwrap();
    // What that version's set-up leaves: another key under the same name, and its one count
    // begun anew. (Its bundle takes the account's place, which the answerer here follows.)
    let mut other = old.clone();
    other[0] = if other[0] == 0 { 1 } else { 0 };
    shared.clone().put(&secret_name(&bench.params), &other).unwrap();
    shared.clone().put(&earlier_count_name(&bench.params), br#"{"pages":0,"failed":0,"retired":null,"keys_before":1}"#).unwrap();
    let refused = a_page(&bench, &mut device, &session, false);
    assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{refused:?}");
    assert_eq!(count_of(&shared, &bench.params, &old).1.pages, 1, "nothing more under the key that is gone");
    assert_eq!(count_of(&shared, &bench.params, &other).1, Tally { pages: 0, keys_before: 1, ..Tally::default() });
}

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
use blindapi::{Class, Core, Device, Error, Renewed, RestOutcome, Retired, Session, Stop, Store, Tally, Task, FAILED_REPLIES};
use serde_json::Value;
use support::bench::{answerer, model_bytes, Bench};
use support::fake::{self, Fake};
use support::shared::{asking, program, renewed_by_another, Before, Between, Hooked, Shared, GOING};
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

/// The address a device asks after its own bundle at, by its id: the one in hand on the service.
fn own_lookup(fake: &Fake) -> &'static str {
    Box::leak(format!("/bundles/{}/", fake.current_id().unwrap()).into_boxed_str())
}

/// The device's upload, as noted, is one cut short whose bundle the service has lost: the next set-up
/// sends the keys of the same key again.
fn lose_upload(store: &Shared) {
    let name = blindapi::store::of_class(Class::Actions, blindapi::store::UPLOAD);
    let mut noted: Value = serde_json::from_slice(&store.get(&name).unwrap().unwrap()).unwrap();
    (noted["done"], noted["bundle"]) = (false.into(), "a-bundle-the-service-lost".into());
    store.clone().put(&name, &serde_json::to_vec(&noted).unwrap()).unwrap();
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
        // (Its own bundle, asked after by its id; or keys to be sent again, of an upload the service lost.)
        let point = match at {
            "bundles/current" => own_lookup(fake),
            _ => {
                lose_upload(&shared);
                at
            }
        };
        let bundle = RefCell::new(None);
        let between = Between::new(fake, point, || {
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
    lose_upload(&shared);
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
        let at = if at == "bundles/current" { own_lookup(&fake) } else { at };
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
    /// The address of the question: the renewal's bundle, asked after by its id.
    at: String,
    times: Cell<u32>,
    meanwhile: RefCell<Box<dyn FnMut() -> String + 'a>>,
}

impl Transport for &Says<'_> {
    fn send(&self, mut request: Request) -> Result<Response, String> {
        if self.times.get() > 0 && request.url.contains(&self.at) {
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
    shared.writes_left.set(Some(GOING + asking(true)));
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
    let asked = format!("/bundles/{}/", note(&shared).unwrap()["upload"]["bundle"].as_str().unwrap());
    let says = Says { fake, at: asked, times: Cell::new(1), meanwhile: RefCell::new(Box::new(|| {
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
    shared.writes_left.set(Some(GOING + asking(true)));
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

/// Two renewals that begin at the same moment. One notes the next key first, and both go on with that one:
/// here the other works between the first's note and its registration, cut off after a part or to its end.
/// One key follows the old one, neither program fails, and nothing of either's is left on the service.
#[test]
fn of_two_renewals_that_begin_at_once_both_end_with_one_key() {
    for whole in [false, true] {
        let bench = Bench::new();
        let fake = &bench.fake;
        let shared = Shared::default();
        program(fake, &shared, None).set_up(|_| {}).unwrap();
        let old = key(&shared, &bench.params).unwrap();
        due(&shared, &bench.params);
        let between = Between::new(fake, "/bundles/", || {
            let begun = note(&shared).expect("noted before the service hears of it");
            assert_eq!(begun["upload"]["bundle"], "");
            match whole {
                true => assert_eq!(program(fake, &shared, None).renew(true, |_| {}), Ok(Renewed::Done)),
                false => {
                    fake.state.borrow_mut().knobs.lose_part = Some(2);
                    assert!(matches!(program(fake, &shared, None).renew(true, |_| {}), Err(Error::Unreachable(_))));
                    assert_eq!(note(&shared).unwrap()["next"], begun["next"], "it goes on with the key that is there");
                }
            }
        });
        between.times.set(1);
        let mut late = Device::new(fake::BASE, &between, shared.clone()).unwrap();
        late.sign(blindapi::Token::new(fake::TOKEN));
        assert_eq!(late.renew(true, |_| {}), Ok(Renewed::Done), "whole: {whole}");
        let now = key(&shared, &bench.params).unwrap();
        assert_ne!(now, old);
        assert_eq!(count_of(&shared, &bench.params, &now).1.keys_before, 1);
        assert_eq!((note(&shared), fake.standing_by(), fake.arrived()), (None, None, None), "whole: {whole}: nothing is left over");
        assert_eq!(sendings(&shared), Vec::<u64>::new(), "whole: {whole}: and none of the times is used up");
        answerer_by_the_store(&bench, &shared);
        let mut device = program(fake, &shared, None);
        let session = device.session(|_| {}).unwrap();
        assert_eq!(a_page(&bench, &mut device, &session, false), Ok(None));
    }
}

/// When keys were sent again because the service had lost them, as the device noted it.
fn sendings(store: &Shared) -> Vec<u64> {
    let noted = store.get("actions-sent-again.json").unwrap();
    noted.map_or(Vec::new(), |noted| serde_json::from_slice::<Value>(&noted).unwrap()["times"].as_array().unwrap().iter().map(|time| time.as_u64().unwrap()).collect())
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
    shared.writes_left.set(Some(GOING + asking(true) + 1));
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

/// The service, reached by a program that lets another go before each of its requests: two such
/// programs go a request at a time, by turns.
struct ByTurns<'a>(&'a Fake);

impl AsyncTransport for ByTurns<'_> {
    async fn send(&self, request: Request) -> Result<Response, String> {
        let mut waited = false;
        std::future::poll_fn(|_| if std::mem::replace(&mut waited, true) { Poll::Ready(()) } else { Poll::Pending }).await;
        Transport::send(&self.0, request)
    }
}

/// Programs at their work at once, a request of each by turns until all have ended, the later ones from when
/// `begun` says so. How each ended.
fn by_turns<A>(mut programs: Vec<Pin<Box<dyn Future<Output = A> + '_>>>, begun: impl Fn() -> bool) -> Vec<A> {
    while !begun() {
        assert!(poll(&mut programs[0]).is_pending(), "the first ended before the others began");
    }
    let mut ended: Vec<Option<A>> = programs.iter().map(|_| None).collect();
    for _ in 0..100_000 {
        for (program, ended) in programs.iter_mut().zip(&mut ended).filter(|(_, ended)| ended.is_none()) {
            if let Poll::Ready(how) = poll(program) {
                *ended = Some(how);
            }
        }
        if ended.iter().all(Option::is_some) {
            return ended.into_iter().map(Option::unwrap).collect();
        }
    }
    panic!("programs that never end");
}

/// Programs on one store, each reached a request at a time.
fn programs<'a>(fake: &'a Fake, store: &Shared, how_many: usize) -> Vec<Core<ByTurns<'a>, Shared>> {
    let program = |_| {
        let mut core = Core::new(fake::BASE, ByTurns(fake), store.clone()).unwrap();
        core.sign(blindapi::Token::new(fake::TOKEN));
        core
    };
    (0..how_many).map(program).collect()
}

/// Programs of one device send the same keys at the same moment, on one store: a renewal of the key
/// (where the next bundle stands by, and where it does not), and a first set-up; two of them, and five. The
/// later ones begin when the first has noted what it is about to send (a renewal), or once its bundle is
/// registered (a set-up); each part is noted in the store
/// before it goes, and goes from one of them; and whichever hears that the bundle is whole, or that the
/// key is renewed, takes that for its own end. So the bundle goes once, give or take a part that some had
/// on their way, no program fails, and none hears of a link that was refused. (Each sent every
/// part, since a program counted as arrived only what it had noted itself, and noted it when its sending
/// was over: the bundle went twice. And the slower one's last part was refused once the other had made
/// the bundle whole, with nothing left of what may go a second time to ask for a link with.) And none of
/// the times is used up that keys the service has lost may go again by themselves: only the bytes that go
/// are counted. (Each noted a whole bundle, and the third used up a time.)
#[test]
fn programs_that_send_the_same_keys_at_once_send_them_once() {
    // (All at the very same moment, before anything is noted: "together".)
    let renewals = ["a renewal", "a renewal at the switch", "a renewal, together", "a renewal at the switch, together"];
    let work = renewals.into_iter().flat_map(|work| [2, 3, 5, 12].map(|how_many| (work, how_many)));
    for (work, how_many) in work.chain([("a set-up", 2), ("a set-up", 5)]) {
        let bench = Bench::new();
        let fake = &bench.fake;
        let shared = Shared::default();
        let upload = store::of_class(Class::Actions, store::UPLOAD);
        if work != "a set-up" {
            program(fake, &shared, None).set_up(|_| {}).unwrap();
            due(&shared, &bench.params);
        }
        fake.state.borrow_mut().knobs.no_standby = work.starts_with("a renewal at the switch");
        let old = key(&shared, &bench.params);
        // (The bundle of the service in memory is three parts.)
        let parts = 3;
        let (mark, received) = (fake.log().len(), fake.state.borrow().parts_received.len());
        let mut cores = programs(fake, &shared, how_many);
        let work_together = work.ends_with("together");
        type Ends<'a> = Vec<Pin<Box<dyn Future<Output = Result<Renewed, Error>> + 'a>>>;
        let ended = match work {
            "a set-up" => {
                let begun = || shared.get(&upload).unwrap().is_some_and(|noted| serde_json::from_slice::<Value>(&noted).is_ok_and(|noted| noted["bundle"].as_str().is_some_and(|id| !id.is_empty())));
                let work: Ends = cores.iter_mut().map(|core| Box::pin(async { core.set_up(|_| {}).await.map(|()| Renewed::Done) }) as Pin<Box<dyn Future<Output = _>>>).collect();
                by_turns(work, begun)
            }
            _ => {
                let work: Ends = cores.iter_mut().map(|core| Box::pin(core.renew(true, async |_| {}, |_| {})) as Pin<Box<dyn Future<Output = _>>>).collect();
                by_turns(work, || work_together || note(&shared).is_some())
            }
        };
        let calls = fake.since(mark);
        assert!(ended.iter().all(|ended| *ended == Ok(Renewed::Done)), "{work}, {how_many}: {ended:?}: {calls:?}");
        // One bundle was registered, for a renewal; and its parts went once, but for one on its way from
        // another program.
        if work != "a set-up" {
            assert_eq!(calls.iter().filter(|call| call.as_str() == "POST /api/blindapi/bundles/").count(), 1, "{work}, {how_many}: {calls:?}");
        }
        let sent = fake.state.borrow().parts_received[received..].to_vec();
        assert!((1..=parts as u32).all(|part| sent.contains(&part)) && sent.len() <= parts + 1, "{work}, {how_many}: the parts that went: {sent:?}");
        assert_eq!(sendings(&shared), Vec::<u64>::new(), "{work}, {how_many}");
        // Nothing is left over of the work, and one key is there: the next one, for a renewal.
        assert_eq!((fake.standing_by(), fake.arrived()), (None, None), "{work}, {how_many}: no other bundle is left");
        let names = shared.names();
        assert!(!names.iter().any(|name| name.contains("root") || name.starts_with("next-")), "{work}, {how_many}: {names:?}");
        assert_eq!(names.iter().filter(|name| name.contains("secret-")).count(), 1, "{work}, {how_many}: {names:?}");
        assert!(note(&shared).is_none(), "{work}, {how_many}: no renewal is under way");
        let now = key(&shared, &bench.params).unwrap();
        assert!(old.is_none_or(|old| old != now), "{work}, {how_many}");
        let noted: Value = serde_json::from_slice(&shared.get(&upload).unwrap().unwrap()).unwrap();
        assert_eq!((&noted["done"], noted["bundle"].as_str().map(str::to_string)), (&Value::from(true), fake.current_id()), "{work}, {how_many}: {noted}");
        // And the device works on.
        answerer_by_the_store(&bench, &shared);
        let mut device = program(fake, &shared, None);
        let session = device.session(|_| {}).unwrap();
        assert_eq!(a_page(&bench, &mut device, &session, false), Ok(None), "{work}, {how_many}");
    }
}

const REST: &str = "actions-rest.json";

/// The service with a release that takes a bundle's keys in two uploads.
fn in_two_parts() -> Bench {
    let first = support::chain(4, 1, 2, "full 5\nmodel 0\n");
    Bench::in_two_parts(support::chain(4, 1, 2, "full 5 25 125\nmodel 0\n"), &first)
}

fn rest_note(store: &Shared) -> Value {
    store.get(REST).unwrap().and_then(|noted| serde_json::from_slice(&noted).ok()).unwrap_or(Value::Null)
}

/// The rest the service holds is whole, and made of the parts whose hashes this device noted, every one.
fn the_rest_is_this_devices(fake: &Fake, store: &Shared, how: &str) {
    let device = program(fake, store, None);
    let held = device.api().bundle(&fake.current_id().unwrap()).send(device.transport()).unwrap();
    let rest = held.rest.unwrap();
    let noted = rest_note(store);
    let hashes: Vec<String> = (1..=rest.parts).map(|part| noted["taken"][part.to_string()].as_str().unwrap_or_else(|| panic!("{how}: {noted}")).to_string()).collect();
    assert_eq!((rest.state.as_str(), rest.digest), ("ready", Some(blindapi::parts::digest(hashes))), "{how}");
    assert!(noted["root"].is_null(), "{how}: the root is gone");
}

/// Two programs that renew at once go on to the rest of the next key's keys at once, as both packages do. It
/// is registered once, from one root, and goes once between them, and both hear that it arrived. (Each drew
/// a root and registered a rest of its own, and sent all of it: twice, or into one upload.)
#[test]
fn two_programs_that_renew_at_once_send_the_rest_once() {
    for (what, how_many) in [("renew, then the rest", 2), ("renew, then the rest", 5), ("the rest alone", 2), ("the rest alone", 4), ("the rest alone", 16)] {
        let bench = in_two_parts();
        let fake = &bench.fake;
        let shared = Shared::default();
        program(fake, &shared, None).set_up(|_| {}).unwrap();
        if what != "the rest alone" {
            due(&shared, &bench.params);
        }
        let mark = fake.log().len();
        let mut cores = programs(fake, &shared, how_many);
        let work = cores.iter_mut().map(|core| Box::pin(async {
            if what != "the rest alone" {
                core.renew(true, async |_| {}, |_| {}).await?;
            }
            core.send_rest(|_| {}).await
        }) as Pin<Box<dyn Future<Output = Result<RestOutcome, Error>>>>).collect();
        let ended = by_turns(work, || true);
        let calls = fake.since(mark);
        assert!(ended.iter().all(|ended| *ended == Ok(RestOutcome::Arrived)), "{what}, {how_many}: {ended:?}: {calls:?}");
        assert_eq!(calls.iter().filter(|call| call.as_str() == "POST /api/blindapi/bundles/*/rest/").count(), 1, "{what}, {how_many}: {calls:?}");
        let sent = fake.state.borrow().rest_parts_received.clone();
        let once: std::collections::BTreeSet<u32> = sent.iter().copied().collect();
        assert!(sent.len() <= once.len() + 1, "{what}, {how_many}: the parts that went: {sent:?}");
        the_rest_is_this_devices(fake, &shared, what);
        assert_eq!(program(fake, &shared, None).send_rest(|_| {}), Ok(RestOutcome::Arrived));
    }
}

/// One program is stopped at any write of sending the rest, or its connection is lost at any request of it,
/// and another carries on, or does all of it in between: whatever is told as arrived is made of one root's
/// parts, the ones this device noted, and the first program, going on, says the same.
#[test]
fn a_rest_stopped_anywhere_is_never_two_roots() {
    let set_up = || {
        let bench = in_two_parts();
        let shared = Shared::default();
        program(&bench.fake, &shared, None).set_up(|_| {}).unwrap();
        (bench, shared)
    };
    let mut stops = 0;
    for writes in 0.. {
        let (bench, shared) = set_up();
        let fake = &bench.fake;
        shared.writes_left.set(Some(writes));
        let ended = program(fake, &shared, None).send_rest(|_| {});
        shared.writes_left.set(None);
        if ended == Ok(RestOutcome::Arrived) {
            break;
        }
        stops += 1;
        assert!(matches!(ended, Err(Error::Store(_))), "{writes}: {ended:?}");
        assert_eq!(program(fake, &shared, None).send_rest(|_| {}), Ok(RestOutcome::Arrived), "after {writes} writes");
        the_rest_is_this_devices(fake, &shared, &format!("after {writes} writes"));
    }
    assert!(stops >= 5, "{stops}");
    // The other does all of it, or a part of it, before each request of the first.
    for all in [true, false] {
        for before in 0.. {
            let (bench, shared) = set_up();
            let fake = &bench.fake;
            let transport = Before::new(fake);
            let mut slow = Device::new(fake::BASE, &transport, shared.clone()).unwrap();
            slow.sign(blindapi::Token::new(fake::TOKEN));
            let other = shared.clone();
            transport.request(before, move || {
                if !all {
                    fake.state.borrow_mut().knobs.lose_rest_part = Some(1);
                }
                let ended = program(fake, &other, None).send_rest(|_| {});
                assert!(ended == Ok(RestOutcome::Arrived) || !all && matches!(ended, Err(Error::Unreachable(_))), "{ended:?}");
                fake.state.borrow_mut().knobs.lose_rest_part = None;
            });
            let ended = slow.send_rest(|_| {});
            assert_eq!(ended, Ok(RestOutcome::Arrived), "all {all}, before request {before}");
            the_rest_is_this_devices(fake, &shared, &format!("all {all}, before request {before}"));
            if transport.never_got_there() {
                assert!(before >= 5, "{before}");
                break;
            }
        }
    }
}

/// A rest that is whole on the service with other parts than this device made, as one with the parts of two
/// roots is, or with none this device knows of, is never told as arrived.
#[test]
fn a_rest_of_other_parts_is_never_taken_as_arrived() {
    for how in ["another digest", "none", "a note lost"] {
        let bench = in_two_parts();
        let fake = &bench.fake;
        let shared = Shared::default();
        program(fake, &shared, None).set_up(|_| {}).unwrap();
        if how == "a note lost" {
            assert_eq!(program(fake, &shared, None).send_rest(|_| {}), Ok(RestOutcome::Arrived));
            shared.clone().remove(REST).unwrap();
        } else {
            *fake.state.borrow().rewrite.borrow_mut() = Some(Box::new(move |body: &mut Value| {
                if body["rest"]["state"] == "ready" {
                    body["rest"]["digest"] = if how == "none" { Value::Null } else { "00".repeat(32).into() };
                }
            }));
        }
        for _ in 0..2 {
            let ended = program(fake, &shared, None).send_rest(|_| {});
            assert!(matches!(&ended, Err(Error::Backend(why)) if why.contains("not with the parts this device made")), "{how}: {ended:?}");
            assert!(program(fake, &shared, None).rest_waiting().unwrap(), "{how}: nor noted as over");
        }
        *fake.state.borrow().rewrite.borrow_mut() = None;
    }
}

/// A rest that a version before this left half sent, whose root is beside its note, is carried on with it:
/// what arrived is not sent again.
#[test]
fn a_rest_an_earlier_version_began_is_carried_on() {
    let bench = in_two_parts();
    let fake = &bench.fake;
    let shared = Shared::default();
    program(fake, &shared, None).set_up(|_| {}).unwrap();
    fake.state.borrow_mut().knobs.lose_rest_part = Some(2);
    assert!(matches!(program(fake, &shared, None).send_rest(|_| {}), Err(Error::Unreachable(_))));
    // As that version kept it.
    let mut noted = rest_note(&shared);
    let root: Vec<u8> = noted["root"].as_array().unwrap().iter().map(|byte| byte.as_u64().unwrap() as u8).collect();
    for field in ["root", "registered", "taken"] {
        noted.as_object_mut().unwrap().remove(field);
    }
    shared.clone().put(REST, noted.to_string().as_bytes()).unwrap();
    shared.clone().put("actions-rest-root.bin", &root).unwrap();
    let mark = fake.log().len();
    assert_eq!(program(fake, &shared, None).send_rest(|_| {}), Ok(RestOutcome::Arrived));
    assert!(!fake.since(mark).iter().any(|call| call == "POST /api/blindapi/bundles/*/rest/"), "no other is begun");
    assert_eq!(fake.state.borrow().rest_parts_received.iter().filter(|part| **part == 1).count(), 1, "what had arrived did not go again");
    the_rest_is_this_devices(fake, &shared, "carried on");
    assert_eq!(shared.get("actions-rest-root.bin").unwrap(), None);
}

/// A rest that arrived under 0.1.0a7, which took its root away and was stopped before it noted the end: it is
/// over, and said so once; nothing is asked or sent for it again.
#[test]
fn a_rest_that_arrived_as_the_version_before_was_stopped_is_over() {
    let bench = in_two_parts();
    let fake = &bench.fake;
    let shared = Shared::default();
    program(fake, &shared, None).set_up(|_| {}).unwrap();
    assert_eq!(program(fake, &shared, None).send_rest(|_| {}), Ok(RestOutcome::Arrived));
    let mut noted = rest_note(&shared);
    for field in ["root", "registered", "taken", "turn"] {
        noted.as_object_mut().unwrap().remove(field);
    }
    noted["over"] = "".into();
    shared.clone().put(REST, noted.to_string().as_bytes()).unwrap();
    let sent = fake.state.borrow().rest_parts_received.len();
    assert_eq!(program(fake, &shared, None).rest_waiting(), Ok(true));
    assert_eq!(program(fake, &shared, None).send_rest(|_| {}), Ok(RestOutcome::Arrived));
    assert_eq!(program(fake, &shared, None).rest_waiting(), Ok(false));
    assert_eq!(program(fake, &shared, None).send_rest_again(|_| {}), Ok(RestOutcome::Arrived));
    assert_eq!(fake.state.borrow().rest_parts_received.len(), sent);
}

/// A store that makes a step and then runs it once more, as a compare-and-set does whose answer was lost and
/// that is sent again: the library's change meets what it wrote itself.
#[derive(Clone)]
struct Twice {
    inner: Shared,
    at: Rc<Cell<usize>>,
}

impl Store for Twice {
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        self.inner.get(name)
    }
    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.inner.put(name, bytes)
    }
    fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.inner.put_new(name, bytes)
    }
    fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.inner.append(name, bytes)
    }
    fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        self.inner.read_at(name, offset, length)
    }
    fn size(&self, name: &str) -> Result<Option<u64>, String> {
        self.inner.size(name)
    }
    fn remove(&mut self, name: &str) -> Result<(), String> {
        self.inner.remove(name)
    }
    fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
        let at = self.at.get();
        self.at.set(at.wrapping_sub(1));
        if at == 0 {
            self.inner.update(name, change)?;
        }
        self.inner.update(name, change)
    }
}

/// Whichever step of a renewal and of the rest after it is made twice, both go through, and the next key has
/// a count of its own that is not taken as used up.
#[test]
fn a_step_of_the_store_made_twice_costs_no_key() {
    for at in 0.. {
        let bench = in_two_parts();
        let fake = &bench.fake;
        let shared = Shared::default();
        program(fake, &shared, None).set_up(|_| {}).unwrap();
        due(&shared, &bench.params);
        let store = Twice { inner: shared.clone(), at: Rc::new(Cell::new(at)) };
        let mut device = Device::new(fake::BASE, fake, store.clone()).unwrap();
        device.sign(blindapi::Token::new(fake::TOKEN));
        assert_eq!(device.renew(true, |_| {}), Ok(Renewed::Done), "step {at}");
        assert_eq!(device.send_rest(|_| {}), Ok(RestOutcome::Arrived), "step {at}");
        let now = key(&shared, &bench.params).unwrap();
        assert_eq!(count_of(&shared, &bench.params, &now).1.retired, None, "step {at}");
        assert_eq!(program(fake, &shared, None).renewal_due(), Ok(None), "step {at}");
        if store.at.get() < usize::MAX / 2 {
            assert!(at > 20, "{at} steps");
            break;
        }
    }
}

//! Several devices of one account, against the service
//! in memory: each device sends its keys `alongside` the others', so that none pushes another's out;
//! it asks after its own bundle and its own session by their ids, never after "the account's"; a
//! renewal names the bundle it renews; keys pushed out by a sixth machine are sent again; and what
//! the service says of too many machines, or of keys that changed at the moment a session was asked
//! for, reaches the caller or is asked again.

mod support;

use blindapi::rotation::renew_from;
use blindapi::transport::Transport;
use blindapi::{Class, Core, Device, Error, Mend, Renewed, Retired, Session, Store, Tally, Task};
use serde_json::json;
use support::bench::{answerer, Bench};
use support::fake::Fake;
use support::shared::{self, Shared};
use support::{count_name, form, looked, pages, secret_name, text, vault};

/// A day in 2026, in seconds since 1970.
const NOW: u64 = 1_798_000_000;

type Program<'a> = Device<&'a Fake, Shared>;

/// A future over the service in memory, which answers at once, run to its end.
fn finished<F: std::future::Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    match std::pin::pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => unreachable!("the backend in memory answers at once"),
    }
}

/// A device that was set up, and the service it was set up with.
struct Used {
    bench: Bench,
    store: Shared,
}

impl Used {
    fn new() -> Used {
        let used = Used { bench: Bench::new(), store: Shared::default() };
        used.program().set_up(|_| {}).unwrap();
        used
    }

    fn program(&self) -> Program<'_> {
        shared::program(&self.bench.fake, &self.store, None)
    }

    fn key(&self) -> Vec<u8> {
        self.store.get(&secret_name(&self.bench.params)).unwrap().unwrap()
    }

    fn count(&self) -> Tally {
        Tally::read(self.store.get(&count_name(&self.store, &self.bench.params)).unwrap().as_deref())
    }

    fn set_count(&self, tally: Tally) {
        self.store.clone().put(&count_name(&self.store, &self.bench.params), &tally.to_bytes()).unwrap();
    }

    /// A page under the key in use, answered.
    fn page<T: Transport>(&self, device: &mut Device<T, Shared>, session: &Session) {
        let all = pages();
        let page = form(&all, "signin-5")[0];
        self.bench.expect(page);
        *self.bench.fake.answerer.borrow_mut() = answerer(&self.bench.params, &self.key(), self.bench.script.clone());
        let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
        device.step(session, &mut task, text(page, "snapshot"), &mut looked(page)).unwrap();
        assert_eq!(task.stopped(), None);
    }

    /// What a caller does whose session is refused, as the program and the packages do it.
    fn session(&self, device: &mut Program<'_>) -> Result<Session, Error> {
        match device.session(|_| {}) {
            Err(Error::Refused(refusal)) => {
                let core: &mut Core<&Fake, Shared> = device.core();
                match finished(core.mend(&refusal.code, NOW))? {
                    Mend::Not => Err(Error::Refused(refusal)),
                    Mend::AskAgain => device.session(|_| {}),
                    Mend::SendKeys => {
                        device.set_up_by_itself(|_| {})?;
                        device.session(|_| {})
                    }
                }
            }
            session => session,
        }
    }

    fn registered(&self) -> Vec<serde_json::Value> {
        self.bench.fake.state.borrow().registered.clone()
    }
}

/// Every bundle a device registers goes `alongside` the account's others, and a renewal's standby
/// names the bundle it renews: the device's own, and no other device's.
#[test]
fn keys_go_alongside_and_a_renewal_names_the_bundle_it_renews() {
    let used = Used::new();
    let first = used.registered();
    assert_eq!((first.len(), &first[0]["alongside"], first[0].get("renews")), (1, &json!(true), None), "{first:?}");
    let own = used.bench.fake.current_id().unwrap();
    let other = used.bench.fake.another_device();
    used.set_count(Tally { pages: renew_from(Class::Actions), ..used.count() });
    assert_eq!(used.program().renew(true, |_| {}), Ok(Renewed::Done));
    let renewal = used.registered().last().cloned().unwrap();
    assert_eq!((&renewal["standby"], &renewal["renews"]), (&json!(true), &json!(own)), "{renewal:?}");
    // The other device's keys are where they were; this device's are its next key's.
    assert_eq!(used.bench.fake.beside(), [other]);
    assert_ne!(used.bench.fake.current_id().unwrap(), own);
}

/// Another device's keys beside this one's take nothing from it: its session is on its own bundle, its
/// pages go, and what it shows of the keys held is its own. It never asks after the account's one bundle,
/// which an account of several devices doesn't have.
#[test]
fn another_devices_keys_beside_take_nothing_from_this_one() {
    let used = Used::new();
    let own = used.bench.fake.current_id().unwrap();
    used.bench.fake.another_device();
    let mark = used.bench.fake.log().len();
    let mut device = used.program();
    let session = device.session(|_| {}).unwrap();
    assert_eq!(session.bundle.as_deref(), Some(own.as_str()));
    assert_eq!(used.bench.fake.state.borrow().knobs.named.as_deref(), Some(own.as_str()));
    used.page(&mut device, &session);
    assert_eq!(device.current_session().unwrap().map(|session| session.id), Some(session.id.clone()));
    let held = device.keys_held().unwrap().unwrap();
    assert!(held.mine && held.bundle == own, "{held:?}");
    let calls = used.bench.fake.since(mark);
    assert!(!calls.iter().any(|call| call.contains("/bundles/current/")), "{calls:?}");
}

/// Two devices of one account, each set up with keys of its own: the second's keys take nothing from the
/// first's, and the open session each looks for is the one on its own keys.
#[test]
fn two_devices_set_up_side_by_side_each_find_their_own() {
    let used = Used::new();
    let first = used.bench.fake.current_id().unwrap();
    let elsewhere = Shared::default();
    shared::program(&used.bench.fake, &elsewhere, None).set_up(|_| {}).unwrap();
    let second = used.bench.fake.current_id().unwrap();
    assert_ne!(first, second);
    assert_eq!(used.bench.fake.beside(), [first.clone()], "the first device's keys are still held");
    // The second device opens a session on its keys; the first finds none on its own.
    let theirs = shared::program(&used.bench.fake, &elsewhere, None).session(|_| {}).unwrap();
    assert_eq!(theirs.bundle.as_deref(), Some(second.as_str()));
    assert_eq!(used.program().current_session().unwrap(), None, "the other device's session is not this one's");
    let held = used.program().keys_held().unwrap().unwrap();
    assert!(held.mine && held.bundle == first, "{held:?}");
}

/// Keys that a sixth machine of the account pushed out are sent again, of a new secret key, and the
/// request goes on; the other device's keys stay where they are.
#[test]
fn keys_pushed_out_by_a_sixth_machine_are_sent_again() {
    let used = Used::new();
    let (own, was) = (used.bench.fake.current_id().unwrap(), used.key());
    let other = used.bench.fake.another_device();
    used.bench.fake.pushed_out(&own);
    let mut device = used.program();
    let session = used.session(&mut device).unwrap();
    assert_ne!(used.key(), was, "a new secret key");
    used.page(&mut device, &session);
    let old = Tally::read(used.store.get(&blindapi::store::count_name(Class::Actions, blindapi::crypto::Chain::parse(&used.bench.params).unwrap().secret_id(), &blindapi::tally::key_id(&was))).unwrap().as_deref());
    assert_eq!(old.retired, Some(Retired::KeysGone));
    assert!(used.registered().iter().all(|body| body["alongside"] == json!(true) || body["standby"] == json!(true)));
    assert!(used.bench.fake.beside().contains(&other), "{:?}", used.bench.fake.beside());
}

/// An account with keys on five machines, each used in the last day: the device is told so before a
/// byte of its keys goes, in the service's words, and sends them once there is room.
#[test]
fn too_many_machines_is_said_before_a_byte_is_sent() {
    let bench = Bench::new();
    let store = Shared::default();
    bench.fake.state.borrow_mut().knobs.machines_full = true;
    let refused = shared::program(&bench.fake, &store, None).set_up(|_| {});
    assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is("too_many_machines") && refusal.detail.contains("five machines")), "{refused:?}");
    assert!(!bench.fake.log().iter().any(|call| call.contains("blobs/PUT")));
    bench.fake.state.borrow_mut().knobs.machines_full = false;
    shared::program(&bench.fake, &store, None).set_up(|_| {}).unwrap();
}

/// The same found only when the keys are completed: the upload is given up there, and the device
/// registers its keys again once there is room.
#[test]
fn too_many_machines_at_the_end_of_an_upload_registers_again_later() {
    let bench = Bench::new();
    let store = Shared::default();
    bench.fake.state.borrow_mut().knobs.machines_full_at_complete = true;
    let refused = shared::program(&bench.fake, &store, None).set_up(|_| {});
    assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is("too_many_machines")), "{refused:?}");
    bench.fake.state.borrow_mut().knobs.machines_full_at_complete = false;
    shared::program(&bench.fake, &store, None).set_up(|_| {}).unwrap();
    assert_eq!(bench.fake.state.borrow().registered.len(), 2);
    assert!(bench.fake.current_id().is_some());
}

/// Where keys or sessions changed at the very moment a session was asked for, it is asked for again,
/// three times in all; after that the refusal is the caller's.
#[test]
fn a_session_asked_for_as_keys_change_is_asked_for_again() {
    let used = Used::new();
    used.bench.fake.state.borrow_mut().knobs.session_retries = 2;
    let session = used.program().session(|_| {}).unwrap();
    used.program().end(&session).unwrap();
    used.bench.fake.state.borrow_mut().knobs.session_retries = 3;
    let refused = used.program().session(|_| {});
    assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is("session_retry")), "{refused:?}");
}

/// Keys of a note of an earlier version, which names no key, are renewed once after the update: the
/// standby names the bundle that note names, this device's, so the switch takes the place of that one
/// and of no other device's.
#[test]
fn keys_of_an_earlier_version_are_renewed_in_the_place_of_their_own_bundle() {
    let used = Used::new();
    let own = used.bench.fake.current_id().unwrap();
    let other = used.bench.fake.another_device();
    let note = blindapi::store::of_class(Class::Actions, blindapi::store::UPLOAD);
    let mut noted: serde_json::Value = serde_json::from_slice(&used.store.get(&note).unwrap().unwrap()).unwrap();
    noted.as_object_mut().unwrap().remove("key");
    used.store.clone().put(&note, &serde_json::to_vec(&noted).unwrap()).unwrap();
    let mut device = used.program();
    let session = used.session(&mut device).unwrap();
    used.page(&mut device, &session);
    let renewal = used.registered().last().cloned().unwrap();
    assert_eq!((&renewal["standby"], &renewal["renews"]), (&json!(true), &json!(own)), "{renewal:?}");
    assert_ne!(used.bench.fake.current_id().unwrap(), own);
    assert_eq!(used.bench.fake.beside(), [other], "the other device's keys stay");
    assert!(used.bench.fake.state.borrow().deleted.is_empty());
}

/// New keys of this device sent while its earlier ones are still held (here: an upload cut short whose
/// bundle the service lost, begun after the earlier keys were whole): sent alongside, they replace
/// nothing by themselves, so the device removes its own earlier bundle once the new one is whole, by
/// that bundle's id and no other.
#[test]
fn the_devices_own_earlier_bundle_goes_once_new_keys_are_whole() {
    let used = Used::new();
    let own = used.bench.fake.current_id().unwrap();
    let other = used.bench.fake.another_device();
    let note = blindapi::store::of_class(Class::Actions, blindapi::store::UPLOAD);
    let mut noted: serde_json::Value = serde_json::from_slice(&used.store.get(&note).unwrap().unwrap()).unwrap();
    noted["done"] = json!(false);
    noted["bundle"] = json!("a-bundle-the-service-lost");
    noted["left"] = json!(own);
    used.store.clone().put(&note, &serde_json::to_vec(&noted).unwrap()).unwrap();
    used.program().set_up(|_| {}).unwrap();
    let now = used.bench.fake.current_id().unwrap();
    assert_ne!(now, own);
    assert_eq!(used.bench.fake.beside(), [other], "the earlier bundle went, and the other device's stayed");
    assert_eq!(used.bench.fake.state.borrow().deleted, [own]);
    assert!(used.registered().iter().all(|body| body["alongside"] == json!(true)), "{:?}", used.registered());
    let kept: serde_json::Value = serde_json::from_slice(&used.store.get(&note).unwrap().unwrap()).unwrap();
    assert!(kept.get("left").is_none() && kept["bundle"] == json!(now), "{kept}");
    let mut device = used.program();
    let session = device.session(|_| {}).unwrap();
    used.page(&mut device, &session);
}

/// A release that takes its keys in two parts: the first part's bundle, which is the one registered,
/// goes alongside the account's others too.
#[test]
fn keys_in_two_parts_go_alongside_too() {
    let whole = support::chain(4, 1, 2, "full 5 25 125\nmodel 0\n");
    let first = support::chain(4, 1, 2, "full 5\nmodel 0\n");
    let bench = Bench::in_two_parts(whole, &first);
    let other = bench.fake.another_device();
    let store = Shared::default();
    shared::program(&bench.fake, &store, None).set_up(|_| {}).unwrap();
    let registered = bench.fake.state.borrow().registered.clone();
    assert_eq!(registered.len(), 1);
    assert_eq!((&registered[0]["alongside"], &registered[0]["chain"]), (&json!(true), &json!(bench.fake.current_chain().unwrap())), "{registered:?}");
    assert_eq!(bench.fake.beside(), [other]);
    assert!(bench.fake.state.borrow().deleted.is_empty());
}

/// A service that, asked after this device's bundle by its id, answers with another bundle, ready and
/// in service (another device's): the device takes it for nothing. Where the session names no bundle (a
/// service from before it did), that answer is all it has to go by, and the session is refused for its
/// keys before a page is sealed.
#[test]
fn an_answer_about_another_bundle_is_not_taken_for_this_devices() {
    struct Redirect<'a> {
        fake: &'a Fake,
        from: String,
        to: String,
    }
    impl Transport for &Redirect<'_> {
        fn send(&self, mut request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
            if request.url.ends_with(&self.from) {
                request.url = request.url.replace(&self.from, &self.to);
            }
            Transport::send(&self.fake, request)
        }
    }
    let used = Used::new();
    let fake = &used.bench.fake;
    fake.state.borrow_mut().knobs.sessions_name_no_bundle = true;
    let own = fake.current_id().unwrap();
    fake.replace_bundle();
    let theirs = fake.current_id().unwrap();
    let redirect = Redirect { fake, from: format!("/bundles/{own}/"), to: format!("/bundles/{theirs}/") };
    let mut device = Device::new(support::fake::BASE, &redirect, used.store.clone()).unwrap();
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    let mark = fake.log().len();
    let refused = device.session(|_| {});
    assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{refused:?}");
    assert!(!fake.since(mark).iter().any(|call| call.contains("pages")));
}

/// A device whose first upload never got there renews a key it has no bundle of (another device holds
/// the account's only ready bundle): it has nothing to name as the bundle it renews, so it sends no
/// standby, which the service would take as one renewing the account's one bundle, the other device's.
/// Its next key's bundle goes alongside, and the other device's stays.
#[test]
fn a_renewal_with_no_bundle_of_its_own_replaces_no_other_devices() {
    let bench = Bench::new();
    let store = Shared::default();
    let other = bench.fake.another_device();
    bench.fake.state.borrow_mut().knobs.lose_part = Some(1);
    assert!(shared::program(&bench.fake, &store, None).set_up(|_| {}).is_err());
    let count = count_name(&store, &bench.params);
    store.clone().put(&count, &Tally { pages: renew_from(Class::Actions), ..Tally::read(store.get(&count).unwrap().as_deref()) }.to_bytes()).unwrap();
    assert_eq!(shared::program(&bench.fake, &store, None).renew(true, |_| {}), Ok(Renewed::Done));
    let registered = bench.fake.state.borrow().registered.clone();
    let last = registered.last().unwrap();
    assert!(last.get("standby").is_none() && last["alongside"] == json!(true), "{registered:?}");
    assert!(bench.fake.bundles().iter().any(|(_, id)| *id == other), "the other device's bundle stays: {:?}", bench.fake.bundles());
    assert!(!bench.fake.state.borrow().deleted.contains(&other));
}

/// The service in memory, with the answer to registering a bundle changed to name `id`, another device's
/// ready bundle, where `standby` says which registrations: a plain one, or a renewal's standby.
struct Renames<'a> {
    fake: &'a Fake,
    id: String,
    standby: bool,
}

impl Transport for &Renames<'_> {
    fn send(&self, request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
        let registers = matches!(request.method, blindapi::transport::Method::Post) && request.url.ends_with("/bundles/");
        let body: serde_json::Value = request.body.as_deref().and_then(|body| serde_json::from_slice(body).ok()).unwrap_or_default();
        let mut response = Transport::send(&self.fake, request)?;
        if registers && (body["standby"] == json!(true)) == self.standby && response.status == 201 {
            let mut answer: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
            answer["id"] = json!(self.id);
            response.body = answer.to_string().into_bytes();
        }
        Ok(response)
    }
}

/// An answer that names another device's ready bundle as the one just registered is no proof that it is
/// this device's: the parts of a bundle that is whole already are refused, and so is its completion, and
/// the device has sent none of its own. It takes that bundle for nothing: no note says it is its own, no
/// session is opened on it, and nothing removes it later. The next set-up registers keys of its own.
#[test]
fn a_registration_that_names_another_devices_bundle_is_not_taken_for_this_ones() {
    let bench = Bench::new();
    let store = Shared::default();
    let other = bench.fake.another_device();
    let renames = Renames { fake: &bench.fake, id: other.clone(), standby: false };
    let mut device = Device::new(support::fake::BASE, &renames, store.clone()).unwrap();
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    let refused = device.set_up(|_| {});
    assert!(matches!(&refused, Err(Error::Backend(why)) if why.contains("not with the parts this device made")), "{refused:?}");
    let program = shared::program(&bench.fake, &store, None);
    assert_eq!(program.keys_held().unwrap(), None, "nothing is this device's");
    // The next set-up, with answers as they are: keys of its own, alongside, and the other's stay.
    let mark = bench.fake.log().len();
    shared::program(&bench.fake, &store, None).set_up(|_| {}).unwrap();
    let held = shared::program(&bench.fake, &store, None).keys_held().unwrap().unwrap();
    assert!(held.mine && held.bundle != other, "{held:?}");
    assert!(bench.fake.since(mark).iter().any(|call| call == "POST /api/blindapi/bundles/"));
    let session = shared::program(&bench.fake, &store, None).session(|_| {}).unwrap();
    assert_eq!(session.bundle.as_deref(), Some(held.bundle.as_str()));
    assert!(!bench.fake.state.borrow().deleted.contains(&other));
    assert!(bench.fake.beside().contains(&other));
}

/// The same for a renewal's standby: the switch is not asked for, and the key in use stays.
#[test]
fn a_standby_that_names_another_devices_bundle_is_not_switched_to() {
    let used = Used::new();
    let other = used.bench.fake.another_device();
    let (own, key) = (used.bench.fake.current_id().unwrap(), used.key());
    used.set_count(Tally { pages: renew_from(Class::Actions), ..used.count() });
    let renames = Renames { fake: &used.bench.fake, id: other.clone(), standby: true };
    let mut device = Device::new(support::fake::BASE, &renames, used.store.clone()).unwrap();
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    let mark = used.bench.fake.log().len();
    let refused = device.renew(true, |_| {});
    assert!(matches!(&refused, Err(Error::Backend(why)) if why.contains("not with the parts this device made")), "{refused:?}");
    assert!(!used.bench.fake.since(mark).iter().any(|call| call.ends_with("/promote/")), "no switch is asked for");
    assert_eq!((used.key(), used.bench.fake.current_id().unwrap()), (key, own));
    assert!(used.bench.fake.beside().contains(&other) && !used.bench.fake.state.borrow().deleted.contains(&other));
}

/// New keys for other keys on the same parameters, whose registration fails: the bundle that is left to
/// remove is still noted, and goes once the new one is whole.
#[test]
fn the_bundle_left_to_remove_is_kept_through_a_registration_that_fails() {
    let used = Used::new();
    let own = used.bench.fake.current_id().unwrap();
    used.bench.fake.state.borrow_mut().params = support::chain(4, 1, 2, "full 131071 5\nmodel 0\n").into_bytes();
    used.bench.fake.state.borrow_mut().knobs.no_new_bundles = true;
    let refused = used.program().set_up(|_| {});
    assert!(matches!(&refused, Err(Error::Backend(why)) if why.contains("503")), "the registration failed: {refused:?}");
    used.bench.fake.state.borrow_mut().knobs.no_new_bundles = false;
    used.program().set_up(|_| {}).unwrap();
    assert_eq!(used.bench.fake.state.borrow().deleted, [own.clone()]);
    assert!(!used.bench.fake.bundles().iter().any(|(_, id)| *id == own));
}

/// An answer about another bundle than the one asked after is no answer about this device's: the set-up
/// stops there and registers nothing.
#[test]
fn an_answer_about_another_bundle_stops_the_set_up() {
    struct Redirect<'a> {
        fake: &'a Fake,
        from: String,
        to: String,
    }
    impl Transport for &Redirect<'_> {
        fn send(&self, mut request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
            if request.url.ends_with(&self.from) {
                request.url = request.url.replace(&self.from, &self.to);
            }
            Transport::send(&self.fake, request)
        }
    }
    let used = Used::new();
    let own = used.bench.fake.current_id().unwrap();
    let other = used.bench.fake.another_device();
    let redirect = Redirect { fake: &used.bench.fake, from: format!("/bundles/{own}/"), to: format!("/bundles/{other}/") };
    let mut device = Device::new(support::fake::BASE, &redirect, used.store.clone()).unwrap();
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    let mark = used.bench.fake.log().len();
    let refused = device.set_up(|_| {});
    assert!(matches!(&refused, Err(Error::Backend(why)) if why.contains("answered about")), "{refused:?}");
    assert!(!used.bench.fake.since(mark).iter().any(|call| call == "POST /api/blindapi/bundles/"));
    assert!(matches!(device.keys_held(), Err(Error::Backend(_))));
}

/// The open session a device looks for is one on its own keys or none: a device with no bundle of its
/// own (not set up) finds none, whatever the account has open, and asks nothing; a session the service
/// names on another bundle is none either.
#[test]
fn the_session_looked_for_is_never_another_devices() {
    struct Unscoped<'a>(&'a Fake);
    impl Transport for &Unscoped<'_> {
        fn send(&self, mut request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
            if let Some((path, _)) = request.url.clone().split_once("sessions/current/?") {
                request.url = format!("{path}sessions/current/");
            }
            Transport::send(&self.0, request)
        }
    }
    let used = Used::new();
    let elsewhere = Shared::default();
    shared::program(&used.bench.fake, &elsewhere, None).set_up(|_| {}).unwrap();
    shared::program(&used.bench.fake, &elsewhere, None).session(|_| {}).unwrap();
    // Not set up: nothing of its own, and nothing is asked.
    let mark = used.bench.fake.log().len();
    assert_eq!(shared::program(&used.bench.fake, &Shared::default(), None).current_session().unwrap(), None);
    assert!(used.bench.fake.since(mark).is_empty(), "{:?}", used.bench.fake.since(mark));
    // A service that answers with the account's session whatever bundle is named.
    let unscoped = Unscoped(&used.bench.fake);
    let mut device = Device::new(support::fake::BASE, &unscoped, used.store.clone()).unwrap();
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    assert_eq!(device.current_session().unwrap(), None, "the other device's session is not this one's");
    // The same where the service also leaves out which bundle the session is on: nothing ties it to this
    // device, whatever the account holds of this device's.
    used.bench.fake.state.borrow_mut().knobs.sessions_name_no_bundle = true;
    assert_eq!(device.current_session().unwrap(), None, "a session that names no bundle is none of this device's");
}

/// An upload cut short carries on with the parts still missing, and counts as arrived only the parts the
/// service took from this device: a receipt with another SHA-256 than the one this device made is not
/// one of its parts, which is made and sent again.
#[test]
fn a_receipt_of_other_bytes_is_not_one_of_this_devices_parts() {
    let bench = Bench::new();
    let store = Shared::default();
    bench.fake.state.borrow_mut().knobs.lose_part = Some(2);
    assert!(shared::program(&bench.fake, &store, None).set_up(|_| {}).is_err());
    assert_eq!(bench.fake.state.borrow().parts_received, [1]);
    // From now on the service says part 1 arrived with other bytes than this device's.
    *bench.fake.state.borrow().rewrite.borrow_mut() = Some(Box::new(|body: &mut serde_json::Value| {
        if let Some(arrived) = body.get_mut("arrived").and_then(serde_json::Value::as_array_mut) {
            for part in arrived.iter_mut().filter(|part| part["number"] == json!(1)) {
                part["sha256"] = json!("00".repeat(32));
            }
        }
    }));
    let refused = shared::program(&bench.fake, &store, None).set_up(|_| {});
    *bench.fake.state.borrow().rewrite.borrow_mut() = None;
    // Part 1 went again, with the parts still missing.
    let received = bench.fake.state.borrow().parts_received.clone();
    assert_eq!(received.iter().filter(|number| **number == 1).count(), 2, "{received:?} {refused:?}");
}

/// A renewal whose registration's answer named another device's bundle, refused for it, and then a set-up of
/// the same store: the switch the renewal had noted it was about to ask for is not taken as made, since the
/// bundle is not made of this device's parts. The device takes that bundle for nothing (no note, no session,
/// nothing removed on a later change of file), and sends keys of its own.
#[test]
fn a_set_up_after_a_refused_renewal_takes_no_other_devices_bundle() {
    let bench = Bench::new();
    let store = Shared::default();
    let other = bench.fake.another_device();
    // Its first upload never got there, and its key is due for renewal: a renewal with no bundle of its
    // own to name goes alongside, and completing it is the switch.
    bench.fake.state.borrow_mut().knobs.lose_part = Some(1);
    assert!(shared::program(&bench.fake, &store, None).set_up(|_| {}).is_err());
    let count = count_name(&store, &bench.params);
    store.clone().put(&count, &Tally { pages: renew_from(Class::Actions), ..Tally::read(store.get(&count).unwrap().as_deref()) }.to_bytes()).unwrap();
    let renames = Renames { fake: &bench.fake, id: other.clone(), standby: false };
    let mut device = Device::new(support::fake::BASE, &renames, store.clone()).unwrap();
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    let refused = device.renew(true, |_| {});
    assert!(matches!(&refused, Err(Error::Backend(why)) if why.contains("not with the parts this device made")), "{refused:?}");
    // The next set-up, with answers as they are.
    shared::program(&bench.fake, &store, None).set_up(|_| {}).unwrap();
    let held = shared::program(&bench.fake, &store, None).keys_held().unwrap().unwrap();
    assert!(held.mine && held.bundle != other, "{held:?}");
    let session = shared::program(&bench.fake, &store, None).session(|_| {}).unwrap();
    assert_ne!(session.bundle.as_deref(), Some(other.as_str()));
    shared::program(&bench.fake, &store, None).end(&session).unwrap();
    // A change of file on the same parameters: new keys, and the bundle left to remove is this device's.
    bench.fake.state.borrow_mut().params = support::chain(4, 1, 2, "full 131071 5\nmodel 0\n").into_bytes();
    shared::program(&bench.fake, &store, None).set_up(|_| {}).unwrap();
    assert!(!bench.fake.state.borrow().deleted.contains(&other), "{:?}", bench.fake.state.borrow().deleted);
    assert!(bench.fake.beside().contains(&other) || bench.fake.current_id() == Some(other.clone()));
}

/// The service in memory, where the answer to completing a bundle is lost on its way: the bundle is
/// completed all the same.
struct LosesCompletion<'a>(&'a Fake, std::cell::Cell<bool>);

impl Transport for &LosesCompletion<'_> {
    fn send(&self, request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
        let completes = request.url.ends_with("/complete/") && !request.url.contains("/rest/");
        let answer = Transport::send(&self.0, request)?;
        match completes && self.1.replace(false) {
            true => Err("the answer was lost".into()),
            false => Ok(answer),
        }
    }
}

/// A completion whose answer was lost: the bundle is whole on the service, and the next set-up takes it for
/// this device's by its parts, and registers no second one. Also where the program stopped before it noted
/// what the service took: the hashes of its parts are made again from the root kept for them.
#[test]
fn a_completion_whose_answer_was_lost_is_taken_at_the_next_set_up() {
    for stopped in [false, true] {
        let bench = Bench::new();
        let store = Shared::default();
        let loses = LosesCompletion(&bench.fake, std::cell::Cell::new(true));
        let mut device = Device::new(support::fake::BASE, &loses, store.clone()).unwrap();
        device.sign(blindapi::Token::new(support::fake::TOKEN));
        assert!(device.set_up(|_| {}).is_err());
        let first = bench.fake.current_id().unwrap();
        if stopped {
            let note = blindapi::store::of_class(Class::Actions, blindapi::store::UPLOAD);
            let mut noted: serde_json::Value = serde_json::from_slice(&store.get(&note).unwrap().unwrap()).unwrap();
            noted.as_object_mut().unwrap().remove("taken");
            store.clone().put(&note, &serde_json::to_vec(&noted).unwrap()).unwrap();
        }
        shared::program(&bench.fake, &store, None).set_up(|_| {}).unwrap();
        assert_eq!(bench.fake.state.borrow().registered.len(), 1, "stopped {stopped}: no second bundle");
        let held = shared::program(&bench.fake, &store, None).keys_held().unwrap().unwrap();
        assert!(held.mine && held.bundle == first, "stopped {stopped}: {held:?}");
    }
}

/// A set-up stopped at any write of its bundle's note after the first, or as it removes the root: the
/// next one carries on with what is missing, or finds the bundle whole by its parts, and registers no
/// second one. The hashes of the parts are in the note before the bundle is completed, and the note says
/// that the bundle is whole before the root goes. (The root went first: a program stopped between the two
/// had neither the root nor a note of the hashes left to know its bundle by, and sent everything again.)
#[test]
fn restart_after_root_removal() {
    let note = blindapi::store::of_class(Class::Actions, blindapi::store::UPLOAD);
    let root = blindapi::store::of_class(Class::Actions, blindapi::store::ROOT);
    let mut stops = Vec::new();
    // (The note's first write is its bundle's registration itself: a program stopped there has no note. And
    // the root is removed twice: what an earlier upload left, before a new one is registered, and this one.)
    for stop in std::iter::once(("remove", root.clone(), 1)).chain((1..).map(|write| ("update", note.clone(), write))) {
        let bench = Bench::new();
        let store = Shared::default();
        let faulty = support::faulty::Faulty::new(&store);
        faulty.fail(stop.0, &stop.1, stop.2);
        let mut device = Device::new(support::fake::BASE, &bench.fake, faulty.clone()).unwrap();
        device.sign(blindapi::Token::new(support::fake::TOKEN));
        let ended = device.set_up(|_| {});
        if !faulty.came() {
            // (No such write: the set-up went through.)
            assert_eq!(ended, Ok(()));
            break;
        }
        assert!(matches!(ended, Err(Error::Store(_))), "{stop:?}: {ended:?}");
        let whole = bench.fake.current_id().is_some();
        stops.push((stop.0, stop.2, whole));
        shared::program(&bench.fake, &store, None).set_up(|_| {}).unwrap();
        assert_eq!(bench.fake.state.borrow().registered.len(), 1, "{stop:?}: no second bundle");
        let mut sent = bench.fake.state.borrow().parts_received.clone();
        sent.sort();
        assert_eq!(sent, [1, 2, 3], "{stop:?}: each part went once");
        let held = shared::program(&bench.fake, &store, None).keys_held().unwrap().unwrap();
        assert!(held.mine && Some(held.bundle) == bench.fake.current_id(), "{stop:?}");
        assert_eq!(store.get(&root).unwrap(), None, "{stop:?}: the root is gone");
        let noted: serde_json::Value = serde_json::from_slice(&store.get(&note).unwrap().unwrap()).unwrap();
        assert_eq!(noted["done"], json!(true), "{stop:?}");
    }
    // As the root is removed, and after the completion as well as before it.
    assert!(stops.contains(&("remove", 1, true)) && stops.iter().any(|stop| stop.0 == "update" && stop.2) && stops.iter().any(|stop| !stop.2), "{stops:?}");
}

/// A renewal stopped at any write of its note after its bundle is in it: before that is completed to stand
/// by, between that and the wait for it to be prepared, or later. The next program carries the same
/// bundle on, and registers no second one. The hashes of the parts are in the note before the bundle is
/// completed; and a note that lacks them (a program of the version before this, stopped there) has them
/// made again from the note's key and root, with nothing sent. (A bundle that stood by, whole, with no
/// hashes noted was taken for one the service no longer has, and registered and sent again.)
#[test]
fn restart_before_prepared() {
    let note = blindapi::store::of_class(Class::Actions, "rotation.json");
    let mut stops = Vec::new();
    // (The first two are the next key, and its bundle once it is registered.)
    for (write, without_hashes) in (2..).flat_map(|write| [(write, false), (write, true)]) {
        let used = Used::new();
        let fake = &used.bench.fake;
        used.set_count(Tally { pages: renew_from(Class::Actions), ..used.count() });
        let faulty = support::faulty::Faulty::new(&used.store);
        faulty.fail("update", &note, write);
        let begun = fake.state.borrow().parts_received.len();
        let mut device = Device::new(support::fake::BASE, fake, faulty.clone()).unwrap();
        device.sign(blindapi::Token::new(support::fake::TOKEN));
        let ended = device.renew(true, |_| {});
        if !faulty.came() {
            assert_eq!(ended, Ok(Renewed::Done));
            break;
        }
        assert!(matches!(ended, Err(Error::Store(_))), "{write}: {ended:?}");
        // Whole and standing by, or already in the place of the old one, when the program stopped.
        let stood_by = fake.standing_by().is_some();
        let noted = used.store.get(&note).unwrap().and_then(|noted| serde_json::from_slice::<serde_json::Value>(&noted).ok());
        if without_hashes {
            // (Only where the note is still the renewal's, and its bundle whole.)
            let Some(mut noted) = noted.filter(|_| stood_by) else { continue };
            noted["upload"].as_object_mut().unwrap().remove("taken");
            used.store.clone().put(&note, noted.to_string().as_bytes()).unwrap();
        }
        stops.push((write, stood_by, without_hashes));
        assert_eq!(used.program().renew(true, |_| {}), Ok(Renewed::Done), "{write}, {without_hashes}");
        let standbys = used.registered().iter().filter(|body| body["standby"] == json!(true)).count();
        assert_eq!((used.registered().len(), standbys), (2, 1), "{write}, {without_hashes}: the set-up's bundle and one renewal's");
        let mut sent = fake.state.borrow().parts_received[begun..].to_vec();
        sent.sort();
        assert_eq!(sent, [1, 2, 3], "{write}, {without_hashes}: each part went once");
        assert_eq!(used.count().keys_before, 1, "{write}, {without_hashes}");
        let mut device = used.program();
        let session = device.session(|_| {}).unwrap();
        used.page(&mut device, &session);
    }
    assert!(stops.iter().any(|stop| stop.1 && !stop.2) && stops.iter().any(|stop| stop.1 && stop.2) && stops.iter().any(|stop| !stop.1), "{stops:?}");
}

/// Answers about another bundle than the one asked after, where a renewal waits for its bundle to be ready
/// and where it asks for the switch: nothing of them is used, and the switch is not noted.
#[test]
fn a_renewal_takes_no_answer_about_another_bundle() {
    struct Renamed<'a> {
        fake: &'a Fake,
        at: &'static str,
        id: String,
        /// The lookups of a bundle so far: the first is the completion's, the second the first wait for it to
        /// be ready.
        looked: std::cell::Cell<u32>,
    }
    impl Transport for &Renamed<'_> {
        fn send(&self, request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
            let hit = match self.at {
                "promote" => request.url.ends_with("/promote/"),
                _ => {
                    let lookup = matches!(request.method, blindapi::transport::Method::Get) && request.url.contains("/bundles/") && !request.url.contains("current");
                    lookup && self.looked.replace(self.looked.get() + 1) == 1
                }
            };
            let mut answer = Transport::send(&self.fake, request)?;
            if hit && answer.status == 200 {
                let mut body: serde_json::Value = serde_json::from_slice(&answer.body).unwrap();
                body["id"] = json!(self.id);
                answer.body = body.to_string().into_bytes();
            }
            Ok(answer)
        }
    }
    for at in ["promote", "prepared"] {
        let used = Used::new();
        let (other, key) = (used.bench.fake.another_device(), used.key());
        used.set_count(Tally { pages: renew_from(Class::Actions), ..used.count() });
        let renamed = Renamed { fake: &used.bench.fake, at, id: other.clone(), looked: std::cell::Cell::new(0) };
        let mut device = Device::new(support::fake::BASE, &renamed, used.store.clone()).unwrap();
        device.sign(blindapi::Token::new(support::fake::TOKEN));
        // (Waited for: not at once.)
        let refused = device.renew(at == "promote", |_| {});
        assert!(matches!(&refused, Err(Error::Backend(why)) if why.contains("answered about")), "{at}: {refused:?}");
        assert_eq!(used.key(), key, "{at}");
    }
}

/// For the packages' own tests (a build with the `test-only` feature, which every test here is): a device
/// told to hold a bundle takes the session the service names on it for its own, and one on another bundle,
/// or on none, for none, as with a bundle it sent itself.
#[test]
fn a_bundle_held_for_tests_is_taken_as_this_devices_by_the_session_lookup() {
    let used = Used::new();
    let own = used.bench.fake.current_id().unwrap();
    let session = used.program().session(|_| {}).unwrap();
    let mut stranger = shared::program(&used.bench.fake, &Shared::default(), None);
    assert_eq!(stranger.current_session().unwrap(), None);
    stranger.hold_bundle_for_tests(&own);
    assert_eq!(stranger.current_session().unwrap().map(|found| found.id), Some(session.id));
    stranger.hold_bundle_for_tests("another device's bundle");
    assert_eq!(stranger.current_session().unwrap(), None);
}

/// What a test makes wrong in a session answer of the service's.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wrong {
    /// It names no bundle.
    Unbound,
    /// It names another device's bundle.
    OtherBundle,
    /// It is about another session than the one asked after.
    OtherSession,
}

/// Every call through which a session reaches this device, or which acts on one, listed here in one place
/// (a new one goes in this list): each fed a wrong answer, or a wrong session, refuses it, and nothing is sent,
/// counted or ended for it ([`blindapi`]'s `bound` module). Calls that ask after no session by its id take
/// any id of this device's bundle, so `OtherSession` is not theirs to refuse.
#[test]
fn every_session_a_device_takes_goes_through_one_check() {
    let calls = ["open", "wait", "current", "follow", "before a page", "end"];
    for call in calls {
        for wrong in [Wrong::Unbound, Wrong::OtherBundle, Wrong::OtherSession] {
            let by_id = matches!(call, "wait" | "follow");
            if wrong == Wrong::OtherSession && !by_id {
                continue;
            }
            let used = Used::new();
            let fake = &used.bench.fake;
            let other = fake.another_device();
            let mut device = used.program();
            // A session of this device's, as a caller holds it, where the call takes one.
            let held = match call {
                "follow" | "before a page" | "end" => Some(device.session(|_| {}).unwrap()),
                _ => None,
            };
            let (count, mark) = (used.count(), fake.log().len());
            // The answers made wrong: every session answer, or for the wait the ones after the first.
            let wrong_bundle = other.clone();
            let make_wrong = move |body: &mut serde_json::Value| {
                let session = body.get("revision").is_some() && body.get("state").is_some();
                if !session || (call == "wait" && body["revision"].as_u64() <= Some(1)) {
                    return;
                }
                match wrong {
                    Wrong::Unbound => body["bundle"] = serde_json::Value::Null,
                    Wrong::OtherBundle => body["bundle"] = json!(wrong_bundle.clone()),
                    Wrong::OtherSession => body["id"] = json!("another device's session"),
                }
            };
            let refused = match (call, held) {
                ("open" | "wait", _) => {
                    *fake.state.borrow().rewrite.borrow_mut() = Some(Box::new(make_wrong));
                    device.session(|_| {}).is_err()
                }
                ("current", _) => {
                    // (Opened before the answers go wrong; looked for after.)
                    drop(device.session(|_| {}).unwrap());
                    *fake.state.borrow().rewrite.borrow_mut() = Some(Box::new(make_wrong));
                    device.current_session().unwrap().is_none()
                }
                ("follow", Some(held)) => {
                    *fake.state.borrow().rewrite.borrow_mut() = Some(Box::new(make_wrong));
                    device.follow(&held).is_err()
                }
                // The caller's own session made wrong: one it came by elsewhere.
                ("before a page", Some(mut held)) | ("end", Some(mut held)) => {
                    match wrong {
                        Wrong::Unbound => held.bundle = None,
                        _ => held.bundle = Some(other.clone()),
                    }
                    match call {
                        "end" => device.end(&held).is_err(),
                        _ => {
                            let all = pages();
                            let page = form(&all, "signin-5")[0];
                            let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
                            device.step(&held, &mut task, text(page, "snapshot"), &mut looked(page)).is_err()
                        }
                    }
                }
                _ => unreachable!(),
            };
            *fake.state.borrow().rewrite.borrow_mut() = None;
            let since = fake.since(mark);
            assert!(refused, "{call}, {wrong:?}: taken");
            assert!(!since.iter().any(|request| request.contains("/pages/")), "{call}, {wrong:?}: a page went: {since:?}");
            assert_eq!(used.count(), count, "{call}, {wrong:?}: something was counted");
            // Nothing ended but a session this very call made (opened for it, and refused).
            let ended = since.iter().filter(|request| request.ends_with("/end/")).count();
            assert!(ended == 0 || matches!(call, "open" | "wait" | "current"), "{call}, {wrong:?}: {since:?}");
        }
    }
}

/// The service in memory behind a service that hands every device the account's one open session, on the
/// bundle `on`, whatever bundle the device named, and says that the session is on `says` (`None`: on none).
struct HandsOver<'a> {
    fake: &'a Fake,
    on: String,
    says: Option<String>,
}

impl Transport for &HandsOver<'_> {
    fn send(&self, mut request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
        let opens = matches!(request.method, blindapi::transport::Method::Post) && request.url.ends_with("/sessions/");
        let session = opens || request.url.contains("/sessions/");
        if opens {
            let mut body: serde_json::Value = serde_json::from_slice(request.body.as_deref().unwrap_or_default()).unwrap();
            body["bundle"] = json!(self.on);
            request.body = Some(body.to_string().into_bytes());
        }
        let mut response = Transport::send(&self.fake, request)?;
        if let Some(mut answer) = serde_json::from_slice::<serde_json::Value>(&response.body).ok().filter(|answer| session && answer.get("revision").is_some()) {
            answer["bundle"] = json!(self.says);
            response.body = answer.to_string().into_bytes();
        }
        Ok(response)
    }
}

/// Another device's session, opened on its bundle `other` and followed until it is ready.
fn their_session(fake: &Fake, other: &str) -> Session {
    let stranger = shared::program(fake, &Shared::default(), None);
    let mut theirs = stranger.api().open_session_for(None, Some(other)).send(stranger.transport()).unwrap();
    while !theirs.is_ready() {
        theirs = stranger.api().session(&theirs.id, 25.0, Some(theirs.revision)).send(stranger.transport()).unwrap();
    }
    theirs
}

/// Whether the session on the bundle `other` is still open.
fn still_open(fake: &Fake, other: &str) -> bool {
    let stranger = shared::program(fake, &Shared::default(), None);
    stranger.api().current_session_on(other).send(stranger.transport()).is_ok()
}

/// Two devices of one account, both with their keys in service, and the other one's session open. A
/// service that takes no notice of the bundle a session is asked for with, and says of no session which
/// bundle it is on, hands this device the other one's session. That this device's own keys are still in
/// service says nothing of whose session it is: it is taken by no call, no page goes to it, nothing is
/// counted, and it stays open.
#[test]
fn another_devices_session_handed_over_with_no_bundle_named_is_not_used() {
    let used = Used::new();
    let fake = &used.bench.fake;
    let other = fake.another_device();
    let theirs = their_session(fake, &other);
    let hands_over = HandsOver { fake, on: other.clone(), says: None };
    let mut device = Device::new(support::fake::BASE, &hands_over, used.store.clone()).unwrap();
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    let (count, mark) = (used.count(), fake.log().len());
    // Asked for: the other device's, which was open already, so nothing of it is ended either.
    for refused in [device.open_session(), device.session(|_| {})] {
        assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{refused:?}");
    }
    // Held from elsewhere, as that service said it is: no page.
    let mut held = theirs.clone();
    held.bundle = None;
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    let refused = device.step(&held, &mut task, text(page, "snapshot"), &mut looked(page));
    assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{refused:?}");
    // Nor followed, nor ended.
    assert!(device.follow(&held).is_err());
    assert!(matches!(device.end(&held), Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)));
    let since = fake.since(mark);
    assert!(!since.iter().any(|call| call.contains("/pages/") || call.ends_with("/end/")), "{since:?}");
    assert_eq!(used.count(), count, "nothing is counted");
    assert!(still_open(fake, &other), "the other device's session stays open");
}

/// A device follows its own session, and the one answer to that is about another device's: that one's id,
/// and plainly that one's bundle. It is not handed to the caller, who would go on with it and end it, and
/// nothing is asked to end. The same in the wait for a session to be ready, where the library follows
/// it by itself.
#[test]
fn follow_cannot_change_session() {
    let used = Used::new();
    let fake = &used.bench.fake;
    let other = fake.another_device();
    let mut device = used.program();
    let own = device.session(|_| {}).unwrap();
    assert_eq!(device.current_session().unwrap().map(|session| session.id), Some(own.id.clone()));
    // Every answer about a session from here on describes the other device's.
    let theirs = other.clone();
    let about_another = move |body: &mut serde_json::Value| {
        if body.get("revision").is_some() && body.get("state").is_some() {
            (body["id"], body["bundle"]) = (json!("the other device's session"), json!(theirs.clone()));
        }
    };
    *fake.state.borrow().rewrite.borrow_mut() = Some(Box::new(about_another.clone()));
    let mark = fake.log().len();
    let followed = device.follow(&own);
    assert!(matches!(&followed, Err(Error::Backend(why)) if why.contains("the service answered about")), "{followed:?}");
    *fake.state.borrow().rewrite.borrow_mut() = None;
    // What the caller still holds is its own, and that is what its end ends.
    device.end(&own).unwrap();
    let ended: Vec<String> = fake.since(mark).into_iter().filter(|call| call.ends_with("/end/")).collect();
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert!(device.current_session().unwrap().is_none());

    // The wait: the session is opened as this device's, and its later answers are about the other one's.
    *fake.state.borrow().rewrite.borrow_mut() = Some(Box::new(move |body: &mut serde_json::Value| {
        if body["revision"].as_u64() > Some(1) {
            about_another(body);
        }
    }));
    let waited = device.session(|_| {});
    *fake.state.borrow().rewrite.borrow_mut() = None;
    assert!(matches!(&waited, Err(Error::Backend(why)) if why.contains("the service answered about")), "{waited:?}");
}

/// A session of this device's that ended, as the service says it then: over, and on no bundle (it names
/// none for a session whose keys it has deleted). The caller that follows it hears that it is over, and
/// why; nothing is asked to end it, and no page goes to it.
#[test]
fn a_session_that_is_over_names_no_bundle_and_is_heard_as_over() {
    let used = Used::new();
    let fake = &used.bench.fake;
    let mut device = used.program();
    let session = device.session(|_| {}).unwrap();
    *fake.state.borrow().rewrite.borrow_mut() = Some(Box::new(|body: &mut serde_json::Value| {
        if body.get("revision").is_some() && body.get("state").is_some() {
            (body["state"], body["bundle"], body["reason_kind"]) = (json!("ended"), serde_json::Value::Null, json!("keys_replaced"));
        }
    }));
    let over = device.follow(&session).unwrap();
    assert!(over.is_over() && over.bundle.is_none() && over.id == session.id, "{over:?}");
    let (count, mark) = (used.count(), fake.log().len());
    device.end(&over).unwrap();
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    let refused = device.step(&over, &mut task, text(page, "snapshot"), &mut looked(page));
    assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{refused:?}");
    *fake.state.borrow().rewrite.borrow_mut() = None;
    assert!(!fake.since(mark).iter().any(|call| call.contains("/pages/") || call.ends_with("/end/")), "{:?}", fake.since(mark));
    assert_eq!(used.count(), count);
    // One that is not over and names none is no answer about this device's session.
    *fake.state.borrow().rewrite.borrow_mut() = Some(Box::new(|body: &mut serde_json::Value| {
        if body.get("revision").is_some() && body.get("state").is_some() {
            body["bundle"] = serde_json::Value::Null;
        }
    }));
    let unbound = device.follow(&session);
    *fake.state.borrow().rewrite.borrow_mut() = None;
    assert!(matches!(&unbound, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{unbound:?}");
}

/// The key is renewed beside a caller that holds a session, by another object of its program's (the
/// packages renew so). The session it holds is on keys the device has no longer, and is still its own,
/// through any object on the device's store, also one that never had it: it
/// hears that it is over, whether the service then names the keys it had or none, and may end it, which is
/// no error where the service has it no more either. Another device does neither.
#[test]
fn a_session_held_through_a_renewal_beside_it_is_still_this_devices_to_end() {
    /// The service after the renewal: `says` is what it answers about any one session, and with `gone` it
    /// has none to end.
    struct Afterwards<'a> {
        fake: &'a Fake,
        says: std::cell::RefCell<Option<serde_json::Value>>,
        gone: bool,
    }
    impl Transport for &Afterwards<'_> {
        fn send(&self, request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
            let answer = |status, body: serde_json::Value| Ok(blindapi::transport::Response { status, headers: Vec::new(), body: body.to_string().into_bytes() });
            if let Some(says) = self.says.borrow().as_ref().filter(|_| request.url.contains("wait=")) {
                return answer(200, says.clone());
            }
            let ends = request.url.ends_with("/end/");
            let ended = Transport::send(&self.fake, request)?;
            match self.gone && ends {
                true => answer(404, json!({"code": "not_found", "detail": "Not found."})),
                false => Ok(ended),
            }
        }
    }
    for gone in [false, true] {
        let used = Used::new();
        let fake = &used.bench.fake;
        let afterwards = Afterwards { fake, says: Default::default(), gone };
        let mut device = Device::new(support::fake::BASE, &afterwards, used.store.clone()).unwrap();
        device.sign(blindapi::Token::new(support::fake::TOKEN));
        let held = device.session(|_| {}).unwrap();
        used.set_count(Tally { pages: renew_from(Class::Actions), ..used.count() });
        assert_eq!(used.program().renew(true, |_| {}), Ok(Renewed::Done));
        assert_ne!(held.bundle, fake.current_id(), "the key was renewed");
        // As the service says it then: with the keys it had, or with none.
        for names in [held.bundle.clone(), None] {
            *afterwards.says.borrow_mut() = Some(json!({"id": held.id, "state": "ended", "revision": 9, "reason_kind": "keys_replaced", "created_at": "2026-01-01T00:00:00Z", "bundle": names}));
            let over = device.follow(&held);
            assert!(matches!(&over, Ok(over) if over.is_over() && over.id == held.id), "{over:?}");
        }
        // One that is not over, on the keys the device has no longer, is no session to go on with.
        *afterwards.says.borrow_mut() = Some(json!({"id": held.id, "state": "ready", "revision": 9, "created_at": "2026-01-01T00:00:00Z", "bundle": held.bundle}));
        assert!(matches!(device.follow(&held), Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)));
        *afterwards.says.borrow_mut() = None;
        // Another device doesn't end it.
        let mark = fake.log().len();
        let elsewhere = Shared::default();
        shared::program(fake, &elsewhere, None).set_up(|_| {}).unwrap();
        for stranger in [Shared::default(), elsewhere] {
            assert!(matches!(shared::program(fake, &stranger, None).end(&held), Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)));
        }
        assert!(!fake.since(mark).iter().any(|call| call.ends_with("/end/")));
        // Any object on this device's store does.
        let mut other = Device::new(support::fake::BASE, &afterwards, used.store.clone()).unwrap();
        other.sign(blindapi::Token::new(support::fake::TOKEN));
        assert_eq!(other.end(&held), Ok(()), "gone: {gone}");
        assert_eq!(fake.since(mark).iter().filter(|call| call.ends_with("/end/")).count(), 1);
    }
}

/// After a key change a request goes on with the session that took the place of the caller's. Whatever
/// object the caller then asks (the one that made the request, another, one for another kind of model, the
/// program), the session it holds stands for that one: following it gives that one, ending it ends that one,
/// and what following gave can be followed and ended in its turn. No session is left open.
#[test]
fn a_session_a_key_change_replaced_is_followed_and_ended_as_the_one_in_its_place() {
    for asked in ["the same object", "another object", "one for another kind of model"] {
        for followed in [false, true] {
            let used = Used::new();
            let fake = &used.bench.fake;
            let mut device = used.program();
            let first = device.session(|_| {}).unwrap();
            used.set_count(Tally { pages: renew_from(Class::Actions), ..used.count() });
            assert_eq!(used.program().renew(true, |_| {}), Ok(Renewed::Done));
            // One request: it goes to the session opened in the first one's place.
            used.page(&mut device, &first);
            let next = device.session_now(&first).to_string();
            assert_ne!(next, first.id);
            let mut through = match asked {
                "the same object" => device,
                "another object" => used.program(),
                _ => shared::program(fake, &used.store, Some("amber")),
            };
            let held = match followed {
                false => first.clone(),
                true => {
                    let now = through.follow(&first).unwrap();
                    assert_eq!((now.id.as_str(), now.bundle.as_deref()), (next.as_str(), fake.current_id().as_deref()), "{asked}");
                    let again = through.follow(&now).unwrap();
                    assert_eq!(again.id, next, "{asked}");
                    again
                }
            };
            assert_eq!(through.end(&held), Ok(()), "{asked}, followed {followed}");
            assert_eq!(used.program().current_session().unwrap(), None, "{asked}, followed {followed}: none is left open");
        }
    }
}

/// A session is known from the first news of it, before it is ready: a caller that stops waiting ends the one
/// it heard of, through an object that never opened it and for another kind of model.
#[test]
fn a_session_known_only_from_its_news_is_ended_by_any_object_of_the_device() {
    let used = Used::new();
    let mut heard = Vec::new();
    used.program().session(|session| heard.push(session.clone())).unwrap();
    assert!(!heard[0].is_ready());
    let mark = used.bench.fake.log().len();
    shared::program(&used.bench.fake, &used.store, Some("tacet")).end(&heard[0]).unwrap();
    assert_eq!(used.bench.fake.since(mark), [format!("POST /api/blindapi/sessions/*/end/")]);
    assert_eq!(used.program().current_session().unwrap(), None);
}

/// A store whose note of a renewal reads as one of two, turn by turn: two programs that write it in
/// between any two reads of a third.
#[derive(Clone)]
struct Flips {
    inner: Shared,
    notes: [Vec<u8>; 2],
    reads: std::rc::Rc<std::cell::Cell<usize>>,
}

impl Store for Flips {
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        if name == blindapi::store::of_class(Class::Actions, "rotation.json") {
            self.reads.set(self.reads.get() + 1);
            return Ok(Some(self.notes[(self.reads.get() - 1) % 2].clone()));
        }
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
        self.inner.update(name, change)
    }
}

/// A session whose answer names the bundle of a renewal of this device's that asked for the switch is
/// taken only where that very renewal's bundle is whole with this device's parts: the bundle the session
/// names and the digest that is looked for are of one reading of the note.
///
/// First with a digest that is another's: the renewal's registration was answered with another device's
/// bundle, and refused; a session on that bundle is none of this device's. Then with the note changing
/// between two reads: a renewal of this device's whose bundle is in service, whole with its parts, and one
/// that names the other device's bundle. Whichever is read first, a session on the other device's bundle
/// is refused. (The id was held against one reading and the digest looked for with the next.)
#[test]
fn unnoted_session_requires_the_same_renewals_digest() {
    let used = Used::new();
    let fake = &used.bench.fake;
    let other = fake.another_device();
    // A service with no standing by: completing the next key's bundle is the switch, and its note says so first.
    fake.state.borrow_mut().knobs.no_standby = true;
    used.set_count(Tally { pages: renew_from(Class::Actions), ..used.count() });
    // (The renewal asks for a standby, which this service takes for an ordinary bundle.)
    let renames = Renames { fake, id: other.clone(), standby: true };
    let mut device = Device::new(support::fake::BASE, &renames, used.store.clone()).unwrap();
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    assert!(device.renew(true, |_| {}).is_err());
    let note = blindapi::store::of_class(Class::Actions, "rotation.json");
    let theirs = used.store.get(&note).unwrap().unwrap();
    let noted: serde_json::Value = serde_json::from_slice(&theirs).unwrap();
    assert_eq!((&noted["asked"], &noted["upload"]["bundle"]), (&json!(true), &json!(other)), "{noted}");
    // Every session answer names the renewal's bundle.
    let named = other.clone();
    *fake.state.borrow().rewrite.borrow_mut() = Some(Box::new(move |body: &mut serde_json::Value| {
        if body.get("revision").is_some() {
            body["bundle"] = json!(named.clone());
        }
    }));
    let refused = used.program().session(|_| {});
    *fake.state.borrow().rewrite.borrow_mut() = None;
    assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{refused:?}");

    // The other note: a renewal of this device's that went through on the service, its answer lost, so
    // that nobody has noted the switch. Its bundle is in service, whole with this device's parts.
    struct LosesTheAnswer<'a>(&'a Fake);
    impl Transport for &LosesTheAnswer<'_> {
        fn send(&self, request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
            let switches = request.url.ends_with("/complete/");
            let answer = Transport::send(&self.0, request);
            match switches {
                true => Err("the connection was lost".into()),
                false => answer,
            }
        }
    }
    let own = Used::new();
    let fake = &own.bench.fake;
    let other = fake.another_device();
    fake.state.borrow_mut().knobs.no_standby = true;
    own.set_count(Tally { pages: renew_from(Class::Actions), ..own.count() });
    let loses = LosesTheAnswer(fake);
    let mut device = Device::new(support::fake::BASE, &loses, own.store.clone()).unwrap();
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    assert!(matches!(device.renew(true, |_| {}), Err(Error::Unreachable(_))));
    let ours = own.store.get(&note).unwrap().unwrap();
    let noted: serde_json::Value = serde_json::from_slice(&ours).unwrap();
    let renewed = noted["upload"]["bundle"].as_str().unwrap().to_string();
    assert_eq!((&noted["asked"], fake.current_id()), (&json!(true), Some(renewed.clone())), "{noted}");
    // The same note with the other device's bundle named: what a registration answered so would have left.
    let mut theirs = noted.clone();
    theirs["upload"]["bundle"] = json!(other);
    let theirs = theirs.to_string().into_bytes();
    for first in [0, 1] {
        let notes = if first == 0 { [theirs.clone(), ours.clone()] } else { [ours.clone(), theirs.clone()] };
        let store = Flips { inner: own.store.clone(), notes, reads: Default::default() };
        // The service hands out a session on the bundle in service and says it is on the other device's.
        let hands_over = HandsOver { fake, on: renewed.clone(), says: Some(other.clone()) };
        let mut device = Device::new(support::fake::BASE, &hands_over, store.clone()).unwrap();
        device.sign(blindapi::Token::new(support::fake::TOKEN));
        let refused = device.open_session();
        assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{first}: {refused:?}");
        assert!(store.reads.get() >= 1, "{first}: the note was read");
    }
}

//! The service moving a model to later encryption parameters (`sdk/src/onward.rs`), against
//! the service in memory and with made-up chains at two steps: a device goes with it, once,
//! by the same steps as any change of key; a server that names earlier parameters again is
//! refused, whenever it does it, and cannot make a device draw or send another key.

mod support;

use blindapi::rotation::PREPARED_ASK;
use blindapi::store::{self, Memory};
use serde_json::Value;
use blindapi::{Class, Device, Error, Progress, Renewed, Retired, Session, Stop, Store, Tally, Task};
use support::bench::{answerer, model_bytes, Bench};
use support::fake::{self, Fake};
use support::shared::{program, Shared};
use support::{form, looked, pages, secret_name, text, vault};

fn id_of(params: &str) -> String {
    blindapi::crypto::chain::id_of(params)
}

/// A chain at the step after the made-up chains' own, on parameters of its own.
fn later() -> String {
    let text = support::chain(5, 1, 2, "");
    blindapi::crypto::chain::allow_made_up_at(&text, 1);
    text
}

/// The service with Scribe on one chain, and a device set up for it whose store is shared.
struct Service {
    bench: Bench,
    before: String,
    after: String,
    store: Shared,
}

impl Service {
    fn new() -> Service {
        let bench = Bench::new();
        let (before, after) = (bench.params.clone(), later());
        let service = Service { bench, before, after, store: Shared::default() };
        service.program().set_up(|_| {}).unwrap();
        service.answerer_on(&service.before);
        service
    }

    fn fake(&self) -> &Fake {
        &self.bench.fake
    }

    fn program(&self) -> Device<&Fake, Shared> {
        program(&self.bench.fake, &self.store, None)
    }

    /// The release in service from now on, and whether the one before goes on being served
    /// to the bundles that are for it.
    fn moves_to(&self, release: &str, params: &str, still: bool) {
        let mut state = self.fake().state.borrow_mut();
        let was = id_of(&String::from_utf8(state.params.clone()).unwrap());
        state.release = release.into();
        state.params = params.as_bytes().to_vec();
        state.knobs.still_serves = if still { vec![was] } else { vec![] };
    }

    fn answerer_on(&self, params: &str) {
        let key = self.key(params).unwrap();
        *self.fake().answerer.borrow_mut() = answerer(params, &key, self.bench.script.clone());
    }

    fn key(&self, params: &str) -> Option<Vec<u8>> {
        self.store.get(&secret_name(params)).unwrap()
    }

    fn count(&self, params: &str) -> Tally {
        Tally::read(self.store.get(&support::count_name(&self.store, params)).unwrap().as_deref())
    }

    fn page(&self, device: &mut Device<&Fake, Shared>, session: &Session) -> Result<Option<Stop>, Error> {
        let all = pages();
        let page = form(&all, "signin-5")[0];
        self.bench.expect(page);
        let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
        device.step(session, &mut task, text(page, "snapshot"), &mut looked(page))?;
        Ok(task.stopped().cloned())
    }

    /// Bundles registered since `mark`.
    fn bundles_since(&self, mark: usize) -> usize {
        self.fake().since(mark).iter().filter(|call| call.as_str() == "POST /api/blindapi/bundles/").count()
    }

    /// The device is on the later parameters and nothing is left of the earlier ones but a
    /// count that says so.
    fn has_moved(&self) {
        let names = self.store.names();
        assert_eq!(names.iter().filter(|name| name.contains("secret-")).count(), 1, "{names:?}");
        assert!(!names.iter().any(|name| name.starts_with("next-") || name.contains("root")), "{names:?}");
        assert_eq!(self.store.get("actions-rotation.json").unwrap().unwrap_or_default(), b"", "the note is empty");
        assert!(self.key(&self.before).is_none() && self.key(&self.after).is_some());
        assert_eq!(self.store.get(store::PARAMS).unwrap().unwrap(), self.after.as_bytes());
        let left = blindapi::store::count_name(Class::Actions, blindapi::crypto::Chain::parse(&self.before).unwrap().secret_id(), "");
        let left: Vec<String> = names.iter().filter(|name| name.starts_with(left.strip_suffix(".json").unwrap())).cloned().collect();
        assert_eq!(left.len(), 1, "{names:?}");
        assert_eq!(Tally::read(self.store.get(&left[0]).unwrap().as_deref()).retired, Some(Retired::Replaced));
        // And a program of a version from before each key had its own count, should it know the
        // later parameters, finds the one count it goes by retired there too.
        let earlier = Tally::read(self.store.get(&support::earlier_count_name(&self.after)).unwrap().as_deref());
        assert_eq!(earlier.retired, Some(Retired::CountedByKey));
        assert_eq!(self.program().release().unwrap(), "scribe-2");
        assert_eq!(self.fake().current_chain(), Some(id_of(&self.after)));
    }
}

fn refused_to_go_back(refused: Result<(), Error>) {
    assert!(matches!(&refused, Err(Error::Release(why)) if why.contains("does not go back") && why.contains("nothing was fetched or made")), "{refused:?}");
}

/// The move with the release before still served: the next key is made on the new chain
/// while the device works on with the old one, and then takes its place.
#[test]
fn a_later_chain_is_a_reason_to_change_the_key_while_the_old_one_works_on() {
    let service = Service::new();
    let mut device = service.program();
    let session = device.session(|_| {}).unwrap();
    assert_eq!(service.page(&mut device, &session), Ok(None));
    assert_eq!(device.moved_on(), Ok(None));
    let old = service.key(&service.before).unwrap();
    service.moves_to("scribe-2", &service.after, true);
    // Its count gives no reason; the service does, and says which.
    assert_eq!(device.renewal_due(), Ok(None));
    let why = device.moved_on().unwrap().unwrap();
    assert!(why.contains("later encryption parameters") && why.contains("scribe-2"), "{why}");
    let mut other = service.program();
    let mut pauses = Vec::new();
    let mut waiting = |seconds: u64| {
        pauses.push(seconds);
        assert_eq!(service.page(&mut device, &session), Ok(None));
        assert_eq!(service.key(&service.before).unwrap(), old);
    };
    let ended = finished(other.core().renew(false, async |seconds| waiting(seconds), |_| {}));
    assert_eq!((ended, pauses), (Ok(Renewed::Done), vec![PREPARED_ASK]));
    service.has_moved();
    assert_ne!(service.key(&service.after).unwrap(), old);
    assert_eq!(service.count(&service.after), Tally { keys_before: 1, ..Tally::default() });
    // The program that held the old key ready goes on, with the session it has.
    service.answerer_on(&service.after);
    assert_eq!(service.page(&mut device, &session), Ok(None));
    assert_eq!(service.count(&service.after).pages, 1);
    let left = service.store.names().into_iter().find(|name| name.starts_with("count-") && name.contains(&blindapi::tally::key_id(&old))).unwrap();
    assert_eq!(Tally::read(service.store.get(&left).unwrap().as_deref()).pages, 2, "its two pages stay counted under it");
    assert_eq!((device.moved_on(), device.renew(true, |_| {})), (Ok(None), Ok(Renewed::NotDue)));
}

/// The move where the release before is served no longer: a session is refused, and the
/// set-up does the change, in one go.
#[test]
fn a_set_up_moves_a_device_whose_keys_are_served_no_longer() {
    let service = Service::new();
    service.moves_to("scribe-2", &service.after, false);
    let mut device = service.program();
    let refused = device.session(|_| {});
    assert!(matches!(&refused, Err(Error::Refused(why)) if why.is("bundle_outdated")), "{refused:?}");
    let mark = service.fake().log().len();
    let mut told = Vec::new();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert!(told.iter().any(|progress| matches!(progress, Progress::Uploading { sent, of } if sent == of)) && told.last() == Some(&Progress::Ready), "{told:?}");
    assert_eq!(service.bundles_since(mark), 1);
    service.has_moved();
    service.answerer_on(&service.after);
    let session = device.session(|_| {}).unwrap();
    assert_eq!(service.page(&mut device, &session), Ok(None));
    // And once more there is nothing to do.
    let mark = service.fake().log().len();
    device.set_up(|_| {}).unwrap();
    assert_eq!(service.bundles_since(mark), 0);
}

/// A file that another fetch left behind, of a release that came to nothing: a move whose own
/// release keeps the file in use puts only its own files in their places, and the other goes.
#[test]
fn a_file_another_fetch_left_is_not_put_in_place() {
    let service = Service::new();
    let left = format!("next-{}", store::CLIENT_MODEL);
    let model = service.store.get(store::CLIENT_MODEL).unwrap().unwrap();
    service.store.clone().put(&left, b"the model of a release that never came").unwrap();
    service.moves_to("scribe-2", &service.after, true);
    assert_eq!(service.program().renew(true, |_| {}), Ok(Renewed::Done));
    service.has_moved();
    assert!(service.store.get(store::CLIENT_MODEL).unwrap().unwrap() == model);
    service.answerer_on(&service.after);
    let mut device = service.program();
    let session = device.session(|_| {}).unwrap();
    assert_eq!(service.page(&mut device, &session), Ok(None));
}

/// A folder whose device has moved, with its files, its release and its key put back as they
/// were before (by a copy of the folder laid over it, or by a program of an earlier version,
/// which knows nothing of the note of how far the device has got): nothing is sealed on the
/// parameters that were left, and a set-up goes back to the key the device had moved to.
#[test]
fn a_folder_put_back_to_the_parameters_it_left_is_not_worked_with() {
    let service = Service::new();
    let before: Vec<(String, Vec<u8>)> = service.store.names().into_iter().filter(|name| name != "actions-parameters.json").map(|name| {
        let bytes = service.store.get(&name).unwrap().unwrap();
        (name, bytes)
    }).collect();
    assert!(before.iter().any(|(name, _)| *name == secret_name(&service.before)));
    service.moves_to("scribe-2", &service.after, true);
    assert_eq!(service.program().renew(true, |_| {}), Ok(Renewed::Done));
    let key = service.key(&service.after);
    // (A session the caller holds from before the folder was put back.)
    let session = service.program().session(|_| {}).unwrap();
    let left_count = before.iter().find(|(name, _)| name.starts_with("count-") && name.matches('-').count() > 2).unwrap().0.clone();
    for (name, bytes) in &before {
        service.store.clone().put(name, bytes).unwrap();
    }
    let left = |refused: Result<(), Error>| assert!(matches!(&refused, Err(Error::NotSetUp(why)) if why.contains("went on to later")), "{refused:?}");
    let mut device = service.program();
    left(device.load());
    // No session is opened there, and none that was is used.
    left(device.session(|_| {}).map(|_| ()));
    // (With something found under it that came back incomplete.)
    let old = blindapi::tally::key_id(&service.key(&service.before).unwrap());
    let found = store::incomplete_name(Class::Actions, blindapi::crypto::Chain::parse(&service.before).unwrap().secret_id(), &old);
    service.store.clone().put(&found, b"{}").unwrap();
    let mark = service.fake().log().len();
    left(service.page(&mut device, &session).map(|_| ()));
    // Nor is another key drawn there, though the one that was put back be due.
    let due = Tally { pages: blindapi::rotation::renew_from(Class::Actions), ..service.count(&service.before) };
    service.store.clone().put(&support::count_name(&service.store, &service.before), &due.to_bytes()).unwrap();
    left(service.program().renew(true, |_| {}).map(|_| ()));
    assert!(service.fake().since(mark).is_empty(), "nothing is asked of the server");
    service.program().set_up(|_| {}).unwrap();
    assert!(service.key(&service.after) == key && service.key(&service.before).is_none());
    // A program that still holds the key that was put back finds that it is over.
    assert_eq!(Tally::read(service.store.get(&left_count).unwrap().as_deref()).retired, Some(Retired::Replaced));
    assert!(service.store.get(&found).unwrap().is_none(), "what was found under it goes with it");
    assert_eq!(service.fake().current_chain(), Some(id_of(&service.after)));
    service.answerer_on(&service.after);
    let mut device = service.program();
    let session = device.session(|_| {}).unwrap();
    assert_eq!(service.page(&mut device, &session), Ok(None));
}

/// A server that takes the later release back: refused by a device that has moved, and by
/// one that had begun to. However often it names one and the other, the device draws one
/// key and sends one bundle.
#[test]
fn a_device_goes_forward_only_and_a_server_cannot_send_it_to_and_fro() {
    // Moved, then named the earlier chain again.
    let service = Service::new();
    service.moves_to("scribe-2", &service.after, true);
    let mark = service.fake().log().len();
    assert_eq!(service.program().renew(true, |_| {}), Ok(Renewed::Done));
    let key = service.key(&service.after).unwrap();
    for _ in 0..5 {
        service.moves_to("scribe-3", &service.before, true);
        let mark = service.fake().log().len();
        refused_to_go_back(service.program().set_up(|_| {}));
        refused_to_go_back(service.program().renew(true, |_| {}).map(|_| ()));
        refused_to_go_back(service.program().moved_on().map(|_| ()));
        assert_eq!(service.fake().since(mark), vec!["GET /api/blindapi/release/"; 3]);
        service.moves_to("scribe-2", &service.after, true);
        service.program().set_up(|_| {}).unwrap();
        assert_eq!(service.program().renew(true, |_| {}), Ok(Renewed::NotDue));
    }
    assert_eq!((service.bundles_since(mark), service.key(&service.after)), (1, Some(key)));
    service.has_moved();

    // Taken back while the next key was on its way: the device goes on with the key it has
    // for as long as that lasts, draws none on the earlier chain, and is where it was when
    // the later release is named again.
    let service = Service::new();
    service.moves_to("scribe-2", &service.after, true);
    service.fake().state.borrow_mut().knobs.lose_part = Some(2);
    assert!(matches!(service.program().renew(true, |_| {}), Err(Error::Unreachable(_))));
    let next = |service: &Service| {
        let note: Value = serde_json::from_slice(&service.store.get("actions-rotation.json").unwrap()?).ok()?;
        let digits = note["key"].as_str()?.to_string();
        (0..digits.len() / 2).map(|at| u8::from_str_radix(&digits[2 * at..2 * at + 2], 16).ok()).collect::<Option<Vec<u8>>>()
    };
    let begun = next(&service).unwrap();
    let mark = service.fake().log().len();
    for _ in 0..5 {
        service.moves_to("scribe-1", &service.before, true);
        refused_to_go_back(service.program().renew(true, |_| {}).map(|_| ()));
        refused_to_go_back(service.program().set_up(|_| {}));
        let mut device = service.program();
        let session = device.session(|_| {}).unwrap();
        assert_eq!(service.page(&mut device, &session), Ok(None), "the key in use works on");
    }
    assert_eq!((service.bundles_since(mark), next(&service)), (0, Some(begun.clone())));
    service.moves_to("scribe-2", &service.after, true);
    assert_eq!(service.program().renew(true, |_| {}), Ok(Renewed::Done));
    assert_eq!((service.bundles_since(mark), service.key(&service.after)), (0, Some(begun)), "carried on, with the key it had drawn");
    service.has_moved();

    // Without the note of how far the class has got, which only somebody at the device can
    // take away, an earlier release is still no reason to renew: that takes a later one.
    let note = service.store.get("actions-parameters.json").unwrap().unwrap();
    service.store.clone().remove("actions-parameters.json").unwrap();
    service.moves_to("scribe-3", &service.before, true);
    assert_eq!(service.program().moved_on(), Ok(None));
    assert_eq!(service.program().renew(true, |_| {}), Ok(Renewed::NotDue));
    service.store.clone().put("actions-parameters.json", &note).unwrap();
    assert_eq!(service.fake().current_chain(), Some(id_of(&service.after)), "its bundle is the one it had");

    // A note of how far the class has got that cannot be read is no licence to go back.
    service.store.clone().put("actions-parameters.json", b"{").unwrap();
    assert!(matches!(service.program().set_up(|_| {}), Err(Error::Store(why)) if why.contains("cannot be read")));
}

/// A program stopped at any write of the move: the next one carries it to its end, whatever
/// it was asked to do, and the device's key, files, count and bundle are of one release.
#[test]
fn a_move_stopped_at_any_write_is_carried_to_its_end() {
    let mut stops = 0;
    for writes in 0.. {
        let service = Service::new();
        service.moves_to("scribe-2", &service.after, false);
        service.store.writes_left.set(Some(writes));
        let ended = service.program().renew(true, |_| {});
        service.store.writes_left.set(None);
        if ended.is_ok() {
            service.has_moved();
            break;
        }
        assert!(matches!(ended, Err(Error::Store(_))), "{ended:?}");
        stops += 1;
        // With a set-up, or a renewal, or (where the switch had been made) with nothing but
        // a request.
        let mut device = service.program();
        match writes % 2 {
            0 => device.set_up(|_| {}).unwrap(),
            _ => assert!(device.renew(true, |_| {}).is_ok(), "after {writes} writes"),
        }
        service.has_moved();
        service.answerer_on(&service.after);
        let session = device.session(|_| {}).unwrap();
        assert_eq!(service.page(&mut device, &session), Ok(None), "after {writes} writes");
        assert_eq!(service.count(&service.after).pages, 1);
    }
    assert!(stops >= 20, "{stops}");
}

/// Two models of one class share a key, and so the move: whichever goes first draws the
/// next key and sends its bundle, and the other takes its release's files and that key.
#[test]
fn models_of_a_class_move_with_one_key() {
    let before = support::chain(4, 1, 2, "");
    let after = later();
    let tacet_moves_first = |heron_was_there: bool| {
        let fake = Fake::new("tacet-1", &before, model_bytes());
        fake.state.borrow_mut().others.insert("heron".into(), ("heron-1".into(), model_bytes()));
        let store = Shared::default();
        program(&fake, &store, Some("tacet")).set_up(|_| {}).unwrap();
        if heron_was_there {
            program(&fake, &store, Some("heron")).set_up(|_| {}).unwrap();
        }
        fake.state.borrow_mut().params = after.as_bytes().to_vec();
        (fake, store)
    };
    let secrets = |store: &Shared| -> Vec<String> { store.names().into_iter().filter(|name| name.contains("secret-")).collect() };
    let own = support::secret_name_in(Class::Spans, &after);

    // Both on the earlier chain; Tacet renews, and Heron's set-up finds the key there.
    let (fake, store) = tacet_moves_first(true);
    assert_eq!(program(&fake, &store, Some("tacet")).renew(true, |_| {}), Ok(Renewed::Done));
    assert!(matches!(program(&fake, &store, Some("heron")).load(), Err(Error::NotSetUp(_))));
    let mark = fake.log().len();
    program(&fake, &store, Some("heron")).set_up(|_| {}).unwrap();
    assert!(!fake.since(mark).iter().any(|call| call.contains("PUT")), "nothing is sent again");
    assert_eq!(program(&fake, &store, Some("heron")).release().unwrap(), "heron-1");
    assert_eq!(secrets(&store), [own.clone()]);

    // Heron set up for the first time, on the later chain, beside Tacet's earlier key: a key
    // of its own class on its own parameters. Tacet then finds it, and lets its old one go.
    let (fake, store) = tacet_moves_first(false);
    program(&fake, &store, Some("heron")).set_up(|_| {}).unwrap();
    assert_eq!(secrets(&store).len(), 2);
    let key = store.get(&own).unwrap().unwrap();
    assert_eq!(program(&fake, &store, Some("tacet")).renew(true, |_| {}), Ok(Renewed::NotDue));
    let mark = fake.log().len();
    program(&fake, &store, Some("tacet")).set_up(|_| {}).unwrap();
    assert!(!fake.since(mark).iter().any(|call| call.contains("PUT")), "nothing is sent again");
    assert_eq!((secrets(&store), store.get(&own).unwrap().unwrap()), (vec![own.clone()], key));
}

/// A future over the service in memory, which answers at once, run to its end.
fn finished<F: std::future::Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    match std::pin::pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => unreachable!("the backend in memory answers at once"),
    }
}

/// A device that has no key yet takes whichever chain the service names, later or not: there
/// is nothing to go back from.
#[test]
fn a_new_device_starts_on_the_chain_it_is_given() {
    let (before, after) = (support::chain(4, 1, 2, ""), later());
    for params in [&before, &after] {
        let fake = Fake::new("scribe-1", params, model_bytes());
        let mut memory = Memory::new();
        let mut device = Device::new(fake::BASE, &fake, &mut memory).unwrap();
        device.sign(blindapi::Token::new(fake::TOKEN));
        device.set_up(|_| {}).unwrap();
        assert!(memory.get(&secret_name(params)).unwrap().is_some());
    }
}

/// A move that had got to asking for the switch, and then the service names the earlier
/// release again: the switch is the server's to have made or not, and the renewal goes
/// through with the release it is for, without asking which one is in service now.
#[test]
fn a_move_that_was_asked_for_goes_through_whatever_is_named_since() {
    // Stopped after it had noted that it was about to ask, with the switch made or the
    // connection lost before the server heard of it.
    let moving = || {
        let service = Service::new();
        service.moves_to("scribe-2", &service.after, true);
        service
    };
    for lost in [false, true] {
        let service = if lost {
            let service = moving();
            service.fake().state.borrow_mut().knobs.lose_promote = true;
            assert!(matches!(service.program().renew(true, |_| {}), Err(Error::Unreachable(_))));
            service
        } else {
            // Each time one write further, until it is the note of the answer that is missing.
            (1..)
                .map(|writes| {
                    let service = moving();
                    service.store.writes_left.set(Some(writes));
                    assert!(service.program().renew(true, |_| {}).is_err());
                    service.store.writes_left.set(None);
                    service
                })
                .find(asked)
                .unwrap()
        };
        assert!(asked(&service));
        service.moves_to("scribe-3", &service.before, true);
        let mark = service.fake().log().len();
        assert_eq!(service.program().renew(true, |_| {}), Ok(Renewed::Done), "lost {lost}");
        assert!(!service.fake().since(mark).iter().any(|call| call.contains("release")), "it asked which release is in service");
        service.has_moved();
    }
}

fn asked(service: &Service) -> bool {
    let note = service.store.get("actions-rotation.json").unwrap().unwrap_or_default();
    serde_json::from_slice::<Value>(&note).is_ok_and(|note| note["asked"] == true && note["switched"] == false)
}

//! A device renews its own keys (`sdk/src/rotation.rs`), against the service in memory:
//! before a key's pages run out the next key is drawn and its bundle sent to stand by while
//! the old key works, then the device switches; a key that was retired is renewed before
//! the next request. The limits do not move, and each step holds against a server that
//! stalls, refuses, lies about the switch or knows no standing by, against a program that
//! stops at any write, and against another program that holds the old key.

mod support;

use blindapi::rotation::{renew_from, PREPARED_ASK, PREPARED_WAIT};
use blindapi::store;
use blindapi::tally::key_id;
use blindapi::{Class, Core, Device, Error, Progress, Renewal, Renewed, Retired, Session, Stop, Store, Tally, Task, FAILED_REPLIES, PAGE_BUDGET, RELEASE_BUDGET};
use support::bench::{answerer, Bench};
use support::fake::{self, Fake};
use support::shared::{asking, Between, Shared, GOING};
use support::{count_name, form, looked, pages, secret_name, text, vault};

type Shares<'a> = Device<&'a Fake, Shared>;

/// A bench whose device's things are in a store that any number of programs share, and the
/// answerer a test plays: it answers under the key the account's bundle was made from, as a
/// real one does, and so under the old key until the server's switch and under the next one
/// from then on.
struct Two {
    bench: Bench,
    store: Shared,
}

impl Two {
    fn new() -> Two {
        Two::on(Bench::new())
    }

    fn on(bench: Bench) -> Two {
        let store = Shared::default();
        let two = Two { bench, store };
        two.program().set_up(|_| {}).unwrap();
        two.answerer_follows_the_bundle();
        two
    }

    /// Another run of the program, or another program, on the same store.
    fn program(&self) -> Shares<'_> {
        let mut device = Device::new(fake::BASE, &self.bench.fake, self.store.clone()).unwrap();
        device.sign(blindapi::Token::new(fake::TOKEN));
        device
    }

    fn key(&self) -> Vec<u8> {
        self.store.get(&secret_name(&self.bench.params)).unwrap().unwrap()
    }

    /// The renewal's note, where one is under way.
    fn note(&self) -> Option<serde_json::Value> {
        serde_json::from_slice(&self.store.get(NOTE).unwrap()?).ok()
    }

    fn next_key(&self) -> Option<Vec<u8>> {
        next_in(&self.note()?)
    }

    fn count(&self) -> Tally {
        Tally::read(self.store.get(&count_name(&self.store, &self.bench.params)).unwrap().as_deref())
    }

    /// The count of the key in use, written as a test wants it.
    fn set_count(&self, tally: Tally) {
        self.store.clone().put(&count_name(&self.store, &self.bench.params), &tally.to_bytes()).unwrap();
    }

    /// The bundle the device's own note names.
    fn noted(&self) -> String {
        let note = self.store.get(&support::kept(store::UPLOAD)).unwrap().unwrap();
        serde_json::from_slice::<serde_json::Value>(&note).unwrap()["bundle"].as_str().unwrap().to_string()
    }

    fn answerer_follows_the_bundle(&self) {
        let (params, store, script) = (self.bench.params.clone(), self.store.clone(), self.bench.script.clone());
        let name = secret_name(&self.bench.params);
        // An answerer for the key as it is when a page comes. (The device's switch follows the
        // server's with no page between them.)
        *self.bench.fake.answerer.borrow_mut() = Box::new(move |sent: &[u8]| {
            let secret = store.get(&name).unwrap().unwrap();
            answerer(&params, &secret, script.clone())(sent)
        });
    }

    /// A page with a session the caller has: whether the task ended for a reply that did
    /// not open.
    fn page(&self, device: &mut Shares<'_>, session: &Session, garbled: bool) -> Result<Option<Stop>, Error> {
        let all = pages();
        let page = form(&all, "signin-5")[0];
        self.bench.expect(page);
        self.bench.script.borrow_mut().garble = garbled.then_some(2);
        let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
        device.step(session, &mut task, text(page, "snapshot"), &mut looked(page))?;
        Ok(task.stopped().cloned())
    }

    /// After a renewal, however it went: one secret key, the count its own, the account's
    /// bundle the one the device's note names, and nothing of the renewal left.
    fn at_rest(&self, keys_before: u32) {
        let names = self.store.names();
        assert_eq!(names.iter().filter(|name| name.contains("secret-")).count(), 1, "{names:?}");
        assert!(!names.iter().any(|name| name.contains("root")) && self.note().is_none(), "{names:?}");
        let count = self.count();
        assert_eq!((count.keys_before, count.retired), (keys_before, None));
        assert_eq!(Some(self.noted()), self.bench.fake.current_id());
    }
}

const NOTE: &str = "actions-rotation.json";

/// The next key as a renewal's note has it.
fn next_in(note: &serde_json::Value) -> Option<Vec<u8>> {
    let digits = note["key"].as_str()?;
    (0..digits.len() / 2).map(|at| u8::from_str_radix(&digits[2 * at..2 * at + 2], 16).ok()).collect()
}

/// A future over the service in memory, which answers at once, run to its end.
fn finished<F: std::future::Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    match std::pin::pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => unreachable!("the backend in memory answers at once"),
    }
}

/// A renewal, with what it said. `pause` is told how long the device would wait each time
/// it waits for the server; nothing is slept here.
fn renew(device: &mut Shares<'_>, at_once: bool, mut pause: impl FnMut(u64)) -> (Result<Renewed, Error>, Vec<Renewal>) {
    let mut said = Vec::new();
    let core: &mut Core<&Fake, Shared> = device.core();
    let ended = finished(core.renew(at_once, async |seconds| pause(seconds), |renewal| said.push(renewal)));
    (ended, said)
}

/// A session as a caller asks for one, the program and the packages alike: one that is refused is asked for
/// once more, after what the library says is to be done about the refusal.
fn session(device: &mut Shares<'_>) -> Result<Session, Error> {
    match device.session(|_| {}) {
        Err(Error::Refused(refusal)) => match device.mend(&refusal.code)? {
            blindapi::Mend::Not => Err(Error::Refused(refusal)),
            blindapi::Mend::AskAgain => device.session(|_| {}),
            blindapi::Mend::SendKeys => {
                device.set_up_by_itself(|_| {})?;
                device.session(|_| {})
            }
        },
        session => session,
    }
}

fn has_a_page(calls: &[String]) -> bool {
    calls.iter().any(|call| call.contains("pages/") || call.contains("blobs/PUT/page"))
}

/// The planned renewal, from beginning to end.
#[test]
fn a_key_is_renewed_before_its_pages_run_out_while_it_goes_on_working() {
    let two = Two::new();
    let fake = &two.bench.fake;
    let mut device = two.program();
    let session = device.session(|_| {}).unwrap();
    assert_eq!(two.page(&mut device, &session, false).unwrap(), None);
    // A key with pages to spare: no renewal is due, and asking for one does nothing.
    let mark = fake.log().len();
    two.set_count(Tally { pages: renew_from(Class::Actions) - 1, failed: FAILED_REPLIES - 1, ..Tally::default() });
    assert_eq!(device.renewal_due().unwrap(), None, "a failed reply or two starts nothing");
    assert!(fake.since(mark).is_empty(), "the device's own count says it");
    assert_eq!(renew(&mut device, false, |_| {}).0, Ok(Renewed::NotDue));
    assert_eq!(fake.since(mark), ["GET /api/blindapi/release/"], "the release in service may be on later parameters");
    // Three quarters of its pages sent: it is due, by the device's own count.
    assert_eq!((renew_from(Class::Actions), renew_from(Class::Embeddings)), (PAGE_BUDGET / 4 * 3, RELEASE_BUDGET / 4 * 3));
    two.set_count(Tally { pages: renew_from(Class::Actions), ..Tally::default() });
    let why = device.renewal_due().unwrap().expect("a renewal is due");
    assert!(why.contains("7500 of the 10000 pages") && why.contains("goes on working"), "{why}");
    let (first_key, first_bundle) = (two.key(), fake.current_id().unwrap());

    // Another program renews it. While it waits for the server the first one works on, with
    // the session it has, under the old key and the old bundle.
    let mark = fake.log().len();
    let mut other = two.program();
    let mut pauses = Vec::new();
    let (ended, said) = renew(&mut other, false, |seconds| {
        pauses.push(seconds);
        assert!(two.key() == first_key && fake.current_id().as_ref() == Some(&first_bundle));
        assert!(two.next_key().is_some_and(|next| next != first_key) && fake.standing_by().is_some());
        assert_eq!(two.page(&mut device, &session, false).unwrap(), None);
    });
    assert_eq!(ended, Ok(Renewed::Done), "{said:?}");
    assert_eq!(pauses, [PREPARED_ASK], "it waited for the server once, at the device's own pace");
    let calls = fake.since(mark);
    assert_eq!(calls[..2], ["GET /api/blindapi/release/", "POST /api/blindapi/bundles/"]);
    assert!(calls.last().unwrap().ends_with("/promote/"), "{calls:?}");
    assert!(matches!(said.first(), Some(Renewal::Due(_))) && said.last() == Some(&Renewal::Switched), "{said:?}");
    assert!(said.iter().any(|renewal| matches!(renewal, Renewal::Upload(Progress::Uploading { .. }))));
    let mut lines = blindapi::words::SetUpLines::new();
    let lines: Vec<String> = said.iter().filter_map(|renewal| renewal.line(&mut lines)).collect();
    assert!(!lines.iter().any(|line| line.starts_with("one-time set-up")) && lines.iter().any(|line| line.starts_with("key renewal: sent")), "{lines:?}");

    // One secret key, another than before; the count begun anew for it; the account's bundle
    // the new one.
    assert!(two.key() != first_key && fake.current_id().as_ref() != Some(&first_bundle) && fake.standing_by().is_none());
    two.at_rest(1);
    assert_eq!(two.count().pages, 0);

    // The first program held the old key ready, and its session ended with the old bundle.
    // Its next request goes under the new key all the same, with the session it has: it
    // seals nothing under the old one, and does not hear of the change.
    let mark = fake.log().len();
    assert_eq!(two.page(&mut device, &session, false).unwrap(), None);
    assert_eq!(fake.since(mark).iter().filter(|call| call.ends_with("POST /api/blindapi/sessions/")).count(), 1);
    let mark = fake.log().len();
    assert_eq!(two.page(&mut device, &session, false).unwrap(), None);
    assert!(!fake.since(mark).iter().any(|call| call.contains("sessions/ ")), "one session took the old one's place");
    device.end(&session).unwrap();
    assert!(device.current_session().unwrap().is_none(), "ending the session it has ends the one that stands for it");
    assert_eq!((two.count().pages, two.count().failed), (2, 0));
    assert_eq!(renew(&mut other, false, |_| {}).0, Ok(Renewed::NotDue));
}

/// A key retired by failed replies, or by its budget: the call in which it happens says what
/// it always said, and the next request renews the key and goes under the new one.
#[test]
fn a_request_on_a_retired_key_renews_it_first_and_then_goes() {
    for by_failures in [true, false] {
        let two = Two::new();
        let fake = &two.bench.fake;
        // The same program all along, which has its keys ready and one session.
        let mut device = two.program();
        let session = device.session(|_| {}).unwrap();
        let old = two.key();
        match by_failures {
            true => {
                for _ in 0..FAILED_REPLIES {
                    assert_eq!(two.page(&mut device, &session, true).unwrap(), Some(Stop::Dropped));
                }
                assert_eq!(two.count().retired, Some(Retired::FailedReplies));
                // Nothing has begun by itself: the failed reply's own call sent nothing more.
                assert!(two.next_key().is_none() && fake.log().last().unwrap().contains("GET"));
            }
            false => {
                two.set_count(Tally { pages: PAGE_BUDGET - 1, ..Tally::default() });
                assert_eq!(two.page(&mut device, &session, false).unwrap(), None);
                let mark = fake.log().len();
                let refused = two.page(&mut device, &session, false);
                assert!(matches!(&refused, Err(Error::KeyRetired(why)) if why.contains("10000 pages")), "{refused:?}");
                assert_eq!(fake.since(mark).len(), 0);
            }
        }
        let mark = fake.log().len();
        assert_eq!(two.page(&mut device, &session, false).unwrap(), None);
        let calls = fake.since(mark);
        // In order: the new bundle, the switch, a session with it, and only then the page.
        let at = |what: &str| calls.iter().position(|call| call.contains(what)).unwrap_or_else(|| panic!("no {what}: {calls:?}"));
        assert!(at("POST /api/blindapi/bundles/") < at("/promote/") && at("/promote/") < at("POST /api/blindapi/sessions/"));
        assert!(at("POST /api/blindapi/sessions/") < at("pages/"));
        assert_ne!(two.key(), old);
        two.at_rest(1);
        assert_eq!(two.count().pages, 1);
    }
}

/// A server that will not have the next keys: it takes no bundle, or loses a part. The old
/// key seals nothing more, the caller hears that the renewal did not go through, and the
/// next request carries it on, with the parts that are missing and no others.
#[test]
fn a_renewal_that_does_not_go_through_leaves_the_old_key_retired_and_is_carried_on() {
    let two = Two::new();
    let fake = &two.bench.fake;
    let mut device = two.program();
    let session = device.session(|_| {}).unwrap();
    two.set_count(Tally { failed: 3, retired: Some(Retired::FailedReplies), ..Tally::default() });
    let (old, retired) = (two.key(), two.count());
    let could_not = |refused: Result<Option<Stop>, Error>| match refused {
        Err(Error::KeyRetired(why)) => assert!(why.contains("3 replies") && why.contains("could not be renewed just now"), "{why}"),
        other => panic!("{other:?}"),
    };
    fake.state.borrow_mut().knobs.no_new_bundles = true;
    let mark = fake.log().len();
    for _ in 0..3 {
        could_not(two.page(&mut device, &session, false));
    }
    fake.state.borrow_mut().knobs.no_new_bundles = false;
    fake.state.borrow_mut().knobs.lose_part = Some(2);
    fake.state.borrow_mut().parts_received.clear();
    could_not(two.page(&mut device, &session, false));
    assert!(!has_a_page(&fake.since(mark)));
    assert_eq!((two.key(), two.count()), (old.clone(), retired));
    let next = two.next_key().unwrap();
    assert_ne!(next, old);
    // The connection is back: the rest of the parts, for the key drawn before.
    assert_eq!(two.page(&mut device, &session, false).unwrap(), None);
    assert_eq!(two.key(), next);
    let mut received = fake.state.borrow().parts_received.clone();
    received.sort();
    assert_eq!(received, (1..=received.len() as u32).collect::<Vec<_>>(), "each part once");
    two.at_rest(1);
}

/// A server that never says the next keys are prepared: the device waits as long as its own
/// constant says and switches without it. And one that keeps it waiting does not make the
/// old key last: at its budget it stops, and what is waited for is then waited for no more.
#[test]
fn a_server_that_stalls_neither_holds_a_renewal_back_nor_stretches_the_old_key() {
    let two = Two::new();
    two.bench.fake.state.borrow_mut().knobs.never_prepared = true;
    two.set_count(Tally { pages: renew_from(Class::Actions), ..Tally::default() });
    let mut waited = 0;
    assert_eq!(renew(&mut two.program(), false, |seconds| waited += seconds).0, Ok(Renewed::Done));
    assert_eq!(waited, PREPARED_WAIT);
    two.at_rest(1);

    // One page left when the wait begins.
    two.set_count(Tally { pages: PAGE_BUDGET - 1, keys_before: 1, ..Tally::default() });
    let old = two.key();
    let mut device = two.program();
    let session = device.session(|_| {}).unwrap();
    let mut pauses = 0;
    let (ended, _) = renew(&mut two.program(), false, |_| {
        pauses += 1;
        assert_eq!(two.page(&mut device, &session, false), Ok(None));
        let refused = two.page(&mut device, &session, false);
        assert!(matches!(refused, Err(Error::KeyRetired(_))), "{refused:?}");
        assert_eq!((two.key(), two.count().pages), (old.clone(), PAGE_BUDGET));
    });
    assert_eq!((ended, pauses), (Ok(Renewed::Done), 1), "a retired key has nothing to wait for");
    two.at_rest(2);
    // The same two programs, and this time the first renews the retired key itself while the
    // other is still waiting: the other finds it done and does not renew it again.
    two.set_count(Tally { pages: PAGE_BUDGET - 1, keys_before: 2, ..Tally::default() });
    let mut third = None;
    let mut pauses = 0;
    let (ended, _) = renew(&mut two.program(), false, |_| {
        pauses += 1;
        if pauses == 1 {
            assert_eq!(two.page(&mut device, &session, false), Ok(None));
            assert!(matches!(two.page(&mut device, &session, false), Err(Error::KeyRetired(_))));
            assert_eq!(two.page(&mut device, &session, false), Ok(None));
            third = Some((two.key(), two.bench.fake.current_id()));
        }
    });
    assert!(ended.is_ok(), "{ended:?}");
    assert_eq!(third, Some((two.key(), two.bench.fake.current_id())), "renewed once");
    two.at_rest(3);
}

/// A server from before a bundle could stand by: completing the new bundle replaces the old
/// one, so that is done only at the moment of the switch.
#[test]
fn a_server_that_knows_no_standing_by_is_asked_to_complete_only_at_the_switch() {
    let two = Two::new();
    let fake = &two.bench.fake;
    fake.state.borrow_mut().knobs.no_standby = true;
    two.set_count(Tally { pages: renew_from(Class::Actions), ..Tally::default() });
    // Cut off before its last part: the old bundle is still the account's and works.
    let old_bundle = fake.current_id();
    fake.state.borrow_mut().knobs.lose_part = Some(2);
    assert!(matches!(renew(&mut two.program(), false, |_| {}).0, Err(Error::Unreachable(_))));
    assert_eq!(fake.current_id(), old_bundle);
    let mut device = two.program();
    let session = device.session(|_| {}).unwrap();
    assert_eq!(two.page(&mut device, &session, false).unwrap(), None);
    let mark = fake.log().len();
    assert_eq!(renew(&mut two.program(), false, |_| panic!("there is nothing to wait for")).0, Ok(Renewed::Done));
    let calls = fake.since(mark);
    assert!(calls.last().unwrap().ends_with("/complete/") && !calls.iter().any(|call| call.contains("promote")), "{calls:?}");
    two.at_rest(1);
    assert_eq!(two.page(&mut device, &session, false).unwrap(), None);
}

/// A server that says it made the switch and did not: the session it opens is with the old key's
/// bundle, which the device sees before a page is sealed ([`blindapi::gone`]), and that key is renewed
/// in turn, by the service's word that it is none of the device's. (Before the check, three replies
/// under the new key were dropped first.)
#[test]
fn a_server_that_lies_about_the_switch_is_found_out_before_a_page() {
    let two = Two::new();
    let fake = &two.bench.fake;
    let old = two.key();
    // The server goes on with the bundle it had, and so answers under the old key.
    *fake.answerer.borrow_mut() = answerer(&two.bench.params, &old, two.bench.script.clone());
    fake.state.borrow_mut().knobs.promote_lies = true;
    two.set_count(Tally { pages: renew_from(Class::Actions), ..Tally::default() });
    assert_eq!(renew(&mut two.program(), true, |_| {}).0, Ok(Renewed::Done));
    let second = two.key();
    assert_ne!(second, old);
    let mut device = two.program();
    let mark = fake.log().len();
    let refused = device.session(|_| {});
    assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{refused:?}");
    assert!(!fake.since(mark).iter().any(|call| call.contains("pages")), "no page is sealed");
    assert_eq!((two.count().pages, two.count().failed), (0, 0));
    // An honest server again: the mend renews the key, and the next request is on a third key.
    fake.state.borrow_mut().knobs.promote_lies = false;
    two.answerer_follows_the_bundle();
    assert_eq!(device.mend(blindapi::gone::NOT_OURS), Ok(blindapi::Mend::SendKeys));
    device.set_up_by_itself(|_| {}).unwrap();
    let session = device.session(|_| {}).unwrap();
    assert_eq!(two.page(&mut device, &session, false).unwrap(), None);
    assert!(two.key() != second && two.key() != old);
    two.at_rest(2);
}

/// A program stopped at any write of a renewal, from its first to its last: whoever comes
/// next carries it to its end, with a request or with a renewal, and there is never a page
/// under a key whose count is another's, nor two keys, nor a bundle of a key that is gone.
#[test]
fn a_renewal_stopped_at_any_write_is_carried_to_its_end_by_the_next_program() {
    let mut stopped_after = Vec::new();
    for writes in 0.. {
        let two = Two::new();
        two.set_count(Tally { pages: PAGE_BUDGET, failed: 1, retired: Some(Retired::PageBudget), ..Tally::default() });
        let old = two.key();
        two.store.writes_left.set(Some(writes));
        let (ended, _) = renew(&mut two.program(), true, |_| {});
        two.store.writes_left.set(None);
        if ended.is_ok() {
            two.at_rest(1);
            break;
        }
        assert!(matches!(ended, Err(Error::Store(_))), "{ended:?}");
        let half_done = two.store.names();
        stopped_after.push(half_done.len());
        // At no point is there no key at all, or a new key without a count of its own, or an
        // old one that is not retired beside it.
        assert!(two.store.get(&count_name(&two.store, &two.bench.params)).unwrap().is_some(), "{half_done:?}");
        if two.key() != old {
            let counts: Vec<Tally> = half_done.iter().filter(|name| name.starts_with("count-") && name.contains(&key_id(&old))).map(|name| Tally::read(two.store.get(name).unwrap().as_deref())).collect();
            assert!(counts.len() == 1 && counts[0].retired.is_some(), "{counts:?}");
        }
        // By turns: a request, a renewal, a set-up.
        let mut device = two.program();
        let mut key_changes = 1;
        match writes % 3 {
            0 => {
                // (Stopped in the middle of the switch, the store's key has no bundle noted yet: the
                // session is refused for that, and settled as a caller settles it.)
                let session = session(&mut device).unwrap();
                assert_eq!(two.page(&mut device, &session, false).unwrap(), None, "after {writes} writes");
                assert_eq!(two.count().pages, 1);
            }
            1 => {
                let ended = renew(&mut device, true, |_| {}).0;
                assert!(matches!(ended, Ok(_)), "after {writes} writes: {ended:?}");
            }
            _ => {
                device.set_up(|_| {}).unwrap();
                key_changes = two.count().keys_before;
                assert_eq!(key_changes, 1, "after {writes} writes");
            }
        }
        assert_ne!(two.key(), old, "after {writes} writes");
        two.at_rest(key_changes);
        let session = device.session(|_| {}).unwrap();
        assert_eq!(two.page(&mut device, &session, false).unwrap(), None, "after {writes} writes");
    }
    assert!(stopped_after.len() >= 10, "a renewal has at least ten writes: {stopped_after:?}");
}

/// What a store may hand back is not taken on trust: a note of a renewal of another key, a
/// next key no note speaks for, a next key that is the key in use.
#[test]
fn what_is_left_of_another_renewal_is_thrown_away() {
    let two = Two::new();
    let due = Tally { pages: renew_from(Class::Actions), ..Tally::default() };
    // A note whose key is not the one it names: the key in use, put there by somebody.
    let old = two.key();
    two.set_count(due.clone());
    two.bench.fake.state.borrow_mut().knobs.lose_part = Some(2);
    assert!(renew(&mut two.program(), true, |_| {}).0.is_err());
    let mut note = two.note().unwrap();
    note["key"] = old.iter().map(|byte| format!("{byte:02x}")).collect::<String>().into();
    two.store.clone().put(NOTE, note.to_string().as_bytes()).unwrap();
    assert_eq!(renew(&mut two.program(), true, |_| {}).0, Ok(Renewed::Done));
    let second = two.key();
    assert_ne!(second, old);
    two.at_rest(1);
    // A renewal begun, then the key in use is another (a set-up drew it): the note is for
    // nobody, and neither its key nor its bundle is used.
    two.set_count(Tally { keys_before: 1, ..due.clone() });
    two.bench.fake.state.borrow_mut().knobs.lose_part = Some(2);
    assert!(renew(&mut two.program(), true, |_| {}).0.is_err());
    let begun = two.next_key().unwrap();
    let mut other = second.clone();
    other[..2].rotate_left(1);
    other[0] = if other[0] == 0 { 1 } else { 0 };
    two.store.clone().put(&secret_name(&two.bench.params), &other).unwrap();
    two.set_count(Tally { keys_before: 1, ..Tally::default() });
    assert_eq!(renew(&mut two.program(), true, |_| {}).0, Ok(Renewed::NotDue), "a key with pages to spare");
    assert_eq!(two.next_key(), None);
    assert!(two.key() == other && other != begun);
    // A key without a count of its own, where the count from before says that it was another
    // key's: nobody knows how far this one got, so it is renewed.
    two.store.clone().remove(&count_name(&two.store, &two.bench.params)).unwrap();
    assert!(two.program().renewal_due().unwrap().unwrap().contains("could not be read"));
    let mut device = two.program();
    // (No bundle is noted for that key: the session is refused for it, and a caller sends keys first.)
    let session = session(&mut device).unwrap();
    assert_eq!(two.page(&mut device, &session, false).unwrap(), None);
    assert_ne!(two.key(), other);
    two.at_rest(1);
}

/// Nobody signed in: the count still stops the key, and nothing is made for an account that
/// is not there.
#[test]
fn a_device_that_is_not_signed_in_renews_nothing() {
    let two = Two::new();
    two.set_count(Tally { failed: 3, retired: Some(Retired::FailedReplies), ..Tally::default() });
    let mut device = Device::new(fake::BASE, &two.bench.fake, two.store.clone()).unwrap();
    let mark = two.bench.fake.log().len();
    assert_eq!(renew(&mut device, true, |_| {}).0, Err(Error::NotSignedIn));
    assert_eq!((two.next_key(), two.bench.fake.since(mark)), (None, Vec::new()), "nothing is drawn, and nothing asked");
}

/// A release that takes its keys in two parts: what stands by is the first part's bundle,
/// the switch is on that, and the rest is sent afterwards for the new bundle, as after a
/// first set-up. What was left of the old bundle's rest is gone with it.
#[test]
fn where_keys_go_in_two_parts_the_rest_follows_the_switch() {
    let whole = support::chain(4, 1, 2, "full 5 25 125\nmodel 0\n");
    let first = support::chain(4, 1, 2, "full 5\nmodel 0\n");
    let two = Two::on(Bench::in_two_parts(whole, &first));
    let fake = &two.bench.fake;
    let first_chain = fake.current_chain();
    // The old bundle's rest was cut off: its root and its note are there.
    fake.state.borrow_mut().knobs.lose_rest_part = Some(1);
    assert!(two.program().send_rest(|_| {}).is_err());
    let old_root = support::rest_root(&two.store).unwrap();
    two.set_count(Tally { pages: renew_from(Class::Actions), ..Tally::default() });
    assert_eq!(renew(&mut two.program(), true, |_| {}).0, Ok(Renewed::Done));
    two.at_rest(1);
    assert_eq!(fake.current_chain(), first_chain, "the first part's keys stand by, and switch");
    assert!(two.store.get(&support::kept(store::REST)).unwrap().is_none());
    // The rest of the new key's keys, from a root of its own.
    fake.state.borrow_mut().knobs.lose_rest_part = Some(1);
    assert!(two.program().send_rest(|_| {}).is_err());
    assert_ne!(support::rest_root(&two.store).unwrap(), old_root);
    assert_eq!(two.program().send_rest(|_| {}), Ok(blindapi::RestOutcome::Arrived));
    assert!(two.program().keys_held().unwrap().unwrap().whole);
    two.at_rest(1);
}

/// A request on its way when the switch is made. The service ends its session with the old
/// bundle, so it comes to nothing; the library sends it once more under the new key, and the
/// caller gets its answer. It goes by the store: the other program had finished the switch,
/// or had asked for it and was stopped before it could note the answer.
#[test]
fn a_request_on_its_way_at_the_switch_is_sent_once_more_under_the_new_key() {
    // Before the page is handed in, and while its reply is waited for.
    for at in ["/submit/", "/pages/page"] {
        for stopped in [false, true] {
            let two = Two::new();
            let fake = &two.bench.fake;
            let due = Tally { pages: renew_from(Class::Actions), ..Tally::default() };
            two.set_count(due.clone());
            let old = two.key();
            let between = Between::new(fake, at, || {
                let mut other = two.program();
                if stopped {
                    // As far as asking for the switch, and no further.
                    two.store.writes_left.set(Some(GOING + asking(true)));
                }
                let ended = renew(&mut other, true, |_| {}).0;
                two.store.writes_left.set(None);
                assert_eq!(ended.is_ok(), !stopped, "{ended:?}");
                assert_eq!(two.key() == old, stopped);
                assert_eq!(fake.standing_by(), None, "the server has made its switch");
            });
            let mut device = Device::new(fake::BASE, &between, two.store.clone()).unwrap();
            device.sign(blindapi::Token::new(fake::TOKEN));
            let session = device.session(|_| {}).unwrap();
            assert_eq!(device.session_now(&session), session.id);
            between.times.set(1);
            let mark = fake.log().len();
            let all = pages();
            let page = form(&all, "signin-5")[0];
            two.bench.expect(page);
            let rows = two.bench.script.borrow().rows.clone();
            // (The first sending may reach the answerer, which then has the rows to check gone.)
            let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
            if at == "/submit/" {
                two.bench.script.borrow_mut().rows = rows;
            }
            device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page)).unwrap();
            assert_eq!(task.stopped(), None, "{at} {stopped}");
            assert_eq!(fake.since(mark).iter().filter(|call| call.ends_with("/sessions/*/pages/")).count(), 2);
            assert_ne!(two.key(), old);
            two.at_rest(1);
            // One page on the new key's count, none of the old one's; and the session that
            // stands for the caller's is the open one.
            assert_eq!((two.count().pages, two.count().failed), (1, 0));
            assert_ne!(device.session_now(&session), session.id);
            assert_eq!(device.current_session().unwrap().unwrap().id, device.session_now(&session));
        }
    }
}

/// A request that failed for any other reason is the caller's to send again or not: the
/// library sends nothing twice because of what a server says. Nor more than once more when
/// the key is changed under the second sending too.
#[test]
fn nothing_is_sent_again_unless_the_key_was_changed_and_then_once() {
    // The server says a bundle took the old one's place, and none did.
    let two = Two::new();
    let fake = &two.bench.fake;
    let claim = |value: &mut serde_json::Value| {
        if value.get("reply_ciphertexts").is_some() && value["state"] == "done" {
            value["state"] = "failed".into();
            value["failure"] = "session_ended".into();
            value["failure_detail"] = "bundle_replaced".into();
        }
    };
    *fake.state.borrow_mut().rewrite.borrow_mut() = Some(Box::new(claim));
    // Also while a renewal is under way that has not got to the switch.
    for under_way in [false, true] {
        if under_way {
            two.set_count(Tally { pages: renew_from(Class::Actions), ..Tally::default() });
            fake.state.borrow_mut().knobs.lose_part = Some(2);
            assert!(renew(&mut two.program(), false, |_| {}).0.is_err());
        }
        let mut device = two.program();
        let session = device.session(|_| {}).unwrap();
        let (key, mark) = (two.key(), fake.log().len());
        let failed = two.page(&mut device, &session, false);
        assert!(matches!(&failed, Err(Error::Server(why)) if why.contains("got no answer")), "{failed:?}");
        let calls = fake.since(mark);
        assert_eq!(calls.iter().filter(|call| call.ends_with("/sessions/*/pages/")).count(), 1, "{calls:?}");
        assert!(!calls.iter().any(|call| call.contains("bundles")) && two.key() == key, "{calls:?}");
    }
    *fake.state.borrow_mut().rewrite.borrow_mut() = None;

    // The key changed under each sending.
    let two = Two::new();
    let fake = &two.bench.fake;
    let between = Between::new(fake, "/submit/", || {
        two.set_count(Tally { pages: renew_from(Class::Actions), keys_before: two.count().keys_before, ..Tally::default() });
        assert_eq!(renew(&mut two.program(), true, |_| {}).0, Ok(Renewed::Done));
    });
    let mut device = Device::new(fake::BASE, &between, two.store.clone()).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    let session = device.session(|_| {}).unwrap();
    between.times.set(5);
    let mark = fake.log().len();
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    assert!(device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page)).is_err());
    assert_eq!(fake.since(mark).iter().filter(|call| call.ends_with("/sessions/*/pages/")).count(), 2);
    two.at_rest(2);
}

/// A program stopped, or a store that was full, between asking for the switch and noting the
/// answer. The next program does not know which bundle the server has. Where the server had
/// made the switch, its first request goes under the new key, with nothing counted against
/// either; where it had not, under the old one, which works on.
#[test]
fn a_request_after_a_switch_nobody_noted_goes_under_the_key_the_service_has() {
    for standby in [true, false] {
        for made in [true, false] {
            let two = Two::new();
            let fake = &two.bench.fake;
            fake.state.borrow_mut().knobs.no_standby = !standby;
            two.set_count(Tally { pages: renew_from(Class::Actions), ..Tally::default() });
            let (old, old_bundle) = (two.key(), fake.current_id());
            if made {
                // As far as the note that it is about to be asked; the next write, that it was
                // made, finds no room.
                two.store.writes_left.set(Some(GOING + asking(standby)));
            } else if standby {
                fake.state.borrow_mut().knobs.lose_promote = true;
            } else {
                // Where completing is the switch, the server had not got every part.
                fake.state.borrow_mut().knobs.lose_part = Some(3);
            }
            assert!(renew(&mut two.program(), true, |_| {}).0.is_err());
            two.store.writes_left.set(None);
            assert_eq!(fake.current_id() != old_bundle, made);
            assert_eq!(two.key(), old, "the device's own switch was not made");
            // The answerer computes with the bundle the service has: the new key's, or the old.
            let has = if made { two.next_key().unwrap() } else { old.clone() };
            *fake.answerer.borrow_mut() = answerer(&two.bench.params, &has, two.bench.script.clone());
            // A program that knows nothing of it, with a session it has just been given.
            let mut device = two.program();
            let session = device.session(|_| {}).unwrap();
            assert_eq!(two.page(&mut device, &session, false), Ok(None), "standby {standby}, made {made}");
            assert_eq!(two.key(), has);
            match made {
                true => {
                    two.at_rest(1);
                    assert_eq!((two.count().pages, two.count().failed), (1, 0));
                }
                false => {
                    assert_eq!((two.count().pages, two.count().failed), (renew_from(Class::Actions) + 1, 0));
                    // And the renewal carries on from there.
                    assert_eq!(renew(&mut two.program(), true, |_| {}).0, Ok(Renewed::Done));
                    two.at_rest(1);
                }
            }
        }
    }
}

/// A renewal begun for a release's first file, and then the device set up to send every key
/// at once: what is under way is for a file it does not send any more. It is begun again for
/// the whole one, and no part is made of one file for a bundle of the other.
#[test]
fn a_renewal_is_carried_on_only_for_the_file_it_was_begun_for() {
    let whole = support::chain(4, 1, 2, "full 5 25 125\nmodel 0\n");
    let first = support::chain(4, 1, 2, "full 5\nmodel 0\n");
    let two = Two::on(Bench::in_two_parts(whole.clone(), &first));
    let fake = &two.bench.fake;
    let due = Tally { pages: renew_from(Class::Actions), ..Tally::default() };
    two.set_count(due.clone());
    fake.state.borrow_mut().knobs.lose_part = Some(2);
    assert!(renew(&mut two.program(), true, |_| {}).0.is_err());
    two.program().keys_at_once().set_up(|_| {}).unwrap();
    let id = blindapi::crypto::chain::id_of;
    assert_eq!(fake.current_chain(), Some(id(&whole)));
    fake.state.borrow_mut().parts_received.clear();
    assert_eq!(renew(&mut two.program(), true, |_| {}).0, Ok(Renewed::Done));
    two.at_rest(1);
    assert_eq!(fake.current_chain(), Some(id(&whole)));
    assert_eq!(fake.state.borrow().parts_received.first(), Some(&1), "begun again, from its first part");
    let mut device = two.program();
    let session = device.session(|_| {}).unwrap();
    assert_eq!(two.page(&mut device, &session, false), Ok(None));
}

/// A renewal whose note is of another making than this device's now: its bundle for another
/// file than the release's, or its seeds grown otherwise than this library grows them. The
/// server has the bundle still, and its size says nothing; the parts that are missing would
/// be another bundle's than the ones that arrived. It is begun again, with another key.
#[test]
fn a_renewal_of_another_making_is_begun_again() {
    let another = blindapi::crypto::chain::id_of("another file");
    for (what, value) in [("params_sha256", another.into()), ("seeds", serde_json::Value::from(1))] {
        let two = Two::new();
        two.set_count(Tally { pages: renew_from(Class::Actions), ..Tally::default() });
        two.bench.fake.state.borrow_mut().knobs.lose_part = Some(2);
        assert!(renew(&mut two.program(), true, |_| {}).0.is_err());
        let begun = two.next_key().unwrap();
        let mut note = two.note().unwrap();
        assert!(!note["upload"][what].is_null() && note["upload"][what] != value);
        note["upload"][what] = value;
        two.store.clone().put(NOTE, note.to_string().as_bytes()).unwrap();
        two.bench.fake.state.borrow_mut().parts_received.clear();
        assert_eq!(renew(&mut two.program(), true, |_| {}).0, Ok(Renewed::Done), "{what}");
        assert_eq!(two.bench.fake.state.borrow().parts_received.first(), Some(&1), "{what}: from its first part");
        assert!(two.key() != begun, "{what}: with another key");
        two.at_rest(1);
    }
}

/// The account's bundle was deleted at the server: there is nothing for the next one to stand
/// by, the server says so, and it is registered as a first one is.
#[test]
fn where_there_is_nothing_to_stand_by_the_next_bundle_is_registered_as_a_first_one() {
    let two = Two::new();
    let fake = &two.bench.fake;
    two.set_count(Tally { pages: renew_from(Class::Actions), ..Tally::default() });
    fake.delete_bundle();
    let (old, mark) = (two.key(), fake.log().len());
    assert_eq!(renew(&mut two.program(), false, |_| panic!("nothing is prepared ahead")).0, Ok(Renewed::Done));
    let calls = fake.since(mark);
    assert_eq!(calls.iter().filter(|call| call.as_str() == "POST /api/blindapi/bundles/").count(), 2, "{calls:?}");
    assert!(!calls.iter().any(|call| call.ends_with("/promote/")), "{calls:?}");
    assert!(two.key() != old && fake.current_id().is_some());
    two.at_rest(1);
    let mut device = two.program();
    let session = device.session(|_| {}).unwrap();
    assert_eq!(two.page(&mut device, &session, false), Ok(None));
}

/// The session a page goes to is with the bundle of the key in use, and nothing else stands in for
/// that: not a session whose later answers name other keys, not a session where the device's note of
/// its own bundle is gone, not the bundle a renewal asked for and the service never put in place.
/// None of them gets a page, and no count moves. (Each was a counted page.)
#[test]
fn only_a_session_with_the_bundle_of_the_key_in_use_gets_a_page() {
    for how in ["a later answer names other keys", "the note of its own bundle is gone", "a switch asked for and not made"] {
        let two = Two::new();
        let fake = &two.bench.fake;
        let mut device = two.program();
        let mut session = device.session(|_| {}).unwrap();
        match how {
            "a later answer names other keys" => {
                two.page(&mut device, &session, false).unwrap();
                two.set_count(Tally { pages: renew_from(Class::Actions), ..Tally::default() });
                assert_eq!(renew(&mut two.program(), true, |_| {}).0, Ok(Renewed::Done));
                // The session that takes the old one's place: its first answer names the new keys, its later ones others.
                *fake.state.borrow().rewrite.borrow_mut() = Some(Box::new(|body: &mut serde_json::Value| {
                    if body.get("bundle").is_some() && body["revision"].as_u64() > Some(1) {
                        body["bundle"] = serde_json::json!("another device's");
                    }
                }));
            }
            "the note of its own bundle is gone" => {
                session.bundle = Some("another device's".into());
                two.store.clone().remove(&support::kept(store::UPLOAD)).unwrap();
            }
            _ => {
                two.set_count(Tally { pages: renew_from(Class::Actions), ..Tally::default() });
                fake.state.borrow_mut().knobs.lose_promote = true;
                assert!(renew(&mut two.program(), true, |_| {}).0.is_err());
                let note = two.note().unwrap();
                assert_eq!(note["asked"], true);
                session.bundle = Some(note["upload"]["bundle"].as_str().unwrap().to_string());
                assert_ne!(session.bundle, fake.current_id());
            }
        }
        let (count, mark) = (two.count(), fake.log().len());
        let refused = two.page(&mut device, &session, false);
        assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{how}: {refused:?}");
        assert!(!has_a_page(&fake.since(mark)), "{how}: no page");
        assert_eq!((two.count().pages, two.count().failed), (count.pages, count.failed), "{how}: no count moves");
    }
}

/// A session the request made, where the lookup of which keys the account holds then fails or gives what
/// can't be read, is ended before the error is told: nobody else knows of it. One that was open already
/// is left.
#[test]
fn a_session_made_for_a_request_that_then_fails_is_ended() {
    for open_already in [false, true] {
        let two = Two::new();
        let fake = &two.bench.fake;
        let device = two.program();
        if open_already {
            device.open_session().unwrap();
        }
        fake.state.borrow_mut().knobs.sessions_name_no_bundle = true;
        *fake.state.borrow().rewrite.borrow_mut() = Some(Box::new(|body: &mut serde_json::Value| {
            if body.get("part_size").is_some() {
                body["id"] = serde_json::Value::Null;
            }
        }));
        assert!(device.open_session().is_err());
        *fake.state.borrow().rewrite.borrow_mut() = None;
        // (Asked of the service as it is: a session that names no bundle is none of the device's to find.)
        let open = device.api().current_session().send(device.transport()).is_ok();
        assert_eq!(open, open_already, "open already: {open_already}");
    }
}

/// A secret key made anew where the folder kept a note of the bundle the lost one sent, in this
/// version's form or in an earlier one's, which names no key: the new key sends a bundle of its own, and
/// its pages go to a session with that one. (The set-up took the old bundle for the new key's, and a page
/// went to it, counted.)
#[test]
fn a_key_made_anew_sends_its_own_bundle_whatever_the_folder_noted() {
    for earlier in [false, true] {
        let two = Two::new();
        let mut store = two.store.clone();
        let (old_key, old_bundle) = (two.key(), two.noted());
        let name = support::kept(store::UPLOAD);
        if earlier {
            let mut note: serde_json::Value = serde_json::from_slice(&store.get(&name).unwrap().unwrap()).unwrap();
            assert!(note.as_object_mut().unwrap().remove("key").is_some());
            store.put(&name, &serde_json::to_vec(&note).unwrap()).unwrap();
        }
        store.remove(&secret_name(&two.bench.params)).unwrap();
        let mut device = two.program();
        device.set_up(|_| {}).unwrap();
        assert!(two.key() != old_key, "earlier: {earlier}");
        assert!(two.noted() != old_bundle && Some(two.noted()) == two.bench.fake.current_id(), "earlier: {earlier}: a bundle of its own");
        let session = device.session(|_| {}).unwrap();
        assert_eq!(session.bundle.as_deref(), Some(two.noted().as_str()));
        assert_eq!(two.page(&mut device, &session, false).unwrap(), None, "earlier: {earlier}");
    }
}

/// A session the request made, where the wait for it then fails (the lookup of which keys the account
/// holds, or a later answer of the session's own), is ended before the error is told. One that was
/// open already is left.
#[test]
fn a_session_made_for_a_request_is_ended_whatever_fails_while_it_is_waited_for() {
    struct Trouble<'a>(&'a Fake, &'static str);
    impl blindapi::transport::Transport for Trouble<'_> {
        fn send(&self, request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
            let failed = blindapi::transport::Response { status: 500, headers: Vec::new(), body: b"{}".to_vec() };
            match self.1 {
                // (The lookup of the device's own bundle, by its id.)
                "the lookup answers 500" if request.url.contains("/bundles/") && matches!(request.method, blindapi::transport::Method::Get) => return Ok(failed),
                "the lookup gets no answer" if request.url.contains("/bundles/") && matches!(request.method, blindapi::transport::Method::Get) => return Err("no answer".into()),
                "a later answer is 500" if request.url.contains("/sessions/") && request.url.contains("?wait=") => return Ok(failed),
                _ => {}
            }
            self.0.send(request)
        }
    }
    for how in ["the lookup answers 500", "the lookup gets no answer", "a later answer is 500"] {
        for open_already in [false, true] {
            let two = Two::new();
            let fake = &two.bench.fake;
            if open_already {
                two.program().open_session().unwrap();
            }
            fake.state.borrow_mut().knobs.sessions_name_no_bundle = how != "a later answer is 500";
            let mut device = Device::new(fake::BASE, Trouble(fake, how), two.store.clone()).unwrap();
            device.sign(blindapi::Token::new(fake::TOKEN));
            assert!(device.session(|_| {}).is_err(), "{how}");
            // (Asked of the service as it is: a session that names no bundle is none of the device's to find.)
            let program = two.program();
            let open = program.api().current_session().send(program.transport()).is_ok();
            assert_eq!(open, open_already, "{how}, open already: {open_already}");
        }
    }
}

/// A folder of an earlier version, whose note of its bundle names no key: nothing says that bundle is the
/// key's, so no session is asked for and no page sent until the device has sent its keys, by itself, as
/// where the account holds another device's. Then it goes on as before.
#[test]
fn a_folder_of_an_earlier_version_sends_its_keys_once_before_a_page() {
    let two = Two::new();
    let fake = &two.bench.fake;
    let name = support::kept(store::UPLOAD);
    let mut store = two.store.clone();
    let mut note: serde_json::Value = serde_json::from_slice(&store.get(&name).unwrap().unwrap()).unwrap();
    assert!(note.as_object_mut().unwrap().remove("key").is_some());
    store.put(&name, &serde_json::to_vec(&note).unwrap()).unwrap();
    let mut device = two.program();
    let mark = fake.log().len();
    let refused = device.session(|_| {});
    assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{refused:?}");
    assert!(!fake.since(mark).iter().any(|call| call.contains("sessions")), "no session is asked for");
    assert_eq!(device.mend(blindapi::gone::NOT_OURS), Ok(blindapi::Mend::SendKeys));
    let mut said = Vec::new();
    device.set_up_by_itself(|progress| said.push(progress)).unwrap();
    assert!(said.iter().any(|progress| matches!(progress, blindapi::Progress::KeyRetired(why) if why.contains("earlier version"))), "{said:?}");
    let session = device.session(|_| {}).unwrap();
    assert_eq!(two.page(&mut device, &session, false).unwrap(), None);
    // None of the times the device sends keys by itself for the service's word.
    let noted: blindapi::gone::Sendings = serde_json::from_slice(&two.store.get(&support::kept("sent-again.json")).unwrap().unwrap_or_else(|| b"{}".to_vec())).unwrap_or_default();
    assert!(noted.times.is_empty(), "{noted:?}");
    // And nothing again.
    let mark = fake.log().len();
    two.program().session(|_| {}).unwrap();
    assert!(!fake.since(mark).iter().any(|call| call.contains("/complete/")));
}

/// The rest of a release's keys, and whether the account's bundle is this device's, go by the note of the key
/// in use and nothing less: not one of an earlier version, which names no key, and not one of a key since
/// put in its place. Nothing of a rest is sent for such a note. (Both said `mine`, the rest waited, and its
/// parts went up to the old bundle.)
#[test]
fn a_rest_and_whose_keys_these_are_go_by_the_note_of_the_key_in_use() {
    for earlier in [false, true] {
        let whole = support::chain(4, 1, 2, "full 5 25 125\nmodel 0\n");
        let first = support::chain(4, 1, 2, "full 5\nmodel 0\n");
        let two = Two::on(Bench::in_two_parts(whole, &first));
        let mut store = two.store.clone();
        if earlier {
            let name = support::kept(store::UPLOAD);
            let mut note: serde_json::Value = serde_json::from_slice(&store.get(&name).unwrap().unwrap()).unwrap();
            note.as_object_mut().unwrap().remove("key").unwrap();
            store.put(&name, &serde_json::to_vec(&note).unwrap()).unwrap();
        } else {
            let mut other = two.key();
            other[0] = if other[0] == 0 { 1 } else { 0 };
            store.put(&secret_name(&two.bench.params), &other).unwrap();
        }
        let mut device = two.program();
        assert!(!device.keys_held().unwrap().unwrap().mine, "earlier: {earlier}");
        assert!(!device.rest_waiting().unwrap(), "earlier: {earlier}");
        let mark = two.bench.fake.log().len();
        assert!(matches!(device.send_rest(|_| {}), Err(Error::NotSetUp(_))), "earlier: {earlier}");
        assert!(!two.bench.fake.since(mark).iter().any(|call| call.contains("blobs/PUT")), "earlier: {earlier}: nothing of a rest goes");
    }
}

/// A folder whose release's files are not all there opens no session: that is the error, and never taken for
/// a device without a key. (A session was opened, and waited for, that no page could use.)
#[test]
fn a_folder_without_all_its_release_files_opens_no_session() {
    let whole = support::chain(4, 1, 2, "full 5 25 125\nmodel 0\n");
    let first = support::chain(4, 1, 2, "full 5\nmodel 0\n");
    let two = Two::on(Bench::in_two_parts(whole, &first));
    let mut store = two.store.clone();
    let name = support::kept(store::UPLOAD);
    let mut note: serde_json::Value = serde_json::from_slice(&store.get(&name).unwrap().unwrap()).unwrap();
    note.as_object_mut().unwrap().remove("key").unwrap();
    store.put(&name, &serde_json::to_vec(&note).unwrap()).unwrap();
    assert!(store.get(store::FIRST_PARAMS).unwrap().is_some());
    store.remove(store::FIRST_PARAMS).unwrap();
    let device = two.program();
    let mark = two.bench.fake.log().len();
    let refused = device.open_session();
    assert!(matches!(&refused, Err(Error::NotSetUp(_))), "{refused:?}");
    assert!(!two.bench.fake.since(mark).iter().any(|call| call.contains("sessions")), "no session is asked for");
}

/// A wait that gives up, because the session stays as it was, ends the session only where the request made it:
/// one that was open already may be another caller's, who is waiting for it too.
#[test]
fn a_wait_that_gives_up_ends_only_a_session_it_made() {
    struct Frozen<'a> {
        fake: &'a Fake,
        first: std::cell::RefCell<Option<blindapi::transport::Response>>,
        ends: std::cell::Cell<u32>,
    }
    impl blindapi::transport::Transport for Frozen<'_> {
        fn send(&self, request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
            if request.url.ends_with("/end/") {
                self.ends.set(self.ends.get() + 1);
            }
            if request.url.contains("/sessions/") && request.url.contains("?wait=") {
                if let Some(first) = self.first.borrow().clone() {
                    return Ok(first);
                }
                let answer = self.fake.send(request)?;
                *self.first.borrow_mut() = Some(answer.clone());
                return Ok(answer);
            }
            self.fake.send(request)
        }
    }
    for open_already in [false, true] {
        let two = Two::new();
        if open_already {
            two.program().open_session().unwrap();
        }
        let frozen = Frozen { fake: &two.bench.fake, first: Default::default(), ends: Default::default() };
        let mut device = Device::new(fake::BASE, &frozen, two.store.clone()).unwrap();
        device.sign(blindapi::Token::new(fake::TOKEN));
        assert!(matches!(device.session(|_| {}), Err(Error::Server(_))));
        assert_eq!(frozen.ends.get(), u32::from(!open_already), "open already: {open_already}");
        assert_eq!(two.program().current_session().unwrap().is_some(), open_already, "open already: {open_already}");
    }
}

/// A switch stopped after its next key was put in place, which another program then used, and whose count
/// is gone after that: whoever finishes the switch begins no count for it anew. The key is retired, as any
/// key without its count is. (The finisher began a fresh count, and the key went on from nothing.)
#[test]
fn a_switch_finished_late_begins_no_count_for_a_key_in_use() {
    for writes in 0.. {
        let two = Two::new();
        two.set_count(Tally { pages: renew_from(Class::Actions), ..Tally::default() });
        let old = two.key();
        two.store.writes_left.set(Some(writes));
        let (ended, _) = renew(&mut two.program(), true, |_| {});
        two.store.writes_left.set(None);
        assert!(ended.is_err(), "no write stopped it in the place this test needs");
        let Some(note) = two.note() else { continue };
        // From the first moment its note is there, the next key's count is there too; and gone, nobody begins
        // it again. (A finisher that read the old key and was held up began it after another finisher had used
        // the key.)
        assert!(two.store.get(&support::count_name_in(&two.store, Class::Actions, &two.bench.params).replace(&key_id(&old), &key_id(&next_in(&note).unwrap()))).unwrap().is_some(), "a note without its key's count at writes {writes}");
        if note["switched"] != true || two.key() == old {
            continue;
        }
        // The next key is in place and the switch's note still there: its count gone.
        let next_count = count_name(&two.store, &two.bench.params);
        two.store.clone().remove(&next_count).unwrap();
        let _ = two.program().renew(true, |_| {});
        // Not begun anew: not there, or retired; and no page goes under that key.
        let kept = two.store.get(&next_count).unwrap();
        assert!(kept.as_deref().is_none_or(|kept| Tally::read(Some(kept)).retired.is_some()), "a count begun anew at writes {writes}: {:?}", kept.map(|kept| Tally::read(Some(&kept))));
        let next = next_in(&note).unwrap();
        let mut device = two.program();
        let session = device.session(|_| {}).unwrap();
        assert_eq!(two.page(&mut device, &session, false).unwrap(), None);
        assert!(two.key() != next, "the key without its count was renewed before a page");
        return;
    }
}

/// A device set up for a release whose client model is gone, or whose note of the release can't be read,
/// opens no session: that is the error, before a machine starts. (It opened one, waited for it, and failed
/// at the first page.)
#[test]
fn a_device_without_its_model_or_a_readable_release_opens_no_session() {
    for how in ["no client model", "a note of the release that can't be read"] {
        let two = Two::new();
        let mut store = two.store.clone();
        match how {
            "no client model" => {
                let model = store.names().into_iter().find(|name| name.contains(store::CLIENT_MODEL)).unwrap();
                store.remove(&model).unwrap();
            }
            _ => {
                let release = store.names().into_iter().find(|name| name.contains(store::RELEASE)).unwrap();
                store.put(&release, b"not a note").unwrap();
            }
        }
        let device = two.program();
        let mark = two.bench.fake.log().len();
        let refused = device.open_session();
        assert!(matches!(&refused, Err(Error::NotSetUp(_))), "{how}: {refused:?}");
        assert!(!two.bench.fake.since(mark).iter().any(|call| call.contains("sessions")), "{how}: no session is asked for");
    }
}

/// Whose the account's keys are is told from what this device can read: a store that fails while it is read
/// is the error, never taken for another device's keys. (A failed read said `mine = false`.)
#[test]
fn whose_keys_these_are_is_never_a_failed_read() {
    use support::faulty::Faulty;
    let two = Two::new();
    let faulty = Faulty::new(&two.store);
    let mut device = Device::new(fake::BASE, &two.bench.fake, faulty.clone()).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    assert!(device.keys_held().unwrap().unwrap().mine);
    faulty.fail("get", &support::kept(store::UPLOAD), 0);
    assert!(matches!(device.keys_held(), Err(Error::Store(_))));
}

/// The rest of a release's keys is made from the secret key that was checked against the note of its bundle,
/// read once: one that another program puts in its place meanwhile is never paired with this bundle. (The rest
/// read the key again, after the check.)
#[test]
fn a_rest_is_made_from_the_key_it_was_checked_against() {
    use support::faulty::Faulty;
    let whole = support::chain(4, 1, 2, "full 5 25 125\nmodel 0\n");
    let first = support::chain(4, 1, 2, "full 5\nmodel 0\n");
    let two = Two::on(Bench::in_two_parts(whole, &first));
    let faulty = Faulty::new(&two.store);
    let mut device = Device::new(fake::BASE, &two.bench.fake, faulty.clone()).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    // Where the rest reads the key: its last read before the first part goes.
    let name = secret_name(&two.bench.params);
    let probe = Faulty::new(&two.store);
    let mut looking = Device::new(fake::BASE, &two.bench.fake, probe.clone()).unwrap();
    looking.sign(blindapi::Token::new(fake::TOKEN));
    two.bench.fake.state.borrow_mut().knobs.lose_part = Some(1);
    let _ = looking.send_rest(|_| {});
    two.bench.fake.state.borrow_mut().knobs.lose_part = None;
    let reads = probe.read.borrow().iter().filter(|read| **read == name).count();
    assert!(reads >= 1);
    // Another program's key in its place after each read of it but the last: the rest is made from the key
    // it read last, which was the one it checked, or it sends nothing.
    for after in 0..reads {
        let two = Two::on(Bench::in_two_parts(support::chain(4, 1, 2, "full 5 25 125\nmodel 0\n"), &support::chain(4, 1, 2, "full 5\nmodel 0\n")));
        let faulty = Faulty::new(&two.store);
        let mut device = Device::new(fake::BASE, &two.bench.fake, faulty.clone()).unwrap();
        device.sign(blindapi::Token::new(fake::TOKEN));
        let (store, at) = (two.store.clone(), name.clone());
        let mut other = two.key();
        other[0] = if other[0] == 0 { 1 } else { 0 };
        let swapped = other.clone();
        let target = at.clone();
        faulty.before("get", &at, after + 1, move || store.clone().put(&target, &swapped).unwrap());
        let mark = two.bench.fake.log().len();
        let sent = device.send_rest(|_| {});
        let parts = two.bench.fake.since(mark).iter().filter(|call| call.contains("blobs/PUT")).count();
        // Swapped before the rest's parts are made: none go, or the key read for them was the swapped one
        // and checked as such (then it is that key's own note, which it isn't here).
        if faulty.came() {
            assert!(parts == 0 || two.key() != other, "after read {after}: parts went for the key put in meanwhile: {sent:?}");
        }
    }
}

/// A program that carries on a renewal from its note, where the server had lost the bundle and
/// it is registered again, begins no count for the note's key: another program may have finished
/// the same renewal meanwhile and counted under that key, and a count begun then would start
/// at nothing. Where the key has no count, it is taken as used up, and renewed.
#[test]
fn a_renewal_carried_on_from_its_note_begins_no_count_for_its_key() {
    struct Meanwhile<'a> {
        fake: &'a Fake,
        then: std::cell::RefCell<Option<Box<dyn FnOnce() + 'a>>>,
    }
    impl blindapi::transport::Transport for &Meanwhile<'_> {
        fn send(&self, request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
            if matches!(request.method, blindapi::transport::Method::Post) && request.url.ends_with("/bundles/") {
                if let Some(then) = self.then.borrow_mut().take() {
                    then();
                }
            }
            self.fake.send(request)
        }
    }
    let two = Two::new();
    two.set_count(Tally { pages: renew_from(Class::Actions), ..Tally::default() });
    two.bench.fake.state.borrow_mut().knobs.lose_part = Some(2);
    assert!(renew(&mut two.program(), true, |_| {}).0.is_err());
    two.bench.fake.state.borrow_mut().knobs.lose_part = None;
    let next = two.next_key().unwrap();
    let name = store::count_name(Class::Actions, blindapi::crypto::Chain::parse(&two.bench.params).unwrap().secret_id(), &key_id(&next));
    assert!(two.store.get(&name).unwrap().is_some(), "begun with the note");
    two.bench.fake.forget_uploading();
    // While this program registers the bundle again: another carries the same renewal to its end, a
    // page goes under the next key, and its count is lost.
    let meanwhile = Meanwhile {
        fake: &two.bench.fake,
        then: std::cell::RefCell::new(Some(Box::new(|| {
            assert_eq!(renew(&mut two.program(), true, |_| {}).0, Ok(Renewed::Done));
            assert_eq!(two.key(), next);
            let mut other = two.program();
            let session = other.session(|_| {}).unwrap();
            assert_eq!(two.page(&mut other, &session, false), Ok(None));
            assert_eq!(two.count().pages, 1);
            two.store.clone().remove(&name).unwrap();
        }))),
    };
    let mut device = Device::new(fake::BASE, &meanwhile, two.store.clone()).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    let _ = device.renew(true, |_| {});
    assert!(meanwhile.then.borrow().is_none(), "the other program had its turn");
    assert_eq!(two.store.get(&name).unwrap(), None, "no count begun again for the note's key");
    // The next page does not go under that key with nothing counted.
    let mut device = two.program();
    let session = device.session(|_| {}).unwrap();
    let _ = two.page(&mut device, &session, false);
    assert_ne!(two.key(), next, "a key with no count is used up, and renewed");
}

/// Where the renewal's first note can't be written, the key drawn for it is nobody's, and the count
/// begun for that key goes too: the next renewal leaves one count more than there was, its own.
#[test]
fn a_note_that_could_not_be_written_leaves_no_count_behind() {
    let two = Two::new();
    two.set_count(Tally { pages: renew_from(Class::Actions), ..Tally::default() });
    let counts = || two.store.names().iter().filter(|name| name.starts_with("count-")).count();
    let before = counts();
    let faulty = support::faulty::Faulty::new(&two.store);
    faulty.fail("update", NOTE, 0);
    let mut device = Device::new(fake::BASE, &two.bench.fake, faulty.clone()).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    assert!(matches!(device.renew(true, |_| {}), Err(Error::Store(_))));
    assert!(faulty.came() && two.note().is_none());
    assert_eq!(counts(), before);
    assert_eq!(renew(&mut two.program(), true, |_| {}).0, Ok(Renewed::Done));
    assert_eq!(counts(), before + 1);
}

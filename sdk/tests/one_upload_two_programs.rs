//! Two programs of one device carry on the same upload, and one of them is done with it while
//! the other is still at it: a renewal of the key, one that moves to later parameters, or a
//! first set-up. What the server says to the slower one then (this bundle is uploaded
//! already, or there is no such bundle) is no fault of anybody's, and its caller does not
//! hear of it. Tried before every request the slower one makes, one after another.

mod support;

use std::cell::{Cell, RefCell};

use blindapi::rotation::renew_from;
use blindapi::transport::{Request, Response, Transport};
use blindapi::{Class, Device, Error, Renewed, Retired, Session, Stop, Store, Tally, Task, PAGE_BUDGET};
use serde_json::Value;
use support::bench::{answerer, Bench};
use support::fake::{self, Fake};
use support::shared::{program, Shared};
use support::{count_name, form, looked, pages, secret_name, text, vault};

/// The service, reached by a program beside which another does its work just before the
/// request with this number, counted from 0.
struct Before<'a> {
    fake: &'a Fake,
    left: Cell<usize>,
    meanwhile: RefCell<Option<Box<dyn FnOnce() + 'a>>>,
}

impl Transport for &Before<'_> {
    fn send(&self, request: Request) -> Result<Response, String> {
        match self.left.get() {
            0 => {
                let meanwhile = self.meanwhile.borrow_mut().take();
                if let Some(work) = meanwhile {
                    work();
                }
            }
            left => self.left.set(left - 1),
        }
        self.fake.send(request)
    }
}

/// What both programs are doing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Work {
    /// The key's renewal, beside its work, on a server where the next bundle stands by.
    Renewal,
    /// The same, and the other program renews the key it made once more: the server has the
    /// bundle no longer that the slower one is sending.
    RenewalTwice,
    /// The same on one that knows no standing by.
    RenewalAtTheSwitch,
    /// A renewal that moves the device to later parameters.
    Move,
    /// A request under a key that is retired, which renews it first.
    Request,
    /// The device's first set-up.
    SetUp,
}

fn page<T: Transport>(bench: &Bench, device: &mut Device<T, Shared>, session: &Session) -> Result<Option<Stop>, Error> {
    let all = pages();
    let page = form(&all, "signin-5")[0];
    bench.expect(page);
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    device.step(session, &mut task, text(page, "snapshot"), &mut looked(page))?;
    Ok(task.stopped().cloned())
}

/// The work begun and cut off after its first part, then taken up by two programs, the
/// second of which does all of it before request `before` of the first. How that ended, or
/// `None` where the first makes no such request.
fn finished_before(work: Work, before: usize) -> Option<()> {
    let bench = Bench::new();
    let fake = &bench.fake;
    let shared = Shared::default();
    let after = support::chain(5, 1, 2, "");
    blindapi::crypto::chain::allow_made_up_at(&after, 1);
    let params = if work == Work::Move { after.clone() } else { bench.params.clone() };
    fake.state.borrow_mut().knobs.no_standby = work == Work::RenewalAtTheSwitch;
    // The answerer answers under whatever key the store has when a page comes.
    let (store, script, chain) = (shared.clone(), bench.script.clone(), params.clone());
    *fake.answerer.borrow_mut() = Box::new(move |sent: &[u8]| {
        let secret = store.get(&secret_name(&chain)).unwrap().unwrap();
        answerer(&chain, &secret, script.clone())(sent)
    });
    let do_it = |device: &mut Device<&Fake, Shared>| match work {
        Work::SetUp => device.set_up(|_| {}),
        // (A request that is past its renewal leaves nothing to renew.)
        _ => device.renew(true, |_| {}).map(|done| assert!(done == Renewed::Done || work == Work::Request)),
    };

    if work != Work::SetUp {
        program(fake, &shared, None).set_up(|_| {}).unwrap();
    }
    let transport = Before { fake, left: Cell::new(usize::MAX), meanwhile: RefCell::new(None) };
    let mut slow = Device::new(fake::BASE, &transport, shared.clone()).unwrap();
    slow.sign(blindapi::Token::new(fake::TOKEN));
    let session = (work == Work::Request).then(|| slow.session(|_| {}).unwrap());
    if work == Work::Move {
        let mut state = fake.state.borrow_mut();
        let was = blindapi::crypto::chain::id_of(&bench.params);
        (state.release, state.params) = ("scribe-2".into(), after.as_bytes().to_vec());
        state.knobs.still_serves = vec![was];
    }
    if work != Work::SetUp {
        let count = match work {
            Work::Request => Tally { pages: PAGE_BUDGET, retired: Some(Retired::PageBudget), ..Tally::default() },
            _ => Tally { pages: renew_from(Class::Actions), ..Tally::default() },
        };
        shared.clone().put(&count_name(&shared, &bench.params), &count.to_bytes()).unwrap();
    }
    fake.state.borrow_mut().knobs.lose_part = Some(2);
    assert!(matches!(do_it(&mut program(fake, &shared, None)), Err(Error::Unreachable(_))));
    let begun = fake.arrived().unwrap().0;
    let mark = fake.log().len();

    let (other, first) = (shared.clone(), bench.params.clone());
    *transport.meanwhile.borrow_mut() = Some(Box::new(move || {
        do_it(&mut program(fake, &other, None)).unwrap();
        if work == Work::RenewalTwice {
            let name = count_name(&other, &first);
            let count = Tally::read(other.get(&name).unwrap().as_deref());
            other.clone().put(&name, &Tally { pages: renew_from(Class::Actions), ..count }.to_bytes()).unwrap();
            do_it(&mut program(fake, &other, None)).unwrap();
        }
    }));
    transport.left.set(before);
    let ended = match (work, &session) {
        (Work::SetUp, _) => slow.set_up(|_| {}),
        (Work::Request, Some(session)) => page(&bench, &mut slow, session).map(|stopped| assert_eq!(stopped, None)),
        _ => slow.renew(true, |_| {}).map(|_| ()),
    };
    if transport.meanwhile.borrow().is_some() {
        assert_eq!(ended, Ok(()));
        return None;
    }
    assert_eq!(ended, Ok(()), "{work:?}, finished before request {before}: {:?}", fake.since(mark));

    // One bundle, the one that was begun, and nothing left over of the work.
    let again = usize::from(work == Work::RenewalTwice);
    assert_eq!(fake.current_id() == Some(begun), again == 0, "{work:?}, {before}");
    let made = fake.since(mark).iter().filter(|call| call.as_str() == "POST /api/blindapi/bundles/").count();
    assert_eq!(made, again, "{work:?}, {before}: no other was begun");
    let names = shared.names();
    assert!(!names.iter().any(|name| name.contains("root") || name.starts_with("next-")), "{work:?}, {before}: {names:?}");
    assert_eq!(names.iter().filter(|name| name.contains("secret-")).count(), 1, "{work:?}, {before}: {names:?}");
    let note = shared.get("actions-rotation.json").unwrap().unwrap_or_default();
    assert!(serde_json::from_slice::<Value>(&note).is_err(), "{work:?}, {before}: the renewal is over");
    // And the slower program goes on, under the key that is there.
    let session = session.unwrap_or_else(|| slow.session(|_| {}).unwrap());
    assert_eq!(page(&bench, &mut slow, &session), Ok(None), "{work:?}, {before}");
    let count = Tally::read(shared.get(&count_name(&shared, &params)).unwrap().as_deref());
    let sent = if work == Work::Request { 2 } else { 1 };
    let keys_before = u32::from(work != Work::SetUp) + again as u32;
    assert_eq!((count.pages, count.failed, count.keys_before), (sent, 0, keys_before), "{work:?}, {before}");
    Some(())
}

fn whenever(work: Work, at_least: usize) {
    let tried = (0..).take_while(|before| finished_before(work, *before).is_some()).count();
    assert!(tried >= at_least, "{work:?}: {tried} requests");
}

#[test]
fn a_renewal_that_another_program_finished_is_finished() {
    whenever(Work::Renewal, 6);
}

#[test]
fn a_renewal_that_another_program_finished_and_did_once_more_is_finished() {
    whenever(Work::RenewalTwice, 6);
}

#[test]
fn a_renewal_completed_at_the_switch_by_another_program_is_finished() {
    whenever(Work::RenewalAtTheSwitch, 5);
}

#[test]
fn a_move_that_another_program_finished_is_finished() {
    whenever(Work::Move, 6);
}

#[test]
fn a_request_whose_key_another_program_renewed_meanwhile_goes_through() {
    whenever(Work::Request, 8);
}

#[test]
fn a_set_up_that_another_program_finished_is_finished() {
    whenever(Work::SetUp, 6);
}

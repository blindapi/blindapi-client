//! The service no longer has a device's keys (`sdk/src/gone.rs`), against the service in
//! memory: the device makes a new secret key and sends its keys by itself, says why before it
//! begins, and goes on. It does so a few times a month at most, whatever the service says,
//! and never with the old key or with its count set back.

mod support;

use blindapi::gone::{Sendings, GONE_DAYS, GONE_LIMIT};
use blindapi::transport::{Method, Request, Response, Transport};
use blindapi::{Class, Core, Device, Error, Mend, Progress, Retired, Session, Store, Tally, Task};
use support::bench::{answerer, Bench};
use support::fake::{Account, Fake};
use support::shared::{self, Before, Shared};
use support::{count_name, count_name_in, encoder, form, looked, pages, secret_name, text, vault};

/// A day in 2026, in seconds since 1970, and a day's seconds.
const NOW: u64 = 1_798_000_000;
const DAY: u64 = 24 * 3600;

type Program<'a> = Device<&'a Fake, Shared>;

/// A future over the service in memory, which answers at once, run to its end.
fn finished<F: std::future::Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    match std::pin::pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => unreachable!("the service in memory answers at once"),
    }
}

/// What to do about a refusal, at a time of the test's choosing.
fn mend(device: &mut Program<'_>, code: &str, now: u64) -> Result<Mend, Error> {
    let core: &mut Core<&Fake, Shared> = device.core();
    finished(core.mend(code, now))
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

    /// Another run of the program.
    fn program(&self) -> Program<'_> {
        shared::program(&self.bench.fake, &self.store, None)
    }

    fn key(&self) -> Vec<u8> {
        self.store.get(&secret_name(&self.bench.params)).unwrap().unwrap()
    }

    fn count(&self) -> Tally {
        Tally::read(self.store.get(&count_name(&self.store, &self.bench.params)).unwrap().as_deref())
    }

    /// Bundles that were completed since `mark`, and parts of keys that went up.
    fn sent(&self, mark: usize) -> (usize, usize) {
        let calls = self.bench.fake.since(mark);
        let count = |what: &str| calls.iter().filter(|call| call.contains(what)).count();
        (count("/complete/"), count("blobs/PUT"))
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

    /// What a caller does whose session is refused, as the program and the packages do it: the
    /// session in the end, and what the set-up said on the way.
    fn session(&self, device: &mut Program<'_>, now: u64) -> Result<(Session, Vec<Progress>), Error> {
        let mut said = Vec::new();
        let session = match device.session(|_| {}) {
            Err(Error::Refused(refusal)) => match mend(device, &refusal.code, now)? {
                Mend::Not => return Err(Error::Refused(refusal)),
                Mend::AskAgain => device.session(|_| {})?,
                Mend::SendKeys => {
                    device.set_up_by_itself(|progress| said.push(progress))?;
                    device.session(|_| {})?
                }
            },
            session => session?,
        };
        Ok((session, said))
    }
}

/// Keys that were deleted or kept their time: whichever of its codes the service uses, and
/// whether or not it says why, the next request goes through under new keys of a new secret
/// key, and the reason is said before a key is made.
#[test]
fn a_device_whose_keys_are_gone_makes_and_sends_new_ones_and_says_why_first() {
    for (why, code, words, retired) in [
        (Some("deleted"), "no_bundle", "You deleted the keys the service held for this device.", Retired::KeysDeleted),
        (Some("expired"), "no_bundle", "The service has deleted this device's keys, which it keeps for a limited time.", Retired::KeysExpired),
        (Some("never_sent"), "no_bundle", "The service holds no keys of this device for this account.", Retired::KeysGone),
        (Some("a word of later"), "no_bundle", "The service holds no keys of this device for this account.", Retired::KeysGone),
        (None, "bundle_expired", "The service holds no keys of this device for this account.", Retired::KeysGone),
    ] {
        let used = Used::new();
        let fake = &used.bench.fake;
        let mut device = used.program();
        let session = device.session(|_| {}).unwrap();
        used.page(&mut device, &session);
        device.end(&session).unwrap();
        let (old, old_count) = (used.key(), count_name(&used.store, &used.bench.params));

        fake.drop_keys(why);
        fake.state.borrow_mut().knobs.none_called = Some(code);
        let mark = fake.log().len();
        let (session, said) = used.session(&mut device, NOW).unwrap();
        let at = |found: &dyn Fn(&Progress) -> bool| said.iter().position(found).unwrap_or_else(|| panic!("{why:?}: {said:?}"));
        let reason = at(&|progress| matches!(progress, Progress::KeyRetired(said) if said.starts_with(words) && said.ends_with("New ones are made and sent now, which takes several minutes.")));
        assert!(reason < at(&|progress| matches!(progress, Progress::SecretMade)) && reason < at(&|progress| matches!(progress, Progress::Uploading { .. })), "{said:?}");
        assert_eq!(said.last(), Some(&Progress::Ready));
        assert_eq!(used.sent(mark).0, 1, "one bundle");
        assert!(used.key() != old, "{why:?}: of a new secret key");
        // The old key's count is where it was, and closed; the next one's is its own.
        let kept = Tally::read(used.store.get(&old_count).unwrap().as_deref());
        assert_eq!((kept.pages, kept.retired), (1, Some(retired)), "{why:?}");
        assert_eq!((used.count().pages, used.count().keys_before, used.count().retired), (0, 1, None));
        used.page(&mut device, &session);
        // And nothing more the next time.
        let mark = fake.log().len();
        assert!(used.session(&mut used.program(), NOW).unwrap().1.is_empty());
        assert_eq!(used.sent(mark), (0, 0));
    }
}

/// A set-up that somebody runs does the same: new keys of a new secret key, and why.
#[test]
fn a_set_up_that_finds_the_keys_gone_makes_a_new_secret_key() {
    let used = Used::new();
    let old = used.key();
    used.bench.fake.drop_keys(Some("deleted"));
    let mut said = Vec::new();
    used.program().set_up(|progress| said.push(progress)).unwrap();
    assert!(said.iter().any(|progress| matches!(progress, Progress::KeyRetired(why) if why.starts_with("You deleted"))), "{said:?}");
    assert!(used.key() != old && used.bench.fake.current_id().is_some());
    assert_eq!(used.count().keys_before, 1);
}

/// A service that says each time that the keys are gone gets them [`GONE_LIMIT`] times in
/// [`GONE_DAYS`] days, each time of a new secret key. After that a request is an error that
/// says what to do, and nothing is made or sent, in any run of the program, until the time is
/// over or somebody runs the set-up.
#[test]
fn a_service_that_always_says_the_keys_are_gone_gets_them_a_few_times_and_no_more() {
    let used = Used::new();
    let fake = &used.bench.fake;
    fake.state.borrow_mut().knobs.always_gone = true;
    let mut keys = vec![used.key()];
    for time in 0..GONE_LIMIT as u64 {
        let refused = used.session(&mut used.program(), NOW + time * DAY);
        assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is("no_bundle")), "asked once more and refused again: {refused:?}");
        assert!(!keys.contains(&used.key()));
        keys.push(used.key());
    }
    let mark = fake.log().len();
    for later in [GONE_LIMIT as u64 * DAY, (GONE_DAYS - 1) * DAY, GONE_DAYS * DAY - 1] {
        for code in ["no_bundle", "bundle_expired"] {
            let refused = mend(&mut used.program(), code, NOW + later);
            assert!(matches!(&refused, Err(Error::NotSetUp(why)) if why.contains("sent again 3 times in the last 30 days") && why.contains("run the set-up")), "{later}: {refused:?}");
        }
    }
    assert_eq!(used.sent(mark), (0, 0), "nothing is sent");
    assert!(keys.last() == Some(&used.key()) && used.count().retired.is_none(), "nothing is made, and the key in use is as it was");
    // Somebody runs the set-up: that is theirs to say.
    used.program().set_up(|_| {}).unwrap();
    assert!(used.sent(mark).0 == 1 && !keys.contains(&used.key()));
    // The first of the three is 30 days old: one more, and then none again.
    assert_eq!(mend(&mut used.program(), "no_bundle", NOW + GONE_DAYS * DAY), Ok(Mend::SendKeys));
    used.program().set_up_by_itself(|_| {}).unwrap();
    let refused = mend(&mut used.program(), "no_bundle", NOW + GONE_DAYS * DAY);
    assert!(matches!(&refused, Err(Error::NotSetUp(_))), "{refused:?} {:?}", used.count());
}

/// Whatever the service calls it: that it needs other keys and that it has none are one limit, and
/// so is a refusal that is found on the way of another. (Its word that keys are outdated went past the
/// limit, and a fourth bundle went up within seconds.)
#[test]
fn the_limit_is_the_same_whatever_reason_the_service_gives() {
    for codes in [["bundle_outdated"; 5], ["no_bundle", "no_bundle", "no_bundle", "bundle_outdated", "bundle_outdated"], ["bundle_outdated", "bundle_expired", "bundle_outdated", "no_bundle", "bundle_outdated"]] {
        let used = Used::new();
        let fake = &used.bench.fake;
        fake.state.borrow_mut().knobs.always_gone = true;
        let mark = fake.log().len();
        for (time, code) in codes.into_iter().enumerate() {
            fake.state.borrow_mut().knobs.none_called = Some(code);
            let refused = used.session(&mut used.program(), NOW + time as u64);
            let more = time < GONE_LIMIT;
            assert!(matches!(&refused, Err(Error::Refused(_))) == more && matches!(&refused, Err(Error::NotSetUp(_))) != more, "{codes:?} {time}: {refused:?}");
            assert_eq!(used.sent(mark).0, (time + 1).min(GONE_LIMIT), "{codes:?} {time}");
        }
    }
}

/// A service that takes what it is sent and loses it, one way or another.
struct Loses<'a> {
    fake: &'a Fake,
    /// The parts that came once.
    seen: std::cell::RefCell<std::collections::BTreeSet<String>>,
    how: Losing,
    /// The bytes of keys that went to it, however often it asked for them.
    taken: &'a std::cell::Cell<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Losing {
    /// The whole bundle, when it is to be completed.
    TheBundle,
    /// Every part of it, as it says when it is asked, and never lets it be completed.
    EveryPart,
    /// The answer to every part.
    TheAnswers,
    /// Every part but the first, whose receipt it gives as often as there are parts, and one of a
    /// part there is none of.
    ButOneReceipt,
    /// Every part, and it refuses each the first time it comes, or lets the connection go.
    RefusesFirst,
    LetsGoFirst,
}

impl Losing {
    const ALL: [Losing; 6] = [Losing::TheBundle, Losing::EveryPart, Losing::TheAnswers, Losing::ButOneReceipt, Losing::RefusesFirst, Losing::LetsGoFirst];

    /// What it says has arrived, where `arrived` has.
    fn receipts(self, arrived: &serde_json::Value) -> serde_json::Value {
        let there = arrived.as_array().cloned().unwrap_or_default();
        match self {
            Losing::ButOneReceipt => {
                let mut said: Vec<serde_json::Value> = there.first().map(|first| vec![first.clone(); 9]).unwrap_or_default();
                said.push(serde_json::json!({"number": 4_000_000_000_u32, "sha256": "00"}));
                said.push(serde_json::json!({"number": 0, "sha256": "00"}));
                said.into()
            }
            _ => serde_json::json!([]),
        }
    }
}

impl Transport for Loses<'_> {
    fn send(&self, request: Request) -> Result<Response, String> {
        let part = request.method == Method::Put && request.url.contains("blobs/PUT");
        if part {
            self.taken.set(self.taken.get() + request.body.as_ref().map_or(0, Vec::len) as u64);
        }
        let completes = request.url.contains("/complete/");
        match self.how {
            Losing::TheBundle if completes => {
                self.fake.forget_uploading();
                Err("no answer".into())
            }
            _ if completes => Err("no answer".into()),
            Losing::RefusesFirst | Losing::LetsGoFirst if part && !self.seen.borrow_mut().remove(&request.url) => {
                self.seen.borrow_mut().insert(request.url);
                match self.how {
                    Losing::RefusesFirst => Ok(Response { status: 403, headers: Vec::new(), body: Vec::new() }),
                    _ => Err("the connection was closed".into()),
                }
            }
            Losing::TheAnswers if part => {
                let _ = self.fake.send(request);
                Err("no answer".into())
            }
            _ => {
                let asks = request.method == Method::Get && request.url.contains("/bundles/");
                let mut answer = self.fake.send(request)?;
                if asks && self.how != Losing::TheBundle {
                    let mut said: serde_json::Value = serde_json::from_slice(&answer.body).unwrap();
                    if said.get("arrived").is_some() {
                        said["arrived"] = self.how.receipts(&said["arrived"]);
                        answer.body = serde_json::to_vec(&said).unwrap();
                    }
                }
                Ok(answer)
            }
        }
    }
}

/// Keys that the service had the device send, and that never get there: whatever the next runs of
/// the program do about it (they renew the retired key as soon as they start, ask what to do about the
/// refused session, or set the device up by themselves), no more goes than the note allows. (Each
/// restart sent everything anew, as one sending.)
#[test]
fn what_never_arrives_is_not_sent_without_end() {
    let mut without_end = Vec::new();
    for how in Losing::ALL {
        for start in ["renews", "mends", "sets up"] {
            let used = Used::new();
            let taken = std::cell::Cell::new(0);
            let whole = used.bench.fake.current_size().unwrap();
            used.bench.fake.drop_keys(Some("expired"));
            let program = || {
                let mut device = Device::new(support::fake::BASE, Loses { fake: &used.bench.fake, seen: Default::default(), how, taken: &taken }, used.store.clone()).unwrap().with_clock(|| NOW as f64);
                device.sign(blindapi::Token::new(support::fake::TOKEN));
                device
            };
            let mends = |device: &mut Device<Loses, Shared>| {
                let core: &mut Core<Loses, Shared> = device.core();
                finished(core.mend("no_bundle", NOW)).and_then(|_| finished(core.set_up_by_itself(|_| {})))
            };
            assert!(mends(&mut program()).is_err());
            let mut over = 0;
            for _ in 0..60 {
                let mut device = program();
                let ended = match start {
                    "renews" => device.renew(true, |_| {}).map(|_| ()),
                    "mends" => mends(&mut device),
                    _ => device.set_up_by_itself(|_| {}),
                };
                match ended {
                    Err(Error::NotSetUp(why)) if why.contains("sent again 3 times in the last 30 days") => over += 1,
                    Err(_) => {}
                    Ok(()) => panic!("{how:?} {start}: nothing arrived"),
                }
            }
            if over < 5 || taken.get() < whole || taken.get() > 2 * GONE_LIMIT as u64 * whole {
                without_end.push(format!("{how:?} {start}: {} of {whole}, and said {over} times that it is enough", taken.get()));
                continue;
            }
            if how == Losing::TheBundle {
                assert!(taken.get() <= GONE_LIMIT as u64 * whole, "{start}: {} of {whole}", taken.get());
            }
            // Somebody runs the set-up, with a service that is well again.
            used.program().set_up(|_| {}).unwrap();
            assert!(used.bench.fake.current_id().is_some());
        }
    }
    assert_eq!(without_end, [] as [&str; 0]);
}

/// The same for a device that was never set up, whose very first keys do not arrive: the first
/// sending is none of the times, and each that is begun anew is one.
#[test]
fn first_keys_that_never_arrive_are_not_sent_without_end() {
    let whole = Used::new().bench.fake.current_size().unwrap();
    let used = Used { bench: Bench::new(), store: Shared::default() };
    let taken = std::cell::Cell::new(0);
    let program = || {
        let mut device = Device::new(support::fake::BASE, Loses { fake: &used.bench.fake, seen: Default::default(), how: Losing::TheBundle, taken: &taken }, used.store.clone()).unwrap().with_clock(|| NOW as f64);
        device.sign(blindapi::Token::new(support::fake::TOKEN));
        device
    };
    assert!(program().set_up(|_| {}).is_err());
    for _ in 0..8 {
        let mut device = program();
        let core: &mut Core<Loses, Shared> = device.core();
        assert!(finished(core.mend("no_bundle", NOW)).and_then(|_| finished(core.set_up_by_itself(|_| {}))).is_err());
    }
    assert_eq!(taken.get(), (1 + GONE_LIMIT as u64) * whole);
}

/// A line that breaks before much has gone costs little: what did not go is not counted, and the keys
/// get there as the one sending they are.
#[test]
fn a_line_that_breaks_early_is_not_held_against_the_device() {
    let used = Used::new();
    let fake = &used.bench.fake;
    fake.drop_keys(Some("expired"));
    assert_eq!(mend(&mut used.program(), "no_bundle", NOW), Ok(Mend::SendKeys));
    for _ in 0..2 {
        fake.state.borrow_mut().knobs.lose_part = Some(1);
        assert!(used.program().with_clock(|| NOW as f64).renew(true, |_| {}).is_err());
    }
    fake.state.borrow_mut().knobs.lose_part = None;
    assert_eq!(used.program().with_clock(|| NOW as f64).renew(true, |_| {}), Ok(blindapi::Renewed::Done));
    let noted: Sendings = serde_json::from_slice(&used.store.get(&support::kept("sent-again.json")).unwrap().unwrap()).unwrap();
    assert_eq!(noted.times, [NOW]);
}

/// The renewal that the device's own count asks for goes whatever else was sent, and is none of the
/// times; lost by the service and begun anew, it is one.
#[test]
fn a_renewal_by_the_devices_own_count_is_free_once() {
    let used = Used::new();
    let taken = std::cell::Cell::new(0);
    let note = support::kept("sent-again.json");
    let full = Sendings { times: vec![NOW; GONE_LIMIT], ..Sendings::default() };
    used.store.clone().put(&note, &serde_json::to_vec(&full).unwrap()).unwrap();
    let due = Tally { pages: blindapi::rotation::renew_from(Class::Actions), ..used.count() };
    used.store.clone().put(&count_name(&used.store, &used.bench.params), &due.to_bytes()).unwrap();
    let whole = used.bench.fake.current_size().unwrap();
    let mut device = Device::new(support::fake::BASE, Loses { fake: &used.bench.fake, seen: Default::default(), how: Losing::TheBundle, taken: &taken }, used.store.clone()).unwrap().with_clock(|| NOW as f64);
    device.sign(blindapi::Token::new(support::fake::TOKEN));
    for _ in 0..5 {
        assert!(device.renew(true, |_| {}).is_err());
    }
    assert_eq!(taken.get(), whole, "once, and not again");
}

/// The device's note is not what lets a service go on: one that cannot be read counts as
/// full, and a clock that was ahead for a while does not hold the device up for years.
#[test]
fn a_note_that_cannot_be_read_is_full_and_a_time_that_lies_ahead_is_now() {
    let used = Used::new();
    used.bench.fake.state.borrow_mut().knobs.always_gone = true;
    let note = support::kept("sent-again.json");
    used.store.clone().put(&note, b"{not a list").unwrap();
    assert!(matches!(mend(&mut used.program(), "no_bundle", NOW), Err(Error::NotSetUp(_))));
    assert!(matches!(mend(&mut used.program(), "no_bundle", NOW + (GONE_DAYS - 1) * DAY), Err(Error::NotSetUp(_))));
    assert_eq!(mend(&mut used.program(), "no_bundle", NOW + GONE_DAYS * DAY), Ok(Mend::SendKeys));

    let used = Used::new();
    used.bench.fake.state.borrow_mut().knobs.always_gone = true;
    let ahead = Sendings { times: vec![NOW + 4000 * DAY; GONE_LIMIT], ..Sendings::default() };
    used.store.clone().put(&note, &serde_json::to_vec(&ahead).unwrap()).unwrap();
    assert!(matches!(mend(&mut used.program(), "no_bundle", NOW), Err(Error::NotSetUp(_))));
    assert_eq!(mend(&mut used.program(), "no_bundle", NOW + GONE_DAYS * DAY), Ok(Mend::SendKeys));
}

/// Two programs are told the same. The one that comes second finds the keys there, or finds
/// them on their way: one secret key is made and one bundle sent, and it is one of the times
/// there may be.
#[test]
fn two_programs_that_are_told_the_same_send_keys_once() {
    let used = Used::new();
    let fake = &used.bench.fake;
    let noted = || serde_json::from_slice::<Sendings>(&used.store.get(&support::kept("sent-again.json")).unwrap().unwrap()).unwrap().times;
    fake.drop_keys(Some("expired"));
    let mark = fake.log().len();
    let (mut first, mut second) = (used.program(), used.program());
    assert_eq!(mend(&mut first, "no_bundle", NOW), Ok(Mend::SendKeys));
    // Before the first has sent anything.
    assert_eq!(mend(&mut second, "no_bundle", NOW), Ok(Mend::SendKeys));
    // The first is stopped on the way, and the second carries on with what it began.
    fake.state.borrow_mut().knobs.lose_part = Some(2);
    assert!(first.set_up_by_itself(|_| {}).is_err());
    assert_eq!(mend(&mut second, "no_bundle", NOW), Ok(Mend::SendKeys));
    second.set_up_by_itself(|_| {}).unwrap();
    assert_eq!(noted(), [NOW]);
    assert_eq!(used.sent(mark).0, 1, "one bundle was registered");
    // After it has: the keys are there, and the session is only to be asked for again.
    let key = used.key();
    assert_eq!(mend(&mut first, "no_bundle", NOW), Ok(Mend::AskAgain));
    assert!(noted() == [NOW] && used.key() == key && used.count().retired.is_none());
}

/// The same where the second one is told while the first is about to note it: it is one time all the
/// same.
#[test]
fn two_programs_that_note_it_at_once_note_it_once() {
    let used = Used::new();
    used.bench.fake.drop_keys(Some("expired"));
    let note = support::kept("sent-again.json");
    let store = shared::Hooked::on(&used.store, &note, || {
        assert_eq!(mend(&mut used.program(), "no_bundle", NOW), Ok(Mend::SendKeys));
    });
    let mut first = Device::new(support::fake::BASE, &used.bench.fake, store).unwrap();
    first.sign(blindapi::Token::new(support::fake::TOKEN));
    assert_eq!(finished(first.core().mend("no_bundle", NOW)), Ok(Mend::SendKeys));
    let noted: Sendings = serde_json::from_slice(&used.store.get(&note).unwrap().unwrap()).unwrap();
    assert_eq!((noted.times, noted.open), (vec![NOW], true));
}

/// Another program that was not told anything, and has its session and the old key still in
/// hand, makes a request at any moment while the first one makes the keys anew. It renews the
/// key by itself where it finds that retired. Both go through, and the device has one key, with
/// one bundle at the service.
#[test]
fn a_request_of_another_program_meanwhile_ends_with_one_key() {
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let mut tried = 0;
    for before in 0.. {
        let used = Used::new();
        let fake = &used.bench.fake;
        let mut other = used.program();
        let session = other.session(|_| {}).unwrap();
        used.page(&mut other, &session);
        // The answerer answers under whatever key the store has when a page comes.
        let (store, script, chain) = (used.store.clone(), used.bench.script.clone(), used.bench.params.clone());
        *fake.answerer.borrow_mut() = Box::new(move |sent: &[u8]| answerer(&chain, &store.get(&secret_name(&chain)).unwrap().unwrap(), script.clone())(sent));
        fake.drop_keys(Some("deleted"));

        let transport = Before::new(fake);
        let mut first = Device::new(support::fake::BASE, &transport, used.store.clone()).unwrap();
        first.sign(blindapi::Token::new(support::fake::TOKEN));
        used.bench.expect(page);
        let ended = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = ended.clone();
        transport.request(before, move || {
            let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
            *out.borrow_mut() = Some(other.step(&session, &mut task, text(page, "snapshot"), &mut looked(page)).map(|_| ()));
        });
        let done = finished(first.core().mend("no_bundle", NOW)).and_then(|mend| match mend {
            Mend::SendKeys => first.set_up_by_itself(|_| {}),
            _ => Ok(()),
        });
        let session = first.session(|_| {});
        if transport.never_got_there() {
            break;
        }
        tried += 1;
        assert!(done.is_ok() && session.is_ok(), "before request {before}: {done:?} {session:?}");
        // (Before the first program was told, the other one is refused like it, and mends it
        // like it.)
        let ended = ended.borrow().clone().unwrap();
        assert!(ended.is_ok() || before == 0, "before request {before}: {ended:?}");
        let names = used.store.names();
        assert_eq!(names.iter().filter(|name| name.contains("secret-")).count(), 1, "{names:?}");
        assert!(!names.iter().any(|name| name.contains("root")), "{names:?}");
        let note: serde_json::Value = serde_json::from_slice(&used.store.get(&support::kept("upload.json")).unwrap().unwrap()).unwrap();
        assert_eq!(note["bundle"].as_str().map(str::to_string), fake.current_id(), "the keys the service has are of the key in use");
        assert_eq!((used.count().keys_before, used.count().retired), (1, None), "before request {before}: one new key");
        used.page(&mut first, &session.unwrap());
    }
    assert!(tried >= 8, "{tried} requests");
}

/// Keys that never got there whole are sent on as they were begun: the same secret key, the
/// parts that are missing.
#[test]
fn keys_that_never_got_there_are_sent_on_and_the_key_stays() {
    let used = Used { bench: Bench::new(), store: Shared::default() };
    let fake = &used.bench.fake;
    fake.state.borrow_mut().knobs.lose_part = Some(3);
    assert!(used.program().set_up(|_| {}).is_err());
    let key = used.key();
    let (_, said) = used.session(&mut used.program(), NOW).unwrap();
    assert!(!said.iter().any(|progress| matches!(progress, Progress::KeyRetired(_) | Progress::SecretMade)), "{said:?}");
    assert!(used.key() == key && used.count().retired.is_none());
}

/// A session that ends because the keys kept their time says so as a refusal for it does, so
/// that the same call sends new ones. One that ends because the account deleted them while it
/// was waited for is over: the next request sends new ones.
#[test]
fn a_session_that_ends_because_the_keys_expired_is_mended_like_one_that_is_refused() {
    let used = Used::new();
    let fake = &used.bench.fake;
    fake.state.borrow_mut().knobs.ends_for = Some("keys_expired");
    let mut device = used.program();
    let ended = device.session(|_| {});
    assert!(matches!(&ended, Err(Error::Refused(refusal)) if refusal.is("bundle_expired") && refusal.detail.contains("The next request makes and sends new ones")), "{ended:?}");
    fake.drop_keys(None);
    fake.state.borrow_mut().knobs.ends_for = None;
    assert_eq!(mend(&mut device, "bundle_expired", NOW), Ok(Mend::SendKeys));
    device.set_up_by_itself(|_| {}).unwrap();
    let session = device.session(|_| {}).unwrap();
    device.end(&session).unwrap();

    // (A session of its own, that ends while it starts: one that is over when it is asked for is no
    // answer to that.)
    fake.state.borrow_mut().knobs.ends_for = Some("keys_removed");
    let ended = used.program().session(|_| {});
    assert!(matches!(&ended, Err(Error::Server(why)) if why.contains("were deleted") && why.contains("The next request makes and sends new ones")), "{ended:?}");
}

/// Any other refusal is the caller's to hear.
#[test]
fn other_refusals_are_not_mended() {
    let used = Used::new();
    let mark = used.bench.fake.log().len();
    for code in ["session_open", "account_cap", "", "no_release"] {
        assert_eq!(mend(&mut used.program(), code, NOW), Ok(Mend::Not), "{code}");
    }
    assert_eq!(used.bench.fake.since(mark), [] as [&str; 0]);
    // (Keys for an earlier release: they are sent, within the same limit.)
    assert_eq!(mend(&mut used.program(), "bundle_outdated", NOW), Ok(Mend::SendKeys));
}

/// What was taught to Cascade stays with the device: after its keys were gone it sorts a text
/// without being taught again.
#[test]
fn labels_stay_when_the_keys_are_made_anew() {
    let bench = encoder::Bench::new("p64");
    let store = Shared::default();
    let mut device = shared::program(&bench.fake, &store, None);
    device.set_up(|_| {}).unwrap();
    bench.give_answerer(&store);
    let session = device.session(|_| {}).unwrap();
    assert!(device.teach(&session, "support", &bench.labels(), |_| {}).unwrap().kept);
    device.end(&session).unwrap();
    let old = store.get(&bench.key()).unwrap();
    bench.fake.drop_keys(Some("expired"));
    let mut device = shared::program(&bench.fake, &store, None);
    assert_eq!(mend(&mut device, "no_bundle", NOW), Ok(Mend::SendKeys));
    device.set_up_by_itself(|_| {}).unwrap();
    assert!(store.get(&bench.key()).unwrap() != old);
    bench.give_answerer(&store);
    let session = device.session(|_| {}).unwrap();
    let (text, order, _, _) = &bench.to_sort()[0];
    assert_eq!(&device.classify(&session, "support", text, 1).unwrap().unwrap().label, &order[0]);
    let count = Tally::read(store.get(&count_name_in(&store, Class::Spans, &bench.params)).unwrap().as_deref());
    assert_eq!((count.pages, count.keys_before), (1, 1), "one text went, and no teaching");
}

/// Whoever signs this device in to another account goes on there: its first request finds no keys,
/// and the device makes and sends new ones, of a new secret key. The key of the account it left is
/// used for nothing more.
#[test]
fn a_device_that_changes_its_account_sends_keys_to_the_new_one() {
    let used = Used::new();
    let fake = &used.bench.fake;
    let mut device = used.program();
    let session = device.session(|_| {}).unwrap();
    used.page(&mut device, &session);
    device.end(&session).unwrap();
    let (first, first_count) = (used.key(), count_name(&used.store, &used.bench.params));

    fake.change_account(Account::default());
    let mut device = used.program();
    let mark = fake.log().len();
    let (session, said) = used.session(&mut device, NOW).unwrap();
    assert!(used.sent(mark).0 == 1 && used.key() != first, "{said:?}");
    // (The words are true here as well: the service never had any for this one.)
    assert!(said.iter().any(|progress| matches!(progress, Progress::KeyRetired(why) if why.starts_with("The service holds no keys of this device for this account."))), "{said:?}");
    assert_eq!(said.last(), Some(&Progress::Ready));
    used.page(&mut device, &session);
    let left = Tally::read(used.store.get(&first_count).unwrap().as_deref());
    assert_eq!((left.pages, left.retired), (1, Some(Retired::KeysGone)));
    assert_eq!((used.count().pages, used.count().retired), (1, None));
}

/// Back in an account that holds keys of this device's from before, or another device's: the device
/// sees before the session that they are not its own, and sends its keys first. No page is sealed for
/// keys that would not open it, and so no reply is lost. (Each reply was dropped, three of them, before
/// the device made new keys.)
#[test]
fn a_device_back_in_an_account_with_other_keys_sends_its_own_before_a_page() {
    for how in ["back in the first account", "another device's keys"] {
        let used = Used::new();
        let fake = &used.bench.fake;
        match how {
            "back in the first account" => {
                let first = fake.change_account(Account::default());
                used.session(&mut used.program(), NOW).unwrap();
                fake.change_account(first);
            }
            _ => fake.replace_bundle(),
        }
        let mut device = used.program();
        let mark = fake.log().len();
        let (session, said) = used.session(&mut device, NOW + 60).unwrap();
        assert_eq!(used.sent(mark).0, 1, "{how}: keys first, once: {said:?}");
        assert!(said.iter().any(|progress| matches!(progress, Progress::KeyRetired(_))), "{how}: {said:?}");
        used.page(&mut device, &session);
        assert_eq!((used.count().pages, used.count().failed, used.count().retired), (1, 0, None), "{how}");
        // And the next session sends nothing, and asks after no bundle: its answer names this device's.
        let mark = fake.log().len();
        assert!(used.session(&mut used.program(), NOW + 120).unwrap().1.is_empty());
        assert_eq!(used.sent(mark), (0, 0), "{how}");
        assert!(!fake.since(mark).iter().any(|call| call.contains("/bundles/")), "{how}: {:?}", fake.since(mark));
        // The session was asked for with this device's bundle named.
        assert!(fake.state.borrow().knobs.named.as_deref() == fake.current_id().as_deref(), "{how}");
    }
}

/// Whatever session a page goes to, it is looked at before anything is counted or sealed: one the caller
/// holds from elsewhere (another folder's, found as the account's open one), one whose later answers name
/// other keys than its first, and one that names no keys at all, held from a service that said nothing of
/// them. None of them gets a page, and no count moves.
#[test]
fn a_page_goes_to_no_session_with_other_keys_however_the_caller_came_by_it() {
    for how in ["the account's open session, with another device's keys", "keys that change while it starts", "a session that names no keys"] {
        let used = Used::new();
        let fake = &used.bench.fake;
        let mut device = used.program();
        let session = match how {
            "the account's open session, with another device's keys" => {
                let session = device.session(|_| {}).unwrap();
                fake.replace_bundle();
                // (Asked for as it is now, by a program that names no keys of its own and so is given the
                // account's: the service names the other keys.)
                let stranger = shared::program(fake, &Shared::default(), None);
                let mut held = stranger.api().current_session().send(stranger.transport()).unwrap();
                held.id = session.id.clone();
                held
            }
            "keys that change while it starts" => {
                // (No such session is handed to a caller: the wait takes no answer that names other keys.
                // So the caller holds its own, as the service says it is now.)
                let mut session = device.session(|_| {}).unwrap();
                session.bundle = Some("another device's".into());
                session
            }
            _ => {
                // (Nor one that names none. Here the account holds this device's keys all the while:
                // that says nothing of whose session it is.)
                let mut session = device.session(|_| {}).unwrap();
                session.bundle = None;
                session
            }
        };
        let (count, mark) = (used.count(), fake.log().len());
        let all = pages();
        let page = form(&all, "signin-5")[0];
        let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
        let refused = device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page));
        assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{how}: {refused:?}");
        assert!(!fake.since(mark).iter().any(|call| call.contains("pages")), "{how}: no page is registered");
        assert_eq!(used.count(), count, "{how}: no count moves");
    }
}

/// A session refused because it is with other keys is ended where the request made it, and nobody else
/// knows of it; one that was open already may be another program's, and is left.
#[test]
fn a_session_refused_for_its_keys_is_ended_only_where_it_was_made_for_it() {
    for open_already in [false, true] {
        let used = Used::new();
        let fake = &used.bench.fake;
        if open_already {
            used.program().open_session().unwrap();
        }
        fake.replace_bundle();
        let mark = fake.log().len();
        let refused = used.program().open_session();
        assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is(blindapi::gone::NOT_OURS)), "{refused:?}");
        let ended = fake.since(mark).iter().any(|call| call.contains("end"));
        assert_eq!(ended, !open_already, "open already: {open_already}: {:?}", fake.since(mark));
    }
}

/// A task that is over asks the service nothing. (Each further ask of a task whose reply was dropped
/// asked which keys the account holds, where its session didn't say.)
#[test]
fn a_task_that_is_over_asks_the_service_nothing() {
    let used = Used::new();
    let fake = &used.bench.fake;
    let mut device = used.program();
    let session = device.session(|_| {}).unwrap();
    let all = pages();
    let page = form(&all, "signin-5")[0];
    used.bench.expect(page);
    *fake.answerer.borrow_mut() = answerer(&used.bench.params, &used.key(), used.bench.script.clone());
    used.bench.script.borrow_mut().garble = Some(2);
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page)).unwrap();
    assert!(task.stopped().is_some());
    let mark = fake.log().len();
    for _ in 0..3 {
        assert!(matches!(device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page)), Ok(blindapi::Step::Stop(_))));
    }
    assert_eq!(fake.since(mark), Vec::<String>::new());
}

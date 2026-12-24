//! What a person is told while a session waits, and when it is over without having been ready:
//! whose side it is on and what to do. The service's own codes and words are no part of it.

mod support;

use blindapi::store::Memory;
use blindapi::{Error, Session};
use serde_json::{json, Value};
use support::bench::Bench;

const SHORT: &str = "We're short of machines right now. This is a capacity problem on our side. We'll keep trying, and your request starts as soon as a machine is free.";
const STAYED_SHORT: &str = "No machine came free in time. This is a capacity problem on our side. Please try again later; nothing needs to be uploaded again.";
const OUR_SIDE: &str = "Something went wrong on our side. Please try again.";

/// A session as the service has it with `news` in place of what it says of it.
fn asked(news: Value) -> (Vec<String>, Result<Session, Error>) {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let device = bench.device(&mut memory);
    // The news is what the first answer says; the stand-in server then goes on by itself.
    let left = std::cell::Cell::new(1);
    *bench.fake.state.borrow_mut().rewrite.borrow_mut() = Some(Box::new(move |body| {
        if body.get("estimate").is_some() && body.get("revision").is_some() && left.replace(0) == 1 {
            body.as_object_mut().unwrap().extend(news.as_object().unwrap().clone());
        }
    }));
    let mut heard = Vec::new();
    let session = device.session(|session| heard.push(session.describe()));
    (heard, session)
}

const OWN: &str = "a_code_of_its_own";
const WORDS: &str = "the service's own words";

fn waiting(kind: &str) -> String {
    let (heard, session) = asked(json!({"state": "queued", "reason": OWN, "reason_kind": kind, "detail": WORDS}));
    assert!(session.unwrap().is_ready());
    heard[0].clone()
}

fn over(state: &str, kind: &str) -> (String, Error) {
    let (heard, session) = asked(json!({"state": state, "reason": OWN, "reason_kind": kind, "detail": WORDS}));
    assert_eq!(heard.len(), 1, "{heard:?}");
    let error = session.unwrap_err();
    assert!(!error.to_string().contains(OWN) && !error.to_string().contains(WORDS), "{error}");
    (heard[0].clone(), error)
}

#[test]
fn a_wait_says_whose_side_it_is_on() {
    assert_eq!(waiting("capacity"), SHORT);
    // Whatever else it waits for: nothing is made up, and nothing of the service's is shown.
    for kind in ["", "service", "something_newer"] {
        assert_eq!(waiting(kind), "getting your session ready", "{kind:?}");
    }
}

#[test]
fn a_session_that_is_over_says_why_and_what_to_do() {
    let (said, error) = over("failed", "capacity");
    assert_eq!(said, STAYED_SHORT);
    // An error of its own, so that a program can tell it from one worth asking again at once.
    assert_eq!(error, Error::Capacity(STAYED_SHORT.into()));
    for kind in ["", "service", "something_newer"] {
        let (said, error) = over("failed", kind);
        assert_eq!((said.as_str(), error), (OUR_SIDE, Error::Server(OUR_SIDE.into())), "{kind:?}");
    }
    for (kind, about) in [
        ("ended_by_account", "was ended from this account"),
        ("idle", "a few minutes without a request"),
        ("keys_removed", "keys were deleted. The next request makes and sends new ones."),
        ("keys_replaced", "replaced the ones it used"),
        ("keys_expired", "The next request makes and sends new ones."),
        ("access_removed", "no longer has access"),
        ("account_limit", "reached its limit"),
    ] {
        let (said, error) = over("ended", kind);
        assert!(said.starts_with("The session ") && said.contains(about), "{said}");
        // (One whose keys kept their time is an error the caller mends, `keys_gone.rs`.)
        match kind {
            "keys_expired" => assert!(matches!(&error, Error::Refused(refusal) if refusal.is("bundle_expired") && refusal.detail == said), "{error:?}"),
            _ => assert_eq!(error, Error::Server(said)),
        }
    }
}

/// A session that failed on the service's side may be asked for again, and works: whatever the
/// service calls what happened to it.
#[test]
fn a_session_after_one_that_failed_is_as_good_as_any() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    *bench.fake.state.borrow_mut().rewrite.borrow_mut() = Some(Box::new(|body| {
        if body.get("estimate").is_some() && body.get("revision").is_some() {
            body.as_object_mut().unwrap().extend(json!({"state": "failed", "reason": OWN, "reason_kind": "service", "ended_at": "2026-01-01T00:00:00Z"}).as_object().unwrap().clone());
        }
    }));
    assert_eq!(device.session(|_| {}).unwrap_err(), Error::Server(OUR_SIDE.into()));
    *bench.fake.state.borrow_mut().rewrite.borrow_mut() = None;
    let mark = bench.fake.log().len();
    let session = device.session(|_| {}).unwrap();
    assert!(session.is_ready());
    assert!(!bench.fake.since(mark).iter().any(|call| call.contains("bundles")), "nothing is uploaded again");
    let all = support::pages();
    let page = support::form(&all, "signin-5")[0];
    bench.expect(page);
    let mut task = blindapi::Task::new(support::text(page, "task"), support::vault(page)).whole_page();
    assert!(device.step(&session, &mut task, support::text(page, "snapshot"), &mut support::looked(page)).is_ok());
}

/// A request that failed on the service, or whose session ended under it: that it did, and that
/// it may be sent again.
#[test]
fn a_request_that_failed_on_the_service_says_so_and_may_be_sent_again() {
    let error = failed(OWN, WORDS);
    assert_eq!(error, Error::Server("This request got no answer. Something went wrong on our side. Send it again.".into()));
}

fn failed(code: &'static str, detail: &'static str) -> Error {
    use blindapi::Task;
    use support::{form, looked, pages, text, vault};
    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    *bench.fake.state.borrow_mut().rewrite.borrow_mut() = Some(Box::new(move |body| {
        if body.get("reply_ciphertexts").is_some() && body.get("upload").is_none() {
            body.as_object_mut().unwrap().extend(json!({"state": "failed", "failure": code, "failure_detail": detail}).as_object().unwrap().clone());
        }
    }));
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    let answer = device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page));
    answer.unwrap_err()
}

/// A service that never says that a session is ready or over: a state the library does not know,
/// the same news again and again, or something new each time. The wait ends by itself, the
/// session is ended, and nothing more is asked.
#[test]
fn a_wait_has_an_end_whatever_the_service_answers() {
    for (what, news, asked_at_most) in [
        ("a state nobody knows, the same each time", json!({"state": "a_step_of_its_own", "revision": 7}), 300),
        ("starting, the same each time", json!({"state": "starting", "revision": 7}), 300),
        ("a state nobody knows, new each time", json!({"state": "a_step_of_its_own"}), 5000),
    ] {
        let bench = Bench::new();
        let mut memory = Memory::new();
        let device = bench.device(&mut memory);
        let revision = std::cell::Cell::new(0);
        *bench.fake.state.borrow_mut().rewrite.borrow_mut() = Some(Box::new(move |body| {
            if body.get("estimate").is_some() && body.get("revision").is_some() {
                revision.set(revision.get() + 1);
                body["revision"] = revision.get().into();
                body.as_object_mut().unwrap().extend(news.as_object().unwrap().clone());
            }
        }));
        let mark = bench.fake.log().len();
        let ended = device.session(|_| {});
        assert!(matches!(&ended, Err(Error::Server(why)) if why.starts_with("The session took too long to get ready")), "{what}: {ended:?}");
        let calls = bench.fake.since(mark);
        let asked = calls.iter().filter(|call| call.starts_with("GET /api/blindapi/sessions/")).count();
        assert_eq!(asked, asked_at_most, "{what}");
        assert!(calls.last().unwrap().ends_with("/end/"), "{what}: {:?}", calls.last());
    }
}

/// An estimate nobody could mean is not shown, and a plan the library does not know is not
/// called another.
#[test]
fn what_makes_no_sense_is_not_shown() {
    for seconds in [json!(-5), json!(1e300), json!({"seconds": -0.5}), json!({"seconds": 1e9})] {
        let (heard, _) = asked(json!({"state": "starting", "estimate": seconds}));
        assert!(!heard[0].contains("to go"), "{heard:?}");
    }
    let (heard, _) = asked(json!({"state": "starting", "estimate": 30, "plan": "one_of_later"}));
    assert!(heard[0].starts_with("Starting a machine for this session.") && heard[0].contains("about 30 s to go") && !heard[0].contains("plan"), "{heard:?}");
}

/// The time left is never said to go up: where the service's estimate does, the line says so in
/// words.
#[test]
fn the_time_left_is_never_said_to_go_up() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let device = bench.device(&mut memory);
    let estimates = [90, 51, 147, 142, 40, 42, 10];
    let at = std::cell::Cell::new(0);
    *bench.fake.state.borrow_mut().rewrite.borrow_mut() = Some(Box::new(move |body| {
        if body.get("estimate").is_some() && body.get("revision").is_some() {
            let now = at.replace(at.get() + 1);
            body["revision"] = (now + 1).into();
            let state = if now < estimates.len() { "starting" } else { "ready" };
            body.as_object_mut().unwrap().extend(json!({"state": state, "reason": "", "reason_kind": "", "estimate": estimates.get(now)}).as_object().unwrap().clone());
        }
    }));
    let mut heard = Vec::new();
    device.session(|session| heard.push(session.describe().lines().last().unwrap().to_string())).unwrap();
    let ends: Vec<&str> = heard.iter().map(|line| line.rsplit(", ").next().unwrap()).collect();
    assert_eq!(ends, ["about 90 s to go", "about 51 s to go", "slower than usual", "slower than usual", "about 40 s to go", "slower than usual", "about 10 s to go", "ready"]);
}

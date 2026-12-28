//! Signing a device in from a browser (`sdk/src/signin.rs`), against the service in memory:
//! the device shows an address and a code, asks at the service's pace whether the person
//! has confirmed, and is signed in with the token it is handed. No password is asked for
//! or sent by anything here. Then a server that misbehaves: it cannot send the person to
//! another host, hurry the device, or keep it asking for ever.

mod support;

use std::cell::RefCell;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use blindapi::signin::{LONGEST, POLL_AT_LEAST, POLL_AT_MOST};
use blindapi::store::{self, Memory};
use blindapi::{Device, Error};
use support::bench::Bench;
use support::fake::{self, Fake, SignInKnobs, DEVICE_SECRET, DEVICE_TOKEN, USER_CODE};

/// A future over the service in memory, which answers at once, run to its end.
fn finished<F: Future>(future: F) -> F::Output {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => unreachable!("the backend in memory answers at once"),
    }
}

/// A sign-in against a server that plays it as `knobs` say: how it ended, the pauses the
/// device took between its asks (in seconds, none of them slept here), and how many
/// times it asked.
fn sign_in(knobs: SignInKnobs) -> (Result<(), Error>, Vec<u64>, u32) {
    let bench = Bench::new();
    bench.fake.state.borrow_mut().knobs.sign_in = knobs;
    let mut memory = Memory::new();
    let mut device = Device::new(fake::BASE, &bench.fake, &mut memory).unwrap();
    let offer = match device.begin_sign_in("a test's device") {
        Ok(offer) => offer,
        Err(refused) => return (Err(refused), Vec::new(), 0),
    };
    let pauses = RefCell::new(Vec::new());
    let ended = finished(device.core().finish_sign_in(&offer, async |seconds| pauses.borrow_mut().push(seconds), |_| {}));
    assert_eq!(device.token().is_some(), ended.is_ok());
    let ended = ended.map(|_| ());
    let asked = bench.fake.state.borrow().knobs.sign_in.asked;
    (ended, pauses.into_inner(), asked)
}

fn refused(ended: Result<(), Error>) -> blindapi::wire::Refusal {
    match ended {
        Err(Error::Refused(refusal)) => refusal,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_device_is_signed_in_from_a_browser_and_no_password_goes_anywhere() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = Device::new(fake::BASE, &bench.fake, &mut memory).unwrap();
    assert!(matches!(device.usage(), Err(Error::NotSignedIn)));
    // What the device calls itself goes with the asking, cut to what the page shows.
    let offer = device.begin_sign_in(&"a laptop with a very long name ".repeat(4)).unwrap();
    // What a person is shown: the service's own page, and a code to enter and compare.
    assert_eq!((offer.address.as_str(), offer.code.as_str()), (format!("{}/device", fake::BASE).as_str(), USER_CODE));
    assert_eq!(offer.address_with_code.as_deref(), Some(format!("{}/device?code={USER_CODE}", fake::BASE).as_str()));
    // What the device holds for itself is in nothing it shows.
    assert!(!format!("{offer:?}").contains(DEVICE_SECRET));
    assert!(device.token().is_none());
    let (pauses, told) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let ended = finished(device.core().finish_sign_in(&offer, async |seconds| pauses.borrow_mut().push(seconds), |left| told.borrow_mut().push(left)));
    let signed_in = ended.unwrap();
    assert_eq!((signed_in.account.as_str(), signed_in.expires_at.as_str()), ("maya@example.test", "2027-01-22T00:00:00Z"));
    // Asked at the service's pace, twice: the person confirmed in between. The caller heard
    // each time how long the code still works.
    assert_eq!((pauses.into_inner(), told.into_inner()), (vec![5, 5], vec![600, 595]));
    // Signed in: the token signs the account's calls from here on.
    assert_eq!(device.token().map(|token| token.reveal().to_string()).as_deref(), Some(DEVICE_TOKEN));
    assert!(device.usage().is_ok());
    // The requests: a sign-in begun, asked after twice, and no account call of the
    // platform's with a password in it.
    let log = bench.fake.log();
    assert_eq!(log[1..4], ["POST /api/blindapi/device/start/", "POST /api/blindapi/device/token/", "POST /api/blindapi/device/token/"]);
    // Signed out: by the service's own call, after which the token signs nothing and the
    // device says to sign in again. It begins no sign-in by itself.
    device.sign_out().unwrap();
    let after = device.usage().unwrap_err();
    assert_eq!(after, Error::NotSignedIn);
    assert!(after.to_string().contains("sign in again"), "{after}");
    let log = bench.fake.log();
    assert_eq!(log[log.len() - 2..], ["POST /api/blindapi/device/sign-out/", "GET /api/blindapi/usage/"]);
    assert!(!log.iter().any(|call| call.contains("_allauth")), "{log:?}");
    // Nothing was kept by the sign-in itself: where the token goes is the caller's to say.
    drop(device);
    assert!(memory.names().is_empty());
}

#[test]
fn a_server_cannot_send_the_person_elsewhere_hurry_the_device_or_keep_it_asking() {
    // Another host for the page where a password is typed: refused before anything is
    // shown or asked.
    for elsewhere in ["https://sign-in.evil.example/device", "http://127.0.0.1:2/device", "http://127.0.0.1:1.evil.example/device"] {
        let (ended, pauses, asked) = sign_in(SignInKnobs { address: Some(elsewhere.into()), ..Default::default() });
        assert!(matches!(&ended, Err(Error::Release(why)) if why.contains("another address than its own")), "{ended:?}");
        assert_eq!((pauses.len(), asked), (0, 0));
    }
    // Nobody confirms: the device stops when the code has run out, by its own count of
    // the seconds it paused, and says so.
    let (ended, pauses, asked) = sign_in(SignInKnobs { never: true, ..Default::default() });
    let expired = refused(ended);
    assert!(expired.is("sign_in_expired") && expired.detail.contains("begin the sign-in again"), "{expired:?}");
    assert_eq!((pauses.iter().sum::<u64>(), asked), (600, 120));
    // A code said to last a day, asked for every instant: the device asks no oftener than
    // its own least pause and no longer than its own longest wait.
    let (ended, pauses, asked) = sign_in(SignInKnobs { never: true, interval: Some(0), expires_in: Some(86_400), ..Default::default() });
    assert!(refused(ended).is("sign_in_expired"));
    assert!(pauses.iter().all(|seconds| *seconds == POLL_AT_LEAST));
    assert_eq!((pauses.iter().sum::<u64>(), asked as u64), (LONGEST, LONGEST / POLL_AT_LEAST));
    // Told to slow down at every ask: it does, up to its own longest pause, and still ends.
    let (ended, pauses, _) = sign_in(SignInKnobs { slow_down: true, ..Default::default() });
    assert!(refused(ended).is("sign_in_expired"));
    assert_eq!(pauses[..6], [5, 10, 15, 20, 25, 30]);
    assert!(pauses.iter().all(|seconds| *seconds <= POLL_AT_MOST) && pauses.iter().sum::<u64>() <= 600);
    // The person says no on the page.
    let (ended, pauses, asked) = sign_in(SignInKnobs { deny: true, ..Default::default() });
    let said_no = refused(ended);
    assert!(said_no.is("sign_in_refused") && said_no.detail.contains("was not signed in"), "{said_no:?}");
    assert_eq!((pauses.len(), asked), (1, 1));
    // Confirmed, and no token in the answer: not signed in, and said to be the service's.
    let (ended, _, _) = sign_in(SignInKnobs { no_token: true, ..Default::default() });
    assert!(matches!(ended, Err(Error::Backend(_))), "{ended:?}");
    let _: &Fake = &Bench::new().fake;
}

/// The service in memory, but for ending a sign-in, which this answers: with what each token was ended, and
/// what the store kept at that moment.
struct Ends<'a> {
    fake: &'a Fake,
    store: support::shared::Shared,
    answer: Result<u16, &'static str>,
    ended: RefCell<Vec<(String, String)>>,
}

impl blindapi::transport::Transport for &Ends<'_> {
    fn send(&self, request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
        if !request.url.ends_with("/device/sign-out/") {
            return blindapi::transport::Transport::send(&self.fake, request);
        }
        let signed = request.headers.iter().find(|(name, _)| name == "Authorization").unwrap().1.clone();
        let kept = blindapi::Store::get(&self.store, store::ACCOUNT).unwrap().unwrap();
        self.ended.borrow_mut().push((signed, String::from_utf8(kept).unwrap()));
        let status = self.answer.map_err(str::to_string)?;
        Ok(blindapi::transport::Response { status, headers: Vec::new(), body: br#"{"code": "", "detail": "Something."}"#.to_vec() })
    }
}

/// A device that signs in again on the same folder ends the sign-in the folder had, once the new one is kept
/// there: the service holds its keys to that one for as long as it is good. The new one counts whatever
/// comes of it, and where the earlier one could not be ended the person is told what to do. Nothing else is
/// ever ended: no sign-in for another service, no API key, and not the new one.
#[test]
fn signing_in_again_ends_the_folders_earlier_sign_in_and_no_other() {
    let earlier = "blindapi_an-earlier-made-up-token-of-this-folder-0123456";
    let base = fake::BASE;
    let account = |backend: &str, token: &str| serde_json::json!({"backend": backend, "token": token}).to_string();
    let cases = [
        ("ended", Some(account(base, earlier)), Ok(204), true, false),
        ("over already", Some(account(&format!("{base}/"), earlier)), Ok(401), true, false),
        ("the service fails", Some(account(base, earlier)), Ok(500), true, true),
        ("no service there", Some(account(base, earlier)), Err("the connection was lost"), true, true),
        ("another service's", Some(account("https://another.example", earlier)), Ok(204), false, false),
        ("an API key", Some(account(base, fake::API_KEY)), Ok(204), false, false),
        ("the same one", Some(account(base, DEVICE_TOKEN)), Ok(204), false, false),
        ("unreadable", Some("{".into()), Ok(204), false, false),
        ("none", None, Ok(204), false, false),
    ];
    for (how, kept, answer, asked, said) in cases {
        let bench = Bench::new();
        let store = support::shared::Shared::default();
        if let Some(kept) = kept {
            blindapi::Store::put(&mut store.clone(), store::ACCOUNT, kept.as_bytes()).unwrap();
        }
        let ends = Ends { fake: &bench.fake, store: store.clone(), answer, ended: RefCell::default() };
        let mut device = Device::new(base, &ends, store.clone()).unwrap();
        let offer = device.begin_sign_in("a test's device").unwrap();
        finished(device.core().finish_sign_in(&offer, async |_| {}, |_| {})).unwrap();
        assert!(ends.ended.borrow().is_empty(), "{how}: not before the new one is kept");
        let note = device.keep_sign_in().unwrap();
        let new = account(base, DEVICE_TOKEN);
        let ended = match asked {
            true => vec![(format!("Bearer {earlier}"), new.clone())],
            false => Vec::new(),
        };
        assert_eq!(*ends.ended.borrow(), ended, "{how}: ended, with the new one kept by then");
        assert_eq!(blindapi::Store::get(&store, store::ACCOUNT).unwrap(), Some(new.into_bytes()), "{how}");
        assert_eq!(device.token().unwrap().reveal(), DEVICE_TOKEN, "{how}: the new one signs");
        assert_eq!(note.is_some(), said, "{how}: {note:?}");
        if let Some(note) = note {
            assert!(note.contains("under Devices") && !note.contains(earlier), "{how}: {note}");
        }
    }
}

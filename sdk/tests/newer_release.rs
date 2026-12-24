//! A newer release of a device's model on the same parameters (`sdk/src/newer.rs`): the
//! device takes its client file when a session names it, before anything is sealed, and goes
//! on under the keys it has. A server that names releases for another purpose gets no page.
//! Through real ciphertexts against the service in memory. The newer file here has two of the
//! older one's labels changed for each other, so what a page's reply says tells which file
//! read it.

mod support;


use std::sync::Mutex;
use std::thread::ThreadId;

use blindapi::store;
use blindapi::transport::{Request, Response, Transport};
use blindapi::{Device, Error, Renewed, Retired, Session, Store, Tally, Task, PAGE_BUDGET};
use serde_json::Value;
use support::bench::{answerer, model_bytes, Bench};
use support::fake::{self, sha256, Fake};
use support::model_support::amended;
use support::shared::{program, Between, Shared};
use support::{count_name, form, looked, pages, secret_name, text, vault};

/// The labels the page below gives, read by the older file and by the newer.
const OLDER: [&str; 4] = ["login.email", "login.password", "click", "act"];
const NEWER: [&str; 4] = ["login.password", "login.email", "click", "act"];

fn newer_file() -> Vec<u8> {
    amended(&model_bytes(), &[], |header| {
        for label in header["labels"].as_array_mut().unwrap() {
            *label = match label.as_str().unwrap() {
                "login.email" => "login.password".into(),
                "login.password" => "login.email".into(),
                _ => continue,
            };
        }
    })
}

struct Service {
    bench: Bench,
    store: Shared,
}

impl Service {
    /// A device set up on `scribe-1`.
    fn new() -> Service {
        let service = Service { bench: Bench::new(), store: Shared::default() };
        service.program().set_up(|_| {}).unwrap();
        // The answerer answers under whatever key the store has when a page comes.
        let (params, store, script) = (service.bench.params.clone(), service.store.clone(), service.bench.script.clone());
        *service.fake().answerer.borrow_mut() = Box::new(move |sent: &[u8]| {
            let secret = store.get(&secret_name(&params)).unwrap().unwrap();
            answerer(&params, &secret, script.clone())(sent)
        });
        service
    }

    fn fake(&self) -> &Fake {
        &self.bench.fake
    }

    fn program(&self) -> Device<&Fake, Shared> {
        program(&self.bench.fake, &self.store, None)
    }

    /// The release in service from now on, on the parameters of the one before.
    fn publish(&self, name: &str, file: &[u8]) {
        let mut state = self.fake().state.borrow_mut();
        state.release = name.into();
        state.model = file.to_vec();
    }

    fn noted(&self) -> Value {
        serde_json::from_slice(&self.store.get(store::RELEASE).unwrap().unwrap()).unwrap()
    }

    fn file(&self) -> Vec<u8> {
        self.store.get(store::CLIENT_MODEL).unwrap().unwrap()
    }

    fn count(&self) -> Tally {
        Tally::read(self.store.get(&count_name(&self.store, &self.bench.params)).unwrap().as_deref())
    }

    /// The release noted is this one, and the file in use is the one its note names.
    fn reads_by(&self, name: &str, file: &[u8]) {
        assert_eq!(self.noted()["name"], name);
        assert_eq!(self.noted()["client_model_sha256"], sha256(file).as_str());
        assert!(self.file() == file, "the file in use is that of {name}");
    }

    /// And no other is beside it.
    fn is_on(&self, name: &str, file: &[u8]) {
        self.reads_by(name, file);
        assert!(!self.store.names().iter().any(|name| name.starts_with("next-")), "{:?}", self.store.names());
    }
}

/// One page of a form: the labels its reply gives.
fn labels<T: Transport, S: Store>(bench: &Bench, device: &mut Device<T, S>, session: &Session) -> Result<Vec<String>, Error> {
    let all = pages();
    let page = form(&all, "signin-5")[0];
    bench.expect(page);
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    device.step(session, &mut task, text(page, "snapshot"), &mut looked(page))?;
    Ok(task.said().expect("the reply opens").labels.clone())
}

/// What was asked of the service before the page: its calls up to the page's own.
fn before_the_page(calls: &[String]) -> &[String] {
    &calls[..calls.iter().position(|call| call.ends_with("/pages/")).expect("a page was sent")]
}

static LINES: Mutex<Vec<(ThreadId, log::Level, String)>> = Mutex::new(Vec::new());
struct Lines;
impl log::Log for Lines {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        LINES.lock().unwrap().push((std::thread::current().id(), record.level(), format!("{} {}", record.target(), record.args())));
    }
    fn flush(&self) {}
}

/// The lines of the set-up's target at INFO or above that this thread wrote since it last asked.
fn setup_lines() -> Vec<String> {
    let me = std::thread::current().id();
    let mut lines = LINES.lock().unwrap();
    let mine = lines.iter().filter(|line| line.0 == me && line.1 <= log::Level::Info && line.2.starts_with("blindapi::setup")).map(|line| line.2.clone()).collect();
    lines.retain(|line| line.0 != me);
    mine
}

#[test]
fn a_device_goes_on_with_the_release_its_session_is_with() {
    let _ = log::set_logger(&Lines);
    log::set_max_level(log::LevelFilter::Info);
    let service = Service::new();
    let (bench, fake) = (&service.bench, service.fake());
    let (older, newer) = (model_bytes(), newer_file());
    let (mut device, mut beside) = (service.program(), service.program());
    let session = device.session(|_| {}).unwrap();
    assert_eq!(session.release.as_deref(), Some("scribe-1"));
    assert_eq!(labels(bench, &mut device, &session).unwrap(), OLDER);
    beside.load().unwrap();
    let key = service.store.get(&secret_name(&bench.params)).unwrap();

    // A session that is open goes on with the release it began with, and so does the device.
    service.publish("scribe-2", &newer);
    setup_lines();
    let mark = fake.log().len();
    assert_eq!(labels(bench, &mut device, &session).unwrap(), OLDER);
    assert!(before_the_page(&fake.since(mark)).is_empty());
    service.is_on("scribe-1", &older);

    // The next is with the new one: its file is fetched before the page is read, nothing else
    // is, and no key is made or sent.
    device.end(&session).unwrap();
    let session = device.session(|_| {}).unwrap();
    assert_eq!(session.release.as_deref(), Some("scribe-2"));
    let mark = fake.log().len();
    assert_eq!(labels(bench, &mut device, &session).unwrap(), NEWER);
    let calls = fake.since(mark);
    assert_eq!(before_the_page(&calls), ["GET /api/blindapi/release/", "GET /blobs/GET/model"]);
    service.is_on("scribe-2", &newer);
    assert_eq!(device.release().unwrap(), "scribe-2");
    assert!(service.store.get(&secret_name(&bench.params)).unwrap() == key);
    assert_eq!(service.count().pages, 3, "the key's count goes on");
    let said = setup_lines();
    assert!(said.len() == 1 && said[0].contains("scribe-2 in the place of scribe-1") && said[0].contains(" MB"), "{said:?}");

    // Once: not for the next page, not for another run, and not for a program that held the
    // keys ready with the file from before.
    let mark = fake.log().len();
    assert_eq!(labels(bench, &mut device, &session).unwrap(), NEWER);
    assert_eq!(labels(bench, &mut service.program(), &session).unwrap(), NEWER);
    assert_eq!(labels(bench, &mut beside, &session).unwrap(), NEWER);
    assert!(!fake.since(mark).iter().any(|call| call.contains("release") || call.contains("model")));
    assert!(setup_lines().is_empty());

    // A release that keeps the file: nothing to fetch.
    service.publish("scribe-3", &newer);
    device.end(&session).unwrap();
    let session = device.session(|_| {}).unwrap();
    let mark = fake.log().len();
    assert_eq!(labels(bench, &mut device, &session).unwrap(), NEWER);
    assert_eq!(before_the_page(&fake.since(mark)), ["GET /api/blindapi/release/"]);
    service.is_on("scribe-3", &newer);
}

/// The files change beside a session that is open: a program that has the keys ready goes on
/// with the ones its session is with. One that has not would read with the newer, and is told.
#[test]
fn a_session_keeps_the_release_it_is_with() {
    let service = Service::new();
    let mut device = service.program();
    let session = device.session(|_| {}).unwrap();
    assert_eq!(labels(&service.bench, &mut device, &session).unwrap(), OLDER);
    service.publish("scribe-2", &newer_file());
    service.program().set_up(|_| {}).unwrap();
    service.is_on("scribe-2", &newer_file());
    assert_eq!(labels(&service.bench, &mut device, &session).unwrap(), OLDER);
    let refused = labels(&service.bench, &mut service.program(), &session);
    assert!(matches!(&refused, Err(Error::Release(why)) if why.contains("end the session and open another")), "{refused:?}");
}

/// Keys in two parts: a newer release with the same first part is taken, and the rest goes
/// up as it would have. One whose first part is another needs the set-up.
#[test]
fn a_newer_release_takes_the_first_part_of_the_keys_as_before_or_is_not_taken() {
    let whole = support::chain(4, 1, 2, "full 5 25 125\nmodel 0\n");
    let (first, other) = (support::chain(4, 1, 2, "full 5\nmodel 0\n"), support::chain(4, 1, 2, "full 25\nmodel 0\n"));
    for (offered, taken) in [(Some(&first), true), (Some(&other), false), (None, false)] {
        let bench = Bench::in_two_parts(whole.clone(), &first);
        let store = Shared::default();
        let mut device = program(&bench.fake, &store, None);
        device.set_up(|_| {}).unwrap();
        bench.give_answerer(&store.get(&secret_name(&whole)).unwrap().unwrap());
        {
            let mut state = bench.fake.state.borrow_mut();
            (state.release, state.model) = ("scribe-2".into(), newer_file());
            state.first_params = offered.map(|first| first.as_bytes().to_vec());
            // (The bundle that is there is of the first part, and is still served.)
            state.knobs.still_serves = vec![sha256(first.as_bytes())];
            state.knobs.names_release = Some("scribe-2".into());
        }
        let session = device.session(|_| {}).unwrap();
        let ended = labels(&bench, &mut device, &session);
        match taken {
            true => {
                assert_eq!(ended.unwrap(), NEWER);
                assert_eq!(device.send_rest(|_| {}), Ok(blindapi::RestOutcome::Arrived));
            }
            false => assert!(matches!(&ended, Err(Error::NotSetUp(why)) if why.contains("another way")), "{ended:?}"),
        }
    }
}

/// A request that changes the key first: the session in the place of the caller's is with the
/// new release, and that is what counts.
#[test]
fn a_key_change_and_a_new_release_in_one_request() {
    let service = Service::new();
    let mut device = service.program();
    let session = device.session(|_| {}).unwrap();
    service.publish("scribe-2", &newer_file());
    let spent = Tally { pages: PAGE_BUDGET, retired: Some(Retired::PageBudget), ..Tally::default() };
    service.store.clone().put(&count_name(&service.store, &service.bench.params), &spent.to_bytes()).unwrap();
    assert_eq!(session.release.as_deref(), Some("scribe-1"));
    for _ in 0..2 {
        assert_eq!(labels(&service.bench, &mut device, &session).unwrap(), NEWER);
    }
    service.is_on("scribe-2", &newer_file());
    assert_eq!((service.count().pages, service.count().failed, service.count().keys_before), (2, 0, 1));
}

/// The service, whose answer to the fetch of the client model has a byte changed.
struct Tampered<'a>(&'a Fake);
impl Transport for &Tampered<'_> {
    fn send(&self, request: Request) -> Result<Response, String> {
        let model = request.url.contains("GET/model");
        let mut answer = self.0.send(request)?;
        if model {
            *answer.body.last_mut().unwrap() ^= 1;
        }
        Ok(answer)
    }
}

/// A server that names a release so that a device reads with a file that does not belong to
/// what serves it, or to make it change its keys: refused before a page is read or counted,
/// with the device's files as they were, and with nothing but the question which release is
/// in service. The device works on as soon as the server says what is so.
#[test]
fn a_server_that_names_another_release_gets_no_page() {
    let (older, newer) = (model_bytes(), newer_file());
    let tacet = std::fs::read(support::texts::text_support::fixture("client-model.bin")).unwrap();
    let later = support::chain(5, 1, 2, "");
    blindapi::crypto::chain::allow_made_up_at(&later, 1);
    let unlisted = support::chain_nobody_let_in(5, 1, 3, "");
    type Lie<'a> = (&'a str, Box<dyn Fn(&mut fake::State) + 'a>, &'a str);
    let names = |name: &'static str| -> Box<dyn Fn(&mut fake::State)> { Box::new(move |state| state.knobs.names_release = Some(name.into())) };
    let serves = |name: &'static str, file: &[u8]| -> Box<dyn Fn(&mut fake::State)> {
        let file = file.to_vec();
        Box::new(move |state| (state.release, state.model) = (name.into(), file.clone()))
    };
    let on = |params: &str| -> Box<dyn Fn(&mut fake::State)> {
        let params = params.as_bytes().to_vec();
        Box::new(move |state| {
            state.knobs.still_serves = vec![sha256(&state.params)];
            (state.release, state.params, state.knobs.names_release) = ("scribe-3".into(), params.clone(), Some("scribe-3".into()));
        })
    };
    let lies: Vec<Lie> = vec![
        ("an earlier release", names("scribe-1"), "has gone on to scribe-2"),
        ("another model's", names("tacet-3"), "no release of scribe"),
        ("no number", names("scribe-latest"), "no release of scribe"),
        ("nothing", names(""), "no release of scribe"),
        ("one that is not in service", names("scribe-9"), "has gone on to scribe-2"),
        ("one that is not in service, where another is", Box::new(|state| {
            (state.release, state.model) = ("scribe-3".into(), older.clone());
            state.knobs.names_release = Some("scribe-9".into());
        }), "has gone on to scribe-3"),
        ("a file that is none", serves("scribe-3", b"no model"), "stays on scribe-2"),
        ("another kind of model's file", serves("scribe-3", &tacet), "stays on scribe-2"),
        ("another class", Box::new(|state| (state.release, state.knobs.class_stated) = ("scribe-3".into(), Some("embeddings".into()))), "class"),
        ("later parameters", on(&later), "run the set-up"),
        ("parameters nobody let in", on(&unlisted), "makes no keys for"),
    ];
    for (what, lie, says) in lies {
        let service = Service::new();
        service.publish("scribe-2", &newer);
        let mut device = service.program();
        let session = device.session(|_| {}).unwrap();
        assert_eq!(labels(&service.bench, &mut device, &session).unwrap(), NEWER);
        let (fake, before) = (service.fake(), service.count());
        device.end(&session).unwrap();
        lie(&mut fake.state.borrow_mut());
        let session = device.session(|_| {}).unwrap();
        let mark = fake.log().len();
        for _ in 0..2 {
            let refused = labels(&service.bench, &mut device, &session);
            assert!(matches!(&refused, Err(why) if why.to_string().contains(says)), "{what}: {refused:?}");
        }
        let calls = fake.since(mark);
        assert!(calls.iter().all(|call| ["GET /api/blindapi/release/", "GET /blobs/GET/model"].contains(&call.as_str())), "{what}: {calls:?}");
        assert!(calls.iter().filter(|call| call.contains("model")).count() < 2, "{what}: a file is fetched once");
        assert_eq!(service.count(), before, "{what}: no page was counted");
        service.reads_by("scribe-2", &newer);
        // The server says what is so again.
        {
            let mut state = fake.state.borrow_mut();
            state.params = service.bench.params.as_bytes().to_vec();
            (state.knobs.names_release, state.knobs.class_stated) = (None, None);
        }
        service.publish("scribe-4", &older);
        device.end(&session).unwrap();
        let session = device.session(|_| {}).unwrap();
        assert_eq!(labels(&service.bench, &mut device, &session).unwrap(), OLDER, "{what}");
        service.is_on("scribe-4", &older);
    }

    // A file that is not the one the release hashes.
    let service = Service::new();
    service.publish("scribe-2", &newer);
    let tampered = Tampered(service.fake());
    let mut device = Device::new(fake::BASE, &tampered, service.store.clone()).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    let session = device.session(|_| {}).unwrap();
    let refused = labels(&service.bench, &mut device, &session);
    assert!(matches!(&refused, Err(Error::Release(why)) if why.contains("is not the file the release names")), "{refused:?}");
    assert_eq!(service.count().pages, 0);
    service.is_on("scribe-1", &older);
}

/// Named to and fro, a device goes forward once.
#[test]
fn a_device_is_not_led_to_and_fro_between_releases() {
    let service = Service::new();
    service.publish("scribe-2", &newer_file());
    let mut device = service.program();
    let (bench, fake) = (&service.bench, service.fake());
    let mark = fake.log().len();
    for _ in 0..3 {
        fake.state.borrow_mut().knobs.names_release = None;
        let session = device.session(|_| {}).unwrap();
        assert_eq!(labels(bench, &mut device, &session).unwrap(), NEWER);
        fake.state.borrow_mut().knobs.names_release = Some("scribe-1".into());
        let session = device.session(|_| {}).unwrap();
        assert!(matches!(labels(bench, &mut device, &session), Err(Error::Release(_))));
    }
    assert_eq!(fake.since(mark).iter().filter(|call| call.contains("GET/model")).count(), 1);
}

/// A program stopped at any write of the change: the next one works, and at no moment is the
/// file of one release read by the note of another.
#[test]
fn a_change_of_release_stopped_at_any_write_is_carried_to_its_end() {
    let (older, newer) = (model_bytes(), newer_file());
    for writes in 0.. {
        let service = Service::new();
        service.publish("scribe-2", &newer);
        let mut device = service.program();
        let session = device.session(|_| {}).unwrap();
        service.store.writes_left.set(Some(writes));
        let ended = labels(&service.bench, &mut device, &session);
        service.store.writes_left.set(None);
        if ended.is_ok() {
            assert!(writes > 4, "{writes} writes");
            break;
        }
        let mut next = service.program();
        next.load().unwrap();
        let (file, noted) = (service.file(), service.noted());
        assert!(noted["client_model_sha256"] == sha256(&file).as_str() && (file == older || file == newer), "{writes}");
        assert_eq!(labels(&service.bench, &mut next, &session).unwrap(), NEWER, "{writes}");
        // (A copy of the file may be left beside the one in use, which a set-up removes.)
        next.set_up(|_| {}).unwrap();
        service.is_on("scribe-2", &newer);
    }
}

/// The service, which has answered a request whose address holds `at` when something else
/// happens beside the program that asked.
struct After<'a> {
    fake: &'a Fake,
    at: &'static str,
    meanwhile: std::cell::RefCell<Option<Box<dyn FnOnce() + 'a>>>,
}

impl Transport for &After<'_> {
    fn send(&self, request: Request) -> Result<Response, String> {
        let now = request.url.contains(self.at);
        let answer = self.fake.send(request);
        if let Some(work) = now.then(|| self.meanwhile.borrow_mut().take()).flatten() {
            work();
        }
        answer
    }
}

/// Two programs find the new release at once; and one of them finds a newer one still.
#[test]
fn two_programs_that_change_release_at_once_end_with_one() {
    for further in [false, true] {
        let service = Service::new();
        service.publish("scribe-2", &newer_file());
        let third = amended(&model_bytes(), &[], |header| header["said"] = "the third".into());
        let session = service.program().session(|_| {}).unwrap();
        let work = || {
            let mut other = service.program();
            let mut session = session.clone();
            if further {
                other.end(&session).unwrap();
                service.publish("scribe-3", &third);
                session = other.session(|_| {}).unwrap();
            }
            labels(&service.bench, &mut other, &session).unwrap();
        };
        let after = After { fake: service.fake(), at: "GET/model", meanwhile: std::cell::RefCell::new(Some(Box::new(work))) };
        let mut slow = Device::new(fake::BASE, &after, service.store.clone()).unwrap();
        slow.sign(blindapi::Token::new(fake::TOKEN));
        let ended = labels(&service.bench, &mut slow, &session);
        match further {
            false => assert_eq!(ended.unwrap(), NEWER),
            true => assert!(matches!(&ended, Err(Error::Server(why)) if why.contains("gone on to scribe-3")), "{ended:?}"),
        }
        let session = slow.session(|_| {}).unwrap();
        labels(&service.bench, &mut slow, &session).unwrap();
        assert_eq!(service.noted()["name"], if further { "scribe-3" } else { "scribe-2" });
        assert_eq!(service.noted()["client_model_sha256"], sha256(&service.file()).as_str());
    }
}

/// The device's key goes on to later parameters with another program while the file of a
/// release on the ones before is on its way: the file is not taken, nor is the device
/// taken back.
#[test]
fn a_release_on_parameters_the_device_has_left_meanwhile_is_not_taken() {
    let service = Service::new();
    let later = support::chain(5, 1, 2, "");
    blindapi::crypto::chain::allow_made_up_at(&later, 1);
    service.publish("scribe-2", &newer_file());
    let session = service.program().session(|_| {}).unwrap();
    let between = Between::new(service.fake(), "GET/model", || {
        {
            let mut state = service.fake().state.borrow_mut();
            state.knobs.still_serves = vec![sha256(&state.params)];
            (state.release, state.params, state.model) = ("scribe-3".into(), later.as_bytes().to_vec(), model_bytes());
        }
        assert_eq!(service.program().renew(true, |_| {}), Ok(Renewed::Done));
        service.publish("scribe-2", &newer_file());
    });
    between.times.set(1);
    let mut slow = Device::new(fake::BASE, &between, service.store.clone()).unwrap();
    slow.sign(blindapi::Token::new(fake::TOKEN));
    let ended = labels(&service.bench, &mut slow, &session);
    assert!(matches!(&ended, Err(Error::Release(why)) if why.contains("does not go back")), "{ended:?}");
    assert_eq!(service.noted()["name"], "scribe-3");
    assert_eq!(service.noted()["client_model_sha256"], sha256(&service.file()).as_str());
    assert_eq!(service.store.get(store::PARAMS).unwrap().unwrap(), later.as_bytes());
    assert_eq!(service.noted()["params_sha256"], sha256(later.as_bytes()).as_str());
}

/// A device whose file is not the one its note names (left so by something else than this
/// library) reads nothing with it.
#[test]
fn a_file_that_is_not_its_releases_is_not_read_with() {
    let service = Service::new();
    service.store.clone().put(store::CLIENT_MODEL, &newer_file()).unwrap();
    // Nor is one that some other fetch left beside it.
    service.store.clone().put(&format!("next-{}", store::CLIENT_MODEL), &newer_file()).unwrap();
    let mut device = service.program();
    let session = device.session(|_| {}).unwrap();
    let refused = labels(&service.bench, &mut device, &session);
    assert!(matches!(&refused, Err(Error::NotSetUp(why)) if why.contains("not that of scribe-1")), "{refused:?}");
    service.program().set_up(|_| {}).unwrap();
    assert_eq!(labels(&service.bench, &mut device, &session).unwrap(), OLDER);
}

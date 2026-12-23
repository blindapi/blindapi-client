//! Amber's vectors leave the device, and a caller holds them to each other. Those of another
//! encoder are in another space, so a device goes over to one only when somebody asks it to,
//! by a set-up, and says then what that means; nothing a device does by itself brings it
//! there: no session, no renewal of its key, no set-up that a program runs because the service
//! has moved on. And every vector says which encoder made it. Through real ciphertexts
//! against the service in memory.

mod support;

use std::sync::Mutex;
use std::thread::ThreadId;

use blindapi::rotation::renew_from;
use blindapi::store::{self, Memory};
use blindapi::{Class, Device, Embedding, Error, Known, Renewed, Retired, Store, Tally, RELEASE_BUDGET};
use support::encoder::fixtures::{measured, model_bytes, with_release};
use support::encoder::Bench;
use support::fake::{sha256, Fake};
use support::model_support::amended;

fn amber() -> Bench {
    Bench::amber("p64", with_release(&model_bytes("p64"), measured(), None))
}

fn renamed(file: &[u8]) -> Vec<u8> {
    amended(file, &[], |header| header["encoder"] = "another encoder".into())
}

fn later() -> String {
    let text = support::chain(5, 1, 2, "");
    blindapi::crypto::chain::allow_made_up_at(&text, 1);
    text
}

/// The service has a release with another encoder in service, on later parameters if `params`
/// is given; and goes on serving the one before, or does not.
fn moves(bench: &Bench, params: Option<&str>, still: bool) {
    let mut state = bench.fake.state.borrow_mut();
    if let Some(params) = params {
        state.knobs.still_serves = if still { vec![sha256(&state.params)] } else { vec![] };
        state.params = params.as_bytes().to_vec();
    }
    (state.release, state.model) = ("amber-2".into(), renamed(&state.model));
}

type Amber<'a> = Device<&'a Fake, &'a mut Memory>;

static LINES: Mutex<Vec<(ThreadId, String)>> = Mutex::new(Vec::new());
struct Lines;
impl log::Log for Lines {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn && metadata.target() == blindapi::logs::SETUP
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            LINES.lock().unwrap().push((std::thread::current().id(), record.args().to_string()));
        }
    }
    fn flush(&self) {}
}

/// This thread's warnings that speak of another encoder, since it last asked.
fn warnings() -> Vec<String> {
    let _ = log::set_logger(&Lines);
    log::set_max_level(log::LevelFilter::Warn);
    let me = std::thread::current().id();
    let mut lines = LINES.lock().unwrap();
    let mine = lines.iter().filter(|line| line.0 == me && line.1.contains("encoder")).map(|line| line.1.clone()).collect();
    lines.retain(|line| line.0 != me);
    mine
}

/// A device that has embedded a text, and what is to stay as it is.
struct Before {
    vector: Embedding,
    file: Vec<u8>,
}

fn begin(bench: &Bench, device: &mut Amber) -> Before {
    let session = device.session(|_| {}).unwrap();
    let vector = device.embed(&session, &bench.to_sort()[0].0).unwrap().unwrap();
    device.end(&session).unwrap();
    warnings();
    Before { vector, file: file_of(device) }
}

fn file_of(device: &Amber) -> Vec<u8> {
    device.store().get(store::CLIENT_MODEL).unwrap().unwrap()
}

/// Whether the device is where it was: the same encoder's file, the same release, and the
/// vector it had for the text.
fn stayed(bench: &Bench, device: &mut Amber, before: &Before) {
    assert!(file_of(device) == before.file, "the file in use is another");
    assert_eq!(device.release().unwrap(), "amber-1");
    assert_eq!(device.known(&bench.to_sort()[0].0).unwrap(), Known::Vector(before.vector.clone()));
}

fn refuses<T: std::fmt::Debug>(refused: Result<T, Error>) {
    assert!(matches!(&refused, Err(Error::Release(why)) if why.contains("another encoder") && why.contains("Run the set-up")), "{refused:?}");
}

fn count(bench: &Bench, device: &mut Amber, tally: Tally) {
    let name = bench.count_name(device.store());
    device.store_mut().put(&name, &tally.to_bytes()).unwrap();
}

/// The key's renewal, whatever it is for, stays with the encoder: a release on later
/// parameters with another one is no reason to renew, and a renewal that is due by the
/// device's own count goes to a key on the parameters it has.
#[test]
fn a_renewal_does_not_go_over_to_another_encoder() {
    let bench = amber();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let before = begin(&bench, &mut device);
    moves(&bench, Some(&later()), true);
    let mark = bench.fake.log().len();
    // The service names a later release; that it holds another encoder is known from its file,
    // which the first try fetches, and is no reason to try from then on.
    assert!(device.moved_on().unwrap().is_some());
    for _ in 0..3 {
        assert_eq!(device.renew(true, |_| {}), Ok(Renewed::NotDue));
        assert_eq!(device.moved_on(), Ok(None));
    }
    let calls = bench.fake.since(mark);
    assert_eq!(calls.iter().filter(|call| call.contains("GET/model")).count(), 1, "{calls:?}");
    assert!(!calls.iter().any(|call| call.starts_with("POST") || call.starts_with("PUT")), "{calls:?}");
    stayed(&bench, &mut device, &before);

    // Due by its own count, while the parameters it is on are still served.
    count(&bench, &mut device, Tally { pages: renew_from(Class::Embeddings), ..Tally::default() });
    assert_eq!(device.renew(true, |_| {}), Ok(Renewed::Done));
    assert!(file_of(&device) == before.file);
    assert_eq!(bench.fake.current_chain(), Some(sha256(bench.params.as_bytes())));
    bench.give_answerer(device.store());
    let session = device.session(|_| {}).unwrap();
    let vector = device.embed(&session, &bench.to_sort()[0].0).unwrap().unwrap();
    assert_eq!(vector.encoder, before.vector.encoder);
    assert_eq!(warnings(), Vec::<String>::new());
}

/// Where the service has nothing but another encoder any more, the caller hears it from the
/// request, from a renewal and from the set-up a program runs by itself, and no key is made.
#[test]
fn where_only_another_encoder_is_served_nothing_is_done_until_somebody_decides() {
    for retired in [false, true] {
        let bench = amber();
        let mut memory = Memory::new();
        let mut device = bench.device(&mut memory);
        let before = begin(&bench, &mut device);
        let key = device.store().get(&bench.key()).unwrap();
        let session = device.session(|_| {}).unwrap();
        if retired {
            count(&bench, &mut device, Tally { pages: RELEASE_BUDGET, retired: Some(Retired::ReleaseBudget), ..Tally::default() });
        }
        moves(&bench, Some(&later()), false);
        let mark = bench.fake.log().len();
        match retired {
            // A new text needs another key, and there is none to be had for this encoder.
            true => {
                refuses(device.embed(&session, &bench.to_sort()[1].0));
                refuses(device.renew(true, |_| {}));
            }
            // The service refuses the keys as no longer served; the program's own set-up says why
            // it does not go on.
            false => {
                device.end(&session).unwrap();
                assert!(matches!(device.session(|_| {}), Err(Error::Refused(why)) if why.is("bundle_outdated")));
            }
        }
        refuses(device.set_up_by_itself(|_| {}));
        let calls = bench.fake.since(mark);
        assert!(!calls.iter().any(|call| call.starts_with("PUT") || call.ends_with("/pages/")), "{calls:?}");
        assert!(device.store().get(&bench.key()).unwrap() == key);
        assert_eq!(device.store().names().iter().filter(|name| name.starts_with("secret-")).count(), 1);
        assert_eq!(warnings(), Vec::<String>::new());
        if !retired {
            stayed(&bench, &mut device, &before);
        }
        // Somebody decides.
        device.set_up(|_| {}).unwrap();
        assert_eq!(device.release().unwrap(), "amber-2");
        assert_eq!(warnings().len(), 1);
    }
}

/// The set-up somebody asks for goes over to it, says once what that means, and from then on
/// every vector says that it is another encoder's.
#[test]
fn a_set_up_that_is_asked_for_goes_over_and_says_so() {
    let bench = amber();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let before = begin(&bench, &mut device);
    moves(&bench, None, true);
    refuses(device.set_up_by_itself(|_| {}));
    stayed(&bench, &mut device, &before);
    assert_eq!(warnings(), Vec::<String>::new());
    device.set_up(|_| {}).unwrap();
    let said = warnings();
    assert!(said.len() == 1 && said[0].contains("amber-2 in the place of amber-1") && said[0].contains("cannot be compared") && said[0].contains("Embed your whole collection again"), "{said:?}");
    device.set_up(|_| {}).unwrap();
    device.set_up_by_itself(|_| {}).unwrap();
    assert_eq!(warnings(), Vec::<String>::new(), "once");
    // The text it had a vector for has none of this encoder's: it goes, and the two tell apart.
    let text = &bench.to_sort()[0].0;
    assert_eq!(device.known(text), Ok(Known::New));
    let session = device.session(|_| {}).unwrap();
    let after = device.embed(&session, text).unwrap().unwrap();
    assert_ne!(after.encoder, before.vector.encoder);
    for vector in [&before.vector, &after] {
        assert!(vector.encoder.len() == 12 && vector.encoder.bytes().all(|digit| digit.is_ascii_hexdigit()));
        assert_eq!(vector.json()["encoder"], vector.encoder.as_str());
    }
    assert_eq!(device.known(text), Ok(Known::Vector(after)), "the same from the table");
}

/// A release that keeps the encoder is taken as any model's is, by all of these ways, and no
/// line speaks of encoders; nor does a first set-up.
#[test]
fn with_the_same_encoder_nothing_is_held_back() {
    for by_renewal in [true, false] {
        let bench = amber();
        let mut memory = Memory::new();
        warnings();
        let mut device = bench.device(&mut memory);
        let before = begin(&bench, &mut device);
        {
            let mut state = bench.fake.state.borrow_mut();
            state.knobs.still_serves = vec![sha256(&state.params)];
            state.params = later().into_bytes();
            let said = amended(&state.model, &[], |header| header["said"] = "a newer file".into());
            (state.release, state.model) = ("amber-2".into(), said);
        }
        match by_renewal {
            true => assert_eq!(device.renew(true, |_| {}), Ok(Renewed::Done)),
            false => device.set_up_by_itself(|_| {}).unwrap(),
        }
        assert_eq!(device.release().unwrap(), "amber-2");
        assert_eq!(bench.fake.current_chain(), Some(sha256(later().as_bytes())));
        assert!(file_of(&device) != before.file);
        assert_eq!(warnings(), Vec::<String>::new());
    }
}

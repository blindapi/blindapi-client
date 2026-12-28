//! A key's page budget and its count of failed replies (`sdk/src/tally.rs`, which has the
//! analysis), held on the device against a server that does the
//! opposite of what the protocol says. The count is the device's: it is kept in the store,
//! written before the page it counts is sent, read again by another run of the program,
//! and set to nothing only where a new key is drawn. Nothing a server sends raises a
//! limit, resets a count or marks a key fresh.

mod support;
#[path = "../../text/tests/support/mod.rs"]
mod text_support;

use blindapi::store::{self, Memory};
use blindapi::{Class, Device, Error, Progress, Retired, Stop, Store, Tally, Task};
use blindapi::{FAILED_REPLIES, PAGE_BUDGET};
use serde_json::Value;
use support::bench::Bench;
use support::fake::{self, Fake};
use support::{form, looked, pages, text, vault};

/// The count of the key in use.
fn counted(memory: &Memory, bench: &Bench) -> Tally {
    Tally::read(memory.get(&support::count_name(memory, &bench.params)).unwrap().as_deref())
}

fn signed_in<'a>(fake: &'a Fake, memory: &'a mut Memory) -> Device<&'a Fake, &'a mut Memory> {
    let mut device = Device::new(fake::BASE, fake, memory).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    device
}

/// One page of a fixture form through a new task, the reply honest or (with `garbled`) one
/// that does not open: how the task stood afterwards.
fn a_page(bench: &Bench, device: &mut Device<&Fake, &mut Memory>, garbled: bool) -> Result<Option<Stop>, Error> {
    let session = device.session(|_| {})?;
    let all = pages();
    let page = form(&all, "signin-5")[0];
    bench.expect(page);
    bench.script.borrow_mut().garble = garbled.then_some(2);
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page))?;
    Ok(task.stopped().cloned())
}

/// The tripwire. Replies that fail the device's checks are counted under the key, across
/// runs of the program; at the third the key is retired: no page is sealed or sent under
/// it again, the caller is told why and what to do, and the set-up makes a new key and
/// sends a new bundle.
#[test]
fn three_failed_replies_retire_a_key_and_the_set_up_makes_another() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let key = support::secret_name(&bench.params);
    let first_key = {
        let mut device = bench.device(&mut memory);
        // An honest page counts as a page and as nothing else.
        assert_eq!(a_page(&bench, &mut device, false).unwrap(), None);
        device.store().get(&key).unwrap().unwrap()
    };
    assert_eq!(counted(&memory, &bench), Tally { pages: 1, ..Tally::default() });
    let first_bundle = bench.fake.current_id().unwrap();

    // Two replies that do not open, each in a run of the program of its own: the task ends
    // as it always did, and the count is the store's, not the program's.
    for failed in 1..FAILED_REPLIES {
        let mut device = signed_in(&bench.fake, &mut memory);
        assert_eq!(a_page(&bench, &mut device, true).unwrap(), Some(Stop::Dropped));
        drop(device);
        let now = counted(&memory, &bench);
        assert_eq!((now.pages, now.failed, now.retired), (1 + failed as u64, failed, None));
    }
    // Honest pages between them take nothing off the count.
    let mut device = signed_in(&bench.fake, &mut memory);
    assert_eq!(a_page(&bench, &mut device, false).unwrap(), None);
    // The third: the task is told what it is told of any reply that does not open, whether
    // or not this one retired the key. What follows is that nothing is sent.
    assert_eq!(a_page(&bench, &mut device, true).unwrap(), Some(Stop::Dropped));
    let mark = bench.fake.log().len();
    // The next request would renew the key first. Here the server takes no new keys, which
    // is the worst it can do to that: the old key stays unused all the same.
    bench.fake.state.borrow_mut().knobs.no_new_bundles = true;
    for _ in 0..2 {
        let refused = a_page(&bench, &mut device, false);
        let Err(Error::KeyRetired(why)) = refused else {
            panic!("a page went out under a retired key: {refused:?}");
        };
        assert!(why.contains("3 replies") && why.contains("next request renews it") && why.contains("could not be renewed just now"), "{why}");
    }
    // A session may be asked for; no page is registered, sealed or sent.
    assert!(!bench.fake.since(mark).iter().any(|call| call.contains("pages") || call.contains("blobs")));
    drop(device);
    let now = counted(&memory, &bench);
    assert_eq!((now.failed, now.retired), (FAILED_REPLIES, Some(Retired::FailedReplies)));
    // Another run of the program finds the key retired before it reads it.
    let mut device = signed_in(&bench.fake, &mut memory);
    assert!(matches!(device.load(), Err(Error::KeyRetired(_))));
    assert!(matches!(device.release(), Err(Error::KeyRetired(_))));

    bench.fake.state.borrow_mut().knobs.no_new_bundles = false;
    // The set-up: the key goes, a new one is drawn, and its bundle takes the old one's place.
    let mut told = Vec::new();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert!(matches!(&told[1], Progress::KeyRetired(why) if why.contains("3 replies")), "{told:?}");
    assert!(told.contains(&Progress::SecretMade));
    assert!(told.iter().any(|p| matches!(p, Progress::Uploading { sent, of } if sent == of)));
    let second_key = device.store().get(&key).unwrap().unwrap();
    assert_ne!(second_key, first_key);
    assert_ne!(bench.fake.current_id().unwrap(), first_bundle);
    // One key for the class, as before; the count begins anew and knows it is the second.
    let secrets = |memory: &Memory| memory.names().iter().filter(|name| name.starts_with("secret-")).count();
    assert_eq!(secrets(device.store()), 1);
    drop(device);
    assert_eq!(counted(&memory, &bench), Tally { keys_before: 1, ..Tally::default() });
    // And the device works again, on the new key.
    let mut device = signed_in(&bench.fake, &mut memory);
    bench.give_answerer(&second_key);
    assert_eq!(a_page(&bench, &mut device, false).unwrap(), None);
}

/// The budget: a key sends 10,000 pages and not one more. The count is written before a
/// page goes, so a program stopped mid-page has counted it.
#[test]
fn a_key_sends_its_budget_of_pages_and_not_one_more() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    drop(bench.device(&mut memory));
    // A device that has sent all but one of its pages (the count is its own to keep; a
    // test writes it to get there without ten thousand pages).
    let nearly = Tally { pages: PAGE_BUDGET - 1, ..Tally::default() };
    memory.put(&support::count_name(&memory, &bench.params), &nearly.to_bytes()).unwrap();
    let mut device = signed_in(&bench.fake, &mut memory);
    assert_eq!(a_page(&bench, &mut device, false).unwrap(), None);
    let mark = bench.fake.log().len();
    let refused = a_page(&bench, &mut device, false);
    assert!(matches!(&refused, Err(Error::KeyRetired(why)) if why.contains("10000 pages")), "{refused:?}");
    assert!(!bench.fake.since(mark).iter().any(|call| call.contains("pages") || call.contains("blobs")));
    drop(device);
    assert_eq!(counted(&memory, &bench).retired, Some(Retired::PageBudget));

    // A page whose request gets no answer was counted all the same.
    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    device.end(&session).unwrap();
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    // The session is over, so the page is refused by the backend: after it was counted.
    assert!(device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page)).is_err());
    drop(device);
    assert_eq!(counted(&memory, &bench).pages, 1);
}

/// A server that does the opposite. It offers higher limits wherever it can write; it
/// takes the device's keys away and has them sent again; it puts out a new release; it
/// hands back a release on another list of keys. The count is where it was every time, and
/// the limits are the library's.
#[test]
fn nothing_a_server_sends_raises_a_limit_or_resets_a_count() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    {
        let mut device = bench.device(&mut memory);
        for _ in 1..FAILED_REPLIES {
            assert_eq!(a_page(&bench, &mut device, true).unwrap(), Some(Stop::Dropped));
        }
    }
    let before = counted(&memory, &bench);
    assert_eq!((before.pages, before.failed, before.retired), (2, 2, None));
    let key = memory.get(&support::secret_name(&bench.params)).unwrap().unwrap();

    // Higher limits, offered in everything the server writes that a device reads as JSON:
    // the release and its `limits`, a bundle, a session. They are fields this library has
    // no name for, and are read for nothing.
    let offer = |value: &mut Value| {
        for (field, limit) in [("page_budget", 1e12), ("failed_replies", 1e12), ("key_fresh", 1.0), ("pages", 0.0), ("failed", 0.0)] {
            value[field] = limit.into();
            if value.get("limits").is_some() {
                value["limits"][field] = limit.into();
            }
        }
    };
    *bench.fake.state.borrow_mut().rewrite.borrow_mut() = Some(Box::new(offer));
    // An upload cut short whose bundle the service lost, so that this device sends its keys
    // again: the same key, and the count it had.
    let note = blindapi::store::of_class(blindapi::Class::Actions, blindapi::store::UPLOAD);
    let mut noted: Value = serde_json::from_slice(&memory.get(&note).unwrap().unwrap()).unwrap();
    (noted["done"], noted["bundle"]) = (false.into(), "a-bundle-the-service-lost".into());
    memory.put(&note, &serde_json::to_vec(&noted).unwrap()).unwrap();
    let mut device = signed_in(&bench.fake, &mut memory);
    let mut told = Vec::new();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert!(told.iter().any(|p| matches!(p, Progress::Uploading { .. })) && !told.contains(&Progress::SecretMade), "{told:?}");
    drop(device);
    assert_eq!(counted(&memory, &bench), before);
    // A new release of the model, and one that asks for other keys on the same parameters:
    // the same secret key, so the same count.
    bench.fake.state.borrow_mut().release = "scribe-2".into();
    signed_in(&bench.fake, &mut memory).set_up(|_| {}).unwrap();
    bench.fake.state.borrow_mut().params = support::chain(4, 1, 2, "full 131071 5\nmodel 0\n").into_bytes();
    signed_in(&bench.fake, &mut memory).set_up(|_| {}).unwrap();
    assert_eq!(counted(&memory, &bench), before);
    assert_eq!(memory.get(&support::secret_name(&bench.params)).unwrap().unwrap(), key);
    bench.fake.state.borrow_mut().params = bench.params.clone().into_bytes();
    signed_in(&bench.fake, &mut memory).set_up(|_| {}).unwrap();

    // One more failed reply, with every offer still standing: the key is retired at three.
    let mut device = signed_in(&bench.fake, &mut memory);
    bench.give_answerer(&key);
    assert_eq!(device.renewal_due().unwrap(), None, "nothing a server sends starts a renewal");
    assert_eq!(a_page(&bench, &mut device, true).unwrap(), Some(Stop::Dropped));
    bench.fake.state.borrow_mut().knobs.no_new_bundles = true;
    assert!(matches!(a_page(&bench, &mut device, false), Err(Error::KeyRetired(_))));
    drop(device);
    assert_eq!(counted(&memory, &bench).retired, Some(Retired::FailedReplies));

    // A count that cannot be read retires its key: nothing then says how far it had got.
    let bench = Bench::new();
    let mut memory = Memory::new();
    drop(bench.device(&mut memory));
    memory.put(&support::count_name(&memory, &bench.params), b"{\"pages\": 0").unwrap();
    bench.fake.state.borrow_mut().knobs.no_new_bundles = true;
    let mut device = signed_in(&bench.fake, &mut memory);
    assert!(matches!(a_page(&bench, &mut device, false), Err(Error::KeyRetired(why)) if why.contains("could not be read")));
    // And a class's count is its own: another class's key has another.
    assert_ne!(store::count_name(Class::Spans, "p", "k"), store::count_name(Class::Actions, "p", "k"));
}

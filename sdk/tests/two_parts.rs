//! Keys in two uploads, against the
//! service in memory: the first part makes a device ready, the rest follows and is only
//! the keys the whole file adds, from a root of its own; an upload of it cut short carries
//! on; a rest the server could not use is sent once more and then left; a bundle that is
//! no longer the account's stops it; and a release whose first file is not one to make
//! keys for gets every key in one upload.

mod support;

use blindapi::crypto::{Chain, KeyMaker, Secret, Seeds};
use blindapi::store::{self, Memory};
use blindapi::transport::{Method, Request, Response, Transport};
use blindapi::{Device, Error, Progress, RestOutcome, Step, Store, Task};
use serde_json::Value;
use support::bench::Bench;
use support::fake::{self, Fake};
use support::{chain, chain_nobody_let_in, form, looked, pages, strings, text, vault};

const WHOLE: &str = "full 5 25 125\nmodel 0\n";
const FIRST: &str = "full 5\nmodel 0\n";

/// A release on a file that asks for three rotations' keys, whose first file asks for one.
fn bench() -> (Bench, String) {
    let first = chain(4, 1, 2, FIRST);
    (Bench::in_two_parts(chain(4, 1, 2, WHOLE), &first), first)
}

fn id_of(params: &str) -> String {
    blindapi::crypto::chain::id_of(params)
}

fn signed_in<'a>(fake: &'a Fake, memory: &'a mut Memory) -> Device<&'a Fake, &'a mut Memory> {
    let mut device = Device::new(fake::BASE, fake, memory).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    device
}

/// The names of the keys in a bundle, or in a rest: its first line.
fn names(file: &[u8]) -> Vec<String> {
    let line = file.split(|&b| b == b'\n').next().unwrap();
    let listed: Value = serde_json::from_slice(line).unwrap();
    let listed = listed.as_array().unwrap().iter();
    listed
        .map(|key| key["name"].as_str().unwrap().to_string())
        .collect()
}

fn secret_of(memory: &Memory, params: &str) -> Secret {
    let chain = Chain::parse(params).unwrap();
    let bytes = memory.get(&support::secret_name(params)).unwrap().unwrap();
    Secret::from_bytes(&bytes, chain.n).unwrap()
}

/// The rest that a secret and a root make, made in one go: the keys the whole file adds to
/// the first, from the root bound to the whole file.
fn rest_of(memory: &Memory, whole: &str, first: &str, root: &[u8]) -> Vec<u8> {
    let (whole_chain, first_chain) = (Chain::parse(whole).unwrap(), Chain::parse(first).unwrap());
    let secret = secret_of(memory, whole);
    let seeds = Seeds::for_bundle(&root.try_into().unwrap(), &whole_chain, &secret);
    let maker = KeyMaker::new(&whole_chain, &secret, seeds).unwrap();
    let entries = maker.rest(&first_chain).unwrap();
    let mut file = Vec::new();
    let mut stream = maker.stream(&entries);
    while let Some(piece) = stream.next_piece().unwrap() {
        file.extend_from_slice(piece);
    }
    file
}

/// One page of a form through real ciphertexts: the labels are the reference's.
fn a_page_works(bench: &Bench, device: &mut Device<&Fake, &mut Memory>) {
    let session = device.session(|_| {}).unwrap();
    let all = pages();
    let page = form(&all, "signin2-6")[0];
    bench.expect(page);
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    let step = device
        .step(&session, &mut task, text(page, "snapshot"), &mut looked(page))
        .unwrap();
    assert!(matches!(step, Step::Act(_)));
    assert_eq!(
        task.said().unwrap().labels,
        strings(&page["expect"]["labels"])
    );
    device.end(&session).unwrap();
}

/// A rest's upload that loses its connection while part 2 is on its way. The root that
/// was drawn for it is returned.
fn rest_cut_short(bench: &Bench, memory: &mut Memory) -> Vec<u8> {
    let mut device = signed_in(&bench.fake, memory);
    bench.fake.state.borrow_mut().knobs.lose_rest_part = Some(2);
    assert!(matches!(
        device.send_rest(|_| {}),
        Err(Error::Unreachable(_))
    ));
    assert_eq!(bench.fake.rest_arrived(), Some(vec![1]));
    let root = support::rest_root(device.store()).unwrap();
    assert_eq!(root.len(), 32);
    root
}

#[test]
fn the_first_part_makes_a_device_ready_and_the_rest_follows() {
    let (bench, first) = bench();
    let mut memory = Memory::new();
    let mut device = signed_in(&bench.fake, &mut memory);

    // The set-up: both files fetched, the first file's keys made and sent as the bundle,
    // registered for the first file's hash. Nothing of the rest is made or sent.
    let mut told = Vec::new();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert!(matches!(told[1], Progress::Fetching("params.txt", _)));
    assert!(matches!(
        told[2],
        Progress::Fetching("the first params.txt", _)
    ));
    assert!(told.contains(&Progress::MakingKeys { made: 0, of: 2 }));
    assert_eq!(told.last(), Some(&Progress::Ready));
    assert!(!told
        .iter()
        .any(|p| matches!(p, Progress::Rest { .. } | Progress::Whole | Progress::AtOnce(_))));
    let sent = bench.fake.bundle().unwrap();
    assert_eq!(names(&sent), ["relin", "auto-5"]);
    assert_eq!(bench.fake.current_chain(), Some(id_of(&first)));
    assert!(!bench
        .fake
        .log()
        .iter()
        .any(|call| call.contains("/rest/")));
    // What the device keeps: both files, and no root.
    assert_eq!(
        device.store().names(),
        [
            "actions-parameters.json",
            "actions-upload.json",
            "client-model.bin",
            support::count_name(device.store(), &bench.params).as_str(),
            support::earlier_count_name(&bench.params).as_str(),
            "first-params.txt",
            "params.txt",
            "release.json",
            support::secret_name(&bench.params).as_str()
        ]
    );
    let held = device.keys_held().unwrap().unwrap();
    assert!(held.mine && !held.whole && held.rest_state.is_none());

    // A session and a page, on the first part alone: sealed and opened as always, the
    // answerer on the first file.
    let secret = device
        .store()
        .get(&support::secret_name(&bench.params))
        .unwrap()
        .unwrap();
    bench.give_answerer(&secret);
    let session = device.session(|_| {}).unwrap();
    device.end(&session).unwrap();
    a_page_works(&bench, &mut device);

    // A later start sends nothing again.
    let mark = bench.fake.log().len();
    device.set_up(|_| {}).unwrap();
    assert_eq!(
        bench.fake.since(mark),
        [
            "GET /api/blindapi/release/",
            "GET /api/blindapi/bundles/*/"
        ]
    );

    // The rest: registered against the bundle's digest for the whole file, sent in parts,
    // completed. It asks for no release.
    let mark = bench.fake.log().len();
    told.clear();
    assert_eq!(
        device.send_rest(|progress| told.push(progress)),
        Ok(RestOutcome::Arrived)
    );
    let calls = bench.fake.since(mark);
    assert_eq!(
        calls[..2],
        [
            "GET /api/blindapi/bundles/*/",
            "POST /api/blindapi/bundles/*/rest/"
        ]
    );
    assert_eq!(
        calls.last().unwrap(),
        "POST /api/blindapi/bundles/*/rest/complete/"
    );
    assert!(calls[2..calls.len() - 1].chunks(2).all(|pair| pair
        == [
            "POST /api/blindapi/bundles/*/rest/parts/",
            "PUT /blobs/PUT/rest/*/*"
        ]));
    let (rest, whole) = bench.fake.rest().unwrap();
    assert!(whole);
    // Only the keys the whole file adds, in its order, and none the first part brought.
    assert_eq!(names(&rest), ["auto-25", "auto-125"]);
    assert!(matches!(told[0], Progress::Rest { sent: 0, of } if of == rest.len() as u64));
    assert!(told
        .iter()
        .any(|p| matches!(p, Progress::Rest { sent, of } if sent == of)));
    assert_eq!(told.last(), Some(&Progress::Whole));
    // The bundle itself was not sent again, and the rest's root is gone.
    assert_eq!(bench.fake.bundle().unwrap(), sent);
    assert_eq!(support::rest_root(device.store()), None);
    let held = device.keys_held().unwrap().unwrap();
    assert!(held.mine && held.whole);
    assert_eq!(
        (held.rest_state.as_deref(), held.rest_sent),
        (Some("ready"), rest.len() as u64)
    );

    // Pages go on as before, now on the whole file.
    let session = device.session(|_| {}).unwrap();
    device.end(&session).unwrap();
    a_page_works(&bench, &mut device);

    // Asked again: one call, nothing sent.
    let mark = bench.fake.log().len();
    assert_eq!(device.send_rest(|_| {}), Ok(RestOutcome::Arrived));
    assert_eq!(bench.fake.since(mark), ["GET /api/blindapi/bundles/*/"]);
    let parts = bench.fake.state.borrow().rest_parts_received.len();
    assert_eq!(parts, rest.len().div_ceil(1 << 20));
}

#[test]
fn a_rest_cut_short_carries_on_and_is_the_keys_its_own_root_makes() {
    let (bench, first) = bench();
    let mut memory = Memory::new();
    signed_in(&bench.fake, &mut memory).set_up(|_| {}).unwrap();
    // The bundle's root is gone by now; the rest's is another, drawn when it is registered.
    assert_eq!(memory.get(&support::kept(store::ROOT)).unwrap(), None);
    let root = rest_cut_short(&bench, &mut memory);
    let expected = rest_of(&memory, &bench.params, &first, &root);

    // Another run of the program: the parts still missing are made again from the root and
    // sent; part 1 is neither made nor sent, and nothing is registered again.
    let mark = bench.fake.log().len();
    let mut device = signed_in(&bench.fake, &mut memory);
    let mut told = Vec::new();
    assert_eq!(
        device.send_rest(|progress| told.push(progress)),
        Ok(RestOutcome::Arrived)
    );
    let calls = bench.fake.since(mark);
    assert_eq!(calls[0], "GET /api/blindapi/bundles/*/");
    assert!(!calls.contains(&"POST /api/blindapi/bundles/*/rest/".to_string()));
    let parts = expected.len().div_ceil(1 << 20) as u32;
    let mut received = bench.fake.state.borrow().rest_parts_received.clone();
    received.sort();
    assert_eq!(received, (1..=parts).collect::<Vec<_>>(), "no part was sent twice");
    assert!(matches!(told[0], Progress::Rest { sent, .. } if sent == 1 << 20));
    // What the service holds, part 1 from the first run and the others from the second, is
    // byte for byte the rest that the secret and the rest's root make in one go.
    assert_eq!(bench.fake.rest().unwrap(), (expected, true));
    assert_eq!(support::rest_root(device.store()), None);
}

#[test]
fn a_rest_the_server_could_not_use_is_sent_once_more_and_then_left() {
    let (bench, first) = bench();
    let mut memory = Memory::new();
    signed_in(&bench.fake, &mut memory).set_up(|_| {}).unwrap();
    bench.fake.state.borrow_mut().knobs.refuse_rests = 2;

    // The first rest arrives; a machine then finds it cannot use it.
    let first_root = rest_cut_short(&bench, &mut memory);
    let first_rest = rest_of(&memory, &bench.params, &first, &first_root);
    let mut device = signed_in(&bench.fake, &mut memory);
    assert_eq!(device.send_rest(|_| {}), Ok(RestOutcome::Arrived));
    drop(device);
    let held = signed_in(&bench.fake, &mut memory).keys_held().unwrap().unwrap();
    assert_eq!((held.whole, held.rest_state.as_deref()), (false, Some("refused")));

    // The device reads `refused` and sends a rest once more, made anew: another root, so
    // other bytes for the same keys, and never the refused one's again.
    let second_root = rest_cut_short(&bench, &mut memory);
    assert_ne!(second_root, first_root);
    let second_rest = rest_of(&memory, &bench.params, &first, &second_root);
    assert_eq!(names(&second_rest), names(&first_rest));
    assert_ne!(second_rest, first_rest);
    let mut device = signed_in(&bench.fake, &mut memory);
    assert_eq!(device.send_rest(|_| {}), Ok(RestOutcome::Arrived));

    // Refused a second time: nothing more is sent by itself, however often it is asked.
    // The refused rest's root does not outlive it, even where the program stopped between
    // the last part and tidying up.
    device
        .store_mut()
        .put(&support::kept(store::REST_ROOT), &second_root)
        .unwrap();
    for _ in 0..2 {
        let mark = bench.fake.log().len();
        assert_eq!(
            device.send_rest(|_| {}),
            Ok(RestOutcome::Refused)
        );
        assert_eq!(bench.fake.since(mark), ["GET /api/blindapi/bundles/*/"]);
        assert_eq!(support::rest_root(device.store()), None);
    }
    // The device goes on with the first part.
    let secret = device
        .store()
        .get(&support::secret_name(&bench.params))
        .unwrap()
        .unwrap();
    bench.give_answerer(&secret);
    a_page_works(&bench, &mut device);

    // When a person asks, it is sent again; this one the server can use.
    assert_eq!(device.rest_waiting(), Ok(false), "refused twice: only a person sends it again");
    // Who does, and is cut off, finds it carried on.
    bench.fake.state.borrow_mut().knobs.lose_rest_part = Some(2);
    assert!(matches!(device.send_rest_again(|_| {}), Err(Error::Unreachable(_))));
    assert_eq!(device.rest_waiting(), Ok(true));
    assert_eq!(device.send_rest_again(|_| {}), Ok(RestOutcome::Arrived));
    assert_eq!(device.rest_waiting(), Ok(false));
    assert!(device.keys_held().unwrap().unwrap().whole);
    assert_eq!(device.send_rest(|_| {}), Ok(RestOutcome::Arrived));
}

#[test]
fn a_bundle_that_is_no_longer_the_accounts_stops_the_rest() {
    // Replaced between two runs: the bundle is not found, and the device stops.
    let (bench, _) = bench();
    let mut memory = Memory::new();
    signed_in(&bench.fake, &mut memory).set_up(|_| {}).unwrap();
    rest_cut_short(&bench, &mut memory);
    bench.fake.replace_bundle();
    assert_eq!(signed_in(&bench.fake, &mut memory).rest_waiting(), Ok(true), "nobody has told the device yet");
    let mut device = signed_in(&bench.fake, &mut memory);
    let mark = bench.fake.log().len();
    assert_eq!(device.send_rest(|_| {}), Ok(RestOutcome::Gone));
    assert_eq!(bench.fake.since(mark), ["GET /api/blindapi/bundles/*/"]);
    // What was kept for sending is gone, the root first of all, and nothing waits to be sent.
    let kept = device.store().names().join(" ");
    assert!(!kept.contains("rest-root"), "{kept}");
    let note: Value = serde_json::from_slice(&device.store().get(&support::kept(store::REST)).unwrap().unwrap()).unwrap();
    assert_eq!((note["size"].as_u64(), device.rest_waiting()), (Some(0), Ok(false)));
    // (Its own is gone: it holds none of this device's, and the other device's is none of its business.)
    assert_eq!(device.keys_held().unwrap(), None);
    // And it stays stopped: the bundle is asked after, nothing is sent.
    let mark = bench.fake.log().len();
    assert_eq!(device.send_rest(|_| {}), Ok(RestOutcome::Gone));
    assert_eq!(bench.fake.since(mark), ["GET /api/blindapi/bundles/*/"]);

    // Replaced while the rest is on its way: the next `rest/` call says so.
    let (bench, _) = self::bench();
    let mut memory = Memory::new();
    let mut device = signed_in(&bench.fake, &mut memory);
    device.set_up(|_| {}).unwrap();
    bench.fake.state.borrow_mut().knobs.replace_at_rest_part = Some(2);
    assert_eq!(device.send_rest(|_| {}), Ok(RestOutcome::Gone));
    assert_eq!(bench.fake.state.borrow().rest_parts_received, [1]);
    assert_eq!(support::rest_root(device.store()), None);
    let calls = bench.fake.log();
    assert_eq!(
        calls.last().unwrap(),
        "POST /api/blindapi/bundles/*/rest/parts/"
    );
}

#[test]
fn a_rest_the_backend_gave_up_is_registered_again() {
    let (bench, first) = bench();
    let mut memory = Memory::new();
    signed_in(&bench.fake, &mut memory).set_up(|_| {}).unwrap();
    let old = rest_cut_short(&bench, &mut memory);
    // The service gave up the unfinished rest.
    bench.fake.give_up_rest();
    let mut device = signed_in(&bench.fake, &mut memory);
    let mark = bench.fake.log().len();
    // Cut short again, to see the root: a new one, since the parts are sent anew.
    bench.fake.state.borrow_mut().knobs.lose_rest_part = Some(3);
    assert!(matches!(
        device.send_rest(|_| {}),
        Err(Error::Unreachable(_))
    ));
    assert_eq!(
        bench.fake.since(mark)[..2],
        [
            "GET /api/blindapi/bundles/*/",
            "POST /api/blindapi/bundles/*/rest/"
        ]
    );
    let root = support::rest_root(device.store()).unwrap();
    assert_ne!(root, old);
    assert_eq!(device.send_rest(|_| {}), Ok(RestOutcome::Arrived));
    drop(device);
    let expected = rest_of(&memory, &bench.params, &first, &root);
    assert_eq!(bench.fake.rest().unwrap(), (expected, true));
    // Giving up is not a refusal: nothing was counted against the device.
    let note: Value = serde_json::from_slice(&memory.get(&support::kept(store::REST)).unwrap().unwrap()).unwrap();
    assert_eq!(note["refused"].as_u64(), Some(0));
}

#[test]
fn a_first_part_cut_short_carries_on_for_the_first_file() {
    let (bench, first) = bench();
    let mut memory = Memory::new();
    let mut device = signed_in(&bench.fake, &mut memory);
    bench.fake.state.borrow_mut().knobs.lose_part = Some(2);
    assert!(matches!(device.set_up(|_| {}), Err(Error::Unreachable(_))));
    // A rest cannot be sent before the first part is there.
    assert!(matches!(device.send_rest(|_| {}), Err(Error::NotSetUp(_))));
    let root = device.store().get(&support::kept(store::ROOT)).unwrap().unwrap();
    device.set_up(|_| {}).unwrap();
    drop(device);
    // The bundle is the first file's, from the root bound to that file.
    let chain = Chain::parse(&first).unwrap();
    let secret = secret_of(&memory, &first);
    let seeds = Seeds::for_bundle(&root.try_into().unwrap(), &chain, &secret);
    let mut expected = Vec::new();
    KeyMaker::new(&chain, &secret, seeds)
        .unwrap()
        .write_bundle(std::path::Path::new(""), &mut expected)
        .unwrap();
    assert_eq!(bench.fake.bundle().unwrap(), expected);
    let parts = expected.len().div_ceil(1 << 20) as u32;
    let mut received = bench.fake.state.borrow().parts_received.clone();
    received.sort();
    assert_eq!(received, (1..=parts).collect::<Vec<_>>());
}

/// The note of an upload in hand as a version of the library before the seeds were bound to
/// the key left it: it does not say how they are grown.
fn begun_by_an_earlier_version(memory: &mut Memory, note: &str) {
    let name = support::kept(note);
    let mut said: serde_json::Map<String, Value> = serde_json::from_slice(&memory.get(&name).unwrap().unwrap()).unwrap();
    assert_eq!(said.remove("seeds"), Some(Value::from(2)));
    memory.put(&name, &serde_json::to_vec(&said).unwrap()).unwrap();
}

/// The parts still missing of an upload that an earlier version began would be made from
/// other seeds than the ones that arrived: it is begun again, from another root, and
/// nothing of the earlier one is left in what the server ends up with.
#[test]
fn an_upload_that_an_earlier_version_began_is_begun_again_from_another_root() {
    let (bench, first) = bench();
    let mut memory = Memory::new();
    let cut_short = |memory: &mut Memory| {
        bench.fake.state.borrow_mut().knobs.lose_part = Some(2);
        assert!(matches!(signed_in(&bench.fake, memory).set_up(|_| {}), Err(Error::Unreachable(_))));
        (memory.get(&support::kept(store::ROOT)).unwrap().unwrap(), bench.fake.arrived().unwrap())
    };
    let (old_root, (old_bundle, _)) = cut_short(&mut memory);
    begun_by_an_earlier_version(&mut memory, store::UPLOAD);
    let (root, (bundle, arrived)) = cut_short(&mut memory);
    assert!(root != old_root && bundle != old_bundle);
    assert_eq!(arrived, [1], "part 1 was sent again, of the new bundle");
    signed_in(&bench.fake, &mut memory).set_up(|_| {}).unwrap();
    assert_eq!(bench.fake.current_id(), Some(bundle), "and this one is carried on");
    let chain = Chain::parse(&first).unwrap();
    let secret = secret_of(&memory, &first);
    let mut expected = Vec::new();
    let seeds = Seeds::for_bundle(&root.try_into().unwrap(), &chain, &secret);
    KeyMaker::new(&chain, &secret, seeds).unwrap().write_bundle(std::path::Path::new(""), &mut expected).unwrap();
    assert!(bench.fake.bundle().unwrap() == expected);

    // And the rest of the keys, which has a root and a note of its own.
    let old_root = rest_cut_short(&bench, &mut memory);
    begun_by_an_earlier_version(&mut memory, store::REST);
    let mark = bench.fake.log().len();
    let root = rest_cut_short(&bench, &mut memory);
    assert!(root != old_root);
    assert!(bench.fake.since(mark).contains(&"POST /api/blindapi/bundles/*/rest/".to_string()));
    let expected = rest_of(&memory, &bench.params, &first, &root);
    assert_eq!(signed_in(&bench.fake, &mut memory).send_rest(|_| {}), Ok(RestOutcome::Arrived));
    assert!(bench.fake.rest().unwrap() == (expected, true));
}

/// The device holds both files to its own list and to being a pair. A first file that is
/// not one to make keys for is not used: nothing is made for it, and every key goes in one
/// upload for the release's own file.
#[test]
fn a_first_file_that_is_not_one_to_make_keys_for_gets_no_keys() {
    let whole = chain(4, 1, 2, WHOLE);
    let all = ["relin", "auto-5", "auto-25", "auto-125"];
    let cases = [
        // Not on the library's list.
        (chain_nobody_let_in(4, 1, 3, FIRST), "makes no keys for"),
        // On the list, and not this release's file with a shorter list: a key the whole
        // file does not ask for, the whole list itself, other parameters.
        (chain(4, 1, 2, "full 5 7\nmodel 0\n"), "does not"),
        (chain(4, 1, 2, WHOLE), "all of them"),
        (chain(5, 1, 2, FIRST), "more than the keys"),
    ];
    for (first, why) in cases {
        let bench = Bench::in_two_parts(whole.clone(), &first);
        let mut memory = Memory::new();
        let mut device = signed_in(&bench.fake, &mut memory);
        let mut told = Vec::new();
        device.set_up(|progress| told.push(progress)).unwrap();
        let said = told.iter().find_map(|p| match p {
            Progress::AtOnce(why) => Some(why.clone()),
            _ => None,
        });
        assert!(said.as_ref().is_some_and(|said| said.contains(why)), "{said:?}");
        assert_eq!(bench.fake.current_chain(), Some(id_of(&whole)));
        assert_eq!(names(&bench.fake.bundle().unwrap()), all);
        assert_eq!(device.store().get(store::FIRST_PARAMS).unwrap(), None);
        // A file that is not on the list is not so much as fetched.
        let fetched = bench.fake.log().iter().any(|call| call.contains("first-params"));
        assert_eq!(fetched, !why.contains("makes no keys"), "{why}");
        // One secret key, the whole file's: none was made for the other file.
        let secrets: Vec<&str> = device
            .store()
            .names()
            .into_iter()
            .filter(|name| name.starts_with("secret-"))
            .collect();
        assert_eq!(secrets, [support::secret_name(&whole).as_str()]);
        // And there is no rest to send: no call is made.
        let mark = bench.fake.log().len();
        assert_eq!(device.send_rest(|_| {}), Ok(RestOutcome::NotNeeded));
        assert_eq!(bench.fake.since(mark), Vec::<String>::new());
    }
}

/// The release names its first file by a hash that is not the file's. The device goes by
/// the hash it takes from a file itself; a release that says two things of one file is not
/// followed into two uploads.
#[test]
fn a_first_file_named_by_another_hash_than_its_own_is_not_used() {
    let (bench, first) = bench();
    // Named as the whole file, which is on the list: the file that would arrive is not it.
    bench.fake.state.borrow_mut().knobs.first_named = Some(id_of(&bench.params));
    let mut memory = Memory::new();
    let mut device = signed_in(&bench.fake, &mut memory);
    let mut told = Vec::new();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert!(told.iter().any(|p| matches!(p, Progress::AtOnce(_))), "{told:?}");
    assert!(!bench.fake.log().iter().any(|call| call.contains("first-params")));
    assert_eq!(bench.fake.current_chain(), Some(id_of(&bench.params)));
    assert_ne!(bench.fake.current_chain(), Some(id_of(&first)));
}

#[test]
fn every_key_in_one_upload_where_no_first_is_offered_or_none_is_wanted() {
    // A release with no first file: as before there were two parts.
    let bench = Bench::on(chain(4, 1, 2, WHOLE));
    let mut memory = Memory::new();
    let mut device = signed_in(&bench.fake, &mut memory);
    let mut told = Vec::new();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert!(!told.iter().any(|p| matches!(p, Progress::AtOnce(_))));
    assert_eq!(bench.fake.bundle().map(|b| names(&b).len()), Some(4));
    let mark = bench.fake.log().len();
    assert_eq!(device.send_rest(|_| {}), Ok(RestOutcome::NotNeeded));
    assert_eq!(bench.fake.since(mark), Vec::<String>::new());
    drop(device);

    // The release begins to offer a first file: the device's whole bundle is the release's
    // already, and nothing is made or sent.
    let first = chain(4, 1, 2, FIRST);
    bench.fake.state.borrow_mut().first_params = Some(first.clone().into_bytes());
    let mut device = signed_in(&bench.fake, &mut memory);
    let mark = bench.fake.log().len();
    device.set_up(|_| {}).unwrap();
    assert!(!bench.fake.since(mark).iter().any(|call| call.starts_with("POST")));
    assert_eq!(device.send_rest(|_| {}), Ok(RestOutcome::NotNeeded));
    assert!(device.keys_held().unwrap().unwrap().whole);

    // A device that wants every key in one upload: the first file is not even fetched.
    let (bench, _) = self::bench();
    let mut memory = Memory::new();
    let mut device = signed_in(&bench.fake, &mut memory).keys_at_once();
    device.set_up(|_| {}).unwrap();
    assert_eq!(bench.fake.current_chain(), Some(id_of(&bench.params)));
    assert!(!bench.fake.log().iter().any(|call| call.contains("first-params")));
    assert_eq!(device.send_rest(|_| {}), Ok(RestOutcome::NotNeeded));

    // A device with the first part only, when a later release offers no first file: its
    // bundle is no longer the release's, and the set-up sends a whole one.
    let (bench, _) = self::bench();
    let mut memory = Memory::new();
    let mut device = signed_in(&bench.fake, &mut memory);
    device.set_up(|_| {}).unwrap();
    assert_eq!(names(&bench.fake.bundle().unwrap()).len(), 2);
    bench.fake.state.borrow_mut().first_params = None;
    bench.fake.state.borrow_mut().release = "scribe-2".into();
    device.set_up(|_| {}).unwrap();
    assert_eq!(bench.fake.current_chain(), Some(id_of(&bench.params)));
    assert_eq!(names(&bench.fake.bundle().unwrap()).len(), 4);
    assert_eq!(device.send_rest(|_| {}), Ok(RestOutcome::NotNeeded));
}

/// Whether keys are still to be sent is known from the folder alone, in every run, so that a
/// program carries on what an earlier one was stopped in and leaves alone what is over.
#[test]
fn a_device_knows_by_itself_whether_the_rest_is_still_to_send() {
    let (bench, _) = bench();
    let mut memory = Memory::new();
    let waiting = |memory: &mut Memory| {
        let mark = bench.fake.log().len();
        let said = signed_in(&bench.fake, memory).rest_waiting();
        assert_eq!(bench.fake.log().len(), mark, "nothing is asked of the service");
        said.unwrap()
    };
    assert!(!waiting(&mut memory), "not set up");
    signed_in(&bench.fake, &mut memory).set_up(|_| {}).unwrap();
    assert!(waiting(&mut memory), "not begun");
    // Put off by somebody: for every program on the folder, and until somebody asks for it.
    signed_in(&bench.fake, &mut memory).put_rest_off().unwrap();
    assert!(!waiting(&mut memory), "put off");
    rest_cut_short(&bench, &mut memory);
    assert!(waiting(&mut memory), "asked for since, and cut short");
    assert_eq!(signed_in(&bench.fake, &mut memory).send_rest(|_| {}), Ok(RestOutcome::Arrived));
    assert!(!waiting(&mut memory), "arrived");

    // A folder of an earlier version, whose note does not say: it is found to be there, once.
    let name = support::kept(store::REST);
    let mut note: serde_json::Map<String, Value> = serde_json::from_slice(&memory.get(&name).unwrap().unwrap()).unwrap();
    // (What is over is so for one chain: a release of the class on another has its own rest.)
    note.insert("over".into(), id_of("another chain").into());
    memory.put(&name, &serde_json::to_vec(&note).unwrap()).unwrap();
    assert!(waiting(&mut memory));
    assert!(note.remove("over").is_some());
    memory.put(&name, &serde_json::to_vec(&note).unwrap()).unwrap();
    assert!(waiting(&mut memory));
    let mark = bench.fake.log().len();
    assert_eq!(signed_in(&bench.fake, &mut memory).send_rest(|_| {}), Ok(RestOutcome::Arrived));
    assert_eq!(bench.fake.since(mark), ["GET /api/blindapi/bundles/*/"]);
    assert!(!waiting(&mut memory));

    // The next key's bundle has a rest of its own, still to go.
    let count = support::count_name(&memory, &bench.params);
    let due = blindapi::Tally { pages: blindapi::rotation::renew_from(blindapi::Class::Actions), ..blindapi::Tally::default() };
    memory.put(&count, &due.to_bytes()).unwrap();
    assert_eq!(signed_in(&bench.fake, &mut memory).renew(true, |_| {}), Ok(blindapi::Renewed::Done));
    assert!(waiting(&mut memory));
    assert_eq!(signed_in(&bench.fake, &mut memory).send_rest(|_| {}), Ok(RestOutcome::Arrived));
    assert!(!waiting(&mut memory));

    // Keys that went in one upload have none.
    let mut memory = Memory::new();
    Device::new(fake::BASE, &bench.fake, &mut memory).unwrap();
    let mut device = signed_in(&bench.fake, &mut memory).keys_at_once();
    device.set_up(|_| {}).unwrap();
    assert_eq!(device.rest_waiting(), Ok(false));
}

/// The keys are deleted on the service while their rest is on its way, and another program
/// makes new ones (`gone.rs`): nothing more is sent of the old key's, by itself, and the rest
/// of the new key's goes up after it.
#[test]
fn a_rest_whose_keys_are_gone_is_sent_no_further() {
    use support::shared::{program, Between, Shared};
    let (bench, _) = bench();
    let shared = Shared::default();
    program(&bench.fake, &shared, None).set_up(|_| {}).unwrap();
    let old = shared.get(&support::secret_name(&bench.params)).unwrap();
    let between = Between::new(&bench.fake, "/rest/parts/", || {
        bench.fake.drop_keys(Some("deleted"));
        let mut other = program(&bench.fake, &shared, None);
        assert_eq!(other.mend("no_bundle"), Ok(blindapi::Mend::SendKeys));
        other.set_up_by_itself(|_| {}).unwrap();
    });
    between.times.set(1);
    let mut slow = Device::new(fake::BASE, &between, shared.clone()).unwrap();
    slow.sign(blindapi::Token::new(fake::TOKEN));
    assert_eq!(slow.send_rest(|_| {}), Ok(RestOutcome::Gone));
    assert!(bench.fake.state.borrow().rest_parts_received.is_empty(), "no part of the old key's went after that");
    assert!(shared.get(&support::secret_name(&bench.params)).unwrap() != old);
    let mut next = program(&bench.fake, &shared, None);
    assert_eq!((next.rest_waiting(), next.send_rest(|_| {})), (Ok(true), Ok(RestOutcome::Arrived)));
    assert!(next.keys_held().unwrap().unwrap().whole);
}

/// Another program changes the key while the rest of the old bundle is on its way, and has
/// begun the new one's rest by then: the slower program ends, and leaves that to be carried on.
#[test]
fn a_rest_that_ends_with_its_bundle_leaves_the_next_ones_alone() {
    use support::shared::{program, Between, Shared};
    let (bench, first) = bench();
    let shared = Shared::default();
    program(&bench.fake, &shared, None).set_up(|_| {}).unwrap();
    let between = Between::new(&bench.fake, "/rest/parts/", || {
        let count = support::count_name(&shared, &bench.params);
        let due = blindapi::Tally { pages: blindapi::rotation::renew_from(blindapi::Class::Actions), ..blindapi::Tally::default() };
        shared.clone().put(&count, &due.to_bytes()).unwrap();
        let mut other = program(&bench.fake, &shared, None);
        assert_eq!(other.renew(true, |_| {}), Ok(blindapi::Renewed::Done));
        bench.fake.state.borrow_mut().knobs.lose_rest_part = Some(2);
        assert!(matches!(other.send_rest(|_| {}), Err(Error::Unreachable(_))));
    });
    between.times.set(1);
    let mut slow = Device::new(fake::BASE, &between, shared.clone()).unwrap();
    slow.sign(blindapi::Token::new(fake::TOKEN));
    assert_eq!(slow.send_rest(|_| {}), Ok(RestOutcome::Gone));
    let next = program(&bench.fake, &shared, None);
    assert_eq!(next.rest_waiting(), Ok(true));
    // It carries on where it was: from the same root, and with no part sent twice.
    let root = support::rest_root(&shared).expect("the root of the next rest");
    let (mark, arrived) = (bench.fake.log().len(), bench.fake.rest_arrived());
    assert_eq!(arrived, Some(vec![1]));
    assert_eq!(program(&bench.fake, &shared, None).send_rest(|_| {}), Ok(RestOutcome::Arrived));
    assert!(!bench.fake.since(mark).contains(&"POST /api/blindapi/bundles/*/rest/".to_string()), "not begun again");
    let chains = [&bench.params, &first].map(|text| Chain::parse(text).unwrap());
    let secret = Secret::from_bytes(&shared.get(&support::secret_name(&bench.params)).unwrap().unwrap(), chains[0].n).unwrap();
    let maker = KeyMaker::new(&chains[0], &secret, Seeds::for_bundle(&root.try_into().unwrap(), &chains[0], &secret)).unwrap();
    let entries = maker.rest(&chains[1]).unwrap();
    let (mut expected, mut stream) = (Vec::new(), maker.stream(&entries));
    while let Some(piece) = stream.next_piece().unwrap() {
        expected.extend_from_slice(piece);
    }
    assert!(bench.fake.rest().unwrap() == (expected, true));
    assert_eq!(program(&bench.fake, &shared, None).rest_waiting(), Ok(false));
}

/// The service that says each time that none of the rest has arrived, gives one receipt as often as
/// there are parts, refuses each part once, or loses the rest when a part does not arrive: by itself
/// a device begins three for a bundle, and sends no more of them than three times its size. By hand
/// it may be asked for again.
#[test]
fn a_rest_that_never_arrives_is_not_sent_without_end() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum How {
        Nothing,
        OneReceipt,
        RefusesOnce,
        Loses,
    }
    struct NothingThere<'a>(&'a Fake, &'a std::cell::Cell<usize>, How, std::cell::RefCell<std::collections::BTreeSet<String>>);
    impl Transport for NothingThere<'_> {
        fn send(&self, request: Request) -> Result<Response, String> {
            let read = request.method == Method::Get && request.url.contains("/bundles/");
            if request.method == Method::Put {
                self.1.set(self.1.get() + request.body.as_ref().map_or(0, Vec::len));
                if self.2 == How::RefusesOnce && !self.3.borrow_mut().remove(&request.url) {
                    self.3.borrow_mut().insert(request.url);
                    return Ok(Response { status: 403, headers: Vec::new(), body: Vec::new() });
                }
            }
            if request.url.ends_with("/rest/complete/") {
                return Err("no answer".into());
            }
            let mut answer = self.0.send(request)?;
            if read {
                let mut said: serde_json::Value = serde_json::from_slice(&answer.body).unwrap();
                if let Some(there) = said["rest"]["arrived"].as_array().cloned() {
                    let first = there.first().filter(|_| self.2 == How::OneReceipt);
                    said["rest"]["arrived"] = first.map_or(Vec::new(), |first| vec![first.clone(); 9]).into();
                    answer.body = serde_json::to_vec(&said).unwrap();
                }
            }
            Ok(answer)
        }
    }
    for how in [How::Nothing, How::OneReceipt, How::RefusesOnce, How::Loses] {
        let loses = how == How::Loses;
        let (bench, _) = bench();
        let mut memory = Memory::new();
        signed_in(&bench.fake, &mut memory).set_up(|_| {}).unwrap();
        let mark = bench.fake.log().len();
        let went = std::cell::Cell::new(0);
        let begun = || bench.fake.since(mark).iter().filter(|call| call.starts_with("POST") && call.ends_with("/rest/")).count();
        let (mut runs, mut size) = (0, 0);
        while signed_in(&bench.fake, &mut memory).rest_waiting().unwrap() {
            runs += 1;
            assert!(runs < 20);
            bench.fake.state.borrow_mut().knobs.lose_rest_part = loses.then_some(3);
            let mut device = Device::new(fake::BASE, NothingThere(&bench.fake, &went, how, Default::default()), &mut memory).unwrap();
            device.sign(blindapi::Token::new(fake::TOKEN));
            let ended = device.send_rest(|progress| {
                if let Progress::Rest { of, .. } = progress {
                    size = of as usize;
                }
            });
            assert!(matches!(&ended, Err(_) | Ok(RestOutcome::Refused)), "{ended:?}");
            if loses {
                bench.fake.give_up_rest();
            }
        }
        assert!(begun() <= 3 && went.get() <= 3 * size && runs >= 2, "{how:?}: begun {}, {} of {size} bytes, {runs} runs", begun(), went.get());
        // Asked for by hand.
        bench.fake.state.borrow_mut().knobs.lose_rest_part = None;
        let mut device = signed_in(&bench.fake, &mut memory);
        assert_eq!(device.send_rest_again(|_| {}).unwrap(), RestOutcome::Arrived);
    }
}

/// A service that cuts the keys into parts which do not make them: nothing goes.
#[test]
fn a_cut_that_does_not_add_up_is_refused() {
    for (parts, part_size) in [(1, 1), (1000, 1 << 20), (0, 1 << 20), (3, 0)] {
        let bench = Bench::new();
        *bench.fake.state.borrow_mut().rewrite.borrow_mut() = Some(Box::new(move |body| {
            if body.get("part_size").is_some() {
                (body["parts"], body["part_size"]) = (parts.into(), part_size.into());
            }
        }));
        let mut memory = Memory::new();
        let refused = signed_in(&bench.fake, &mut memory).set_up(|_| {});
        assert!(matches!(&refused, Err(Error::Backend(why)) if why.contains("bytes of the keys")), "{refused:?}");
        assert!(!bench.fake.log().iter().any(|call| call.contains("blobs/PUT")));
    }
}

/// Answers about another bundle than the one whose rest is sent, to registering the rest and to completing
/// it: nothing of them is used, and the rest is not taken as arrived.
#[test]
fn a_rest_takes_no_answer_about_another_bundle() {
    struct Renamed<'a> {
        fake: &'a Fake,
        at: &'static str,
    }
    impl blindapi::transport::Transport for &Renamed<'_> {
        fn send(&self, request: blindapi::transport::Request) -> Result<blindapi::transport::Response, String> {
            let hit = matches!(request.method, blindapi::transport::Method::Post) && request.url.ends_with(self.at);
            let mut answer = blindapi::transport::Transport::send(&self.fake, request)?;
            if hit && (200..300).contains(&answer.status) {
                let mut body: Value = serde_json::from_slice(&answer.body).unwrap();
                body["id"] = "another-device-s-bundle".into();
                answer.body = body.to_string().into_bytes();
            }
            Ok(answer)
        }
    }
    for at in ["/rest/", "/rest/complete/"] {
        let (bench, _) = bench();
        let mut memory = Memory::new();
        signed_in(&bench.fake, &mut memory).set_up(|_| {}).unwrap();
        let renamed = Renamed { fake: &bench.fake, at };
        let mut device = Device::new(fake::BASE, &renamed, &mut memory).unwrap();
        device.sign(blindapi::Token::new(fake::TOKEN));
        let refused = device.send_rest(|_| {});
        assert!(matches!(&refused, Err(Error::Backend(why)) if why.contains("answered about")), "{at}: {refused:?}");
    }
}

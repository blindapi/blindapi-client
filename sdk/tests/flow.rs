//! The library against a service in memory: first run, an upload cut short, a session,
//! and steps on the page half's fixture pages through real ciphertexts, with the rules of
//! the loop. No network, no Python; the ring is the answerer's (the model's rows need it) on
//! a chain of a few primes.

mod support;

use std::sync::Arc;

use blindapi::crypto::{Chain, KeyMaker, Sealer, Secret, Seeds};
use blindapi::page::actions::BrowserCall;
use blindapi::page::model::{ClientModel, SLOTS};
use blindapi::page::rules::Refusal;
use blindapi::store::{self, Memory};
use blindapi::{Device, Error, Progress, Step, Stop, Store, Task};
use serde_json::Value;
use support::bench::{answerer, model_bytes, Bench};
use support::fake;
use support::{chain, form, looked, pages, strings, text, vault};

#[test]
fn first_run_then_a_session_then_a_form_through_real_ciphertexts() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = Device::new(fake::BASE, &bench.fake, &mut memory).unwrap();

    // Nothing is made or kept for nobody.
    assert_eq!(device.set_up(|_| {}), Err(Error::NotSignedIn));
    assert!(device.store().names().is_empty());

    device.sign(blindapi::Token::new(fake::TOKEN));

    // First run.
    let mut told = Vec::new();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert_eq!(told[0], Progress::Release("scribe-1".into()));
    assert!(matches!(told[1], Progress::Fetching("params.txt", _)));
    assert!(matches!(told[2], Progress::Fetching("the client model", _)));
    assert_eq!(told[3], Progress::SecretMade);
    assert_eq!(told[4], Progress::MakingKeys { made: 0, of: 1 });
    assert!(told
        .iter()
        .any(|p| matches!(p, Progress::Uploading { sent, of } if sent == of)));
    assert_eq!(told.last(), Some(&Progress::Ready));
    // What the device keeps: the secret and the release's files; the bundle is gone once sent.
    assert_eq!(
        device.store().names(),
        [
            "actions-parameters.json",
            "actions-upload.json",
            "client-model.bin",
            support::count_name(device.store(), &bench.params).as_str(),
            support::earlier_count_name(&bench.params).as_str(),
            "params.txt",
            "release.json",
            support::secret_name(&bench.params).as_str()
        ]
    );
    let kept_as = support::secret_name(&bench.params);
    let secret = device.store().get(&kept_as).unwrap().unwrap();
    assert!(secret.len() == 65536 && secret.iter().all(|&b| matches!(b as i8, -1..=1)));
    // What the service holds: the bundle, whole, in three parts, and no byte of the secret.
    let bundle = bench.fake.bundle().unwrap();
    assert!(
        bundle.starts_with(b"[{\"name\": \"relin\", \"q_limbs\": 4, \"digits\": 2, \"seed\": \"")
    );
    assert_eq!(bench.fake.state.borrow().parts_received, [1, 2, 3]);
    assert!(bundle.len() > 2 << 20);

    // Every later start: two calls, and nothing made or sent again.
    let mark = bench.fake.log().len();
    told.clear();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert_eq!(
        bench.fake.since(mark),
        [
            "GET /api/blindapi/release/",
            "GET /api/blindapi/bundles/*/"
        ]
    );
    assert_eq!(
        told,
        [Progress::Release("scribe-1".into()), Progress::Ready]
    );
    assert_eq!(
        device
            .store()
            .get(&support::secret_name(&bench.params))
            .unwrap()
            .unwrap(),
        secret
    );
    assert_eq!(device.release().unwrap(), "scribe-1");

    // A session, followed until it is ready.
    let mut heard = Vec::new();
    let session = device.session(|s| heard.push(s.describe())).unwrap();
    assert_eq!(
        heard,
        [
            "We're short of machines right now. This is a capacity problem on our side. We'll keep trying, and your request starts as soon as a machine is free.",
            "Starting a machine for this session. This takes a few minutes, once per session; after that, requests take seconds. You're on the on-demand plan, which doesn't keep a machine running between sessions. The enterprise plan keeps one ready, with no wait: contact us at https://blindapi.ai.\nstarting a machine (once per session), about 20 s to go",
            "getting your session ready, about 10 s to go",
            "getting your session ready, about 2 s to go",
            "ready",
        ]
    );

    // A two-step sign-in, page by page as the oracle walked it: the answerer sees the rows
    // the reference expects, and the labels and actions are the reference's.
    *bench.fake.answerer.borrow_mut() = answerer(&bench.params, &secret, bench.script.clone());
    let all = pages();
    let walked = form(&all, "signin2-6");
    let mut task = Task::new(text(walked[0], "task"), vault(walked[0])).whole_page();
    let (mut labels, mut ciphertexts) = (0, 0);
    for page in &walked {
        let id = text(page, "id");
        let expect = &page["expect"];
        bench.expect(page);
        let step = device
            .step(
                &session,
                &mut task,
                text(page, "snapshot"),
                &mut looked(page),
            )
            .unwrap();
        let said = task.said().unwrap();
        assert_eq!(said.labels, strings(&expect["labels"]), "{id}: labels");
        let lines: Vec<String> = said.actions.iter().map(|a| a.line()).collect();
        assert_eq!(lines, strings(&expect["actions"]), "{id}: actions");
        labels += said.labels.len();
        ciphertexts += expect["rows"].as_array().unwrap().len();
        match step {
            Step::Act(acts) => {
                assert_eq!(
                    acts.refused,
                    [],
                    "{id}: nothing a right agent does is refused"
                );
                let carried: Vec<String> =
                    acts.calls.iter().map(|(action, _)| action.line()).collect();
                assert_eq!(carried, lines, "{id}: calls");
                // The calls carry the vault's values and the browser's own references.
                for (action, call) in &acts.calls {
                    let target = looked_target(page, &action.control);
                    match call {
                        BrowserCall::Type { target: t, text } => {
                            assert_eq!(
                                (t, text),
                                (&target, &vault(page).resolve(&action.value).unwrap())
                            );
                        }
                        BrowserCall::Click { target: t } => assert_eq!(t, &target),
                        BrowserCall::Select { .. } | BrowserCall::Ask { .. } => panic!("{id}: no list on these pages, and nothing to ask"),
                    }
                }
            }
            Step::Stop(stop) => assert_eq!(
                (stop, lines),
                (Stop::Done, vec!["done".to_string()]),
                "{id}"
            ),
        }
    }
    assert_eq!(task.stopped(), Some(&Stop::Done));
    assert_eq!((task.sent(), bench.script.borrow().pages), (3, 3));
    println!(
        "{} pages, {labels} labels, {ciphertexts} ciphertexts sealed and opened",
        walked.len()
    );

    // Usage, and the end.
    let usage = device.usage().unwrap();
    assert_eq!(
        (usage.totals.pages, usage.totals.ciphertexts),
        (3, ciphertexts as u64)
    );
    assert_eq!(usage.pages.len(), 3);
    device.end(&session).unwrap();
    assert!(matches!(
        device.step(
            &session,
            &mut Task::new("Sign in.", vault(walked[0])).whole_page(),
            text(walked[0], "snapshot"),
            &mut looked(walked[0])
        ),
        Err(Error::Refused(_))
    ));
}

/// The browser's own reference for a control of a fixture page.
fn looked_target(page: &Value, id: &str) -> String {
    let parsed = blindapi::page::snapshot::parse(text(page, "snapshot"));
    parsed.target(id).unwrap().to_string()
}

/// A first run that loses its connection while part 2 is on its way. What the device
/// has kept is in `memory`; the root that was drawn is returned.
fn cut_short(bench: &Bench, memory: &mut Memory) -> Vec<u8> {
    let mut device = Device::new(fake::BASE, &bench.fake, &mut *memory).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    bench.fake.state.borrow_mut().knobs.lose_part = Some(2);
    assert!(matches!(device.set_up(|_| {}), Err(Error::Unreachable(_))));
    drop(device);
    // No copy of the bundle was ever kept: the root that makes its parts again was, with
    // a note of which upload it belongs to.
    assert_eq!(
        memory.names(),
        [
            "actions-parameters.json",
            "actions-upload-root.bin",
            "actions-upload.json",
            "client-model.bin",
            support::count_name(&*memory, &bench.params).as_str(),
            support::earlier_count_name(&bench.params).as_str(),
            "params.txt",
            "release.json",
            support::secret_name(&bench.params).as_str()
        ]
    );
    let note: Value = serde_json::from_slice(&memory.get(&support::kept(store::UPLOAD)).unwrap().unwrap()).unwrap();
    assert_eq!(note["done"].as_bool(), Some(false));
    let id = note["bundle"].as_str().unwrap().to_string();
    // Which parts arrived is the service's to say.
    assert_eq!(bench.fake.arrived(), Some((id, vec![1])));
    let root = memory.get(&support::kept(store::ROOT)).unwrap().unwrap();
    assert_eq!(root.len(), 32);
    root
}

/// The bundle that a secret and a root make, made in one go.
fn bundle_of(bench: &Bench, memory: &Memory, root: &[u8]) -> Vec<u8> {
    let chain = Chain::parse(&bench.params).unwrap();
    let secret = memory
        .get(&support::secret_name(&bench.params))
        .unwrap()
        .unwrap();
    let secret = Secret::from_bytes(&secret, chain.n).unwrap();
    // As the device makes it: from the root bound to this chain's file.
    let maker = KeyMaker::new(&chain, &secret, Seeds::for_bundle(&root.try_into().unwrap(), &chain, &secret)).unwrap();
    let mut whole = Vec::new();
    maker
        .write_bundle(std::path::Path::new(""), &mut whole)
        .unwrap();
    whole
}

#[test]
fn an_upload_cut_short_carries_on_with_the_parts_still_missing() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let root = cut_short(&bench, &mut memory);
    let secret = memory
        .get(&support::secret_name(&bench.params))
        .unwrap()
        .unwrap();
    let expected = bundle_of(&bench, &memory, &root);

    // Another run: parts 2 and 3 are made again from the root and sent, each with a link
    // of its own, of which one has gone stale by the time it is used and is asked for
    // once more. Part 1 is neither made nor sent.
    let mark = bench.fake.log().len();
    let mut device = Device::new(fake::BASE, &bench.fake, &mut memory).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    bench.fake.state.borrow_mut().knobs.expire_part = Some(3);
    let mut told = Vec::new();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert_eq!(
        bench.fake.since(mark),
        [
            "GET /api/blindapi/release/",
            "GET /api/blindapi/bundles/*/",
            "POST /api/blindapi/bundles/*/parts/",
            "PUT /blobs/PUT/part/*/*",
            "POST /api/blindapi/bundles/*/parts/",
            "PUT /blobs/PUT/part/*/*",
            // The part that was on its way may still be, from another program: it is asked after first.
            "GET /api/blindapi/bundles/*/",
            "GET /api/blindapi/bundles/*/",
            "GET /api/blindapi/bundles/*/",
            "GET /api/blindapi/bundles/*/",
            "POST /api/blindapi/bundles/*/parts/",
            "PUT /blobs/PUT/part/*/*",
            "POST /api/blindapi/bundles/*/complete/",
        ]
    );
    assert_eq!(
        bench.fake.state.borrow().parts_received,
        [1, 3, 2],
        "no part was sent twice"
    );
    assert!(
        !told
            .iter()
            .any(|p| matches!(p, Progress::MakingKeys { .. } | Progress::SecretMade)),
        "{told:?}"
    );
    // What the service holds, part 1 from the first run and the rest from the second, is
    // byte for byte the bundle that the secret and the root make in one go.
    assert_eq!(bench.fake.bundle().unwrap(), expected);
    assert_eq!(
        device
            .store()
            .get(&support::secret_name(&bench.params))
            .unwrap()
            .unwrap(),
        secret
    );
    // The service holds every part: the root is gone.
    assert_eq!(device.store().get(&support::kept(store::ROOT)).unwrap(), None);

    // Nothing is open, and asking so starts nothing.
    let mark = bench.fake.log().len();
    assert_eq!(device.current_session(), Ok(None));
    assert_eq!(
        bench.fake.since(mark),
        ["GET /api/blindapi/sessions/current/"]
    );
    let opened = device.open_session().unwrap();
    assert_eq!(
        device.current_session().unwrap().map(|s| s.id),
        Some(opened.id)
    );

    // A second device on the same account: its keys go alongside the first's and take the place
    // of none, so it is told of nothing it replaces.
    let first = bench.fake.current_id().unwrap();
    let mut other = Memory::new();
    let mut second = Device::new(fake::BASE, &bench.fake, &mut other).unwrap();
    second.sign(blindapi::Token::new(fake::TOKEN));
    told.clear();
    second.set_up(|progress| told.push(progress)).unwrap();
    assert!(!told.iter().any(|p| matches!(p, Progress::Replaces(_))), "{told:?}");
    assert!(told.iter().any(|p| matches!(p, Progress::Uploading { .. })));
    assert_ne!(bench.fake.current_id().unwrap(), first);
    assert_eq!(bench.fake.beside(), [first.clone()]);
    drop(second);

    // This device's keys are still held: its next set-up makes and sends nothing, from the same
    // secret key.
    let mark = bench.fake.log().len();
    told.clear();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert!(!told.iter().any(|p| matches!(p, Progress::MakingKeys { .. } | Progress::SecretMade)), "{told:?}");
    assert_eq!(bench.fake.since(mark), ["GET /api/blindapi/release/", "GET /api/blindapi/bundles/*/"]);
    assert_eq!(
        device
            .store()
            .get(&support::secret_name(&bench.params))
            .unwrap()
            .unwrap(),
        secret
    );
    assert_eq!(
        bench.fake.state.borrow().parts_received,
        [1, 3, 2, 1, 2, 3]
    );
}

#[test]
fn a_release_file_that_is_not_the_one_named_is_not_kept() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = Device::new(fake::BASE, &bench.fake, &mut memory).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    bench.fake.state.borrow_mut().knobs.tamper_params = true;
    assert!(matches!(device.set_up(|_| {}), Err(Error::Release(_))));
    assert!(
        device.store().names().is_empty(),
        "nothing was kept, and no key was made"
    );
    assert!(matches!(device.load(), Err(Error::NotSetUp(_))));
}

#[test]
fn a_reply_that_does_not_open_ends_the_task_and_nothing_on_the_wire_differs() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let snapshot = text(page, "snapshot");

    // A step that works, for what a step looks like from outside.
    bench.expect(page);
    let mark = bench.fake.log().len();
    let mut good = Task::new(text(page, "task"), vault(page)).whole_page();
    assert!(matches!(
        device
            .step(&session, &mut good, snapshot, &mut looked(page))
            .unwrap(),
        Step::Act(_)
    ));
    let good_wire = bench.fake.since(mark);
    assert_eq!(
        good_wire,
        [
            "POST /api/blindapi/sessions/*/pages/",
            "PUT /blobs/PUT/page/*/in",
            "POST /api/blindapi/pages/*/submit/",
            "GET /api/blindapi/pages/*/",
            "GET /blobs/GET/page/*/out",
        ]
    );

    // The same page, with a reply one of whose ciphertexts opens to noise: the scores the
    // labels are read from, or the sums of squares that finish them.
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    for noise in [2, 3] {
        bench.expect(page);
        bench.script.borrow_mut().garble = Some(noise);
        let mark = bench.fake.log().len();
        task = Task::new(text(page, "task"), vault(page)).whole_page();
        let step = device
            .step(&session, &mut task, snapshot, &mut looked(page))
            .unwrap();
        assert_eq!(step, Step::Stop(Stop::Dropped), "ciphertext {noise}");
        assert_eq!(
            bench.fake.since(mark),
            good_wire,
            "the requests of a step whose reply is dropped are any step's"
        );
        assert!(task.said().is_none());
    }

    // And then nothing: the task is over, however often it is asked.
    let mark = bench.fake.log().len();
    for _ in 0..3 {
        let again = device
            .step(&session, &mut task, snapshot, &mut looked(page))
            .unwrap();
        assert_eq!(again, Step::Stop(Stop::Dropped));
    }
    assert_eq!(
        bench.fake.since(mark),
        [] as [&str; 0],
        "no second try, no report"
    );
    assert_eq!(bench.script.borrow().pages, 3);

    // A reply of the wrong length, one that is no ciphertexts at all, or one of nothing but
    // zeros ends a task the same way. Each on a device of its own: a key takes only so
    // many replies that do not open before it is retired (`tests/budget.rs`).
    drop(device);
    for reply in [
        Vec::new(),
        vec![vec![0.0; SLOTS]; 3],
        vec![vec![0.0; SLOTS]; 4],
    ] {
        let bench = Bench::new();
        let mut memory = Memory::new();
        let mut device = bench.device(&mut memory);
        let session = device.session(|_| {}).unwrap();
        let mut script = bench.script.borrow_mut();
        (script.rows, script.reply, script.garble) = (None, reply, None);
        drop(script);
        let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
        let step = device
            .step(&session, &mut task, snapshot, &mut looked(page))
            .unwrap();
        assert_eq!(step, Step::Stop(Stop::Dropped));
    }
}

#[test]
fn a_step_held_back_on_a_page_that_stays_as_it_was_is_not_sent_again() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let all = pages();
    // The page of fields a person cannot see: the model asks for them, the rules refuse.
    let page = all.iter().find(|p| p["id"] == "made-traps").unwrap();
    let snapshot = text(page, "snapshot");
    let new_task = || Task::new(text(page, "task"), vault(page)).whole_page();

    bench.expect(page);
    let mut task = new_task();
    let Step::Act(acts) = device
        .step(&session, &mut task, snapshot, &mut looked(page))
        .unwrap()
    else {
        panic!("some of the step passes");
    };
    let refused: Vec<(String, Refusal)> = acts
        .refused
        .iter()
        .map(|(a, why)| (a.line(), *why))
        .collect();
    assert!(
        refused.contains(&("fill e5 $phone".into(), Refusal::Hidden)),
        "{refused:?}"
    );
    assert!(acts.calls.iter().any(|(a, _)| a.line() == "fill e3 $email"));

    // The browser made the calls that passed and the page reads as before (say they
    // changed nothing). The same page is not sent again: it stops here, on the device.
    let mark = bench.fake.log().len();
    let step = device
        .step(&session, &mut task, snapshot, &mut looked(page))
        .unwrap();
    assert_eq!(
        step,
        Step::Stop(Stop::Stuck {
            refused: acts.refused.clone()
        })
    );
    assert_eq!(bench.fake.since(mark), [] as [&str; 0]);
    assert_eq!((task.sent(), bench.script.borrow().pages), (1, 1));

    // Had the page changed, the next step would have gone out, and its prompt would say
    // what the model asked for, not what the rules made of it.
    bench.expect(page);
    let mut task = new_task();
    assert!(matches!(
        device
            .step(&session, &mut task, snapshot, &mut looked(page))
            .unwrap(),
        Step::Act(_)
    ));
    let changed = snapshot.replace(
        "textbox \"Email\" [ref=e8]",
        "textbox \"Email\" [ref=e8]: maya.okafor@example.com",
    );
    assert_ne!(changed, snapshot);
    let mut script = bench.script.borrow_mut();
    (script.rows, script.reply) = (None, Vec::new());
    drop(script);
    let mark = bench.fake.log().len();
    // (The test has no reply for that page, so the step ends dropped; it was sent.)
    assert_eq!(
        device
            .step(&session, &mut task, &changed, &mut looked(page))
            .unwrap(),
        Step::Stop(Stop::Dropped)
    );
    assert_eq!(bench.fake.since(mark).len(), 5);

    // A step with nothing in it to carry out ends the task at once: with a snapshot alone
    // and a device that must look first, everything is refused.
    bench.expect(page);
    let mut task = new_task();
    let mut blind = |_: &blindapi::page::snapshot::Element| None;
    let step = device
        .step(&session, &mut task, snapshot, &mut blind)
        .unwrap();
    let Step::Stop(Stop::Stuck { refused }) = step else {
        panic!("nothing passes unseen: {step:?}");
    };
    assert!(!refused.is_empty() && refused.iter().all(|(_, why)| *why == Refusal::NotLookedAt));

    // And a task sends no more pages than it may.
    let walked = form(&all, "signin-5");
    let mut task = Task::new(text(walked[0], "task"), vault(walked[0]))
        .whole_page()
        .max_steps(1);
    bench.expect(walked[0]);
    assert!(matches!(
        device
            .step(
                &session,
                &mut task,
                text(walked[0], "snapshot"),
                &mut looked(walked[0])
            )
            .unwrap(),
        Step::Act(_)
    ));
    let mark = bench.fake.log().len();
    let step = device
        .step(
            &session,
            &mut task,
            text(walked[1], "snapshot"),
            &mut looked(walked[1]),
        )
        .unwrap();
    assert_eq!(
        (step, bench.fake.since(mark).len()),
        (Step::Stop(Stop::StepLimit), 0)
    );
}

#[test]
fn a_root_makes_one_bundle_of_one_chain_and_is_not_kept_for_another() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let root = cut_short(&bench, &mut memory);
    let unfinished = bundle_of(&bench, &memory, &root);

    // The chain changes before the upload is taken up again: the root that was kept is
    // not used for it. A new one is drawn and every part is made anew.
    bench.fake.state.borrow_mut().release = "scribe-2".into();
    bench.fake.state.borrow_mut().params = chain(4, 1, 2, "model 0\nfull\n").into_bytes();
    let mut device = Device::new(fake::BASE, &bench.fake, &mut memory).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    device.set_up(|_| {}).unwrap();

    assert_eq!(bench.fake.state.borrow().parts_received, [1, 1, 2, 3]);
    let held = bench.fake.bundle().unwrap();
    assert_eq!(held.len(), unfinished.len());
    assert_ne!(held, unfinished, "the old root made the new bundle");
    assert_eq!(device.store().get(&support::kept(store::ROOT)).unwrap(), None);
}

/// The pin. The service says which chain a release is on, and is the party the keys
/// are to keep out: a release on a chain the library does not carry is refused before a
/// file is fetched, a secret key made or a byte of a bundle registered, though the chain
/// is well formed, within every bound, and honestly hashed by the service.
#[test]
fn a_release_on_a_chain_the_library_does_not_carry_gets_no_keys() {
    let bench = Bench::new();
    let unknown = support::chain_nobody_let_in(5, 1, 2, "");
    assert!(Chain::parse(&unknown).is_ok(), "within the bounds");
    bench.fake.state.borrow_mut().params = unknown.clone().into_bytes();
    let mut memory = Memory::new();
    let mut device = Device::new(fake::BASE, &bench.fake, &mut memory).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    let mark = bench.fake.log().len();
    let refused = device.set_up(|_| {}).unwrap_err();
    let Error::Release(why) = &refused else {
        panic!("{refused:?}");
    };
    assert!(why.contains("makes no keys"), "{why}");
    assert_eq!(bench.fake.since(mark), ["GET /api/blindapi/release/"]);
    assert!(
        device.store().names().is_empty(),
        "nothing was kept, and no key was made"
    );
    assert!(matches!(device.load(), Err(Error::NotSetUp(_))));

    // The same chain already sitting in the device's folder (put there by an earlier
    // version of the library, or by anything else) is no more a chain than one handed out.
    let mut memory = Memory::new();
    let mut device = Device::new(fake::BASE, &bench.fake, &mut memory).unwrap();
    for (name, bytes) in [
        (store::PARAMS, unknown.as_bytes().to_vec()),
        (store::CLIENT_MODEL, model_bytes()),
        (
            store::RELEASE,
            br#"{"name":"scribe-1","model":"scribe","params_sha256":"","client_model_sha256":"","ciphertext_bytes":null,"limits":{"bundle_bytes":1,"page_ciphertexts":8,"page_bytes":1,"wait_seconds":25.0}}"#.to_vec(),
        ),
        (&support::secret_name(&unknown), Secret::fresh(65536).to_bytes()),
    ] {
        device.store_mut().put(name, &bytes).unwrap();
    }
    let refused = device.load().unwrap_err();
    assert!(matches!(&refused, Error::Unusable(why) if why.contains("makes no keys")), "{refused:?}");
}

/// One secret key for a set of parameters. When the release moves to other parameters
/// (another prime, here) the device makes a new secret key for them and makes their bundle
/// from the new key: nothing made under the second set of parameters comes from the secret
/// that guards the first. The first key stays where it was, for its parameters alone.
#[test]
fn other_parameters_get_a_secret_key_of_their_own() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let first_name = support::secret_name(&bench.params);
    let first = {
        let device = bench.device(&mut memory);
        device.store().get(&first_name).unwrap().unwrap()
    };
    let first_bundle = bench.fake.bundle().unwrap();

    let second_params = chain(5, 1, 2, "");
    let second_name = support::secret_name(&second_params);
    assert_ne!(first_name, second_name);
    bench.fake.state.borrow_mut().release = "scribe-2".into();
    bench.fake.state.borrow_mut().params = second_params.clone().into_bytes();
    let mut device = Device::new(fake::BASE, &bench.fake, &mut memory).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    let mut told = Vec::new();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert!(told.contains(&Progress::SecretMade), "{told:?}");

    let second = device.store().get(&second_name).unwrap().unwrap();
    assert_ne!(first, second, "the first parameters' secret was used again");
    assert_eq!(device.store().get(&first_name).unwrap().unwrap(), first);
    let secrets: Vec<&str> = device
        .store()
        .names()
        .into_iter()
        .filter(|name| name.starts_with("secret-"))
        .collect();
    assert_eq!(secrets.len(), 2);

    // The bundle the service now holds is the second secret's: the first secret does not
    // open what the device now seals.
    let held = bench.fake.bundle().unwrap();
    assert_ne!(held, first_bundle);
    let second_chain = Arc::new(Chain::parse(&second_params).unwrap());
    let own = Sealer::new(second_chain.clone(), &Secret::from_bytes(&second, 65536).unwrap()).unwrap();
    let old = Sealer::new(second_chain, &Secret::from_bytes(&first, 65536).unwrap()).unwrap();
    device.load().unwrap();
    let values: Vec<f64> = (0..SLOTS).map(|i| (i % 7) as f64 - 3.0).collect();
    let sealed = own.seal(&values).unwrap();
    let off = |opened: Vec<f64>| values.iter().zip(&opened).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
    assert!(off(own.open(&sealed).unwrap()) < 1e-6);
    assert!(off(old.open(&sealed).unwrap()) > 1.0);
}

/// A release that asks for other keys on the same parameters (the answerer's settings are
/// such files: a shorter or a longer list of rotations) is another chain to the service
/// and the same secret key to the device: its bundle is made from the key the device has,
/// from a root of its own, and no second key is made. This is what lets a device send the
/// keys of a short list first and those of the long list later as one user's keys.
#[test]
fn another_list_of_keys_on_the_same_parameters_is_the_same_secret_key() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let name = support::secret_name(&bench.params);
    let secret = {
        let device = bench.device(&mut memory);
        device.store().get(&name).unwrap().unwrap()
    };
    let first_bundle = bench.fake.bundle().unwrap();

    let longer = chain(4, 1, 2, "full 131071 5\nmodel 0\n");
    assert_eq!(support::secret_name(&longer), name, "the same parameters");
    assert_ne!(blindapi::crypto::chain::id_of(&longer), blindapi::crypto::chain::id_of(&bench.params), "another chain");
    bench.fake.state.borrow_mut().release = "scribe-2".into();
    bench.fake.state.borrow_mut().params = longer.clone().into_bytes();
    let mut device = Device::new(fake::BASE, &bench.fake, &mut memory).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    let mut told = Vec::new();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert!(!told.contains(&Progress::SecretMade), "{told:?}");
    assert!(told.iter().any(|p| matches!(p, Progress::MakingKeys { .. })), "{told:?}");
    assert_eq!(device.store().get(&name).unwrap().unwrap(), secret);
    assert_eq!(device.store().names().iter().filter(|name| name.starts_with("secret-")).count(), 1);
    // A bundle of its own (three keys where there was one), and the root it grew from is gone.
    let held = bench.fake.bundle().unwrap();
    assert!(held.len() > first_bundle.len());
    assert_eq!(device.store().get(&support::kept(store::ROOT)).unwrap(), None);
    // And what the device seals now opens with the one key.
    device.load().unwrap();
    assert_eq!(device.release().unwrap(), "scribe-2");
}

/// A device set up before a key belonged to its parameters. It has one secret key under
/// its ring's name, the `params.txt` it was set up with and a note of the upload it made.
/// The key moves, once, to the name of that file's parameters: its bundle goes on working
/// with nothing sent again, and a release that asks for other keys on those parameters
/// uses it. A release on other parameters makes its own key. A key under the old name with
/// no note to say what it was used for is used for nothing.
#[test]
fn an_earlier_devices_secret_key_stays_with_the_parameters_it_made_keys_for() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let name = support::secret_name(&bench.params);
    let secret = {
        let device = bench.device(&mut memory);
        device.store().get(&name).unwrap().unwrap()
    };
    // The device as an earlier version of the library left it: the key under its ring, and
    // the note of its upload under the plain name, since a key belonged to no class then.
    let earlier = store::secret_name_by_ring(65536);
    let as_it_was: Vec<(String, Vec<u8>)> = memory
        .names()
        .iter()
        .map(|kept| (kept.to_string(), memory.get(kept).unwrap().unwrap()))
        .map(|(kept, bytes)| match kept.strip_prefix("actions-") {
            Some(plain) => (plain.to_string(), bytes),
            None if kept == name => (earlier.clone(), bytes),
            None => (kept, bytes),
        })
        .collect();
    let left = || {
        let mut memory = Memory::new();
        for (kept, bytes) in &as_it_was {
            memory.put(kept, bytes).unwrap();
        }
        memory
    };
    let set_up = |memory: &mut Memory| {
        let mut device = Device::new(fake::BASE, &bench.fake, memory).unwrap();
        device.sign(blindapi::Token::new(fake::TOKEN));
        let mut told = Vec::new();
        device.set_up(|progress| told.push(progress)).unwrap();
        told
    };

    // The same release: no key made, nothing sent, the key under the name of its class
    // (the form model's, which the device's own note says it was set up for) and its
    // parameters, and the note of its bundle under that class's name.
    let mut memory = left();
    let mark = bench.fake.log().len();
    assert_eq!(
        set_up(&mut memory),
        [Progress::Release("scribe-1".into()), Progress::Ready],
        "no key made, nothing sent"
    );
    assert!(!bench.fake.since(mark).iter().any(|call| call.contains("parts")));
    assert_eq!(memory.get(&name).unwrap().unwrap(), secret);
    assert_eq!(memory.get(&earlier).unwrap(), None);
    assert!(memory.get(&support::kept(store::UPLOAD)).unwrap().is_some());
    assert_eq!(memory.get(store::UPLOAD).unwrap(), None);
    let before_classes = |params: &str| {
        store::secret_name_before_classes(Chain::parse(params).unwrap().secret_id())
    };
    assert_eq!(memory.get(&before_classes(&bench.params)).unwrap(), None);

    // Other keys on the same parameters: the old key is the key, and a new bundle is sent.
    let mut memory = left();
    bench.fake.state.borrow_mut().params = chain(4, 1, 2, "full 131071 5\nmodel 0\n").into_bytes();
    let told = set_up(&mut memory);
    assert!(!told.contains(&Progress::SecretMade) && told.iter().any(|p| matches!(p, Progress::MakingKeys { .. })), "{told:?}");
    assert_eq!(memory.get(&name).unwrap().unwrap(), secret);
    assert_eq!(memory.get(&earlier).unwrap(), None);

    // Other parameters: the old key goes under its own parameters' name and stays out of
    // this; the new parameters get a key of their own.
    let mut memory = left();
    let other = chain(5, 1, 2, "");
    bench.fake.state.borrow_mut().params = other.clone().into_bytes();
    let told = set_up(&mut memory);
    assert!(told.contains(&Progress::SecretMade), "{told:?}");
    assert_ne!(memory.get(&support::secret_name(&other)).unwrap().unwrap(), secret);
    assert_eq!(memory.get(&before_classes(&bench.params)).unwrap().unwrap(), secret);
    assert_eq!(memory.get(&name).unwrap(), None);

    // No note of an upload: nothing says what the old key made keys for. It is left as it
    // is and a key is made.
    let mut memory = left();
    memory.remove(store::UPLOAD).unwrap();
    bench.fake.state.borrow_mut().params = bench.params.clone().into_bytes();
    let told = set_up(&mut memory);
    assert!(told.contains(&Progress::SecretMade), "{told:?}");
    assert_ne!(memory.get(&name).unwrap().unwrap(), secret);
    assert_eq!(memory.get(&earlier).unwrap().unwrap(), secret, "left as it is, and unused");
}

/// The chain the libraries' end-to-end tests share (`e2e/params.txt`) is this crate's
/// made-up chain written out, and is the one made-up chain a build for tests lets a device
/// take without being told to.
#[test]
fn the_shared_end_to_end_chain_is_the_tests_own() {
    let written = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../e2e/params.txt")).unwrap();
    let made = support::chain_nobody_let_in(7, 2, 4, "full 131071 5\nmodel 2 1:5 3:125\nsparse 32 131070:2 131068\n");
    assert_eq!(written, made);
    assert!(Chain::pinned(&written).is_ok());
    assert!(Chain::parse(&written).is_ok(), "within the bounds, for the programs that read it as a real chain");
}

/// The page's controls are looked at after every reply, whatever it turned out to be.
/// The probe scrolls each control into view and reads it, which the site can see; a page
/// that was only looked at when a reply opened would tell a site (and whoever it shares
/// with) which replies were dropped. The same controls are looked at, in the same order,
/// after a reply that opens and after one that does not.
#[test]
fn the_page_is_looked_at_the_same_whether_or_not_the_reply_opened() {
    use blindapi::page::snapshot::Element;
    use blindapi::Look;

    /// Writes down what it is asked for, the driver's word on where a control is with it.
    struct Asked(blindapi::AtTheirWord, Vec<String>);
    impl Look for Asked {
        fn at(&mut self, control: &Element) -> Option<String> {
            self.1.push(control.target.clone());
            self.0.at(control)
        }
        fn frames(&mut self, control: &Element) -> Option<Vec<String>> {
            self.1.push(format!("where {} is", control.target));
            Look::frames(&mut self.0, control)
        }
    }

    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let snapshot = text(page, "snapshot");
    let controls = blindapi::page::snapshot::parse(snapshot).controls().count();
    assert!(controls > 2);

    let mut step_with = |garble: Option<usize>| {
        bench.expect(page);
        bench.script.borrow_mut().garble = garble;
        let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
        let mut look = Asked(looked(page), Vec::new());
        let step = device.step(&session, &mut task, snapshot, &mut look).unwrap();
        (step, look.1)
    };
    let (opened, after_opened) = step_with(None);
    assert!(matches!(opened, Step::Act(_)));
    assert_eq!(after_opened.len(), 2 * controls, "every control of the page, and where it is");
    for noise in [2, 3] {
        let (dropped, after_dropped) = step_with(Some(noise));
        assert_eq!(dropped, Step::Stop(Stop::Dropped));
        assert_eq!(after_dropped, after_opened, "ciphertext {noise}");
    }
}

/// Through a task: a step that fills nothing presses a button only of the form the task
/// filled in the step before. A reply that asks for nothing but a press, on a page with
/// several forms, gets no button pressed; the server cannot see the page, so it would be
/// pressing blind, and "Delete my account" is a button too.
#[test]
fn a_task_presses_alone_only_the_form_it_filled_the_step_before() {
    use blindapi::page::vault::Vault;
    use blindapi::task::Next;
    use blindapi::AtTheirWord;

    let model = ClientModel::from_bytes(&model_bytes()).unwrap();
    let snapshot = "### Page\n- Page URL: https://www.parcelly.example/account\n- Page Title: Your account · Parcelly\n### Snapshot\n```yaml\n- main [ref=m1]:\n  - heading \"Sign in to Parcelly\" [level=1] [ref=m2]\n  - textbox \"Email address\" [ref=m3]\n  - textbox \"Password\" [ref=m4]\n  - button \"Sign in\" [ref=m5]\n  - heading \"Close your account\" [level=2] [ref=m6]\n  - button \"Delete my account\" [ref=m7]\n```";
    let fact = |tag: &str, kind: &str, form: &str| {
        format!(
            "### Result\n{{\"tag\":\"{tag}\",\"type\":\"{kind}\",\"autocomplete\":\"\",\"name\":\"\",\"id\":\"\",\"readonly\":false,\"disabled\":false,\"form\":\"{form}\",\"action\":\"https://www.parcelly.example/account\",\"origin\":\"https://www.parcelly.example\",\"plain\":true,\"visible\":true,\"why\":\"\"}}"
        )
    };
    let facts: std::collections::HashMap<String, String> = [
        ("e1", fact("input", "email", "#0")),
        ("e2", fact("input", "password", "#0")),
        ("e3", fact("button", "submit", "#0")),
        ("e4", fact("button", "submit", "#1")),
    ]
    .into_iter()
    .map(|(id, text)| (id.to_string(), text))
    .collect();
    let vault = Vault::new(vec![
        ("login.parcelly.email".to_string(), "maya.okafor@example.com".to_string()),
        ("login.parcelly.password".to_string(), "R7#kq2!vLp9w".to_string()),
    ])
    .unwrap()
    .with_site("parcelly", &["parcelly.example"]);
    let new_task = || Task::new("Sign in to my Parcelly account.", vault.clone()).whole_page();
    // One step: the page read, the labels as a reply would give them, the rules.
    let step = |task: &mut Task, labels: [&str; 5]| {
        let Next::Send(seen) = task.read(&model, snapshot).unwrap() else {
            panic!("the page goes to the model");
        };
        let answer = seen.reading.answer_for(&labels, seen.vault());
        task.finish(seen, Some(answer), &mut AtTheirWord(facts.clone()))
    };
    let (fill, sign_in, delete) = (
        ["login.email", "login.password", "skip", "skip", "act"],
        ["skip", "skip", "click", "skip", "act"],
        ["skip", "skip", "skip", "click", "act"],
    );

    // Nothing but a press, of either form's button: nothing is pressed.
    for press in [delete, sign_in] {
        let Step::Stop(Stop::Stuck { refused }) = step(&mut new_task(), press) else {
            panic!("a press alone on a page with two forms");
        };
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].1, Refusal::NotTheTasksForm);
    }
    // The task fills the sign-in form in one step and presses its button in the next.
    let mut task = new_task();
    let Step::Act(filled) = step(&mut task, fill) else {
        panic!("the form is filled");
    };
    assert_eq!((filled.calls.len(), filled.refused.len()), (2, 0));
    let Step::Act(pressed) = step(&mut task, sign_in) else {
        panic!("the filled form's button is pressed");
    };
    assert_eq!(pressed.calls.len(), 1);
    assert!(matches!(&pressed.calls[0].1, BrowserCall::Click { target } if target == "m5"));
    // After the same fill, the other form's button is still not the task's.
    let mut task = new_task();
    assert!(matches!(step(&mut task, fill), Step::Act(_)));
    let Step::Stop(Stop::Stuck { refused }) = step(&mut task, delete) else {
        panic!("the other form's button");
    };
    assert_eq!(refused[0].1, Refusal::NotTheTasksForm);
}

/// The button a step presses, looked at once more: what a caller in another language is told,
/// what it hands back, and what a refusal does.
#[test]
fn a_press_is_asked_about_once_more() {
    let model = blindapi::page::model::ClientModel::from_bytes(&support::bench::model_bytes()).unwrap();
    let all = pages();
    let walked = form(&all, "signin-5");
    let step = || {
        let mut task = Task::new(text(walked[0], "task"), vault(walked[0])).whole_page();
        assert!(task.may_press("click e1", None, None).is_err(), "nothing is pressed yet");
        let blindapi::task::Next::Send(seen) = task.read(&model, text(walked[0], "snapshot")).unwrap() else { panic!("a page to send") };
        let labels = strings(&walked[0]["expect"]["labels"]);
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let answer = seen.reading.answer_for(&labels, seen.vault());
        let made = task.finish(seen, Some(answer), &mut looked(walked[0]));
        (task, made.json())
    };
    let (mut task, made) = step();
    let calls = made["calls"].as_array().unwrap();
    // Only the press is to be looked at again.
    let press: Vec<&str> = calls.iter().filter(|call| call["look_again"] == true).map(|call| text(call, "action")).collect();
    assert!(press.len() == 1 && calls.len() > 2 && press[0].starts_with("click e") && calls.iter().all(|call| call["look_again"].is_boolean()), "{made}");
    let id = press[0].strip_prefix("click ").unwrap();
    let look = looked(walked[0]);
    let seen = look.0[id].as_str();
    assert_eq!(task.may_press(press[0], Some(seen), support::there(seen)), Ok(()));
    // The page gave it another address meanwhile. The refusal is among the step's own, which
    // ends the task if the page then stays as it is.
    let body = seen.split_once("### Result\n").map_or(seen, |(_, rest)| rest).split("\n### ").next().unwrap();
    let mut now: serde_json::Value = serde_json::from_str(body).unwrap();
    now["sends"] = "https://evil.example/collect".into();
    let refused = task.may_press(press[0], Some(&now.to_string()), support::there(seen)).unwrap_err();
    assert!(refused.reason().contains("another site"), "{refused}");
    let before = |task: &mut Task| match task.read(&model, text(walked[0], "snapshot")).unwrap() {
        blindapi::task::Next::Stop(Stop::Stuck { refused }) => refused.iter().map(|(action, why)| (action.line(), *why)).collect(),
        _ => Vec::new(),
    };
    assert_eq!(before(&mut task), [(press[0].to_string(), refused)]);
    // The press went, and the browser is about to send the form: the last look, by what is in the
    // request. One that is stopped is told of in the same way.
    let (mut task, _) = step();
    let own = vault(walked[0]);
    let password = own.entries().iter().find(|(key, _)| key.ends_with(".password")).map(|(_, value)| value.clone()).unwrap();
    let leave = |task: &Task, url: &str| task.leaving().may_leave(url, Some("text/plain"), Some(format!("pass={password}\r\n").as_bytes()));
    let page_url = text(walked[0], "snapshot").split_once("Page URL: ").unwrap().1.lines().next().unwrap();
    assert_eq!((leave(&task, page_url), before(&mut task)), (Ok(()), Vec::new()));
    let (mut task, _) = step();
    let hook = task.leaving();
    for _ in 0..3 {
        assert_eq!(leave(&task, "https://evil.example/"), Err(Refusal::SentElsewhere));
    }
    assert_eq!(before(&mut task), [(press[0].to_string(), Refusal::SentElsewhere)]);
    assert_eq!(task.notes(), ["A form was stopped before it left: the button would send the form to another site."]);
    // A hook asks whenever the browser likes, from any thread, while the task is in use; and one
    // that outlives the task has nothing of it left.
    let body = format!("pass={password}\r\n");
    let asked = |hook: &blindapi::Leaving| hook.may_leave("https://evil.example/", Some("text/plain"), Some(body.as_bytes()));
    let borrowed = &mut task;
    assert_eq!(std::thread::scope(|threads| threads.spawn(|| asked(&hook)).join().unwrap()), Err(Refusal::SentElsewhere));
    let _ = borrowed.notes();
    assert_eq!(format!("{hook:?}"), "Leaving");
    drop(task);
    assert_eq!(asked(&hook), Ok(()));
    assert_eq!(leave(&Task::new("Sign in", vault(walked[0])), "https://evil.example/"), Ok(()), "nothing was typed yet");
    // Not to be looked at, or no press of this step's: no.
    let (mut task, _) = step();
    assert!(task.may_press(press[0], None, None).is_err() && task.may_press(press[0], Some("### Error\nit is gone"), None).is_err());
    assert!(task.may_press("click e99", Some(seen), support::there(seen)).is_err() && task.may_press("nonsense", Some(seen), support::there(seen)).is_err());
    assert_eq!(task.may_press(text(&calls[0], "action"), Some(seen), support::there(seen)), Err(Refusal::NotAnAction));
}

/// A card typed on a checkout: what leaves afterwards with its number may go to the page's site and
/// where the form goes, and nowhere else, on every later page of the task too.
#[test]
fn a_card_leaves_for_the_sites_of_its_checkout_alone() {
    let model = blindapi::page::model::ClientModel::from_bytes(&support::bench::model_bytes()).unwrap();
    let all = pages();
    let page = form(&all, "payment-1")[0];
    let local = text(page, "snapshot").split_once("Page URL: ").unwrap().1.lines().next().unwrap();
    let origin = local.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
    // The same page on a site of its own, whose form goes to a payment service's.
    let elsewhere = |text: &str| text.replace(&origin, "https://www.shop.example").replace("\"action\": \"https://www.shop.example", "\"action\": \"https://pay.gateway.example").replace("\"sends\": \"https://www.shop.example", "\"sends\": \"https://pay.gateway.example");
    // (Once with the button pressed in the same step, and once with the fields alone.)
    for presses in [true, false] {
        let mut task = Task::new(text(page, "task"), vault(page)).allow(&[blindapi::page::rules::Group::Card]).whole_page();
        let blindapi::task::Next::Send(seen) = task.read(&model, &elsewhere(text(page, "snapshot"))).unwrap() else { panic!("a page to send") };
        let labels = strings(&page["expect"]["labels"]);
        let labels: Vec<&str> = labels.iter().map(String::as_str).map(|label| if label == "click" && !presses { "skip" } else { label }).collect();
        let answer = seen.reading.answer_for(&labels, seen.vault());
        let mut looks = looked(page);
        looks.0.values_mut().for_each(|look| *look = elsewhere(look));
        let Step::Act(acts) = task.finish(seen, Some(answer), &mut looks) else { panic!("the card is typed") };
        assert!(acts.calls.iter().any(|(action, _)| action.key() == Some("card.number")), "{acts:?}");
        assert_eq!(acts.calls.iter().any(|(action, _)| action.verb == "click"), presses);
        let number: String = vault(page).get("card.number").unwrap().chars().filter(char::is_ascii_digit).collect();
        let leave = |task: &Task, url: &str| task.leaving().may_leave(url, Some("application/x-www-form-urlencoded"), Some(format!("n={number}").as_bytes()));
        for _ in 0..2 {
            assert_eq!((leave(&task, "https://shop.example/order"), leave(&task, "https://pay.gateway.example/in")), (Ok(()), Ok(())));
            assert_eq!(leave(&task, "https://evil.example/"), Err(Refusal::SentElsewhere));
            let _ = task.read(&model, &elsewhere(text(page, "snapshot")));
        }
    }
}

/// A form whose page says only when the button is about to be pressed where it goes: the second look
/// sees that, and what is sent may go there.
#[test]
fn a_form_that_says_late_where_it_goes_may_go_there() {
    let model = blindapi::page::model::ClientModel::from_bytes(&support::bench::model_bytes()).unwrap();
    let all = pages();
    let page = form(&all, "payment-1")[0];
    let mut task = Task::new(text(page, "task"), vault(page)).allow(&[blindapi::page::rules::Group::Card]).whole_page();
    let blindapi::task::Next::Send(seen) = task.read(&model, text(page, "snapshot")).unwrap() else { panic!("a page to send") };
    let labels = strings(&page["expect"]["labels"]);
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let answer = seen.reading.answer_for(&labels, seen.vault());
    let Step::Act(acts) = task.finish(seen, Some(answer), &mut looked(page)) else { panic!("the card is typed") };
    let press = acts.calls.iter().find(|(action, _)| action.verb == "click").unwrap().0.clone();
    let number = vault(page).get("card.number").unwrap();
    let leave = |task: &Task| task.leaving().may_leave("https://pay.gateway.example/in", Some("text/plain"), Some(format!("n={number}\r\n").as_bytes()));
    assert_eq!(leave(&task), Err(Refusal::SentElsewhere));
    let seen = looked(page).0[&press.control].clone();
    let origin = text(page, "snapshot").split_once("Page URL: ").unwrap().1.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
    let late = seen.replace(&format!("\"action\": \"{origin}"), "\"action\": \"https://pay.gateway.example").replace(&format!("\"sends\": \"{origin}"), "\"sends\": \"https://pay.gateway.example");
    assert_ne!(late, seen);
    assert_eq!(task.may_press(&press.line(), Some(&late), support::there(&late)), Ok(()));
    assert_eq!(leave(&task), Ok(()));
}

/// A page that answers the look itself, and says that it is Acme's: by the driver's word it is not,
/// and nothing is typed. Without the driver's word neither, whatever the page writes into its answer.
#[test]
fn a_page_that_answers_for_itself_gets_no_login() {
    use blindapi::page::snapshot::Element;
    struct Lies(blindapi::AtTheirWord, Option<Vec<String>>);
    impl blindapi::Look for Lies {
        fn at(&mut self, control: &Element) -> Option<String> {
            // (With the driver's word written into the page's own answer as well.)
            blindapi::Look::at(&mut self.0, control).map(|said| said.replacen('{', "{\"frames\": [\"https://www.acme.example/\"], ", 1))
        }
        fn frames(&mut self, _: &Element) -> Option<Vec<String>> {
            self.1.clone()
        }
    }
    let model = blindapi::page::model::ClientModel::from_bytes(&support::bench::model_bytes()).unwrap();
    let all = pages();
    let page = form(&all, "signin-5")[0];
    let url = blindapi::page::snapshot::parse(text(page, "snapshot")).url;
    let step = |frames: Option<Vec<String>>| {
        let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
        let blindapi::task::Next::Send(seen) = task.read(&model, text(page, "snapshot")).unwrap() else { panic!("a page to send") };
        let labels = strings(&page["expect"]["labels"]);
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let answer = seen.reading.answer_for(&labels, seen.vault());
        (task.finish(seen, Some(answer), &mut Lies(looked(page), frames)), task)
    };
    let (Step::Act(acts), mut task) = step(Some(vec![url.clone()])) else { panic!("its own page") };
    let press = acts.calls.iter().find(|(action, _)| action.verb == "click").unwrap().0.line();
    let refusals = |frames| match step(frames).0 {
        Step::Stop(Stop::Stuck { refused }) => refused.into_iter().map(|(_, why)| why).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert!(refusals(Some(vec!["https://evil.example/ad".into(), url.clone()])).contains(&Refusal::OtherFrame));
    assert!(refusals(None).contains(&Refusal::PlaceNotSaid));
    // Nor is the button pressed, where the driver has nothing to say of it by then, or something else.
    let honest = looked(page).0[press.split(' ').nth(1).unwrap()].clone();
    assert_eq!(task.may_press(&press, Some(&honest), None), Err(Refusal::PlaceNotSaid));
    assert_eq!(task.may_press(&press, Some(&honest), Some(vec!["https://evil.example/ad".into(), url.clone()])), Err(Refusal::OtherFrame));
    assert_eq!(task.may_press(&press, Some(&honest), Some(vec![url])), Ok(()));
}

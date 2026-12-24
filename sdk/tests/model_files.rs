//! Which client model files a device reads (`model_files.rs`): the table's and no others,
//! against a server that hands out one of its own, for every model and at every place a file
//! is taken.

mod support;

use blindapi::class::MODELS;
use blindapi::crypto::{Chain, Secret};
use blindapi::model_files::{hold_to_the_table, MODEL_FILES};
use blindapi::{Class, Error, Store, Tally};
use serde_json::{json, Value};
use support::encoder::fixtures;
use support::fake::Fake;
use support::shared::{program, Shared};
use support::texts::text_support::Set;

/// A made-up file for each model: one its reader takes, and that is not in the table.
fn made_up(model: &str) -> Vec<u8> {
    match model {
        "scribe" => support::bench::model_bytes(),
        "tacet" | "tacet-fast" => Set::Tacet.model_bytes(),
        "heron" | "heron-fast" => Set::HeronBothWays.model_bytes(),
        _ => fixtures::model_bytes("p64"),
    }
}

fn params() -> String {
    support::chain(4, 1, 2, "")
}

fn update(refused: Result<impl std::fmt::Debug, Error>, at: &str) {
    let Err(Error::Release(why)) = &refused else { panic!("{at}: {refused:?}") };
    assert!(why.starts_with("This model needs a newer version of blindapi. Please update."), "{at}: {why}");
}

/// A first set-up. Whatever the server calls its file, nothing is fetched, made or sent.
#[test]
fn a_file_that_is_not_in_the_table_gets_no_device_set_up() {
    for (model, class, _) in MODELS {
        let known = MODEL_FILES.iter().find(|(release, _)| release.rsplit_once('-').unwrap().0 == model).unwrap();
        type Lie = Box<dyn Fn(&mut Value)>;
        let lies: [(&str, String, Lie); 4] = [
            // Its own file, under the name of a release there is, and under a new one.
            ("another file", known.0.to_string(), Box::new(|_| {})),
            ("a new release", format!("{model}-99"), Box::new(|_| {})),
            // The hash of the right file with a name it is not the file of.
            ("the hash of another release", format!("{model}-99"), Box::new(|body| body["client_model"]["sha256"] = json!(known.1))),
            // The right name and hash, and another file: only then is one fetched.
            ("a file that is not what it is said to be", known.0.to_string(), Box::new(|body| body["client_model"]["sha256"] = json!(known.1))),
        ];
        for (lie, release, says) in lies {
            let at = format!("{model}, {lie}");
            let fake = Fake::new(&release, &params(), made_up(model));
            *fake.state.borrow_mut().rewrite.borrow_mut() = Some(Box::new(move |body| {
                if body.get("client_model").is_some() {
                    says(body);
                }
            }));
            let store = Shared::default();
            hold_to_the_table(true);
            let ended = program(&fake, &store, Some(model)).set_up(|_| {});
            hold_to_the_table(false);
            let fetched = fake.log().iter().any(|call| call.contains("GET/model"));
            if lie.starts_with("a file") {
                assert!(fetched && matches!(&ended, Err(Error::Release(why)) if why.contains("not the file the release names")), "{at}: {ended:?}");
            } else {
                update(ended, &at);
                assert_eq!(fake.log(), ["GET /api/blindapi/release/"], "{at}");
            }
            assert!(!store.names().iter().any(|name| name.contains("secret") || name.contains("client-model")), "{at}: {:?}", store.names());
            assert!(!fake.log().iter().any(|call| call.starts_with("POST")), "{at}: no key and no session was asked for");
        }
        assert!(Class::of(model) == Some(class));
    }
}

/// A device that works. The service publishes a file of its own under the next number, or moves
/// the model to later parameters with it; or the file that is here was put there by something
/// else. Every way in is closed, and no page or text goes.
#[test]
fn a_file_that_is_not_in_the_table_is_not_gone_on_to() {
    let later = support::chain(5, 1, 2, "");
    blindapi::crypto::chain::allow_made_up_at(&later, 1);
    for (model, class, _) in MODELS {
        // Amber releases nothing for a file without its rule, which the made-up one has not.
        if model == "amber" {
            continue;
        }
        let fake = Fake::new(&format!("{model}-1"), &params(), made_up(model));
        let store = Shared::default();
        let device = || program(&fake, &store, Some(model));
        device().set_up(|_| {}).unwrap();
        // A request that would go through, but for the file: each with the session as it is now.
        let all = support::pages();
        let page = support::form(&all, "signin-5")[0];
        let labels = support::encoder::Bench::new("p64").labels();
        let texts = if model.starts_with("heron") { Set::HeronBothWays } else { Set::Tacet }.texts();
        // (Another text each time: one that got no usable reply is not sent again.)
        let next = std::cell::Cell::new(0);
        let ask = |device: &mut blindapi::Device<&Fake, Shared>| {
            let session = device.current_session().unwrap().unwrap_or_else(|| program(&fake, &store, Some(model)).session(|_| {}).unwrap());
            match model {
                "scribe" => {
                    let mut task = blindapi::Task::new(support::text(page, "task"), support::vault(page)).whole_page();
                    device.step(&session, &mut task, support::text(page, "snapshot"), &mut support::looked(page)).map(drop)
                }
                "cascade" | "cascade-fast" => device.teach(&session, "support", &labels, |_| {}).map(drop),
                _ => device.text(&session, support::text(&texts["texts"][2 + next.replace(next.get() + 1)], "text"), |_| {}).map(drop),
            }
        };
        // (It gets as far as a page of ciphertexts, which no answerer here answers.)
        *fake.answerer.borrow_mut() = Box::new(|_| b"no reply".to_vec());
        let mark = fake.log().len();
        let _ = ask(&mut device());
        assert!(fake.since(mark).iter().any(|call| call.contains("PUT")), "{model}: the request is one that goes");
        // (What came back opened to nothing, which is counted: the key is as new again.)
        let count = support::count_name_in(&store, class, &params());
        store.clone().put(&count, &Tally::default().to_bytes()).unwrap();
        let nothing_went = |mark: usize, at: &str| assert!(!fake.since(mark).iter().any(|call| call.contains("/pages/") || call.contains("PUT")), "{model}, {at}");

        // Its own file is not in the table: put there by hand, or by a library that had none.
        let mark = fake.log().len();
        hold_to_the_table(true);
        update(ask(&mut device()), &format!("{model}, the file here"));
        update(device().check_text("Call Dana."), &format!("{model}, a check"));
        nothing_went(mark, "the file here");
        hold_to_the_table(false);

        // The session is with a release whose file is not. (The device has its keys ready, with
        // a file it is let have.)
        let mut ready = device();
        ready.load().unwrap();
        fake.state.borrow_mut().release = format!("{model}-2");
        fake.state.borrow_mut().knobs.names_release = Some(format!("{model}-2"));
        let mark = fake.log().len();
        hold_to_the_table(true);
        update(ask(&mut ready), &format!("{model}, a newer release"));
        assert!(!fake.since(mark).iter().any(|call| call.contains("GET/model")), "{model}");
        nothing_went(mark, "a newer release");

        // And one on later parameters, which a key would be renewed for.
        fake.state.borrow_mut().params = later.as_bytes().to_vec();
        let mark = fake.log().len();
        update(device().renew(true, |_| {}), &format!("{model}, a renewal"));
        update(device().moved_on(), &format!("{model}, asking whether there is one"));
        update(device().set_up(|_| {}), &format!("{model}, a set-up"));
        hold_to_the_table(false);
        nothing_went(mark, "later parameters");
        let secrets = store.names().into_iter().filter(|name| name.starts_with("secret-")).count();
        assert_eq!(secrets, 1, "{model}: no key was drawn for it");
    }
}

/// The keys anybody makes with the library alone are made with a file of the table too.
#[test]
fn no_keys_are_made_ready_with_another_file() {
    let secret = Secret::fresh(Chain::parse(&params()).unwrap().n);
    blindapi::crypto::chain::allow_made_up(&params());
    for held in [false, true] {
        hold_to_the_table(held);
        let tagger = blindapi::Keys::new(Class::Actions, &params(), &made_up("scribe"), &secret);
        let encoder = blindapi::vectors::EncoderKeys::new(Class::of("cascade").unwrap(), &params(), &made_up("cascade"), &secret);
        assert_eq!((tagger.is_err(), encoder.is_err()), (held, held));
    }
    hold_to_the_table(false);
}

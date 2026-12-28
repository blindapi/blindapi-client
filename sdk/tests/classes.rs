//! One secret key for a class of model, held on the device
//! against a server that does the opposite of what the protocol says. A class's key seals
//! and opens for that class and for no other, whatever the caller or the server hands
//! over; the class is the library's to say and nothing a server sends changes it; a device
//! from before keys belonged to a class gives its one key to one class.
//!
//! `text_flow.rs` has the honest path: a model of another class gets a key and a bundle of
//! its own, and one of the same class shares.

mod support;
#[path = "../../text/tests/support/mod.rs"]
mod text_support;

use blindapi::crypto::{Chain, Sealer, Secret};
use blindapi::store::{self, Memory};
use blindapi::task::Next;
use blindapi::{Class, Device, Error, Keys, Progress, Store, Task, TextTask};
use std::sync::Arc;
use support::bench::{model_bytes, Bench};
use support::fake::{self, Fake};
use support::{chain, form, looked, pages, text, vault};
use text_support::Set;

fn signed_in<'a>(fake: &'a Fake, memory: &'a mut Memory, model: &str) -> Device<&'a Fake, &'a mut Memory> {
    let mut device = Device::new(fake::BASE, fake, memory).unwrap().for_model(model);
    device.sign(blindapi::Token::new(fake::TOKEN));
    device
}

/// A service with the form model and the text model in service on one chain.
fn both() -> Bench {
    let bench = Bench::new();
    let text_model = Set::Tacet.model_bytes();
    let also = ("tacet-1".to_string(), text_model);
    bench.fake.state.borrow_mut().others.insert("tacet".into(), also);
    bench
}

fn secrets(memory: &Memory) -> Vec<String> {
    let kept = memory.names().into_iter();
    kept.filter(|name| name.starts_with("secret-"))
        .map(str::to_string)
        .collect()
}

/// The keys of one class seal nothing and open nothing for another: not a page under the
/// text models' key, not a text under the form model's, and not a reply, however it was
/// made. This is the library's own rule and no server is in it.
#[test]
fn a_classes_keys_seal_and_open_for_that_class_alone() {
    let params = chain(4, 1, 2, "");
    let parsed = Arc::new(Chain::parse(&params).unwrap());
    let secret = Secret::fresh(parsed.n);
    let (forms, texts) = (model_bytes(), Set::Tacet.model_bytes());
    let all = pages();
    let page = form(&all, "signin2-6")[0];

    // A page, read as a step reads it.
    let actions = Keys::new(Class::Actions, &params, &forms, &secret).unwrap();
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    let Next::Send(seen) = task.read(&actions.model, text(page, "snapshot")).unwrap() else {
        panic!("the page is one to send");
    };
    let sealed = actions.seal(&seen).unwrap();
    let sent = sealed.ciphertexts;

    // The same secret key and the same model file, said to be the text models' class: no
    // page is sealed with it. (A device never has one key under two classes; the keys are
    // made so here to show that it is the class that is asked, not the bytes.)
    let spans = Keys::new(Class::Spans, &params, &forms, &secret).unwrap();
    for refused in [
        spans.seal(&seen).err(),
        spans.seal_rows(vec![vec![0.0; 32768]]).err(),
        spans.seal_streams(vec![vec![0.0; 32768]], false).err(),
    ] {
        let Some(Error::Unusable(why)) = refused else {
            panic!("a page was sealed under the text models' key");
        };
        assert!(why.contains("`actions`") && why.contains("`spans`"), "{why}");
    }
    // Nor a text's windows with the form model's keys.
    assert!(matches!(
        actions.seal_streams(vec![vec![0.0; 32768]], true),
        Err(Error::Unusable(_))
    ));

    // A reply that is a true answer to the page, sealed by whoever holds the key: under the
    // form model's keys it opens; said to be another class's it opens to nothing, though
    // the key is the very one that would open it.
    let sealer = Sealer::new(parsed.clone(), &secret).unwrap();
    let mut reply = Vec::new();
    for _ in 0..2 * sent {
        sealer.seal(&vec![0.25; 32768]).unwrap().write(&mut reply).unwrap();
    }
    assert!(actions.open_rows(Class::Actions, sent, &reply).is_some());
    assert!(actions.open_rows(Class::Spans, sent, &reply).is_none());
    assert!(actions.open_rows(Class::Embeddings, sent, &reply).is_none());
    assert!(spans.open_rows(Class::Actions, sent, &reply).is_none());
    assert!(spans.open(&seen, sent, &reply).is_none());
    // And ciphertexts under the form model's key handed back as the reply to a text (what a
    // server would do to have a page read out as spans): the text models' key is another
    // secret, so they open to noise there, are no tag scores, and the text stays unchecked.
    let other = Secret::fresh(parsed.n);
    let text_keys = Keys::new(Class::Spans, &params, &texts, &other).unwrap();
    // A text of the fixture's: the model file here is cut down to the tokens of those.
    let fixture = Set::Tacet.texts();
    let said = fixture["texts"][2]["text"].as_str().unwrap();
    let mut reading = TextTask::new(&text_keys.model, said).unwrap();
    assert!(reading.next(&text_keys).unwrap().is_some());
    let mut under_the_forms_key = Vec::new();
    for _ in 0..2 {
        sealer.seal(&vec![0.25; 32768]).unwrap().write(&mut under_the_forms_key).unwrap();
    }
    reading.take(&text_keys, &under_the_forms_key);
    assert!(!reading.found(&text_keys).unchecked.is_empty());

    // A text, with keys said to be the form model's: no window is sealed, and a reply
    // handed to it leaves the whole text unchecked.
    let mut reading = TextTask::new(&text_keys.model, said).unwrap();
    let wrong = Keys::new(Class::Actions, &params, &texts, &other).unwrap();
    assert!(matches!(reading.next(&wrong), Err(Error::Unusable(_))));
    let window = reading.next(&text_keys).unwrap().unwrap();
    reading.take(&wrong, &window.body);
    assert!(!reading.found(&text_keys).unchecked.is_empty());
    let _ = sealed;
}

/// The same from a device: one set up for the text model does not take a step on a page,
/// and one set up for the form model does not read a text. Nothing is sent either way.
#[test]
fn a_device_makes_no_request_of_another_class_than_its_models() {
    let bench = both();
    let mut memory = Memory::new();
    let all = pages();
    let page = form(&all, "signin2-6")[0];

    let mut texts = signed_in(&bench.fake, &mut memory, "tacet");
    texts.set_up(|_| {}).unwrap();
    let session = texts.session(|_| {}).unwrap();
    let mark = bench.fake.log().len();
    let mut task = Task::new(text(page, "task"), vault(page)).whole_page();
    let refused = texts.step(&session, &mut task, text(page, "snapshot"), &mut looked(page));
    assert!(refused.is_err(), "a page went out under the text models' key");
    assert_eq!(bench.fake.since(mark), Vec::<String>::new());
    texts.end(&session).unwrap();
    drop(texts);

    let mut forms = signed_in(&bench.fake, &mut memory, "scribe");
    forms.set_up(|_| {}).unwrap();
    let session = forms.session(|_| {}).unwrap();
    let mark = bench.fake.log().len();
    assert!(forms.text(&session, "Call Dana Whitfield on 415 555 0142.", |_| {}).is_err());
    assert_eq!(bench.fake.since(mark), Vec::<String>::new());
    // Two classes, two keys, and neither is the other.
    drop(forms);
    let kept = secrets(&memory);
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert_ne!(memory.get(&kept[0]).unwrap(), memory.get(&kept[1]).unwrap());

    // What the store holds is held to the model too: a note under the text model's name
    // that says it is the form model's release (written there by anything at all) does not
    // put the form model's key in the hands of a device for texts.
    let forms_note = memory.get("scribe-release.json").unwrap().unwrap();
    memory.put("tacet-release.json", &forms_note).unwrap();
    let mut texts = signed_in(&bench.fake, &mut memory, "tacet");
    assert!(matches!(texts.load(), Err(Error::Unusable(why)) if why.contains("`actions`")));
}

/// A server that lies about classes. It says a model's keys are another class's; it answers
/// for another model than the one asked for; it keeps no classes apart and hands one
/// class's bundle to another. The device goes by its own table every time.
#[test]
fn a_server_that_lies_about_a_class_changes_no_key() {
    // The text model's release says its keys are the form model's class, which would have
    // the device send texts under the key that guards pages. Refused, and nothing made.
    let bench = both();
    let mut memory = Memory::new();
    signed_in(&bench.fake, &mut memory, "scribe").set_up(|_| {}).unwrap();
    let before = memory.names().join(" ");
    bench.fake.state.borrow_mut().knobs.class_stated = Some("actions".into());
    let mut device = signed_in(&bench.fake, &mut memory, "tacet");
    let mark = bench.fake.log().len();
    let refused = device.set_up(|_| {});
    assert!(matches!(&refused, Err(Error::Release(why)) if why.contains("`actions`") && why.contains("`spans`")), "{refused:?}");
    assert_eq!(bench.fake.since(mark), ["GET /api/blindapi/release/"]);
    drop(device);
    assert_eq!(memory.names().join(" "), before, "nothing was fetched, made or kept");
    // The form model's own release, said to be the text models' class: refused the same way.
    bench.fake.state.borrow_mut().knobs.class_stated = Some("spans".into());
    assert!(matches!(
        signed_in(&bench.fake, &mut memory, "scribe").set_up(|_| {}),
        Err(Error::Release(_))
    ));
    bench.fake.state.borrow_mut().knobs.class_stated = None;

    // Asked for the text model, the server answers with the form model's release: the
    // device would take a form model's files for texts. Refused before anything is fetched.
    bench.fake.state.borrow_mut().knobs.release_of = Some("scribe".into());
    let mut device = signed_in(&bench.fake, &mut memory, "tacet");
    let mark = bench.fake.log().len();
    let refused = device.set_up(|_| {});
    assert!(matches!(&refused, Err(Error::Release(why)) if why.contains("not the model that was asked for")), "{refused:?}");
    assert_eq!(bench.fake.since(mark), ["GET /api/blindapi/release/"]);
    drop(device);
    assert_eq!(memory.names().join(" "), before);
    bench.fake.state.borrow_mut().knobs.release_of = None;

    // A server that keeps no classes apart: asked for the account's bundle of the text
    // models' class, it hands over the form model's. The device knows its own bundles by the
    // ids it noted for each class, so it takes that one for nothing: the text model gets a
    // key of its own and a bundle made from it.
    // (A server from before classes is one from before several devices too: it replaces what it holds.)
    bench.fake.state.borrow_mut().knobs.one_bundle_for_all = true;
    bench.fake.state.borrow_mut().knobs.no_alongside = true;
    let forms_bundle = bench.fake.current_id().unwrap();
    let forms_keys = bench.fake.bundle().unwrap();
    let mut device = signed_in(&bench.fake, &mut memory, "tacet");
    let mut told = Vec::new();
    device.set_up(|progress| told.push(progress)).unwrap();
    assert!(told.contains(&Progress::SecretMade), "{told:?}");
    assert!(told.iter().any(|p| matches!(p, Progress::Uploading { sent, of } if sent == of)), "{told:?}");
    // It was told, before a byte went, whose keys such a server would put these in place of.
    assert!(told.contains(&Progress::Replaces(forms_bundle.clone())), "{told:?}");
    drop(device);
    assert_ne!(bench.fake.current_id().unwrap(), forms_bundle);
    assert_ne!(bench.fake.bundle().unwrap(), forms_keys);
    let kept = secrets(&memory);
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert_ne!(memory.get(&kept[0]).unwrap(), memory.get(&kept[1]).unwrap());
    // The form model's key was read for nothing in this: it is where it was, as it was.
    let forms_secret = memory.get(&support::secret_name(&bench.params)).unwrap().unwrap();
    let spans_secret = memory
        .get(&support::secret_name_in(Class::Spans, &bench.params))
        .unwrap()
        .unwrap();
    assert_ne!(forms_secret, spans_secret);
}

/// A device set up before keys belonged to a class has one key for a set of parameters and
/// the note of its one bundle under the plain name. The key goes, once, to the class its own
/// notes say it was used for: the form model's if the device was ever set up for it, else
/// the class of its one model. Every other class makes a key of its own. With nothing to
/// say whose it was, the key is left where it is and never read.
#[test]
fn a_device_from_before_classes_gives_its_one_key_to_one_class() {
    let bench = both();
    let params = bench.params.clone();
    let before_classes = store::secret_name_before_classes(Chain::parse(&params).unwrap().secret_id());
    // Such a device, set up for `first` and then also for `more`: one key, and one bundle
    // noted under the plain name.
    let left_by_an_earlier_version = |first: &str, more: &[&str]| {
        let mut memory = Memory::new();
        signed_in(&bench.fake, &mut memory, first).set_up(|_| {}).unwrap();
        let class = Class::of(first).unwrap();
        let name = store::secret_name(class, Chain::parse(&params).unwrap().secret_id());
        let secret = memory.get(&name).unwrap().unwrap();
        memory.remove(&name).unwrap();
        memory.put(&before_classes, &secret).unwrap();
        let note = store::of_class(class, store::UPLOAD);
        let upload = memory.get(&note).unwrap().unwrap();
        memory.remove(&note).unwrap();
        memory.put(store::UPLOAD, &upload).unwrap();
        // The other models' files, as an earlier device kept them: fetched, and no key made.
        for model in more {
            for file in [store::RELEASE, store::PARAMS, store::CLIENT_MODEL] {
                let kept = memory.get(&format!("{first}-{file}")).unwrap().unwrap();
                let kept = match file == store::RELEASE {
                    true => String::from_utf8(kept).unwrap().replace(first, model).into_bytes(),
                    false => kept,
                };
                memory.put(&format!("{model}-{file}"), &kept).unwrap();
            }
        }
        (memory, secret)
    };
    let set_up = |memory: &mut Memory, model: &str| {
        let mut device = signed_in(&bench.fake, memory, model);
        let mut told = Vec::new();
        device.set_up(|progress| told.push(progress)).unwrap();
        told
    };
    let made = |told: &[Progress]| told.contains(&Progress::SecretMade);
    let name_in = |class| support::secret_name_in(class, &params);

    // Set up for the form model and the text model, the text model first to come back: the
    // key is the form model's, whoever asks, so the text model makes its own and the form
    // model then finds its key and its bundle with nothing made or sent.
    let (mut memory, secret) = left_by_an_earlier_version("scribe", &["tacet"]);
    bench.fake.turn_to("actions");
    let forms_bundle = bench.fake.current_id().unwrap();
    assert!(made(&set_up(&mut memory, "tacet")));
    assert_eq!(memory.get(&name_in(Class::Actions)).unwrap().unwrap(), secret);
    assert_ne!(memory.get(&name_in(Class::Spans)).unwrap().unwrap(), secret);
    assert_eq!(memory.get(&before_classes).unwrap(), None);
    assert!(memory.get(store::UPLOAD).unwrap().is_none() && memory.get("actions-upload.json").unwrap().is_some());
    let mark = bench.fake.log().len();
    assert_eq!(set_up(&mut memory, "scribe"), [Progress::Release("scribe-1".into()), Progress::Ready]);
    assert!(!bench.fake.since(mark).iter().any(|call| call.starts_with("POST") && call.contains("bundles")));
    bench.fake.turn_to("actions");
    assert_eq!(bench.fake.current_id().unwrap(), forms_bundle);
    assert_eq!(secrets(&memory).len(), 2);

    // Set up for the text model alone: the key is that class's, and the form model, new to
    // the device, makes its own.
    let (mut memory, secret) = left_by_an_earlier_version("tacet", &[]);
    assert!(!made(&set_up(&mut memory, "tacet")));
    assert_eq!(memory.get(&name_in(Class::Spans)).unwrap().unwrap(), secret);
    assert!(made(&set_up(&mut memory, "scribe")));
    assert_ne!(memory.get(&name_in(Class::Actions)).unwrap().unwrap(), secret);

    // Nothing says what the key was used for (no note of any release): it is left where it
    // is, and no class reads it.
    let (mut memory, secret) = left_by_an_earlier_version("tacet", &[]);
    for note in ["tacet-release.json", "tacet-params.txt", "tacet-client-model.bin"] {
        memory.remove(note).unwrap();
    }
    assert!(made(&set_up(&mut memory, "scribe")));
    assert_eq!(memory.get(&before_classes).unwrap().unwrap(), secret, "left as it is");
    assert_ne!(memory.get(&name_in(Class::Actions)).unwrap().unwrap(), secret);
    assert_eq!(memory.get(&name_in(Class::Spans)).unwrap(), None);
}

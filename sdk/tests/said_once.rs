//! What a set-up says while it renews a key it found retired: each line once, in the renewal's own
//! words, and why it began at WARNING. (The reason was logged twice, once at WARNING and once at INFO,
//! and so was every piece of the upload, the second time as a first set-up's.)

mod support;

use std::sync::Mutex;

use blindapi::Store;

use support::bench::Bench;
use support::shared::{self, Shared};

/// Every record, kept. (A test file of its own: a logger is the program's.)
struct Kept(Mutex<Vec<String>>);

static KEPT: Kept = Kept(Mutex::new(Vec::new()));

impl log::Log for Kept {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        self.0.lock().unwrap().push(format!("{} {} {}", record.level(), record.target(), record.args()));
    }

    fn flush(&self) {}
}

#[test]
fn a_set_up_that_renews_a_key_says_each_line_once() {
    log::set_logger(&KEPT).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    for (how, gone) in [("keys gone, mended", true), ("keys gone, set up by hand", false)] {
        let bench = Bench::new();
        let store = Shared::default();
        shared::program(&bench.fake, &store, None).set_up(|_| {}).unwrap();
        bench.fake.drop_keys(Some("deleted"));
        KEPT.0.lock().unwrap().clear();
        let mut device = shared::program(&bench.fake, &store, None);
        let mut told = Vec::new();
        if gone {
            let Err(blindapi::Error::Refused(refused)) = device.session(|_| {}) else { panic!("{how}") };
            assert_eq!(device.mend(&refused.code), Ok(blindapi::Mend::SendKeys));
            device.set_up_by_itself(|progress| told.push(progress)).unwrap();
        } else {
            device.set_up(|progress| told.push(progress)).unwrap();
        }
        let said: Vec<String> = KEPT.0.lock().unwrap().iter().filter(|line| line.contains(" blindapi::setup ")).cloned().collect();
        let text = |line: &String| line.splitn(3, ' ').nth(2).unwrap().to_string();
        let mut seen = std::collections::BTreeSet::new();
        for line in &said {
            assert!(seen.insert(text(line)), "{how}: said twice: {line}\n{said:#?}");
        }
        assert_eq!(said.iter().filter(|line| line.contains("You deleted the keys")).collect::<Vec<_>>().len(), 1, "{how}: {said:#?}");
        assert!(said.iter().any(|line| line.starts_with("WARN ") && line.contains("You deleted the keys")), "{how}: {said:#?}");
        assert!(!said.iter().any(|line| line.contains("one-time set-up") || line.contains("One-time set-up")), "{how}: a renewal is no first set-up: {said:#?}");
        assert!(said.iter().any(|line| line.starts_with("INFO ") && line.contains("key renewal: sent")), "{how}: the upload at the set-up's level: {said:#?}");
        // The caller hears all of it as before.
        assert!(told.iter().any(|progress| matches!(progress, blindapi::Progress::Uploading { .. })) && told.last() == Some(&blindapi::Progress::Ready), "{how}: {told:?}");
    }
    // With a display, which shows why and that the keys replace others as its note: neither is said
    // over it as a line. (Both came as a plain line over the program's display.)
    let bench = Bench::new();
    let store = Shared::default();
    shared::program(&bench.fake, &store, None).set_up(|_| {}).unwrap();
    bench.fake.drop_keys(Some("deleted"));
    KEPT.0.lock().unwrap().clear();
    let mut device = shared::program(&bench.fake, &store, None);
    device.show_on(Some(blindapi::shown::Shown::new(false)));
    device.set_up(|_| {}).unwrap();
    let said = KEPT.0.lock().unwrap().clone();
    assert!(!said.iter().any(|line| line.starts_with("WARN ") && line.contains("You deleted the keys")), "{said:#?}");
    // Another device's keys in the account of a service from before several devices, which keeps one
    // bundle a class: what replaces them is the display's note as well.
    // (The keys of the same key are sent again, those of an upload whose bundle the service lost.)
    bench.fake.state.borrow_mut().knobs.no_alongside = true;
    bench.fake.replace_bundle();
    let note = blindapi::store::of_class(blindapi::Class::Actions, blindapi::store::UPLOAD);
    let mut noted: serde_json::Value = serde_json::from_slice(&store.get(&note).unwrap().unwrap()).unwrap();
    (noted["done"], noted["bundle"]) = (false.into(), "a-bundle-the-service-lost".into());
    store.clone().put(&note, &serde_json::to_vec(&noted).unwrap()).unwrap();
    KEPT.0.lock().unwrap().clear();
    let mut device = shared::program(&bench.fake, &store, None);
    device.show_on(Some(blindapi::shown::Shown::new(false)));
    let mut told = Vec::new();
    device.set_up(|progress| told.push(progress)).unwrap();
    let said = KEPT.0.lock().unwrap().clone();
    assert!(told.iter().any(|progress| matches!(progress, blindapi::Progress::Replaces(_))), "{told:?}");
    assert!(!said.iter().any(|line| line.starts_with("WARN ")), "{said:#?}");
}

//! A device over a store of the program's own: everything in it sealed, and two devices on one
//! store are one device, with one secret key and one set of keys on the service.

mod support;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use blindapi::own::{Own, Sealed, StoreKey};
use blindapi::{Device, Progress, Token};
use support::bench::Bench;
use support::fake;

/// A store in memory, shared by every clone of it, as a database is by its programs.
#[derive(Clone, Default)]
struct Shared(Rc<RefCell<BTreeMap<String, Vec<u8>>>>);

impl Own for Shared {
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.0.borrow().get(name).cloned())
    }
    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.0.borrow_mut().insert(name.into(), bytes.to_vec());
        Ok(())
    }
    fn remove(&mut self, name: &str) -> Result<(), String> {
        self.0.borrow_mut().remove(name);
        Ok(())
    }
    fn compare_and_set(&mut self, name: &str, expected: Option<&[u8]>, new: &[u8]) -> Result<bool, String> {
        let mut things = self.0.borrow_mut();
        if things.get(name).map(Vec::as_slice) != expected {
            return Ok(false);
        }
        things.insert(name.into(), new.to_vec());
        Ok(true)
    }
}

#[test]
fn two_devices_on_one_sealed_store_are_one_device() {
    let bench = Bench::new();
    let key = StoreKey::parse(&"5a".repeat(32)).unwrap();
    let shared = Shared::default();
    let set_up = |store: Shared, key: &StoreKey| {
        let mut device = Device::new(fake::BASE, &bench.fake, Sealed::new(store, key)).unwrap();
        device.sign(Token::new(fake::API_KEY));
        let mut told = Vec::new();
        device.set_up(|progress| told.push(progress)).map(|()| told)
    };
    let first = set_up(shared.clone(), &key).unwrap();
    assert!(first.contains(&Progress::SecretMade) && first.iter().any(|progress| matches!(progress, Progress::Uploading { .. })), "{first:?}");
    // Everything kept is sealed: no secret, no count, no file of the release in the clear.
    let things = shared.0.borrow().clone();
    assert!(things.keys().any(|name| name.starts_with("secret")) && things.len() > 4, "{:?}", things.keys());
    assert!(things.values().all(|value| value.starts_with(b"blindapi-sealed-1:")));
    // A second program on the same store makes no key and sends nothing: it is the same device.
    let second = set_up(shared.clone(), &key).unwrap();
    assert!(!second.iter().any(|progress| matches!(progress, Progress::SecretMade | Progress::Uploading { .. } | Progress::Replaces(_))), "{second:?}");
    // Under another store key nothing in it opens, and nothing is made in its place.
    let before = shared.0.borrow().clone();
    let refused = set_up(shared.clone(), &StoreKey::parse(&"a5".repeat(32)).unwrap()).unwrap_err();
    assert!(refused.to_string().contains("not sealed with this store key"), "{refused}");
    assert_eq!(*shared.0.borrow(), before);
}

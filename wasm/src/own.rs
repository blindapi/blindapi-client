//! A store of the program's own, in Node's folder's place: an object with `get(name)`,
//! `put(name, bytes)`, `remove(name)` and `compareAndSet(name, expected, bytes)`, each a
//! promise ([`JsOwn`]). Everything kept there is sealed with the store key, and every change in
//! one step is made with `compareAndSet`, by the library ([`blindapi::own::SealedLater`]); nothing
//! of either is written here. This hands the program's calls to it, and wipes what passes.

use blindapi::own::{AsyncOwn, SealedLater, StoreKey};
use blindapi::store::{AsyncStore, Room};
use js_sys::{Array, Function, Promise, Reflect, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

use crate::device::Kept;

/// The program's store, as the library asks it.
#[derive(Clone)]
pub(crate) struct JsOwn {
    store: JsValue,
}

impl JsOwn {
    async fn ask(&self, method: &str, given: &Array) -> Result<JsValue, String> {
        let function: Function = Reflect::get(&self.store, &method.into())
            .ok()
            .and_then(|found| found.dyn_into().ok())
            .ok_or_else(|| format!("the program's store has no {method}"))?;
        // (What the program's store threw is its own, and may hold anything: only the call is named.)
        let failed = |_| format!("the program's store's {method} failed");
        let promised = function.apply(&self.store, given).map_err(failed)?;
        JsFuture::from(Promise::resolve(&promised)).await.map_err(failed)
    }
}

/// Bytes handed to the program: a copy of its own, sealed already, which the store may keep.
fn handed(bytes: &[u8]) -> Uint8Array {
    Uint8Array::from(bytes)
}

impl AsyncOwn for JsOwn {
    async fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let found = self.ask("get", &Array::of1(&name.into())).await?;
        if found.is_undefined() || found.is_null() {
            return Ok(None);
        }
        let given: Uint8Array = found.dyn_into().map_err(|_| format!("the program's store gave something other than bytes for {name}"))?;
        Ok(Some(given.to_vec()))
    }

    async fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.ask("put", &Array::of2(&name.into(), &handed(bytes))).await.map(drop)
    }

    async fn remove(&mut self, name: &str) -> Result<(), String> {
        self.ask("remove", &Array::of1(&name.into())).await.map(drop)
    }

    async fn compare_and_set(&mut self, name: &str, expected: Option<&[u8]>, new: &[u8]) -> Result<bool, String> {
        let expected = expected.map(handed).map(JsValue::from).unwrap_or(JsValue::UNDEFINED);
        let kept = self.ask("compareAndSet", &Array::of3(&name.into(), &expected, &handed(new))).await;
        kept?.as_bool().ok_or_else(|| "the program's store's compareAndSet gave no true or false".to_string())
    }
}

/// The program's store and the key everything in it is sealed with, as the package holds it:
/// the devices are made on it ([`crate::device::Device::on_own`]).
#[wasm_bindgen]
pub struct OwnStore {
    own: JsOwn,
    key: StoreKey,
}

impl OwnStore {
    pub(crate) fn sealed(&self) -> SealedLater<JsOwn> {
        SealedLater::new(self.own.clone(), &self.key)
    }
}

#[wasm_bindgen]
impl OwnStore {
    /// `store` is the program's object; `key` the store key, 32 bytes in hexadecimal or base64,
    /// which is parsed here and never handed back.
    #[wasm_bindgen(constructor)]
    pub fn new(store: JsValue, key: &str) -> Result<OwnStore, JsValue> {
        let key = StoreKey::parse(key).map_err(|why| crate::thrown(blindapi::Error::Unusable(why)))?;
        Ok(OwnStore { own: JsOwn { store }, key })
    }
}

/// The one store a device has: one of the package's, or the program's own, sealed.
pub(crate) enum Place {
    Kept(Kept),
    Own(SealedLater<JsOwn>),
}

macro_rules! either {
    ($place:expr, $store:ident => $call:expr) => {
        match $place {
            Place::Kept($store) => $call,
            Place::Own($store) => $call,
        }
    };
}

impl AsyncStore for Place {
    async fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        either!(self, store => AsyncStore::get(store, name).await)
    }
    async fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        either!(self, store => AsyncStore::put(store, name, bytes).await)
    }
    async fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        either!(self, store => AsyncStore::put_new(store, name, bytes).await)
    }
    async fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        either!(self, store => AsyncStore::append(store, name, bytes).await)
    }
    async fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        either!(self, store => AsyncStore::read_at(store, name, offset, length).await)
    }
    async fn size(&self, name: &str) -> Result<Option<u64>, String> {
        either!(self, store => AsyncStore::size(store, name).await)
    }
    async fn remove(&mut self, name: &str) -> Result<(), String> {
        either!(self, store => AsyncStore::remove(store, name).await)
    }
    async fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
        either!(self, store => AsyncStore::update(store, name, change).await)
    }
    async fn room(&self) -> Option<Room> {
        either!(self, store => AsyncStore::room(store).await)
    }
}

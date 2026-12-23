//! The parts of a key bundle made by a page's web workers: how the library's core asks the
//! page for them ([`lend`]), and the one function a worker calls ([`make_part`]), which is
//! the library's own ([`blindapi::parts::make_part`]). The page starts the workers and
//! carries an order to one and its part back; it makes nothing and decides nothing.
//!
//! An order holds the secret key and the root the bundle's seeds grow from. They leave this
//! module as copies made for one worker, whose memory is moved to it and not copied again;
//! the worker's module wipes its own when the part is made.

use blindapi::parts::{hash_of, Hashing, Lend, Making, PartMaker, PartOrder};
use js_sys::{Array, Function, Promise, Reflect, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use zeroize::Zeroizing;

use crate::told;

/// One part of a bundle, made here: called by a worker of the page's and by nothing else.
/// `first` is the file whose keys the bundle already brought, for the rest of its keys;
/// `number` counts from 1.
#[wasm_bindgen(js_name = makePart)]
pub fn make_part(params: String, first: Option<String>, secret: Vec<u8>, root: Vec<u8>, size: f64, part_size: f64, number: u32) -> Result<Vec<u8>, JsError> {
    let (secret, given) = (Zeroizing::new(secret), Zeroizing::new(root));
    let mut root = Zeroizing::new([0; 32]);
    if given.len() != root.len() {
        return Err(told("a root is 32 bytes"));
    }
    root.copy_from_slice(&given);
    let order = PartOrder { params, first, secret, root, size: size as u64, part_size: part_size as u64, number };
    blindapi::parts::make_part(&order).map_err(told)
}

/// The page's workers for one bundle: an object with `width`, `make(params, first, secret,
/// root, size, partSize, number)`, a promise of the part's bytes, and `end()`.
struct Workers {
    page: JsValue,
    make: Function,
    width: usize,
}

impl Workers {
    fn of(page: JsValue) -> Option<Workers> {
        let make = Reflect::get(&page, &"make".into()).ok()?.dyn_into().ok()?;
        let width = Reflect::get(&page, &"width".into()).ok()?.as_f64()? as usize;
        Some(Workers { page, make, width })
    }
}

impl Drop for Workers {
    fn drop(&mut self) {
        if let Some(end) = Reflect::get(&self.page, &"end".into()).ok().and_then(|end| end.dyn_into::<Function>().ok()) {
            let _ = end.call0(&self.page);
        }
    }
}

impl PartMaker for Workers {
    fn width(&self) -> usize {
        self.width
    }

    fn make(&self, order: PartOrder) -> Making {
        // Nothing of what the page threw is kept: it had the order in its hands.
        let failed = |_: JsValue| "the page did not make it".to_string();
        let given: Array = [
            order.params.as_str().into(),
            order.first.as_deref().map_or(JsValue::UNDEFINED, JsValue::from_str),
            Uint8Array::from(&order.secret[..]).into(),
            Uint8Array::from(&order.root[..]).into(),
            (order.size as f64).into(),
            (order.part_size as f64).into(),
            order.number.into(),
        ]
        .iter()
        .collect::<Array>();
        let promised = self.make.apply(&self.page, &given).map(|made| Promise::resolve(&made)).map_err(failed);
        Box::pin(async move {
            let made = JsFuture::from(promised?).await.map_err(failed)?;
            let bytes: Uint8Array = made.dyn_into().map_err(failed)?;
            Ok(bytes.to_vec())
        })
    }

    /// By the browser itself, beside the page, which would stand still for as long as this
    /// module takes over it (a third of a second a part). A page that has no such thing, or
    /// whose browser would not, gets the library's own.
    fn hash<'a>(&'a self, bytes: &'a [u8]) -> Hashing<'a> {
        Box::pin(async move {
            match by_the_browser(bytes).await {
                Ok(hash) => Uint8Array::new(&hash).to_vec().try_into().map_err(|_| "the browser gave a hash of another length".to_string()),
                Err(_) => Ok(hash_of(bytes)),
            }
        })
    }
}

/// What the browser's `crypto.subtle` says the SHA-256 of `bytes` is.
async fn by_the_browser(bytes: &[u8]) -> Result<JsValue, JsValue> {
    let subtle = Reflect::get(&Reflect::get(&js_sys::global(), &"crypto".into())?, &"subtle".into())?;
    let digest: Function = Reflect::get(&subtle, &"digest".into())?.dyn_into()?;
    let promised = digest.call2(&subtle, &"SHA-256".into(), &Uint8Array::from(bytes))?;
    JsFuture::from(Promise::resolve(&promised)).await
}

/// What the core is given to have parts made with: `page` is asked once a bundle and gives a
/// promise of the page's workers, or of nothing where it can have none.
pub fn lend(page: Function) -> Lend {
    Box::new(move || {
        let page = page.clone();
        Box::pin(async move {
            let promised = page.call0(&JsValue::NULL).ok()?;
            let workers = JsFuture::from(Promise::resolve(&promised)).await.ok()?;
            Workers::of(workers).map(|workers| Box::new(workers) as Box<dyn PartMaker>)
        })
    })
}

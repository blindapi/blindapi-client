//! The service's calls for a host that sends requests its own way: each call of
//! the service, as the request to send and the way to read its answer, both
//! the core's (`sdk/src/api.rs`). The page does the sending (`fetch`); what a call is, what
//! signs it and what its answer means stay in one place.

use blindapi::api::{self, Api, Token};
use blindapi::transport::{Request, Response};
use blindapi::wire::Link;
use blindapi::Error;
use js_sys::{Array, Uint8Array};
use wasm_bindgen::prelude::*;

use crate::thrown;

type Read = Box<dyn Fn(Response) -> Result<JsValue, Error>>;

/// One call: the request to send, and how to read whatever comes back.
#[wasm_bindgen]
pub struct Call {
    request: Request,
    read: Read,
}

/// A call whose answer is JSON: the answer is read by the core, which is what says whether
/// it is one, and handed on as the text the service sent.
fn json<T: 'static>(call: api::Call<T>) -> Call {
    let request = call.request.clone();
    let read: Read = Box::new(move |response| {
        let text = String::from_utf8_lossy(&response.body).into_owned();
        call.read(response)?;
        Ok(JsValue::from_str(&text))
    });
    Call { request, read }
}

fn nothing(call: api::Call<()>) -> Call {
    let request = call.request.clone();
    let read: Read = Box::new(move |response| call.read(response).map(|()| JsValue::UNDEFINED));
    Call { request, read }
}

#[wasm_bindgen]
impl Call {
    #[wasm_bindgen(getter)]
    pub fn method(&self) -> String {
        self.request.method.name().to_string()
    }

    #[wasm_bindgen(getter)]
    pub fn url(&self) -> String {
        self.request.url.clone()
    }

    /// The headers to send, as `[name, value]` pairs: these and no others.
    #[wasm_bindgen(getter)]
    pub fn headers(&self) -> Array {
        let pair = |(name, value): &(String, String)| {
            Array::of2(&JsValue::from_str(name), &JsValue::from_str(value))
        };
        self.request.headers.iter().map(pair).collect()
    }

    /// The body to send, if the call has one.
    #[wasm_bindgen(getter)]
    pub fn body(&self) -> Option<Uint8Array> {
        self.request.body.as_deref().map(Uint8Array::from)
    }

    /// How long the answer may take, in seconds: a call that waits for news says so here.
    #[wasm_bindgen(getter, js_name = timeoutSeconds)]
    pub fn timeout_seconds(&self) -> u32 {
        self.request.timeout_seconds
    }

    /// Read the answer, whatever its status: JSON text, bytes, or nothing, as the call has
    /// it. Throws the library's error (see `thrown`) for an answer that is a refusal or is
    /// not what the protocol describes.
    pub fn read(&self, status: u16, body: Vec<u8>) -> Result<JsValue, JsValue> {
        let response = Response { status, headers: Vec::new(), body };
        (self.read)(response).map_err(thrown)
    }
}

/// The service, as an address and (once signed in) an account's token.
#[wasm_bindgen]
pub struct Calls(Api);

#[wasm_bindgen]
impl Calls {
    /// `base` is the service's address. Plain `http` is taken only for this machine itself.
    #[wasm_bindgen(constructor)]
    pub fn new(base: &str) -> Result<Calls, JsValue> {
        Api::new(base).map(Calls).map_err(thrown)
    }

    /// Sign every call from here on with `token`.
    pub fn sign(&mut self, token: &str) {
        self.0.sign(Token::new(token));
    }

    /// The token that signs the calls, for keeping it (with care) between runs.
    #[wasm_bindgen(getter)]
    pub fn token(&self) -> Option<String> {
        self.0.token().map(|token| token.reveal().to_string())
    }

    #[wasm_bindgen(js_name = signOut)]
    pub fn sign_out(&self) -> Call {
        nothing(self.0.sign_out())
    }

    /// The release in service of a model named without its number (`scribe`).
    pub fn release(&self, model: &str) -> Call {
        json(self.0.release_of(model))
    }

    /// Register a key bundle by its size, for the chain its keys are for (the release's
    /// `chain`) and the model the device means to use first (the release's `model`). The
    /// bundle is the keys of that model's class, which the library says from its own table;
    /// a model it does not know has none, and the call throws.
    #[wasm_bindgen(js_name = registerBundle)]
    pub fn register_bundle(&self, size: f64, chain: &str, model: &str) -> Result<Call, JsValue> {
        let class = blindapi::Class::for_model(model).map_err(thrown)?;
        Ok(json(self.0.register_bundle_of(class.name(), size as u64, chain, model)))
    }

    pub fn bundle(&self, bundle: &str) -> Call {
        json(self.0.bundle(bundle))
    }

    /// A link for one part, stated by its number and the SHA-256 of its bytes. The answer
    /// is `{"part_links": [{"number", "size", "upload"}]}`.
    #[wasm_bindgen(js_name = partLink)]
    pub fn part_link(&self, bundle: &str, number: u32, sha256: &str) -> Call {
        json(self.0.part_links(bundle, &[(number, sha256.to_string())]))
    }

    #[wasm_bindgen(js_name = completeBundle)]
    pub fn complete_bundle(&self, bundle: &str) -> Call {
        json(self.0.complete_bundle(bundle))
    }

    /// The account's ready bundle of the class `model` is in.
    #[wasm_bindgen(js_name = currentBundle)]
    pub fn current_bundle(&self, model: &str) -> Result<Call, JsValue> {
        let class = blindapi::Class::for_model(model).map_err(thrown)?;
        Ok(json(self.0.current_bundle_of(class.name())))
    }

    /// Register the rest of a ready bundle's keys: `size` bytes that complete it for
    /// `chain`, the release's own; `completes` is the bundle's digest.
    #[wasm_bindgen(js_name = registerRest)]
    pub fn register_rest(&self, bundle: &str, size: f64, chain: &str, completes: &str) -> Call {
        json(self.0.register_rest(bundle, size as u64, chain, completes))
    }

    /// A link for one part of a bundle's rest, as [`Calls::part_link`] gives a bundle's.
    #[wasm_bindgen(js_name = restPartLink)]
    pub fn rest_part_link(&self, bundle: &str, number: u32, sha256: &str) -> Call {
        json(self.0.rest_part_links(bundle, &[(number, sha256.to_string())]))
    }

    #[wasm_bindgen(js_name = completeRest)]
    pub fn complete_rest(&self, bundle: &str) -> Call {
        json(self.0.complete_rest(bundle))
    }

    /// Give up a rest that is still uploading.
    #[wasm_bindgen(js_name = deleteRest)]
    pub fn delete_rest(&self, bundle: &str) -> Call {
        nothing(self.0.delete_rest(bundle))
    }

    #[wasm_bindgen(js_name = currentSession)]
    pub fn current_session(&self) -> Call {
        json(self.0.current_session())
    }

    /// A new session with the model named, or the account's open one with it.
    #[wasm_bindgen(js_name = openSession)]
    pub fn open_session(&self, model: &str) -> Call {
        json(self.0.open_session_with(model))
    }

    /// The session, waiting up to `wait` seconds for it to be past revision `seen`.
    pub fn session(&self, session: &str, wait: f64, seen: Option<f64>) -> Call {
        json(self.0.session(session, wait, seen.map(|seen| seen as u64)))
    }

    #[wasm_bindgen(js_name = endSession)]
    pub fn end_session(&self, session: &str) -> Call {
        nothing(self.0.end_session(session))
    }

    #[wasm_bindgen(js_name = newPage)]
    pub fn new_page(&self, session: &str, ciphertexts: u32, size: f64) -> Call {
        json(self.0.new_page(session, ciphertexts.into(), size as u64))
    }

    #[wasm_bindgen(js_name = submitPage)]
    pub fn submit_page(&self, page: &str) -> Call {
        nothing(self.0.submit_page(page))
    }

    /// The page, waiting up to `wait` seconds for it to be done or failed.
    pub fn page(&self, page: &str, wait: f64) -> Call {
        json(self.0.page(page, wait))
    }

    pub fn usage(&self) -> Call {
        json(self.0.usage())
    }
}

fn link(text: &str) -> Result<Link, JsValue> {
    serde_json::from_str(text)
        .map_err(|_| thrown(Error::Backend("a link that could not be read".into())))
}

/// Follow a link that fetches (`link` is the link as JSON, as the service gave it): the
/// answer is the object's bytes.
#[wasm_bindgen(js_name = fetchLink)]
pub fn fetch_link(link_json: &str) -> Result<Call, JsValue> {
    let call = api::fetch(&link(link_json)?).map_err(thrown)?;
    let request = call.request.clone();
    let read: Read = Box::new(move |response| {
        call.read(response).map(|bytes| Uint8Array::from(&bytes[..]).into())
    });
    Ok(Call { request, read })
}

/// Follow a link that stores. The request has the link's method, address and headers and
/// no body: the page sends the bytes the link was made for as its body, from where it
/// holds them, so that they are not copied through this module.
#[wasm_bindgen(js_name = storeLink)]
pub fn store_link(link_json: &str) -> Result<Call, JsValue> {
    let mut call = api::store(&link(link_json)?, Vec::new()).map_err(thrown)?;
    call.request.body = None;
    Ok(nothing(call))
}

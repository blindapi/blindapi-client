//! BlindAPI client for the browser and for Node: a thin JavaScript-facing layer over the
//! library's core. Nothing is computed or decided here.
//!
//! What the module a package ships has:
//!
//! * [`device`]: the library's own calls ([`blindapi::Core`]) as promises, over the page's
//!   way of sending a request and the page's storage.
//! * [`form`]: a task on a page as those calls take it, with what a caller asks of it between
//!   the steps.
//! * [`display`]: what a person at a terminal sees meanwhile, a frame at a time.
//! * [`logs`]: the library's log records, handed to the page's logger.
//! * [`workers`]: the parts of a key bundle made by the page's web workers.
//!
//! And what only the module for tests has (`build.sh --test-only`, the `test-only`
//! feature): [`raw`] and [`calls`], the library's pieces one at a time (a key bundle a part
//! at a time, a sealer, a page's and a text's bytes, the counts under a key, each call to
//! the service as a request to send). Whoever put those together would be writing the
//! library's order of things again, with its counts and checks to forget, so nobody is
//! handed them.
//!
//! The chain comes from the server, so everything here that takes a `params.txt` takes only
//! one this library carries by its hash (`Chain::pinned` in `blindapi-crypto`).
//!
//! What must hold here as everywhere: the secret key and
//! everything decrypted stay on the device. This layer writes nothing to the console by
//! itself; it sets no panic hook, so a failure inside it says nothing of the values it held.
//!
//! The crate is empty on every target but `wasm32`. `build.sh` builds it.

#![cfg(target_arch = "wasm32")]

use blindapi::page::rules::Group;
use blindapi::page::vault::Vault;
use blindapi::Error;
use js_sys::Reflect;
use serde_json::Value;
use wasm_bindgen::prelude::*;

#[cfg(feature = "test-only")]
mod calls;
mod device;
mod display;
mod form;
mod logs;
mod own;
#[cfg(feature = "test-only")]
mod raw;
mod workers;

pub(crate) fn told(why: impl std::fmt::Display) -> JsError {
    JsError::new(&why.to_string())
}

/// The library's error as a JavaScript `Error` with what a program reads beside its words:
/// `kind` (which of the library's errors it is) and, for a refusal, the service's `code`
/// and `detail`.
pub(crate) fn thrown(error: Error) -> JsValue {
    let (kind, refusal) = match &error {
        Error::Unreachable(_) => ("unreachable", None),
        Error::NotSignedIn => ("not_signed_in", None),
        Error::ApiKey(_) => ("api_key", None),
        Error::NotFound => ("not_found", None),
        Error::Refused(refusal) => ("refused", Some(refusal.clone())),
        Error::Backend(_) => ("protocol", None),
        Error::Server(_) => ("server", None),
        Error::Capacity(_) => ("capacity", None),
        Error::Release(_) => ("release", None),
        Error::Store(_) => ("store", None),
        Error::NotSetUp(_) => ("not_set_up", None),
        Error::Unusable(_) => ("unusable", None),
        Error::KeyRetired(_) => ("key_retired", None),
    };
    let thrown = js_sys::Error::new(&error.to_string());
    let set = |name: &str, value: &str| {
        let _ = Reflect::set(&thrown, &JsValue::from_str(name), &JsValue::from_str(value));
    };
    set("kind", kind);
    if let Some(refusal) = refusal {
        set("code", &refusal.code);
        set("detail", &refusal.detail);
    }
    thrown.into()
}

fn vault(text: &str) -> Result<Vault, JsError> {
    let given: Value = serde_json::from_str(text).map_err(told)?;
    let word = |v: &Value| v.as_str().map(str::to_string).ok_or_else(|| JsError::new("the vault is {\"values\": [[key, value], ...], \"sites\": {site: [domain, ...]}}"));
    let mut values = Vec::new();
    for pair in given["values"].as_array().into_iter().flatten() {
        values.push((word(&pair[0])?, word(&pair[1])?));
    }
    let mut vault = Vault::new(values).map_err(told)?;
    for (site, domains) in given["sites"].as_object().into_iter().flatten() {
        let domains = domains.as_array().into_iter().flatten().map(word).collect::<Result<Vec<_>, _>>()?;
        vault = vault.with_site(site, &domains.iter().map(String::as_str).collect::<Vec<_>>());
    }
    Ok(vault)
}

/// A task in the user's words with the vault it may type from, and what else was said of it
/// as JSON, every entry optional: `{"whole_page": bool, "allow": ["card", ...], "max_steps":
/// n, "submit": bool}`. `allow` names kinds of vault value the task may use beyond what its wording asks
/// for; `max_steps` is the most pages it sends; with `submit` false no button is pressed.
pub(crate) fn task_with(text: &str, vault_json: &str, options_json: &str) -> Result<blindapi::Task, JsError> {
    let options: Value = serde_json::from_str(options_json).map_err(told)?;
    let mut groups = Vec::new();
    for name in options["allow"].as_array().into_iter().flatten() {
        groups.push(name.as_str().and_then(Group::named).ok_or_else(|| {
            let names: Vec<&str> = Group::all().iter().map(Group::name).collect();
            JsError::new(&format!("{name} is not one of {}", names.join(", ")))
        })?);
    }
    let mut task = blindapi::Task::new(text, vault(vault_json)?).allow(&groups);
    if options["whole_page"].as_bool() == Some(true) {
        task = task.whole_page();
    }
    if options["submit"].as_bool() == Some(false) {
        task = task.submit(false);
    }
    if let Some(steps) = options["max_steps"].as_u64() {
        task = task.max_steps(steps as usize);
    }
    Ok(task)
}

/// Whether this module is a build for tests, which takes made-up chains. The module a
/// package ships says `false`.
#[wasm_bindgen(js_name = testOnly)]
pub fn test_only() -> bool {
    blindapi::crypto::TEST_ONLY
}

/// Whether a token is an API key made in the app rather than a device's sign-in.
#[wasm_bindgen(js_name = isApiKey)]
pub fn is_api_key(token: &str) -> bool {
    blindapi::Token::new(token).is_api_key()
}

/// Whether a token is a whole API key: the form a key made in the app has, and no part of one.
#[wasm_bindgen(js_name = isWholeApiKey)]
pub fn is_whole_api_key(token: &str) -> bool {
    blindapi::well_formed_api_key(token)
}

/// The library's sentence for a program that has ended its session and stays until the
/// device's keys are sent.
#[wasm_bindgen(js_name = stillSending)]
pub fn still_sending() -> String {
    blindapi::words::still_sending().to_string()
}

/// The library's sentence for a program that was ended while the device's keys were still on
/// their way.
#[wasm_bindgen(js_name = cutShort)]
pub fn cut_short() -> String {
    blindapi::words::cut_short().to_string()
}

/// Which kind of trouble a browser driver's error is, as one of the library's own sentences:
/// the driver's text may repeat what was typed, and none of it is passed on. One of these
/// sentences comes back as it is.
#[wasm_bindgen]
pub fn trouble(raw: &str) -> String {
    blindapi::browser::trouble(raw).to_string()
}

/// The function that writes a text into one control and into nothing else
/// (`page/src/write.js`): `(element, text)`, with `written` or a sentence for why not.
#[wasm_bindgen]
pub fn write() -> String {
    blindapi::page::actions::WRITE.to_string()
}

/// The function a browser runs on one control to say what the rules need to know of it
/// (`page/src/probe.js`).
#[wasm_bindgen]
pub fn probe() -> String {
    blindapi::page::facts::PROBE.to_string()
}

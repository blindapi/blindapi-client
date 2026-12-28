//! The device for a browser, and for Node: the library's own calls ([`blindapi::Core`]) over
//! the page's requests and the page's storage.
//!
//! Nothing of a call's order is written here or in the page. First run, sessions, a step on
//! a page, a text, a text's label, the rest of the keys, and with them every count and check
//! that protects a key, are the core's futures; this hands JavaScript's arguments to them and their answers
//! back as promises. What the page brings is two things that cannot be Rust's in a browser:
//! how a request is sent ([`Wire`], one function) and where a device keeps its things
//! ([`Kept`], an object with `get`, `put`, `putNew` and `remove`).
//!
//! What holds here as everywhere: the secret key and everything decrypted stay on this side.
//! A call's answer is what the core hands any caller (a session, spans, labels), as JSON.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;

use blindapi::api::{PageState, SessionState};
use blindapi::page::snapshot::Element;
use blindapi::store::{AsyncStore, Room};
use blindapi::task::AsyncLook;
use blindapi::text::Units;
use blindapi::transport::{AsyncTransport, Request, Response, ANSWER_BYTES};
use blindapi::wire::PageRecord;
use blindapi::{Class, Core, Error, Known, Label, Mend, Progress, Renewal, Renewed, RestOutcome, SetUpLines, Token};
use js_sys::{Array, Function, Promise, Reflect, Uint8Array};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{future_to_promise, JsFuture};
use zeroize::Zeroize;

use crate::display::Display;
use crate::form::Form;
use crate::own::{OwnStore, Place};
use crate::thrown;

/// What a failure of the page's own (a request that got no answer, storage that threw) is
/// called, without anything it may hold: an address can be a link, which is its whole
/// permission, so only the error's name is taken.
fn named(failure: &JsValue) -> String {
    Reflect::get(failure, &"name".into())
        .ok()
        .and_then(|name| name.as_string())
        .unwrap_or_else(|| "an error".to_string())
}

/// The words of a failure of the page's storage, which names no address.
pub(crate) fn worded(failure: &JsValue) -> String {
    Reflect::get(failure, &"message".into())
        .ok()
        .and_then(|words| words.as_string())
        .unwrap_or_else(|| named(failure))
}

/// What a callback of the caller's threw, kept until the call is over. Once one is kept no
/// further request is sent, and it is what the call's promise rejects with, whatever the
/// work itself came to.
#[derive(Clone, Default)]
struct Stopped(Rc<RefCell<Option<JsValue>>>);

impl Stopped {
    fn unless(&self, outcome: Result<JsValue, JsValue>) {
        if let Err(threw) = outcome {
            self.0.borrow_mut().get_or_insert(threw);
        }
    }

    fn stopped(&self) -> bool {
        self.0.borrow().is_some()
    }

    fn take(&self) -> Option<JsValue> {
        self.0.borrow_mut().take()
    }
}

/// The page's way of sending a request: a function called with `(method, url, headers, body,
/// timeoutSeconds, again, mostBytes)`, `headers` an array of `[name, value]`, that resolves to
/// `{status, headers, body}` whatever the status and rejects when the request got no answer, or
/// one of more than `mostBytes`, which it stops reading there. It
/// follows no redirect and adds nothing of its own. `again` says that the request may be sent
/// once more if its connection was closed before any of an answer came ([`Request::again`]).
struct Wire {
    send: Function,
    stopped: Stopped,
}

impl AsyncTransport for Wire {
    async fn send(&self, request: Request) -> Result<Response, String> {
        if self.stopped.stopped() {
            return Err("the call was stopped by its caller".into());
        }
        let method = request.method.name();
        let unanswered = |failure: JsValue| format!("{method} request: {}", named(&failure));
        let headers = Array::new();
        for (name, value) in &request.headers {
            headers.push(&Array::of2(&name.into(), &value.into()));
        }
        let body = match &request.body {
            Some(bytes) => Uint8Array::from(&bytes[..]).into(),
            None => JsValue::UNDEFINED,
        };
        let given = Array::of5(&method.into(), &request.url.as_str().into(), &headers, &body, &request.timeout_seconds.into());
        given.push(&request.again.into());
        given.push(&(ANSWER_BYTES as f64).into());
        let promised = self.send.apply(&JsValue::NULL, &given).map_err(unanswered)?;
        let answer = JsFuture::from(Promise::resolve(&promised)).await.map_err(unanswered)?;
        let part = |name: &str| Reflect::get(&answer, &name.into()).unwrap_or(JsValue::UNDEFINED);
        let status = part("status").as_f64().ok_or("the page's sender gave no status")? as u16;
        let mut headers = Vec::new();
        for pair in Array::from(&part("headers")).iter() {
            let pair = Array::from(&pair);
            if let (Some(name), Some(value)) = (pair.get(0).as_string(), pair.get(1).as_string()) {
                headers.push((name, value));
            }
        }
        let body = match part("body") {
            body if body.is_undefined() || body.is_null() => Vec::new(),
            body => Uint8Array::new(&body).to_vec(),
        };
        Ok(Response { status, headers, body })
    }
}

/// Where the page keeps a device's things, as the package's own stores do (a folder, the
/// browser's storage, memory): an object with `get(name)`, `put(name, bytes)`,
/// `putNew(name, bytes)`, `remove(name)` and `update(name, change)`, each a promise, and
/// `room()` where it can say how much more it holds (`{free, place, setting}`, or nothing). It
/// hands out copies and keeps copies: what passes here is wiped on this side and on the page's
/// once it has been taken.
///
/// `update` calls `change` with what is kept (`undefined` for nothing) and keeps what `change`
/// returns in its place (`undefined`: leave it as it is), letting nobody else read or write
/// the thing between the two (a transaction of the browser's storage, a lock on a folder).
/// A key's counts go through it ([`AsyncStore::update`]), so that two tabs or two programs
/// under one key each count their own pages; a store without it is an error, never a read and
/// then a write. A store of the program's own is not this but [`JsOwn`], sealed.
pub(crate) struct Kept {
    store: JsValue,
}

impl Kept {
    async fn ask(&self, method: &str, given: &Array) -> Result<JsValue, String> {
        let function: Function = Reflect::get(&self.store, &method.into())
            .ok()
            .and_then(|found| found.dyn_into().ok())
            .ok_or_else(|| format!("the store has no {method}"))?;
        let promised = function.apply(&self.store, given).map_err(|threw| worded(&threw))?;
        JsFuture::from(Promise::resolve(&promised)).await.map_err(|threw| worded(&threw))
    }

    async fn keep(&self, method: &str, name: &str, bytes: &[u8]) -> Result<(), String> {
        let handed = Uint8Array::from(bytes);
        let kept = self.ask(method, &Array::of2(&name.into(), &handed)).await;
        handed.fill(0, 0, handed.length());
        kept.map(|_| ())
    }
}

impl AsyncStore for Kept {
    async fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let found = self.ask("get", &Array::of1(&name.into())).await?;
        if found.is_undefined() || found.is_null() {
            return Ok(None);
        }
        let handed = Uint8Array::new(&found);
        let bytes = handed.to_vec();
        handed.fill(0, 0, handed.length());
        Ok(Some(bytes))
    }

    async fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.keep("put", name, bytes).await
    }

    async fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.keep("putNew", name, bytes).await
    }

    async fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let mut whole = AsyncStore::get(self, name).await?.unwrap_or_default();
        whole.extend_from_slice(bytes);
        let kept = self.keep("put", name, &whole).await;
        whole.zeroize();
        kept
    }

    async fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        let mut whole = AsyncStore::get(self, name).await?.ok_or_else(|| format!("no {name}"))?;
        let start = offset as usize;
        let part = whole.get(start..start.saturating_add(length)).map(<[u8]>::to_vec);
        whole.zeroize();
        part.ok_or_else(|| format!("{name} is shorter than that"))
    }

    async fn size(&self, name: &str) -> Result<Option<u64>, String> {
        let found = AsyncStore::get(self, name).await?;
        Ok(found.map(|mut bytes| {
            let size = bytes.len() as u64;
            bytes.zeroize();
            size
        }))
    }

    async fn remove(&mut self, name: &str) -> Result<(), String> {
        self.ask("remove", &Array::of1(&name.into())).await.map(|_| ())
    }

    /// One step of the page's store (`update`).
    ///
    /// `change` cannot be handed to the page (it borrows what the caller counts with), so
    /// the step is made of what it came to: the thing is read, `change` says what to keep
    /// for it, and the store's own step then keeps that only if the thing is still as it
    /// was read. If someone changed it in between, nothing is written and all of it is
    /// done again from what is there now. What `change` says for a state that was never
    /// written is forgotten, so it may be asked any number of times.
    async fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
        // Tried anew for as long as others keep changing the thing: each of their changes
        // is a step that was made, so this ends.
        loop {
            let read = AsyncStore::get(self, name).await?;
            let next = change(read.as_deref());
            let written = Rc::new(Cell::new(false));
            let kept = written.clone();
            let asked = Rc::new(Cell::new(false));
            let heard = asked.clone();
            let swap = Closure::<dyn FnMut(JsValue) -> JsValue>::new(move |current: JsValue| {
                heard.set(true);
                let mut now = (!current.is_undefined() && !current.is_null()).then(|| Uint8Array::new(&current).to_vec());
                let as_read = now == read;
                now.zeroize();
                // Said afresh at every call: a store may ask again after its own step did
                // not go through, and what counts is what it was told last.
                kept.set(as_read);
                match as_read {
                    true => Uint8Array::from(next.as_slice()).into(),
                    false => JsValue::UNDEFINED,
                }
            });
            self.ask("update", &Array::of2(&name.into(), swap.as_ref())).await?;
            if written.get() {
                return Ok(());
            }
            // (A store whose update never asked what to keep would be asked for ever.)
            if !asked.get() {
                return Err(format!("the store's update kept nothing of {name}: it has to call the change it is given"));
            }
        }
    }

    /// What the page's store says it can still hold (`room`), where it has that and can say.
    async fn room(&self) -> Option<Room> {
        let has = Reflect::get(&self.store, &"room".into()).is_ok_and(|found| found.is_function());
        // (One that cannot say is no reason to stop: what does not fit is an error when it is kept.)
        let said = if has { self.ask("room", &Array::new()).await.ok()? } else { return None };
        let part = |name: &str| Reflect::get(&said, &name.into()).ok();
        Some(Room {
            free: part("free")?.as_f64()? as u64,
            place: part("place")?.as_string()?,
            setting: part("setting").and_then(|setting| setting.as_string()),
        })
    }
}

fn session_state(state: SessionState) -> &'static str {
    match state {
        SessionState::Queued => "queued",
        SessionState::Starting => "starting",
        SessionState::Ready => "ready",
        SessionState::Ended => "ended",
        SessionState::Failed => "failed",
    }
}

/// A session as JSON, in the service's own field names so that it can be handed back to a
/// later call as it is, with the library's words beside it: `words` (one line for a person,
/// and before it, once, what a wait for a machine is), `cold_start` (that explanation, for
/// as long as a machine is being started) and `explains_wait`.
fn session_json(session: &blindapi::Session) -> String {
    json!({
        "id": session.id,
        "release": session.release,
        "state": session_state(session.state),
        "revision": session.revision,
        "reason": session.reason_word(),
        "estimate": session.estimate,
        "created_at": session.created_at,
        "ready_at": session.ready_at,
        "idle_ends_at": session.idle_ends_at,
        "ended_at": session.ended_at,
        "plan": session.plan,
        // (The keys it is with, which the library checks again when it is handed back.)
        "bundle": session.bundle,
        "words": session.describe(),
        "cold_start": session.cold_start(),
        "explains_wait": session.explain_wait && session.cold_start().is_some(),
        "slower": session.slower,
    })
    .to_string()
}

fn session_of(json: &str) -> Result<blindapi::Session, Error> {
    serde_json::from_str(json).map_err(|_| Error::Unusable("that is not a session of this library's".into()))
}

/// A stage of the first run or of the rest's upload, as `(stage, name, done, total, line)`:
/// the names the Python package gives the same stages, and the library's own sentence for
/// it ([`SetUpLines`]). `None` for a piece of progress the library has no line for: an
/// upload is told of every tenth of the way, not at every part.
fn event(progress: Progress, lines: &mut SetUpLines) -> Option<Array> {
    let line = lines.line(&progress)?;
    let (stage, name, done, total): (&str, Option<String>, Option<f64>, Option<f64>) = match progress {
        Progress::Release(name) => ("release", Some(name), None, None),
        Progress::Fetching(what, size) => ("fetching", Some(what.to_string()), None, Some(size as f64)),
        Progress::SecretMade => ("secret_made", None, None, None),
        Progress::Replaces(bundle) => ("replaces", Some(bundle), None, None),
        Progress::MakingKeys { made, of } => ("making_keys", None, Some(made as f64), Some(of as f64)),
        Progress::Uploading { sent, of } => ("uploading", None, Some(sent as f64), Some(of as f64)),
        Progress::Ready => ("ready", None, None, None),
        Progress::AtOnce(why) => ("at_once", Some(why), None, None),
        Progress::Rest { sent, of } => ("rest", None, Some(sent as f64), Some(of as f64)),
        Progress::Whole => ("whole", None, None, None),
        Progress::KeyRetired(why) => ("key_retired", Some(why), None, None),
    };
    let or_undefined = |number: Option<f64>| number.map_or(JsValue::UNDEFINED, JsValue::from);
    let name = name.map_or(JsValue::UNDEFINED, JsValue::from);
    Some(Array::of5(&stage.into(), &name, &or_undefined(done), &or_undefined(total), &line.into()))
}

fn page_state(state: PageState) -> &'static str {
    match state {
        PageState::Uploading => "uploading",
        PageState::Queued => "queued",
        PageState::Computing => "computing",
        PageState::Done => "done",
        PageState::Failed => "failed",
        PageState::Other => "other",
    }
}

/// A page as the service records it: sizes, times and seconds of computing, never its contents and
/// never its links.
fn page_record(page: &PageRecord) -> Value {
    json!({
        "id": page.id,
        "state": page_state(page.state),
        "ciphertexts": page.ciphertexts,
        "size": page.size,
        "reply_ciphertexts": page.reply_ciphertexts,
        "reply_size": page.reply_size,
        "compute_seconds": page.compute_seconds,
        "streams": page.streams,
        "created_at": page.created_at,
        "finished_at": page.finished_at,
    })
}

/// The page's look at one control: a function called with `(target, id)`, the browser's
/// reference for the control and the short name the model sees it by, that resolves to what
/// the probe ([`crate::probe`]) said of it, to nothing where it could not look, or to `{answer,
/// frames}`: the same text, and beside it what the browser's driver says of where the control is
/// ([`AsyncLook::frames`]). (Beside it and never in it: the text is the page's.) The core awaits it for every control of the page once the reply has come, whether
/// or not the reply opened. A look that throws has looked at nothing: the control is
/// refused, no further control is looked at, and what it threw is the caller's once the
/// step is over.
struct Looks {
    look: Function,
    stopped: Stopped,
    /// Of the control that was looked at last.
    frames: Option<Vec<String>>,
}

/// A look's `frames`: a list of texts, or nothing.
fn frames_of(looked: &JsValue) -> Option<Vec<String>> {
    let frames: Array = Reflect::get(looked, &"frames".into()).ok()?.dyn_into().ok()?;
    frames.iter().map(|frame| frame.as_string()).collect()
}

impl AsyncLook for Looks {
    async fn at(&mut self, control: &Element) -> Option<String> {
        self.frames = None;
        if self.stopped.stopped() {
            return None;
        }
        let asked = self.look.call2(&JsValue::NULL, &control.target.as_str().into(), &control.id.as_str().into());
        let said = match asked {
            Ok(promised) => JsFuture::from(Promise::resolve(&promised)).await,
            Err(threw) => Err(threw),
        };
        match said {
            Ok(said) if said.is_object() => {
                self.frames = frames_of(&said);
                Reflect::get(&said, &"answer".into()).ok()?.as_string()
            }
            Ok(said) => said.as_string(),
            Err(threw) => {
                self.stopped.unless(Err(threw));
                None
            }
        }
    }

    fn frames(&mut self, _control: &Element) -> Option<Vec<String>> {
        self.frames.take()
    }
}

type Inner = Core<Wire, Place>;

/// A device: an account on a service and the place the page keeps its secret key, for one
/// model. Every call that waits is a promise. One call at a time: a second made while one is
/// under way rejects, so the page makes them one after another.
#[wasm_bindgen]
pub struct Device {
    core: Rc<RefCell<Inner>>,
    model: String,
    stopped: Stopped,
}

fn busy() -> Error {
    Error::Unusable("this device is at work on another call; wait for that one first".into())
}

fn text(words: impl Into<String>) -> JsValue {
    JsValue::from_str(&words.into())
}

/// What to show a person so that they can sign this device in from a browser: an address
/// on the service itself and a short code. What the token is given for is held inside and
/// is in nothing JavaScript can read.
#[wasm_bindgen]
pub struct SignInOffer(Rc<blindapi::SignInOffer>);

#[wasm_bindgen]
impl SignInOffer {
    /// The page to open, on the service itself.
    #[wasm_bindgen(getter)]
    pub fn address(&self) -> String {
        self.0.address.clone()
    }

    /// The code the page shows too, to check before allowing.
    #[wasm_bindgen(getter)]
    pub fn code(&self) -> String {
        self.0.code.clone()
    }

    /// The same page with the code already in it, where the service gives one.
    #[wasm_bindgen(getter, js_name = addressWithCode)]
    pub fn address_with_code(&self) -> Option<String> {
        self.0.address_with_code.clone()
    }

    /// Seconds the code works for.
    #[wasm_bindgen(getter, js_name = expiresIn)]
    pub fn expires_in(&self) -> f64 {
        self.0.expires_in as f64
    }
}

/// Wait `seconds` with the page's own timer, which a browser, a worker and Node all have.
async fn pause(seconds: u64) {
    let wait = Promise::new(&mut |done, _| {
        let timer = Reflect::get(&js_sys::global(), &"setTimeout".into()).ok().and_then(|timer| timer.dyn_into::<Function>().ok());
        match timer {
            Some(timer) => drop(timer.call2(&JsValue::NULL, &done, &((seconds * 1000) as f64).into())),
            // No timer at all: asking at once is what is left, and the service slows it.
            None => drop(done.call0(&JsValue::NULL)),
        }
    });
    let _ = JsFuture::from(wait).await;
}

impl Device {
    /// A call of the core as a promise. If the caller stopped the work on the way (a
    /// callback of its own threw), that is what the promise rejects with.
    fn promise<F>(&self, work: impl FnOnce(Rc<RefCell<Inner>>, Stopped) -> F + 'static) -> Promise
    where
        F: Future<Output = Result<JsValue, Error>> + 'static,
    {
        let (core, stopped) = (self.core.clone(), self.stopped.clone());
        future_to_promise(async move {
            let outcome = work(core, stopped.clone()).await;
            match stopped.take() {
                Some(threw) => Err(threw),
                None => outcome.map_err(thrown),
            }
        })
    }
}

/// What a callback hears, when one was given; what it throws stops the call.
fn told(tell: &Option<Function>, stopped: &Stopped, given: &Array) {
    if let Some(tell) = tell {
        stopped.unless(tell.apply(&JsValue::NULL, given));
    }
}

/// The caller's callback hearing how far a text has got: `(answered, parts)`.
fn hearing<'a>(tell: &'a Option<Function>, stopped: &'a Stopped) -> impl FnMut(blindapi::TextProgress) + 'a {
    move |progress| told(tell, stopped, &Array::of2(&(progress.answered as f64).into(), &(progress.parts as f64).into()))
}

/// What was found in a text as JSON: the core's own `Found::json` with places as JavaScript
/// indexes a string, and `redacted`.
fn found_json(found: &blindapi::Found, given: &str) -> JsValue {
    let mut json = found.json(given, Units::Utf16);
    json["redacted"] = found.redacted(given).into();
    text(json.to_string())
}

#[wasm_bindgen]
impl Device {
    /// `base` is the service's address and `model` the model the device is for, without its
    /// number (`tacet`). `send` sends a request ([`Wire`]) and `store` keeps the device's
    /// things ([`Kept`]); one store serves every model. `keys_at_once` sends every key in one
    /// upload even where a release takes them in two. `workers`, if given, is a function that
    /// starts the page's workers for one key bundle ([`crate::workers::lend`]), which are
    /// then handed the secret key; without it the keys are made where this module runs.
    #[wasm_bindgen(constructor)]
    pub fn new(base: &str, model: &str, send: Function, store: JsValue, keys_at_once: bool, workers: Option<Function>) -> Result<Device, JsValue> {
        Device::made(base, model, send, Place::Kept(Kept { store }), keys_at_once, workers)
    }

    /// The same on a store of the program's own ([`OwnStore`]): everything the device keeps is
    /// sealed with its key.
    #[wasm_bindgen(js_name = onOwn)]
    pub fn on_own(base: &str, model: &str, send: Function, own: &OwnStore, keys_at_once: bool, workers: Option<Function>) -> Result<Device, JsValue> {
        Device::made(base, model, send, Place::Own(own.sealed()), keys_at_once, workers)
    }
}

impl Device {
    fn made(base: &str, model: &str, send: Function, place: Place, keys_at_once: bool, workers: Option<Function>) -> Result<Device, JsValue> {
        let stopped = Stopped::default();
        let wire = Wire { send, stopped: stopped.clone() };
        let mut core = Core::new(base, wire, place).map_err(thrown)?.for_model(model).with_clock(|| js_sys::Date::now() / 1000.0);
        if keys_at_once {
            core = core.keys_at_once();
        }
        if let Some(workers) = workers {
            core = core.with_part_maker(crate::workers::lend(workers));
        }
        Ok(Device { core: Rc::new(RefCell::new(core)), model: model.to_string(), stopped })
    }
}

#[wasm_bindgen]
impl Device {
    /// Stop the call under way at its next request, as a callback of the caller's that threw
    /// would: nothing more is sent, what has arrived stays, and the call's promise rejects. For
    /// an upload beside the program's work that nobody waits for, once the program is at its
    /// end.
    pub fn stop(&self) {
        self.stopped.unless(Err(js_sys::Error::new("the upload was stopped as the program ended").into()));
    }

    // The account.

    pub fn sign(&self, token: &str) -> Result<(), JsValue> {
        self.core.try_borrow_mut().map_err(|_| thrown(busy()))?.sign(Token::new(token));
        Ok(())
    }

    /// The token that signs this device's calls, for keeping it (with care) between runs.
    pub fn token(&self) -> Result<Option<String>, JsValue> {
        let core = self.core.try_borrow().map_err(|_| thrown(busy()))?;
        Ok(core.token().map(|token| token.reveal().to_string()))
    }

    /// Begin a sign-in from a browser: a [`SignInOffer`], which says what to show the
    /// person. `name` is what the page calls this device. No password is ever given to
    /// this module: the person signs in on the service's own page.
    #[wasm_bindgen(js_name = beginSignIn)]
    pub fn begin_sign_in(&self, name: String) -> Promise {
        self.promise(|core, _| async move {
            let core = core.try_borrow().map_err(|_| busy())?;
            let offer = core.begin_sign_in(&name).await?;
            Ok(SignInOffer(Rc::new(offer)).into())
        })
    }

    /// Wait for the person to allow the sign-in on the service's page: `[account,
    /// expiresAt]` as the service states them, with the device signed in (`token()` is
    /// what to keep). `tell`, if given, hears before each ask the seconds the code still
    /// works for; what it throws ends the wait.
    #[wasm_bindgen(js_name = finishSignIn)]
    pub fn finish_sign_in(&self, offer: &SignInOffer, tell: Option<Function>) -> Promise {
        let offer = offer.0.clone();
        self.promise(|core, stopped| async move {
            let mut core = core.try_borrow_mut().map_err(|_| busy())?;
            let waiting = stopped.clone();
            let hear = |left: u64| told(&tell, &stopped, &Array::of1(&(left as f64).into()));
            // A callback that threw ends the wait at its next turn: no further ask is sent.
            let signed = core.finish_sign_in(&offer, async |seconds| if !waiting.stopped() { pause(seconds).await }, hear).await?;
            Ok(Array::of2(&signed.account.into(), &signed.expires_at.into()).into())
        })
    }

    /// Keep the sign-in in the store, and end the one that was there before (the core's
    /// `keep_sign_in`): `undefined`, or what is left to do, in a sentence.
    #[wasm_bindgen(js_name = keepSignIn)]
    pub fn keep_sign_in(&self) -> Promise {
        self.promise(|core, _| async move {
            let mut core = core.try_borrow_mut().map_err(|_| busy())?;
            core.keep_sign_in().await.map(|note| note.map_or(JsValue::UNDEFINED, Into::into))
        })
    }

    #[wasm_bindgen(js_name = signOut)]
    pub fn sign_out(&self) -> Promise {
        self.promise(|core, _| async move {
            let mut core = core.try_borrow_mut().map_err(|_| busy())?;
            core.sign_out().await.map(|()| JsValue::UNDEFINED)
        })
    }

    // First run.

    /// Whether the service has this device's model in service.
    #[wasm_bindgen(js_name = inService)]
    pub fn in_service(&self) -> Promise {
        let model = self.model.clone();
        self.promise(|core, _| async move {
            let core = core.try_borrow().map_err(|_| busy())?;
            match core.api().release_of(&model).ask(core.transport()).await {
                Ok(_) => Ok(true.into()),
                Err(Error::NotFound) => Ok(false.into()),
                Err(other) => Err(other),
            }
        })
    }

    /// Everything a device needs before its first request, and nothing if it is all there
    /// (the core's `set_up`). `tell`, if given, is called with `(stage, name, done, total,
    /// line)`, `line` being the library's own sentence for the stage. `by_itself` is for a
    /// set-up nobody asked for, run because the service refuses the keys it has: it changes no
    /// encoder (the core's `set_up_by_itself`).
    #[wasm_bindgen(js_name = setUp)]
    pub fn set_up(&self, tell: Option<Function>, by_itself: bool) -> Promise {
        self.promise(move |core, stopped| async move {
            let mut core = core.try_borrow_mut().map_err(|_| busy())?;
            let mut lines = SetUpLines::new();
            let hear = |progress| {
                if let Some(event) = event(progress, &mut lines) {
                    told(&tell, &stopped, &event)
                }
            };
            match by_itself {
                true => core.set_up_by_itself(hear).await?,
                false => core.set_up(hear).await?,
            }
            Ok(JsValue::UNDEFINED)
        })
    }

    /// What to do about a session the service refused with `code`, a word (the core's `mend`):
    /// `not` (the refusal is the caller's to hear), `ask_again`, or `send_keys` (`setUp` by
    /// itself first, with nothing between the two, and then the session once more). It rejects
    /// where keys were sent again as often as a device does so by itself.
    pub fn mend(&self, code: String) -> Promise {
        self.promise(|core, _| async move {
            let now = (js_sys::Date::now() / 1000.0) as u64;
            let mend = core.try_borrow_mut().map_err(|_| busy())?.mend(&code, now).await?;
            Ok(match mend {
                Mend::Not => "not",
                Mend::AskAgain => "ask_again",
                Mend::SendKeys => "send_keys",
            }
            .into())
        })
    }

    /// Tell `display` what this device does from now on. `beside` is for a device that works
    /// beside the caller's calls: a line under what they show, and no step of its own.
    #[wasm_bindgen(js_name = showOn)]
    pub fn show_on(&self, display: &Display, beside: bool) -> Result<(), JsValue> {
        let shown = display.shown();
        self.core.try_borrow_mut().map_err(|_| thrown(busy()))?.show_on(Some(if beside { shown.beside() } else { shown.clone() }));
        Ok(())
    }

    /// Tell no display from now on.
    #[wasm_bindgen(js_name = showNowhere)]
    pub fn show_nowhere(&self) -> Result<(), JsValue> {
        self.core.try_borrow_mut().map_err(|_| thrown(busy()))?.show_on(None);
        Ok(())
    }

    /// The kind of key this device's model works under (`spans`), from the library's own
    /// table: models of one kind share the secret key, and so what the service holds of it.
    #[wasm_bindgen(getter, js_name = keyClass)]
    pub fn key_class(&self) -> String {
        Class::of(&self.model).map_or("", Class::name).to_string()
    }

    /// Why this device's key is due for renewal, in a sentence, or `undefined` while it is
    /// not: from the device's own count, with nothing asked of the service.
    #[wasm_bindgen(js_name = renewalDue)]
    pub fn renewal_due(&self) -> Promise {
        self.promise(|core, _| async move {
            let core = core.try_borrow().map_err(|_| busy())?;
            Ok(core.renewal_due().await?.map_or(JsValue::UNDEFINED, JsValue::from))
        })
    }

    /// Why this device's key is to be renewed for a release the service has moved its model
    /// to since, in a sentence, or `undefined` while it is on the one in service. Asks the
    /// service.
    #[wasm_bindgen(js_name = movedOn)]
    pub fn moved_on(&self) -> Promise {
        self.promise(|core, _| async move {
            let core = core.try_borrow().map_err(|_| busy())?;
            Ok(core.moved_on().await?.map_or(JsValue::UNDEFINED, JsValue::from))
        })
    }

    /// Renew this device's key if it is due, or carry on a renewal that was cut off (the
    /// core's `renew`): whether the device is on a new key now. Meant for a device object of
    /// its own over the same store, beside the one that works. `tell` hears `("renewal",
    /// undefined, sent, size, line)` for every line the library has. `at_once` does not
    /// wait for the service to have the next keys prepared.
    pub fn renew(&self, tell: Option<Function>, at_once: bool) -> Promise {
        self.promise(move |core, stopped| async move {
            let mut core = core.try_borrow_mut().map_err(|_| busy())?;
            let mut lines = SetUpLines::new();
            let hear = |renewal: Renewal| {
                let Some(line) = renewal.line(&mut lines) else { return };
                let (sent, size) = match &renewal {
                    Renewal::Upload(Progress::Uploading { sent, of }) => ((*sent as f64).into(), (*of as f64).into()),
                    _ => (JsValue::UNDEFINED, JsValue::UNDEFINED),
                };
                told(&tell, &stopped, &Array::of5(&"renewal".into(), &JsValue::UNDEFINED, &sent, &size, &line.into()));
            };
            Ok((core.renew(at_once, pause, hear).await? == Renewed::Done).into())
        })
    }

    // What a call refuses by itself, asked before a session is: nothing is sent.

    /// The incomplete result this text had before under the device's key, in the form of
    /// `text`; `undefined` for a text that has to go. Refuses what `text` would refuse (the
    /// core's `known_text`).
    #[wasm_bindgen(js_name = knownText)]
    pub fn known_text(&self, given: String) -> Promise {
        self.promise(|core, _| async move {
            let found = core.try_borrow_mut().map_err(|_| busy())?.known_text(&given).await?;
            Ok(found.map_or(JsValue::UNDEFINED, |found| found_json(&found, &given)))
        })
    }

    /// Whether `textAgainByHand` would take this text (the core's `check_text_again`).
    #[wasm_bindgen(js_name = checkTextAgain)]
    pub fn check_text_again(&self, given: String) -> Promise {
        self.promise(|core, _| async move {
            core.try_borrow_mut().map_err(|_| busy())?.check_text_again(&given).await.map(|()| JsValue::UNDEFINED)
        })
    }

    /// Whether `teach` would take this name and these labels (the core's `check_teach`).
    #[wasm_bindgen(js_name = checkTeach)]
    pub fn check_teach(&self, name: String, labels: String) -> Promise {
        self.promise(|core, _| async move {
            let labels = Label::list(&labels)?;
            core.try_borrow_mut().map_err(|_| busy())?.check_teach(&name, &labels).await.map(|()| JsValue::UNDEFINED)
        })
    }

    /// Whether this text was sent before under the device's key and got no label, so that
    /// `classify` gives none again and sends nothing. Refuses what `classify` would refuse
    /// (the core's `known_to_have_no_label`).
    #[wasm_bindgen(js_name = knownToHaveNoLabel)]
    pub fn known_to_have_no_label(&self, name: String, given: String) -> Promise {
        self.promise(|core, _| async move {
            core.try_borrow_mut().map_err(|_| busy())?.known_to_have_no_label(&name, &given).await.map(JsValue::from_bool)
        })
    }

    /// Whether `classifyAgainByHand` would take this text (the core's `check_classify_again`).
    #[wasm_bindgen(js_name = checkClassifyAgain)]
    pub fn check_classify_again(&self, name: String, given: String) -> Promise {
        self.promise(|core, _| async move {
            core.try_borrow_mut().map_err(|_| busy())?.check_classify_again(&name, &given).await.map(|()| JsValue::UNDEFINED)
        })
    }

    /// `[known, vector]`: whether this text was sent before under the device's key, and then
    /// what `embed` gives for it again with nothing sent, in the same form. Refuses what
    /// `embed` would refuse (the core's `known`).
    pub fn known(&self, given: String) -> Promise {
        self.promise(|core, _| async move {
            let (known, vector) = match core.try_borrow_mut().map_err(|_| busy())?.known(&given).await? {
                Known::Vector(released) => (true, text(released.json().to_string())),
                Known::NoVector => (true, JsValue::UNDEFINED),
                Known::New => (false, JsValue::UNDEFINED),
            };
            Ok(Array::of2(&known.into(), &vector).into())
        })
    }

    /// Whether `embedAgainByHand` would take this text (the core's `check_embed_again`).
    #[wasm_bindgen(js_name = checkEmbedAgain)]
    pub fn check_embed_again(&self, given: String) -> Promise {
        self.promise(|core, _| async move {
            core.try_borrow_mut().map_err(|_| busy())?.check_embed_again(&given).await.map(|()| JsValue::UNDEFINED)
        })
    }

    /// Put the second upload off, for every program or page on this store, until `sendRest`
    /// is called (the core's `put_rest_off`).
    #[wasm_bindgen(js_name = putRestOff)]
    pub fn put_rest_off(&self) -> Promise {
        self.promise(|core, _| async move {
            core.try_borrow_mut().map_err(|_| busy())?.put_rest_off().await.map(|()| JsValue::UNDEFINED)
        })
    }

    /// Whether keys of the second upload are still to be sent, from what the device keeps:
    /// nothing is asked of the service (the core's `rest_waiting`).
    #[wasm_bindgen(js_name = restWaiting)]
    pub fn rest_waiting(&self) -> Promise {
        self.promise(|core, _| async move {
            core.try_borrow_mut().map_err(|_| busy())?.rest_waiting().await.map(JsValue::from_bool)
        })
    }

    /// The id of the session that stands for `session` now: its own, or the one a key change
    /// put in its place on this device.
    #[wasm_bindgen(js_name = sessionNow)]
    pub fn session_now(&self, session: &str) -> Result<String, JsValue> {
        let session = session_of(session).map_err(thrown)?;
        let core = self.core.try_borrow().map_err(|_| thrown(busy()))?;
        Ok(core.session_now(&session).to_string())
    }

    /// Send the rest of this device's keys, for a release that takes them in two uploads:
    /// `[outcome, detail]`, with `outcome` one of `not_needed`, `arrived`, `gone`, `refused`
    /// (`detail` the service's code) and `taken` (`detail` the other chain). What has
    /// arrived is not sent again; `again` sends a rest once more after two could not be used.
    #[wasm_bindgen(js_name = sendRest)]
    pub fn send_rest(&self, tell: Option<Function>, again: bool) -> Promise {
        self.promise(move |core, stopped| async move {
            let mut core = core.try_borrow_mut().map_err(|_| busy())?;
            let mut lines = SetUpLines::new();
            let hear = |progress| {
                if let Some(event) = event(progress, &mut lines) {
                    told(&tell, &stopped, &event)
                }
            };
            let outcome = match again {
                true => core.send_rest_again(hear).await?,
                false => core.send_rest(hear).await?,
            };
            let (outcome, detail) = match outcome {
                RestOutcome::NotNeeded => ("not_needed", None),
                RestOutcome::Arrived => ("arrived", None),
                RestOutcome::Gone => ("gone", None),
                RestOutcome::Refused => ("refused", None),
                RestOutcome::Taken(chain) => ("taken", Some(chain)),
            };
            Ok(Array::of2(&outcome.into(), &detail.map_or(JsValue::UNDEFINED, JsValue::from)).into())
        })
    }

    /// What the service holds of the account's keys, for showing, as JSON, or `undefined`
    /// when it holds none.
    #[wasm_bindgen(js_name = keysHeld)]
    pub fn keys_held(&self) -> Promise {
        self.promise(|core, _| async move {
            let core = core.try_borrow().map_err(|_| busy())?;
            Ok(match core.keys_held().await? {
                None => JsValue::UNDEFINED,
                Some(held) => text(
                    json!({
                        "bundle": held.bundle,
                        "mine": held.mine,
                        "whole": held.whole,
                        "rest_state": held.rest_state,
                        "rest_sent": held.rest_sent,
                        "rest_size": held.rest_size,
                    })
                    .to_string(),
                ),
            })
        })
    }

    /// The name of the release this device is set up for.
    pub fn release(&self) -> Promise {
        self.promise(|core, _| async move {
            let mut core = core.try_borrow_mut().map_err(|_| busy())?;
            core.release().await.map(text)
        })
    }

    // Sessions.

    /// Ask for a session and follow it until pages can be sent (the core's `session`). `tell`,
    /// if given, hears of every change on the way, as a session's JSON.
    pub fn session(&self, tell: Option<Function>) -> Promise {
        self.promise(|core, stopped| async move {
            let core = core.try_borrow().map_err(|_| busy())?;
            let session = core.session(|session| told(&tell, &stopped, &Array::of1(&text(session_json(session))))).await?;
            Ok(text(session_json(&session)))
        })
    }

    /// This device's open session, if it has one. Asks for nothing.
    #[wasm_bindgen(js_name = currentSession)]
    pub fn current_session(&self) -> Promise {
        self.promise(|core, _| async move {
            let core = core.try_borrow().map_err(|_| busy())?;
            let found = core.current_session().await?;
            Ok(found.map_or(JsValue::UNDEFINED, |session| text(session_json(&session))))
        })
    }

    /// A new session, or this device's open one, as it is now.
    #[wasm_bindgen(js_name = openSession)]
    pub fn open_session(&self) -> Promise {
        self.promise(|core, _| async move {
            let core = core.try_borrow().map_err(|_| busy())?;
            core.open_session().await.map(|session| text(session_json(&session)))
        })
    }

    /// Wait once for news of a session.
    pub fn follow(&self, session: String) -> Promise {
        self.promise(|core, _| async move {
            let core = core.try_borrow().map_err(|_| busy())?;
            core.follow(&session_of(&session)?).await.map(|session| text(session_json(&session)))
        })
    }

    pub fn end(&self, session: String) -> Promise {
        self.promise(|core, _| async move {
            let core = core.try_borrow().map_err(|_| busy())?;
            core.end(&session_of(&session)?).await.map(|()| JsValue::UNDEFINED)
        })
    }

    // A step on a page.

    /// One step of a task on a page, as JSON (the core's own `Step::json`): the browser
    /// calls that passed the rules, with what the rules held back, or a stop. The page is
    /// read and sealed, counted under its key, sent, and its reply opened and judged, all
    /// by the core; `look` ([`Looks`]) looks at each control of the live page once the
    /// reply has come. A control it says nothing of is refused.
    pub fn step(&self, session: String, form: &Form, snapshot: String, look: Function) -> Promise {
        let task = form.task();
        self.promise(|core, stopped| async move {
            let mut core = core.try_borrow_mut().map_err(|_| busy())?;
            let mut task = task.try_borrow_mut().map_err(|_| busy())?;
            let mut looks = Looks { look, stopped, frames: None };
            let step = core.step(&session_of(&session)?, &mut task, &snapshot, &mut looks).await?;
            Ok(text(step.json().to_string()))
        })
    }

    // A text.

    /// Read a text and say what was found in it, as JSON: the core's own `Found::json` with
    /// places as JavaScript indexes a string, and `redacted`. `tell`, if given, hears
    /// `(answered, parts)` as the parts of the text come back.
    pub fn text(&self, session: String, given: String, tell: Option<Function>) -> Promise {
        self.promise(|core, stopped| async move {
            let mut core = core.try_borrow_mut().map_err(|_| busy())?;
            let session = session_of(&session)?;
            Ok(found_json(&core.text(&session, &given, hearing(&tell, &stopped)).await?, &given))
        })
    }

    /// One text again that came back incomplete, at a person's word (the core's
    /// `text_again_by_hand`); any other is refused.
    #[wasm_bindgen(js_name = textAgainByHand)]
    pub fn text_again_by_hand(&self, session: String, given: String, tell: Option<Function>) -> Promise {
        self.promise(|core, stopped| async move {
            let mut core = core.try_borrow_mut().map_err(|_| busy())?;
            let session = session_of(&session)?;
            Ok(found_json(&core.text_again_by_hand(&session, &given, hearing(&tell, &stopped)).await?, &given))
        })
    }

    // A text's label.

    /// Teach the device a set of labels and keep it as `name`. `labels` is JSON, a list of
    /// `{"label", "description", "examples"}`; what comes back is JSON too: words, counts
    /// and flags, and nothing of what was decrypted.
    pub fn teach(&self, session: String, name: String, labels: String, tell: Option<Function>) -> Promise {
        self.promise(|core, stopped| async move {
            let labels = Label::list(&labels)?;
            let mut core = core.try_borrow_mut().map_err(|_| busy())?;
            let session = session_of(&session)?;
            let taught = core.teach(&session, &name, &labels, hearing(&tell, &stopped)).await?;
            Ok(text(taught.json().to_string()))
        })
    }

    /// A text's vector as the library lets one leave the device (the core's `embed`: noised,
    /// rounded, released once a text under a key of its own), as JSON: `{"values", "step",
    /// "cut_short"}`; `undefined` for a text whose reply could not be used. A device for
    /// another model than one whose vectors may leave is refused by the library.
    pub fn embed(&self, session: String, given: String) -> Promise {
        self.promise(|core, _| async move {
            let session = session_of(&session)?;
            let mut core = core.try_borrow_mut().map_err(|_| busy())?;
            let released = core.embed(&session, &given).await?;
            Ok(released.map_or(JsValue::UNDEFINED, |released| text(released.json().to_string())))
        })
    }

    /// One text again that got no vector, at a person's word (the core's
    /// `embed_again_by_hand`); any other is refused.
    #[wasm_bindgen(js_name = embedAgainByHand)]
    pub fn embed_again_by_hand(&self, session: String, given: String) -> Promise {
        self.promise(|core, _| async move {
            let session = session_of(&session)?;
            let released = core.try_borrow_mut().map_err(|_| busy())?.embed_again_by_hand(&session, &given).await?;
            Ok(released.map_or(JsValue::UNDEFINED, |released| text(released.json().to_string())))
        })
    }

    /// Sort a text into the labels taught as `name`, as JSON: `{"label", "next",
    /// "cut_short"}`, labels and a flag; `undefined` for a text whose reply could not be
    /// used. No score and no vector comes back in any form.
    pub fn classify(&self, session: String, name: String, given: String, most: usize) -> Promise {
        self.promise(move |core, _| async move {
            let mut core = core.try_borrow_mut().map_err(|_| busy())?;
            let sorted = core.classify(&session_of(&session)?, &name, &given, most).await?;
            Ok(sorted.map_or(JsValue::UNDEFINED, |sorted| text(sorted.json().to_string())))
        })
    }

    /// One text again that got no label, at a person's word (the core's
    /// `classify_again_by_hand`); any other is refused.
    #[wasm_bindgen(js_name = classifyAgainByHand)]
    pub fn classify_again_by_hand(&self, session: String, name: String, given: String, most: usize) -> Promise {
        self.promise(move |core, _| async move {
            let session = session_of(&session)?;
            let sorted = core.try_borrow_mut().map_err(|_| busy())?.classify_again_by_hand(&session, &name, &given, most).await?;
            Ok(sorted.map_or(JsValue::UNDEFINED, |sorted| text(sorted.json().to_string())))
        })
    }

    /// The labels taught as `name`, in the order they were given, or `undefined`.
    pub fn labels(&self, name: String) -> Promise {
        self.promise(|core, _| async move {
            let core = core.try_borrow().map_err(|_| busy())?;
            Ok(match core.labels(&name).await? {
                None => JsValue::UNDEFINED,
                Some(labels) => labels.iter().map(|label| JsValue::from_str(label)).collect::<Array>().into(),
            })
        })
    }

    /// Forget the labels taught as `name`.
    pub fn forget(&self, name: String) -> Promise {
        self.promise(|core, _| async move {
            let mut core = core.try_borrow_mut().map_err(|_| busy())?;
            core.forget(&name).await.map(|()| JsValue::UNDEFINED)
        })
    }

    // Usage.

    /// What the account's pages have used, as JSON: `{"totals": {...}, "pages": [...]}`.
    pub fn usage(&self) -> Promise {
        self.promise(|core, _| async move {
            let core = core.try_borrow().map_err(|_| busy())?;
            let usage = core.usage().await?;
            let pages: Vec<Value> = usage.pages.iter().map(page_record).collect();
            let totals = json!({
                "pages": usage.totals.pages,
                "ciphertexts": usage.totals.ciphertexts,
                "streams": usage.totals.streams,
                "compute_seconds": usage.totals.compute_seconds,
            });
            Ok(text(json!({"totals": totals, "pages": pages}).to_string()))
        })
    }
}

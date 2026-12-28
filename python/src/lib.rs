//! BlindAPI for Python: the Rust client (`blindapi`, the crate in `../sdk`) behind an
//! extension module. Nothing is computed or decided here. Keys, sealing, opening, the calls
//! to the service, the loop's rules and the checks on every action are the Rust library's;
//! this file hands Python's arguments to it and its answers back.
//!
//! The module is `blindapi._native`, and the package beside it (`../blindapi`) is what a
//! developer imports. What holds here as everywhere: the secret
//! key never crosses into Python at all (it is made, kept, read and used on this side), and
//! neither does a decrypted score. Nothing here prints or logs.
//!
//! Every call that waits (on the network, or on making keys) lets go of the interpreter
//! while it does, so other Python threads run; that is what the package's `Async` classes
//! lean on.

mod place;
mod shown;
mod surroundings;
mod task;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;

use blindapi::api::{PageState, SessionState};
use blindapi::native::{Folder, Http};
use blindapi::wire::PageRecord;
use blindapi::text::Units;
use blindapi::shown::Shown;
use blindapi::{Error, Found, Known, Label, Mend, Progress, Renewal, Renewed, RestOutcome, SetUpLines, Store, TextProgress, Token};
use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use serde_json::json;

use place::{Place, Where};
use shown::Display;
use surroundings::{Stopped, Wire};
use task::{said_of, Earlier, PyLook, Task};

create_exception!(_native, BlindAPIError, PyException);
create_exception!(_native, UnreachableError, BlindAPIError);
create_exception!(_native, NotSignedInError, BlindAPIError);
// An API key the service doesn't take is not signed in either: whoever handles that handles this.
create_exception!(_native, ApiKeyError, NotSignedInError);
create_exception!(_native, NotFoundError, BlindAPIError);
create_exception!(_native, RefusedError, BlindAPIError);
create_exception!(_native, ProtocolError, BlindAPIError);
create_exception!(_native, ServerError, BlindAPIError);
// No machine for a session is something on the service's side: whoever handles that handles this.
create_exception!(_native, CapacityError, ServerError);
create_exception!(_native, ReleaseError, BlindAPIError);
create_exception!(_native, StoreError, BlindAPIError);
create_exception!(_native, NotSetUpError, BlindAPIError);
create_exception!(_native, UnusableError, BlindAPIError);
// A retired key is a device that has to be set up again: whoever handles that handles this.
create_exception!(_native, KeyRetiredError, NotSetUpError);

/// The library's error as the Python exception of the same kind. A refusal carries the
/// service's code, which is what a program reads, as `code`, and its words as `detail`.
fn raised(py: Python<'_>, error: Error) -> PyErr {
    let words = error.to_string();
    match error {
        Error::Unreachable(_) => UnreachableError::new_err(words),
        Error::NotSignedIn => NotSignedInError::new_err(words),
        Error::ApiKey(_) => ApiKeyError::new_err(words),
        Error::NotFound => NotFoundError::new_err(words),
        Error::Refused(refusal) => {
            let error = RefusedError::new_err(words);
            let value = error.value(py);
            let set = value
                .setattr("code", refusal.code)
                .and_then(|()| value.setattr("detail", refusal.detail));
            match set {
                Ok(()) => error,
                Err(other) => other,
            }
        }
        Error::Backend(_) => ProtocolError::new_err(words),
        Error::Server(_) => ServerError::new_err(words),
        Error::Capacity(_) => CapacityError::new_err(words),
        Error::Release(_) => ReleaseError::new_err(words),
        Error::Store(_) => StoreError::new_err(words),
        Error::NotSetUp(_) => NotSetUpError::new_err(words),
        Error::Unusable(_) => UnusableError::new_err(words),
        Error::KeyRetired(_) => KeyRetiredError::new_err(words),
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
fn page_record(page: &PageRecord) -> serde_json::Value {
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

/// A session as the service last described it.
#[pyclass(frozen, module = "blindapi._native")]
pub struct Session {
    inner: blindapi::Session,
}

#[pymethods]
impl Session {
    #[getter]
    fn id(&self) -> &str {
        &self.inner.id
    }

    #[getter]
    fn state(&self) -> &'static str {
        session_state(self.inner.state)
    }

    #[getter]
    fn revision(&self) -> u64 {
        self.inner.revision
    }

    /// Why it waits or is over, for a program: one of the library's own words, or empty.
    #[getter]
    fn reason(&self) -> &'static str {
        self.inner.reason_word()
    }

    /// Seconds until the session is ready, about, when the service can say.
    #[getter]
    fn estimate(&self) -> Option<f64> {
        self.inner.estimate
    }

    #[getter]
    fn created_at(&self) -> &str {
        &self.inner.created_at
    }

    #[getter]
    fn ready_at(&self) -> Option<&str> {
        self.inner.ready_at.as_deref()
    }

    #[getter]
    fn idle_ends_at(&self) -> Option<&str> {
        self.inner.idle_ends_at.as_deref()
    }

    #[getter]
    fn ended_at(&self) -> Option<&str> {
        self.inner.ended_at.as_deref()
    }

    /// The release whose model the session is with, such as `scribe-1`.
    #[getter]
    fn release(&self) -> Option<&str> {
        self.inner.release.as_deref()
    }

    /// Whether it takes longer than the service had said.
    #[getter]
    fn slower(&self) -> bool {
        self.inner.slower
    }

    #[getter]
    fn is_ready(&self) -> bool {
        self.inner.is_ready()
    }

    #[getter]
    fn is_over(&self) -> bool {
        self.inner.is_over()
    }

    /// One line on where the session is, for a person. On the first news of a session that
    /// waits for a machine to start, what that wait is comes before it, on lines of its own.
    /// A session that is ready also says when it ends and how to end it now: an open session
    /// keeps a machine running.
    fn describe(&self) -> String {
        let mut words = self.inner.describe();
        if let Some(how) = self.how_to_end() {
            words.push_str(". ");
            words.push_str(&how);
        }
        words
    }

    /// For a session that is ready, when it ends and how to end it now, as a sentence;
    /// `None` in any other state. `describe()` ends with it.
    #[getter]
    fn how_to_end(&self) -> Option<String> {
        if !self.inner.is_ready() {
            return None;
        }
        let after = match idle_minutes(self.inner.idle_ends_at.as_deref()) {
            Some(1) => "after about a minute".to_string(),
            Some(minutes) => format!("after about {minutes} minutes"),
            None => "after some minutes".to_string(),
        };
        Some(format!(
            "The session ends {after} without a request; end it at once with client.sessions.end(), or by leaving `with BlindAPI(...) as client:`"
        ))
    }

    /// What the wait at the start of a session is, in plain words, while a machine is being
    /// started for it; `None` in any other state. `describe()` says it once for a session
    /// that is followed with `session()`; this is for a caller that follows one itself.
    #[getter]
    fn cold_start(&self) -> Option<String> {
        self.inner.cold_start()
    }

    /// Whether this is the news with which `describe()` says what the wait is.
    #[getter]
    fn explains_wait(&self) -> bool {
        self.inner.explain_wait && self.inner.cold_start().is_some()
    }

    fn __repr__(&self) -> String {
        format!("Session({}, {})", self.inner.id, self.state())
    }
}

/// The whole minutes from now until a time the service gave (`2026-01-01T00:00:00Z`, with
/// or without a fraction of a second), rounded to the nearest and at least one; `None` for
/// no time, one that is past, or one written another way.
fn idle_minutes(ends_at: Option<&str>) -> Option<u64> {
    let text = ends_at?.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let mut date = date.split('-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (date.next()??, date.next()??, date.next()??);
    let mut time = time.split(':');
    let hours: i64 = time.next()?.parse().ok()?;
    let minutes: i64 = time.next()?.parse().ok()?;
    let seconds: f64 = time.next()?.parse().ok()?;
    // Days since 1970-01-01 of a date in the Gregorian calendar.
    let (y, m) = if month <= 2 { (year - 1, month + 9) } else { (year, month - 3) };
    let era = y.div_euclid(400);
    let of_era = y.rem_euclid(400);
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + (153 * m + 2) / 5 + day - 1 - 719_468;
    let ends = (days * 86_400 + hours * 3_600 + minutes * 60) as f64 + seconds;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64();
    let left = ends - now;
    (left > 0.0).then(|| ((left / 60.0).round() as u64).max(1))
}

/// Where a folder keeps a device's sign-in: the `blindapi` program's own file.
const ACCOUNT: &str = blindapi::store::ACCOUNT;

/// What to show a person so that they can sign this device in from a browser: the page to
/// open, on the service itself, and the code to check there. The secret the sign-in's
/// token is given for stays inside and is in no attribute and no `repr`.
#[pyclass(frozen, module = "blindapi._native")]
pub struct SignInOffer {
    inner: blindapi::SignInOffer,
}

#[pymethods]
impl SignInOffer {
    /// The page to open, on the service itself.
    #[getter]
    fn address(&self) -> &str {
        &self.inner.address
    }

    /// The code the page shows too: allow the sign-in only if it is this one.
    #[getter]
    fn code(&self) -> &str {
        &self.inner.code
    }

    /// The same page with the code already in it, where the service gives one.
    #[getter]
    fn address_with_code(&self) -> Option<&str> {
        self.inner.address_with_code.as_deref()
    }

    /// Seconds the code works for.
    #[getter]
    fn expires_in(&self) -> u64 {
        self.inner.expires_in
    }

    fn __repr__(&self) -> String {
        format!("SignInOffer({}, {})", self.inner.address, self.inner.code)
    }
}

/// The sign-in a folder keeps (`account.json`), as `(service, token)`, or `None` where it
/// keeps none: what the `blindapi` program's `sign-in` left there, or `keep_account`.
#[pyfunction]
fn kept_account(py: Python<'_>, home: std::path::PathBuf) -> PyResult<Option<(String, String)>> {
    if !home.join(ACCOUNT).is_file() {
        return Ok(None);
    }
    let folder = Folder::at(&home).map_err(|error| raised(py, error))?;
    let kept = folder.get(ACCOUNT).map_err(|error| raised(py, Error::Store(error)))?;
    let account: Option<serde_json::Value> = kept.and_then(|text| serde_json::from_slice(&text).ok());
    Ok(account.and_then(|account| Some((account["backend"].as_str()?.to_string(), account["token"].as_str()?.to_string()))))
}

type Inner = blindapi::Device<Wire, Place>;

/// A device: an account on a service and the folder its secret key is kept in.
#[pyclass(frozen, module = "blindapi._native")]
pub struct Device {
    inner: Arc<Mutex<Inner>>,
    /// The model the device is for, without its number.
    model: String,
    /// What a second device over the same folder is made from, for sending the rest of the
    /// keys while this one works.
    keys_at_once: bool,
    base_url: String,
    /// The folder, or the program's own store with its key.
    place: Where,
    transport: Option<Py<PyAny>>,
    /// What stops the rest's upload ([`Device::stop_rest`]).
    rest_stopped: Stopped,
    /// The thread a call is running on, so that a call made from inside a callback of that
    /// call is refused instead of waiting on itself for ever.
    busy: Arc<Mutex<Option<ThreadId>>>,
    stopped: Stopped,
    /// The display of the client this is a device of, if it has one.
    shown: Option<Shown>,
}

/// A stage of the first run or of the rest's upload, as `(stage, name, done, total, line)`:
/// `line` is the library's own sentence for it ([`SetUpLines`]).
type Event = (&'static str, Option<String>, Option<u64>, Option<u64>, String);

/// What a caller is told of a piece of progress, or `None` for one the library has no line
/// for: an upload is told of every tenth of the way, not at every part.
fn event(progress: Progress, lines: &mut SetUpLines) -> Option<Event> {
    let line = lines.line(&progress)?;
    let (stage, name, done, total) = staged(progress);
    Some((stage, name, done, total, line))
}

fn staged(progress: Progress) -> (&'static str, Option<String>, Option<u64>, Option<u64>) {
    let none = None::<u64>;
    match progress {
        Progress::Release(name) => ("release", Some(name), none, none),
        Progress::Fetching(what, size) => ("fetching", Some(what.to_string()), none, Some(size)),
        Progress::SecretMade => ("secret_made", None, none, none),
        Progress::Replaces(bundle) => ("replaces", Some(bundle), none, none),
        Progress::MakingKeys { made, of } => {
            ("making_keys", None, Some(made as u64), Some(of as u64))
        }
        Progress::Uploading { sent, of } => ("uploading", None, Some(sent), Some(of)),
        Progress::Ready => ("ready", None, none, none),
        Progress::AtOnce(why) => ("at_once", Some(why), none, none),
        Progress::Rest { sent, of } => ("rest", None, Some(sent), Some(of)),
        Progress::Whole => ("whole", None, none, none),
        Progress::KeyRetired(why) => ("key_retired", Some(why), none, none),
    }
}

/// The library's device for `model` over its place.
fn made(base_url: &str, wire: Wire, place: Where, model: &str, keys_at_once: bool) -> Result<Inner, Error> {
    let device = blindapi::Device::new(base_url, wire, place.open()?)?.for_model(model);
    Ok(if keys_at_once { device.keys_at_once() } else { device })
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What was found in a text as JSON: the library's own `Found::json` with places counted in
/// characters, as Python indexes a string, and `redacted`, the text with every span and
/// every unchecked stretch replaced.
fn found_json(found: &Found, text: &str) -> String {
    let mut json = found.json(text, Units::Chars);
    json["redacted"] = found.redacted(text).into();
    json.to_string()
}

/// A step is running on this thread, until this is dropped.
struct Stepping(Arc<Mutex<Option<ThreadId>>>);

impl Stepping {
    fn begins(stepping: Arc<Mutex<Option<ThreadId>>>) -> Stepping {
        *locked(&stepping) = Some(std::thread::current().id());
        Stepping(stepping)
    }
}

impl Drop for Stepping {
    fn drop(&mut self) {
        *locked(&self.0) = None;
    }
}

impl Device {
    /// The caller's callback hearing how far a text has got: `(answered, parts)`.
    fn hearing(&self, tell: Option<Py<PyAny>>) -> impl FnMut(TextProgress) + Send {
        let stopped = self.stopped.clone();
        move |progress| {
            let Some(tell) = &tell else { return };
            let event = (progress.answered, progress.parts);
            Python::attach(|py| stopped.unless(tell.call1(py, event)));
        }
    }

    /// Run `work` on a second device over the same folder, signed with `token`, while this
    /// one goes on with its own calls: for what goes up beside the device's work (the rest
    /// of its keys, a renewal). `stop_rest` stops it at its next request.
    fn beside<R: Send>(
        &self,
        py: Python<'_>,
        token: String,
        work: impl FnOnce(&mut Inner, &Stopped) -> Result<R, Error> + Send,
    ) -> PyResult<R> {
        // An earlier stop is over: this is a new try.
        self.rest_stopped.take();
        let stopped = self.rest_stopped.clone();
        let wire = match &self.transport {
            Some(send) => Wire::python(send.clone_ref(py), stopped.clone()),
            None => Wire::http(Http::new(), stopped.clone()),
        };
        let (base_url, place, model) = (self.base_url.as_str(), self.place.again(py), &self.model);
        let outcome = py.detach(move || {
            let mut device =
                blindapi::Device::new(base_url, wire, place.open()?)?.for_model(model);
            device.show_on(self.shown.as_ref().map(Shown::beside));
            device.sign(Token::new(token));
            work(&mut device, &stopped)
        });
        if let Some(stopped) = self.rest_stopped.take() {
            return Err(stopped);
        }
        outcome.map_err(|error| raised(py, error))
    }

    /// Run `work` on the device with the interpreter let go. If Python stopped the work on
    /// the way (an exception out of a callback or a transport, Ctrl-C), that is what the
    /// caller hears, whatever the work itself came to.
    fn run<R: Send>(
        &self,
        py: Python<'_>,
        work: impl FnOnce(&mut Inner) -> Result<R, Error> + Send,
    ) -> PyResult<R> {
        let here = std::thread::current().id();
        if *locked(&self.busy) == Some(here) {
            return Err(PyRuntimeError::new_err(
                "the device was called from inside one of its own callbacks",
            ));
        }
        let (inner, busy) = (self.inner.clone(), self.busy.clone());
        let outcome = py.detach(move || {
            let mut device = locked(&inner);
            *locked(&busy) = Some(here);
            let outcome = work(&mut device);
            *locked(&busy) = None;
            outcome
        });
        if let Some(stopped) = self.stopped.take() {
            return Err(stopped);
        }
        outcome.map_err(|error| raised(py, error))
    }
}

#[pymethods]
impl Device {

    /// `home` is the folder the device keeps its things in (made if missing, closed to
    /// everyone but its owner). `model` is the model the device is for, without its number
    /// (`scribe`): its set-up, its sessions and its pages are that model's. One folder
    /// serves every model: the secret key and the keys sent to the service are shared.
    /// `transport`, if given, sends every request instead of the built-in HTTP client: it is
    /// called with `(method, url, headers, body, timeout_seconds)` and returns
    /// `(status, headers, body)`.
    /// `keys_at_once` sends every key in one upload even where a release takes them in
    /// two.
    #[new]
    /// `store`, if given, is the program's own store in the folder's place (`get`, `put`,
    /// `remove` and `compare_and_set`), and everything in it is sealed with `store_key`.
    #[pyo3(signature = (base_url, home, model, transport=None, keys_at_once=false, display=None, store=None, store_key=None))]
    fn new(
        py: Python<'_>,
        base_url: &str,
        home: std::path::PathBuf,
        model: &str,
        transport: Option<Py<PyAny>>,
        keys_at_once: bool,
        display: Option<&Display>,
        store: Option<Py<PyAny>>,
        store_key: Option<&str>,
    ) -> PyResult<Device> {
        let place = match store {
            Some(store) => Where::own(py, store, store_key.ok_or_else(|| PyValueError::new_err("a store needs its store key"))?)?,
            None => Where::Home(home),
        };
        forward_logs(py);
        let stopped = Stopped::default();
        let wire = match &transport {
            Some(send) => Wire::python(send.clone_ref(py), stopped.clone()),
            None => Wire::http(Http::new(), stopped.clone()),
        };
        let shown = display.and_then(Display::shown);
        let mut inner = made(base_url, wire, place.again(py), model, keys_at_once).map_err(|e| raised(py, e))?;
        inner.show_on(shown.clone());
        Ok(Device {
            keys_at_once,
            inner: Arc::new(Mutex::new(inner)),
            model: model.to_string(),
            base_url: base_url.to_string(),
            place,
            transport,
            rest_stopped: Stopped::default(),
            busy: Arc::default(),
            stopped,
            shown,
        })
    }

    // The account.

    fn sign(&self, py: Python<'_>, token: &str) -> PyResult<()> {
        self.run(py, |device| {
            device.sign(Token::new(token));
            Ok(())
        })
    }

    /// The token that signs this device's calls, for keeping it (with care) between runs.
    fn token(&self, py: Python<'_>) -> PyResult<Option<String>> {
        self.run(py, |device| {
            Ok(device.token().map(|token| token.reveal().to_string()))
        })
    }

    /// Begin a sign-in from a browser: what to show the person (the library's own
    /// `begin_sign_in`). `name` is what this device calls itself, which the service's page
    /// shows as the device's own words. Nothing is kept, and the device is not signed in
    /// until `finish_sign_in` returns. No password is asked for or seen here.
    fn begin_sign_in(&self, py: Python<'_>, name: &str) -> PyResult<SignInOffer> {
        let inner = self.run(py, |device| device.begin_sign_in(name))?;
        Ok(SignInOffer { inner })
    }

    /// Wait for the person to sign in on the service's page and allow the sign-in there.
    /// Then the device is signed in (`token()` is the token to keep) and the value is
    /// `(account, expires_at)`, the service's own word for both. `tell`, if given, hears
    /// the seconds the code still works for, before each ask. A sign-in nobody allowed in
    /// time, or that was refused on the page, raises `RefusedError` with its code.
    #[pyo3(signature = (offer, tell=None))]
    fn finish_sign_in(&self, py: Python<'_>, offer: &SignInOffer, tell: Option<Py<PyAny>>) -> PyResult<(String, String)> {
        let stopped = self.stopped.clone();
        let signed_in = self.run(py, move |device| {
            device.finish_sign_in(&offer.inner, |left| {
                let Some(tell) = &tell else { return };
                Python::attach(|py| stopped.unless(tell.call1(py, (left,))));
            })
        })?;
        Ok((signed_in.account, signed_in.expires_at))
    }

    /// Keep this device's sign-in in its folder, in the file the `blindapi` program keeps
    /// its own in (`account.json`: the service's address and the token), so that the
    /// program and the next run of a script find the device signed in; the sign-in that was
    /// there before is ended (`Core::keep_sign_in`), and what to do where it could not be is
    /// returned. The folder and the file are their owner's alone.
    fn keep_account(&self, py: Python<'_>) -> PyResult<Option<String>> {
        self.run(py, |device| device.keep_sign_in())
    }

    /// Forget the sign-in kept in the folder. The secret key and the models' files stay.
    fn forget_account(&self, py: Python<'_>) -> PyResult<()> {
        self.run(py, |device| device.store_mut().remove(ACCOUNT).map_err(Error::Store))
    }

    /// End the sign-in on the service's side. Every device that holds its token is then to
    /// `unsign`.
    fn sign_out(&self, py: Python<'_>) -> PyResult<()> {
        self.run(py, |device| device.sign_out())
    }

    /// Hold no token from now on: the device made anew over the same folder, signed in as
    /// nobody, so that a call refuses without a request.
    fn unsign(&self, py: Python<'_>) -> PyResult<()> {
        let wire = match &self.transport {
            Some(send) => Wire::python(send.clone_ref(py), self.stopped.clone()),
            None => Wire::http(Http::new(), self.stopped.clone()),
        };
        let (base_url, place, model, keys_at_once) = (&self.base_url, self.place.again(py), &self.model, self.keys_at_once);
        self.run(py, move |device| {
            *device = made(base_url, wire, place, model, keys_at_once)?;
            Ok(())
        })
    }

    // First run.

    /// Whether the service has this device's model in service.
    fn in_service(&self, py: Python<'_>) -> PyResult<bool> {
        let model = self.model.as_str();
        self.run(py, |device| {
            match device.api().release_of(model).send(device.transport()) {
                Ok(_) => Ok(true),
                Err(Error::NotFound) => Ok(false),
                Err(other) => Err(other),
            }
        })
    }

    /// Everything a device needs before its first step, and nothing if it is all there.
    /// `tell`, if given, is called with `(stage, name, done, total)` as the work goes on.
    /// `by_itself` is for a set-up nobody asked for, run because the service refuses the keys
    /// it has: it changes no encoder (`Device::set_up_by_itself`).
    #[pyo3(signature = (tell=None, by_itself=false))]
    fn set_up(&self, py: Python<'_>, tell: Option<Py<PyAny>>, by_itself: bool) -> PyResult<()> {
        let stopped = self.stopped.clone();
        self.run(py, move |device| {
            let mut lines = SetUpLines::new();
            let hear = |progress| {
                let (Some(tell), Some(event)) = (&tell, event(progress, &mut lines)) else { return };
                Python::attach(|py| stopped.unless(tell.call1(py, event)));
            };
            match by_itself {
                true => device.set_up_by_itself(hear),
                false => device.set_up(hear),
            }
        })
    }

    /// What to do about a session the service refused with `code` (`Device::mend`): `not` where
    /// the refusal is the caller's to hear, `ask_again`, or `send_keys`: then a set-up by itself
    /// comes first.
    fn mend(&self, py: Python<'_>, code: &str) -> PyResult<&'static str> {
        self.run(py, |device| {
            Ok(match device.mend(code)? {
                Mend::Not => "not",
                Mend::AskAgain => "ask_again",
                Mend::SendKeys => "send_keys",
            })
        })
    }

    /// The kind of key this device's model works under (`spans`), from the library's own
    /// table: models of one kind share the secret key, and so what the service holds of it.
    #[getter]
    fn key_class(&self) -> &'static str {
        blindapi::Class::of(&self.model).map_or("", blindapi::Class::name)
    }

    // What a call refuses by itself, asked before a session is: nothing is sent.

    /// The incomplete result this text had before under the device's key, in the form of
    /// `text`; `None` for a text that has to go. Refuses what `text` would refuse
    /// (`Device::known_text`).
    fn known_text(&self, py: Python<'_>, text: &str) -> PyResult<Option<String>> {
        self.run(py, |device| Ok(device.known_text(text)?.map(|found| found_json(&found, text))))
    }

    /// Whether `text_again_by_hand` would take this text (`Device::check_text_again`).
    fn check_text_again(&self, py: Python<'_>, text: &str) -> PyResult<()> {
        self.run(py, |device| device.check_text_again(text))
    }

    /// Whether `teach` would take this name and these labels (`Device::check_teach`).
    fn check_teach(&self, py: Python<'_>, name: &str, labels: &str) -> PyResult<()> {
        let labels = Label::list(labels).map_err(|error| raised(py, error))?;
        self.run(py, move |device| device.check_teach(name, &labels))
    }

    /// Whether this text was sent before under the device's key and got no label, so that
    /// `classify` gives none again and sends nothing. Refuses what `classify` would refuse
    /// (`Device::known_to_have_no_label`).
    fn known_to_have_no_label(&self, py: Python<'_>, name: &str, text: &str) -> PyResult<bool> {
        self.run(py, |device| device.known_to_have_no_label(name, text))
    }

    /// Whether `classify_again_by_hand` would take this text (`Device::check_classify_again`).
    fn check_classify_again(&self, py: Python<'_>, name: &str, text: &str) -> PyResult<()> {
        self.run(py, |device| device.check_classify_again(name, text))
    }

    /// Whether this text was sent before under the device's key, and then what `embed` gives
    /// for it again with nothing sent, in the same form. Refuses what `embed` would refuse
    /// (`Device::known`).
    fn known(&self, py: Python<'_>, text: &str) -> PyResult<(bool, Option<String>)> {
        self.run(py, |device| {
            Ok(match device.known(text)? {
                Known::Vector(released) => (true, Some(released.json().to_string())),
                Known::NoVector => (true, None),
                Known::New => (false, None),
            })
        })
    }

    /// Whether `embed_again_by_hand` would take this text (`Device::check_embed_again`).
    fn check_embed_again(&self, py: Python<'_>, text: &str) -> PyResult<()> {
        self.run(py, |device| device.check_embed_again(text))
    }

    /// The id of the session that stands for `session` now: its own, or the one a key change
    /// put in its place on this device.
    fn session_now(&self, py: Python<'_>, session: &Session) -> PyResult<String> {
        self.run(py, |device| Ok(device.session_now(&session.inner).to_string()))
    }

    /// In the build for tests alone: take `bundle` for this device's own ready bundle in the
    /// session's lookup, and nowhere else, so that a test's canned session naming it is found
    /// without an upload (`Core::hold_bundle_for_tests`).
    #[cfg(feature = "test-only")]
    #[pyo3(name = "_hold_bundle_for_tests")]
    fn hold_bundle_for_tests(&self, py: Python<'_>, bundle: &str) -> PyResult<()> {
        self.run(py, |device| {
            device.hold_bundle_for_tests(bundle);
            Ok(())
        })
    }

    /// Put the second upload off, for every program on this folder, until `send_rest` is
    /// called (`Device::put_rest_off`).
    fn put_rest_off(&self, py: Python<'_>) -> PyResult<()> {
        self.run(py, |device| device.put_rest_off())
    }

    /// Whether keys of the second upload are still to be sent, from what the device keeps:
    /// nothing is asked of the service (`Device::rest_waiting`).
    fn rest_waiting(&self, py: Python<'_>) -> PyResult<bool> {
        self.run(py, |device| device.rest_waiting())
    }

    /// Why this device's key is due for renewal, in a sentence, or `None` while it is not:
    /// from the device's own count, with nothing asked of the service.
    fn renewal_due(&self, py: Python<'_>) -> PyResult<Option<String>> {
        self.run(py, |device| device.renewal_due())
    }

    /// Why this device's key is to be renewed for a release the service has moved its model
    /// to since, in a sentence, or `None` while it is on the one in service. Asks the service.
    fn moved_on(&self, py: Python<'_>) -> PyResult<Option<String>> {
        self.run(py, |device| device.moved_on())
    }

    /// Renew this device's key if it is due, or carry on a renewal that was cut off
    /// (`Device::renew`), beside the device's work. Whether the device is on a new key now.
    /// `tell` hears `("renewal", None, sent, size, line)` for every line the library has.
    /// `at_once` does not wait for the service to have the next keys prepared.
    #[pyo3(signature = (tell=None, at_once=false))]
    fn renew(&self, py: Python<'_>, tell: Option<Py<PyAny>>, at_once: bool) -> PyResult<bool> {
        let Some(token) = self.token(py)? else {
            return Err(raised(py, Error::NotSignedIn));
        };
        let renewed = self.beside(py, token, move |device, stopped| {
            let mut lines = SetUpLines::new();
            device.renew(at_once, |renewal| {
                let (Some(tell), Some(line)) = (&tell, renewal.line(&mut lines)) else { return };
                let (sent, size) = match &renewal {
                    Renewal::Upload(Progress::Uploading { sent, of }) => (Some(*sent), Some(*of)),
                    _ => (None, None),
                };
                let event: Event = ("renewal", None, sent, size, line);
                Python::attach(|py| stopped.unless(tell.call1(py, event)));
            })
        })?;
        Ok(renewed == Renewed::Done)
    }

    /// Send the rest of this device's keys, for a release that takes them in two uploads,
    /// and say how it came out: `(outcome, detail)` with `outcome` one of `not_needed`,
    /// `arrived`, `gone`, `refused` (`detail` the service's code) and `taken` (`detail`
    /// the other chain). Safe to call again: what has arrived is not sent again.
    ///
    /// It runs on a second device over the same folder, so this one's sessions and pages
    /// go on meanwhile; `tell` hears `(stage, name, done, total)` on the thread this was
    /// called from. `again` sends a rest once more after two could not be used.
    #[pyo3(signature = (tell=None, again=false))]
    fn send_rest(
        &self,
        py: Python<'_>,
        tell: Option<Py<PyAny>>,
        again: bool,
    ) -> PyResult<(&'static str, Option<String>)> {
        let Some(token) = self.token(py)? else {
            return Err(raised(py, Error::NotSignedIn));
        };
        let outcome = self.beside(py, token, move |device, stopped| {
            let mut lines = SetUpLines::new();
            let hear = |progress| {
                let (Some(tell), Some(event)) = (&tell, event(progress, &mut lines)) else { return };
                Python::attach(|py| stopped.unless(tell.call1(py, event)));
            };
            match again {
                true => device.send_rest_again(hear),
                false => device.send_rest(hear),
            }
        });
        Ok(match outcome? {
            RestOutcome::NotNeeded => ("not_needed", None),
            RestOutcome::Arrived => ("arrived", None),
            RestOutcome::Gone => ("gone", None),
            RestOutcome::Refused => ("refused", None),
            RestOutcome::Taken(chain) => ("taken", Some(chain)),
        })
    }

    /// Stop the rest's upload at its next request: the `send_rest` under way raises
    /// `KeyboardInterrupt`. What has arrived stays, and a later `send_rest` carries on.
    fn stop_rest(&self) {
        let stop = pyo3::exceptions::PyKeyboardInterrupt::new_err("the rest of the keys was stopped");
        self.rest_stopped.unless(Err::<(), _>(stop));
    }

    /// What the service holds of the account's keys, for showing: `(bundle, mine, whole,
    /// rest_state, rest_sent, rest_size)`, or `None` when it holds none. `mine` is whether
    /// they are this device's, `whole` whether they are every key this device's release
    /// asks for or the first part only, and the last three say how far a rest has got.
    #[allow(clippy::type_complexity)]
    fn keys_held(
        &self,
        py: Python<'_>,
    ) -> PyResult<Option<(String, bool, bool, Option<String>, u64, u64)>> {
        let held = self.run(py, |device| device.keys_held())?;
        Ok(held.map(|held| {
            (
                held.bundle,
                held.mine,
                held.whole,
                held.rest_state,
                held.rest_sent,
                held.rest_size,
            )
        }))
    }

    /// The name of the release this device is set up for.
    fn release(&self, py: Python<'_>) -> PyResult<String> {
        self.run(py, |device| device.release().map(str::to_string))
    }

    // Sessions.

    /// Ask for a session and follow it until pages can be sent. `tell`, if given, hears of
    /// every change on the way.
    #[pyo3(signature = (tell=None))]
    fn session(&self, py: Python<'_>, tell: Option<Py<PyAny>>) -> PyResult<Session> {
        let stopped = self.stopped.clone();
        let inner = self.run(py, move |device| {
            device.session(|session| {
                let Some(tell) = &tell else { return };
                let session = Session {
                    inner: session.clone(),
                };
                Python::attach(|py| stopped.unless(tell.call1(py, (session,))));
            })
        })?;
        Ok(Session { inner })
    }

    /// This device's open session, if it has one. Asks for nothing.
    fn current_session(&self, py: Python<'_>) -> PyResult<Option<Session>> {
        let found = self.run(py, |device| device.current_session())?;
        Ok(found.map(|inner| Session { inner }))
    }

    /// A new session, or this device's open one, as it is now.
    fn open_session(&self, py: Python<'_>) -> PyResult<Session> {
        let inner = self.run(py, |device| device.open_session())?;
        Ok(Session { inner })
    }

    /// Wait once for news of a session.
    fn follow(&self, py: Python<'_>, session: &Session) -> PyResult<Session> {
        let inner = self.run(py, |device| device.follow(&session.inner))?;
        Ok(Session { inner })
    }

    fn end(&self, py: Python<'_>, session: &Session) -> PyResult<()> {
        self.run(py, |device| device.end(&session.inner))
    }

    // A step.

    /// One step of a task on a page, as JSON (the library's own `Step::json`): the browser
    /// calls that passed the rules, with what the rules held back, or a stop.
    ///
    /// `look` is called with `(target, id)` for every control of the page once the reply
    /// has come, and returns what the probe said of it (or `None`); `facts` is the same
    /// taken earlier, by control id. A control with neither is refused.
    ///
    /// `stop`, if given, is asked before every request whether to give up. A step that is given
    /// up on the way raises `KeyboardInterrupt`; its page counts as sent.
    #[pyo3(signature = (session, task, snapshot, look=None, facts=None, stop=None))]
    #[allow(clippy::too_many_arguments)]
    fn step(
        &self,
        py: Python<'_>,
        session: &Session,
        task: &Task,
        snapshot: &str,
        look: Option<Py<PyAny>>,
        facts: Option<std::collections::HashMap<String, Py<PyAny>>>,
        stop: Option<Py<PyAny>>,
    ) -> PyResult<String> {
        if look.is_some() && facts.is_some() {
            return Err(PyValueError::new_err("give look or facts, not both"));
        }
        let facts = facts.unwrap_or_default().into_iter().map(|(id, said)| Ok((id, said_of(said.bind(py))?))).collect::<PyResult<_>>()?;
        let (stepping, task, stopped) = (task.stepping.clone(), task.inner.clone(), self.stopped.clone());
        self.run(py, move |device| {
            let mut task = locked(&task);
            let _stepping = Stepping::begins(stepping);
            let _asked = stopped.asks(stop);
            let step = match look {
                Some(look) => {
                    let mut look = PyLook { look, stopped, frames: None };
                    device.step(&session.inner, &mut task, snapshot, &mut look)?
                }
                None => {
                    let mut recorded = Earlier(facts);
                    device.step(&session.inner, &mut task, snapshot, &mut recorded)?
                }
            };
            Ok(step.json().to_string())
        })
    }

    // A text.

    /// Check a text for personal information, as JSON: the library's own `Found::json`
    /// with places counted in characters, as Python indexes a string, and `redacted`, the
    /// text with every span and every unchecked stretch replaced. `tell`, if given, hears
    /// `(answered, parts)` as the parts of the text come back.
    #[pyo3(signature = (session, text, tell=None))]
    fn text(
        &self,
        py: Python<'_>,
        session: &Session,
        text: &str,
        tell: Option<Py<PyAny>>,
    ) -> PyResult<String> {
        let hear = self.hearing(tell);
        self.run(py, move |device| Ok(found_json(&device.text(&session.inner, text, hear)?, text)))
    }

    /// One text again that came back incomplete, at a person's word
    /// (`Device::text_again_by_hand`); any other is refused.
    #[pyo3(signature = (session, text, tell=None))]
    fn text_again_by_hand(&self, py: Python<'_>, session: &Session, text: &str, tell: Option<Py<PyAny>>) -> PyResult<String> {
        let hear = self.hearing(tell);
        self.run(py, move |device| Ok(found_json(&device.text_again_by_hand(&session.inner, text, hear)?, text)))
    }

    // A text's label.

    /// Teach the device a set of labels and keep it as `name`. `labels` is JSON, a list of
    /// `{"label", "description", "examples"}`. What comes back is JSON too: the labels, how
    /// many texts each was taught with, how many texts were dropped or cut short, and
    /// whether the set was kept. Words and counts, and nothing of what was decrypted.
    /// `tell`, if given, hears `(answered, parts)` as the texts come back.
    #[pyo3(signature = (session, name, labels, tell=None))]
    fn teach(
        &self,
        py: Python<'_>,
        session: &Session,
        name: &str,
        labels: &str,
        tell: Option<Py<PyAny>>,
    ) -> PyResult<String> {
        let labels = Label::list(labels).map_err(|error| raised(py, error))?;
        let hear = self.hearing(tell);
        self.run(py, move |device| {
            let taught = device.teach(&session.inner, name, &labels, hear)?;
            Ok(taught.json().to_string())
        })
    }

    /// A text's vector as the library lets one leave the device (`Device::embed`: noised,
    /// rounded, released once a text under a key of its own), as JSON: `{"values", "step",
    /// "cut_short"}`. `None` for a text whose reply could not be used. A device for another
    /// model than one whose vectors may leave is refused by the library.
    fn embed(&self, py: Python<'_>, session: &Session, text: &str) -> PyResult<Option<String>> {
        self.run(py, move |device| {
            let released = device.embed(&session.inner, text)?;
            Ok(released.map(|released| released.json().to_string()))
        })
    }

    /// One text again that got no vector, at a person's word (`Device::embed_again_by_hand`);
    /// any other is refused.
    fn embed_again_by_hand(&self, py: Python<'_>, session: &Session, text: &str) -> PyResult<Option<String>> {
        self.run(py, move |device| {
            let released = device.embed_again_by_hand(&session.inner, text)?;
            Ok(released.map(|released| released.json().to_string()))
        })
    }

    /// Sort a text into the labels taught as `name`, as JSON: `{"label", "next",
    /// "cut_short"}`, labels and a flag. `None` for a text whose reply could not be used.
    /// No score and no vector comes back in any form: they stay in the library.
    #[pyo3(signature = (session, name, text, most=1))]
    fn classify(
        &self,
        py: Python<'_>,
        session: &Session,
        name: &str,
        text: &str,
        most: usize,
    ) -> PyResult<Option<String>> {
        self.run(py, move |device| {
            let sorted = device.classify(&session.inner, name, text, most)?;
            Ok(sorted.map(|sorted| sorted.json().to_string()))
        })
    }

    /// One text again that got no label, at a person's word
    /// (`Device::classify_again_by_hand`); any other is refused.
    #[pyo3(signature = (session, name, text, most=1))]
    fn classify_again_by_hand(&self, py: Python<'_>, session: &Session, name: &str, text: &str, most: usize) -> PyResult<Option<String>> {
        self.run(py, move |device| {
            let sorted = device.classify_again_by_hand(&session.inner, name, text, most)?;
            Ok(sorted.map(|sorted| sorted.json().to_string()))
        })
    }

    /// The labels taught as `name`, in the order they were given, or `None`.
    fn labels(&self, py: Python<'_>, name: &str) -> PyResult<Option<Vec<String>>> {
        self.run(py, move |device| device.labels(name))
    }

    /// Forget the labels taught as `name`.
    fn forget(&self, py: Python<'_>, name: &str) -> PyResult<()> {
        self.run(py, move |device| device.forget(name))
    }

    // Usage.

    /// What the account's pages have used, as JSON: `{"totals": {...}, "pages": [...]}`.
    fn usage(&self, py: Python<'_>) -> PyResult<String> {
        let usage = self.run(py, |device| device.usage())?;
        let pages: Vec<_> = usage.pages.iter().map(page_record).collect();
        let totals = json!({
            "pages": usage.totals.pages,
            "ciphertexts": usage.totals.ciphertexts,
            "streams": usage.totals.streams,
            "compute_seconds": usage.totals.compute_seconds,
        });
        Ok(json!({"totals": totals, "pages": pages}).to_string())
    }
}

/// The `blindapi` program, which is the Rust library's own (`blindapi::program`, whose first
/// comment is its usage): `arguments` are what follows its name on a command line, and the
/// value is its exit status. `again` is the command that starts it again, for the one thing
/// it leaves to a process of its own. What it says goes to the process's own standard
/// output and standard error, not through Python's; the interpreter is let go while it runs.
#[pyfunction]
fn program(py: Python<'_>, arguments: Vec<String>, again: Vec<String>) -> i32 {
    py.detach(move || blindapi::program::run(arguments, again))
}

/// The commit of https://github.com/blindapi/blindapi-client this was built from, where the
/// build was told it (`build.rs`).
const COMMIT: Option<&str> = option_env!("BLINDAPI_COMMIT");

/// The library's sentence for a program that has ended its session and stays until the
/// device's keys are sent (`blindapi::words::still_sending`).
#[pyfunction]
fn still_sending() -> &'static str {
    blindapi::words::still_sending()
}

/// Whether `text` has an API key's whole form (`blindapi::well_formed_api_key`).
#[pyfunction]
fn well_formed_api_key(text: &str) -> bool {
    blindapi::well_formed_api_key(text)
}

/// What is said where a program ends while keys are still going up and does not stay for them.
#[pyfunction]
fn keys_cut_short() -> &'static str {
    blindapi::words::cut_short()
}

/// What kind of trouble a browser driver's error is, in one of the library's sentences
/// (`blindapi::browser::trouble`): nothing of the driver's own words, which may repeat what was
/// typed.
#[pyfunction]
fn trouble(raw: &str) -> &'static str {
    blindapi::browser::trouble(raw)
}

/// The function a browser runs on one control to say what the rules need to know of it.
#[pyfunction]
fn probe() -> &'static str {
    blindapi::page::facts::PROBE
}

/// The function a browser runs on one field to write a text into it, and into nothing else.
#[pyfunction]
fn write() -> &'static str {
    blindapi::page::actions::WRITE
}

/// The Rust library's log records handed to Python's `logging`, under `blindapi.setup`,
/// `blindapi.session` and `blindapi.http`, from the first device made: no other crate's
/// (the HTTP client's own records can name a storage link's address). Levels are asked of
/// Python each time, so a level set later counts. Not at import: the `blindapi` command
/// imports the package too, and its program writes its lines on standard error itself
/// (`blindapi::program`), which it can only do where no logger was installed before it.
fn forward_logs(py: Python<'_>) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if let Ok(logger) = pyo3_log::Logger::new(py, pyo3_log::Caching::Loggers) {
            let _ = logger
                .filter(log::LevelFilter::Off)
                .filter_target("blindapi".to_owned(), log::LevelFilter::Trace)
                .install();
        }
    });
}

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = module.py();
    module.add_class::<Device>()?;
    module.add_class::<Session>()?;
    module.add_class::<SignInOffer>()?;
    module.add_function(wrap_pyfunction!(kept_account, module)?)?;
    module.add_class::<Task>()?;
    module.add_function(wrap_pyfunction!(probe, module)?)?;
    module.add_function(wrap_pyfunction!(write, module)?)?;
    module.add_function(wrap_pyfunction!(trouble, module)?)?;
    module.add_function(wrap_pyfunction!(still_sending, module)?)?;
    module.add_function(wrap_pyfunction!(keys_cut_short, module)?)?;
    module.add_function(wrap_pyfunction!(well_formed_api_key, module)?)?;
    module.add_function(wrap_pyfunction!(program, module)?)?;
    module.add_function(wrap_pyfunction!(task::check_vault, module)?)?;
    module.add_class::<Display>()?;
    module.add_class::<task::Leaving>()?;
    module.add("BlindAPIError", py.get_type::<BlindAPIError>())?;
    module.add("UnreachableError", py.get_type::<UnreachableError>())?;
    module.add("NotSignedInError", py.get_type::<NotSignedInError>())?;
    module.add("ApiKeyError", py.get_type::<ApiKeyError>())?;
    module.add("NotFoundError", py.get_type::<NotFoundError>())?;
    module.add("RefusedError", py.get_type::<RefusedError>())?;
    module.add("ProtocolError", py.get_type::<ProtocolError>())?;
    module.add("ServerError", py.get_type::<ServerError>())?;
    module.add("CapacityError", py.get_type::<CapacityError>())?;
    module.add("ReleaseError", py.get_type::<ReleaseError>())?;
    module.add("StoreError", py.get_type::<StoreError>())?;
    module.add("NotSetUpError", py.get_type::<NotSetUpError>())?;
    module.add("UnusableError", py.get_type::<UnusableError>())?;
    module.add("KeyRetiredError", py.get_type::<KeyRetiredError>())?;
    // Whether this is a build for tests, which takes the made-up chain the tests run on.
    module.add("TEST_ONLY", blindapi::crypto::TEST_ONLY)?;
    module.add("COMMIT", COMMIT)?;
    module.add("API_KEY_PREFIX", blindapi::API_KEY_PREFIX)?;
    Ok(())
}

//! The service's API for a client, call by call . Nothing here touches the network: a
//! [`Call`] is a request and the way to read its answer, and whoever has a way to send
//! requests does the sending ([`Call::send`] with a [`Transport`], or by hand in two steps).

use std::fmt;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use zeroize::Zeroize;

use crate::class::Class;
use crate::error::{Error, KeyRefused};
use crate::logs::{self, Clock};
use crate::transport::{AsyncTransport, Method, Request, Response, Transport};
pub use crate::wire::*;

const API: &str = "/api/blindapi/";
/// Seconds an ordinary call may take.
const CALL_SECONDS: u32 = 60;
/// Seconds a storage link may take: a part of a key bundle over a home connection.
const LINK_SECONDS: u32 = 3600;

/// The start of an API key, which a person makes in the app for a program; a device's token
/// starts otherwise.
pub const API_KEY_PREFIX: &str = "blindapi_key_";

/// What signs an account's calls: the token a device was handed when it was signed in from
/// a browser, or an API key made in the app. It is never printed: `Debug` leaves it out, and
/// the one way to its text is named for what it does.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    pub fn new(text: impl Into<String>) -> Token {
        Token(text.into())
    }

    /// The token itself, for the header it goes into and for keeping it.
    pub fn reveal(&self) -> &str {
        &self.0
    }

    /// Whether it is meant as an API key rather than a device's sign-in, by its beginning.
    pub fn is_api_key(&self) -> bool {
        self.0.starts_with(API_KEY_PREFIX)
    }

    /// Whether it has an API key's whole form: the prefix and 49 letters and digits.
    pub fn is_well_formed_api_key(&self) -> bool {
        well_formed_api_key(&self.0)
    }
}

/// Whether `text` has an API key's whole form: [`API_KEY_PREFIX`] and 49 of `0-9A-Za-z`.
pub fn well_formed_api_key(text: &str) -> bool {
    text.strip_prefix(API_KEY_PREFIX).is_some_and(|rest| rest.len() == 49 && rest.bytes().all(|b| b.is_ascii_alphanumeric()))
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(not shown)")
    }
}

impl Drop for Token {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// The answer to a request for part links.
#[derive(Deserialize)]
struct PartLinks {
    part_links: Vec<PartLink>,
}

/// A request and how to read its answer.
#[derive(Debug)]
pub struct Call<T> {
    pub request: Request,
    read: fn(Response) -> Result<T, Error>,
    /// What the log calls the request: its path without the query, or "storage link" for
    /// a link, whose address signs it and is never said ([`crate::logs`]).
    route: String,
}

impl<T> Call<T> {
    /// The answer read. An answer to a signed request that repeats its credential is read for
    /// nothing, whatever its status: what came back would otherwise carry the credential into
    /// progress, logs and errors. And the credential is taken out of any error.
    pub fn read(&self, response: Response) -> Result<T, Error> {
        // Every credential, whatever its length: one the library was given is protected as it is.
        let Some(secret) = self.signed_with().filter(|secret| !secret.is_empty()) else {
            return (self.read)(response);
        };
        let repeats = |bytes: &[u8]| bytes.windows(secret.len()).any(|window| window == secret.as_bytes());
        // Also as the library reads it: JSON's escapes undone and what can't be printed taken
        // out, as `printable` does, so that an escaped or broken-up credential is found too.
        let decoded = serde_json::from_slice::<Value>(&response.body).is_ok_and(|value| in_strings(&value, secret));
        if decoded || repeats(&response.body) || response.headers.iter().any(|(name, value)| repeats(name.as_bytes()) || repeats(value.as_bytes())) {
            return Err(Error::Backend("an answer that repeats the credential its request was signed with; it was not read".into()));
        }
        (self.read)(response).map_err(|error| without(error, secret))
    }

    /// The token or key the request is signed with.
    fn signed_with(&self) -> Option<&str> {
        self.request.headers.iter().find(|(name, _)| name == "Authorization").and_then(|(_, value)| value.strip_prefix("Bearer "))
    }

    pub fn send(self, transport: &impl Transport) -> Result<T, Error> {
        let clock = Clock::start();
        let response = transport.send(self.request.clone());
        self.answered(response, clock)
    }

    /// The same over a transport whose answer is a future: what the library's own calls
    /// use ([`crate::Core`]).
    pub async fn ask(self, transport: &impl AsyncTransport) -> Result<T, Error> {
        let clock = Clock::start();
        let response = transport.send(self.request.clone()).await;
        self.answered(response, clock)
    }

    /// The answer read, and the request said to the log: method, route, status, sizes and
    /// time. Not the words of a request that got no answer, which can hold its address.
    fn answered(&self, response: Result<Response, String>, clock: Clock) -> Result<T, Error> {
        // Whatever a service or a gateway says back, the token or key this request was signed
        // with is in none of the library's errors: one that echoes it is not repeated.
        self.heard(response, clock).map_err(|error| match self.signed_with() {
            Some(secret) => without(error, secret),
            None => error,
        })
    }

    fn heard(&self, response: Result<Response, String>, clock: Clock) -> Result<T, Error> {
        let method = self.request.method.name();
        let up = self.request.body.as_ref().map_or(0, Vec::len);
        match response {
            Ok(response) => {
                log::debug!(
                    target: logs::HTTP,
                    "{method} {} {}{} ({up} bytes up, {} down)",
                    self.route,
                    response.status,
                    clock.took(),
                    response.body.len()
                );
                // (A key the service doesn't take is told apart from a device's sign-in: signing
                // in again is no help with it.)
                let key = self.request.headers.iter().any(|(name, value)| name == "Authorization" && value.starts_with(&format!("Bearer {API_KEY_PREFIX}")));
                let refused = key.then(|| KeyRefused::said(&response.body));
                match (self.read(response), refused) {
                    (Err(Error::NotSignedIn), Some(why)) => Err(Error::ApiKey(why)),
                    (read, _) => read,
                }
            }
            Err(why) => {
                log::debug!(target: logs::HTTP, "{method} {} got no answer{}", self.route, clock.took());
                Err(Error::Unreachable(why))
            }
        }
    }
}

/// `error` with `secret` taken out of every word of it that came from outside.
fn without(error: Error, secret: &str) -> Error {
    if secret.is_empty() {
        return error;
    }
    let clean = |text: String| text.replace(secret, "(not shown)");
    match error {
        Error::Refused(refusal) => Error::Refused(Refusal { code: clean(refusal.code), detail: clean(refusal.detail) }),
        Error::Unreachable(why) => Error::Unreachable(clean(why)),
        Error::Backend(why) => Error::Backend(clean(why)),
        Error::Server(why) => Error::Server(clean(why)),
        Error::Capacity(why) => Error::Capacity(clean(why)),
        Error::Release(why) => Error::Release(clean(why)),
        Error::NotSetUp(why) => Error::NotSetUp(clean(why)),
        Error::Unusable(why) => Error::Unusable(clean(why)),
        Error::Store(why) => Error::Store(clean(why)),
        Error::KeyRetired(why) => Error::KeyRetired(clean(why)),
        other @ (Error::NotSignedIn | Error::ApiKey(_) | Error::NotFound) => other,
    }
}

/// The service, as an address and (once signed in) an account's token.
#[derive(Clone, Debug)]
pub struct Api {
    base: String,
    token: Option<Token>,
}

fn loopback(base: &str) -> bool {
    let host = base
        .strip_prefix("http://")
        .unwrap_or("")
        .split(['/', '?', '#', '\\'])
        .next()
        .unwrap_or("");
    // What stands before an `@` is a name to sign in with, and the machine is after it.
    if host.contains('@') {
        return false;
    }
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    matches!(name, "127.0.0.1" | "localhost" | "::1")
}

impl Api {
    /// `base` is the service's address, such as `https://api.example`. Plain `http` is
    /// taken only for this machine itself (development): the token would travel in the
    /// open anywhere else.
    pub fn new(base: &str) -> Result<Api, Error> {
        let base = base.trim().trim_end_matches('/').to_string();
        if !(base.starts_with("https://") || loopback(&base)) {
            return Err(Error::Unusable(format!(
                "{base} is not an https address (plain http is only for 127.0.0.1)"
            )));
        }
        Ok(Api { base, token: None })
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn signed_in(&self) -> bool {
        self.token.is_some()
    }

    /// Sign every call from here on with `token`.
    pub fn sign(&mut self, token: Token) {
        self.token = Some(token);
    }

    pub fn token(&self) -> Option<&Token> {
        self.token.as_ref()
    }

    fn call<T>(
        &self,
        method: Method,
        path: String,
        body: Option<Value>,
        seconds: u32,
        read: fn(Response) -> Result<T, Error>,
    ) -> Call<T> {
        let mut headers = vec![("Accept".to_string(), "application/json".to_string())];
        if body.is_some() {
            headers.push(("Content-Type".into(), "application/json".into()));
        }
        if let Some(token) = &self.token {
            headers.push(("Authorization".into(), format!("Bearer {}", token.reveal())));
        }
        Call {
            route: path.split('?').next().unwrap_or_default().to_string(),
            request: Request {
                method,
                url: format!("{}{path}", self.base),
                headers,
                body: body.map(|b| b.to_string().into_bytes()),
                timeout_seconds: seconds,
                again: method == Method::Get,
            },
            read,
        }
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Call<T> {
        self.call(
            Method::Get,
            format!("{API}{path}"),
            None,
            CALL_SECONDS,
            json::<T>,
        )
    }

    fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> Call<T> {
        let path = format!("{API}{path}");
        self.call(Method::Post, path, Some(body), CALL_SECONDS, json::<T>)
    }

    // Signing in.

    /// Begin a sign-in from a browser ([`crate::signin`]): unsigned, and it carries nothing.
    /// `name` is what the device calls itself, for the person to recognise on the page.
    pub fn begin_sign_in(&self, name: &str) -> Call<Value> {
        let name: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
        Api { base: self.base.clone(), token: None }.post("device/start/", json!({"name": name}))
    }

    /// Ask whether a sign-in begun with `secret` has been confirmed: unsigned but for the
    /// secret itself, which only the device that began it holds.
    pub fn poll_sign_in(&self, secret: &str) -> Call<Value> {
        Api { base: self.base.clone(), token: None }.post("device/token/", json!({"device_code": secret}))
    }

    /// End the sign-in that `earlier` stands for, which this device had before the one it has now.
    pub(crate) fn sign_out_of(&self, earlier: Token) -> Call<()> {
        Api { base: self.base.clone(), token: Some(earlier) }.sign_out()
    }

    /// End the sign-in the token stands for, on the service's side.
    pub fn sign_out(&self) -> Call<()> {
        self.call(Method::Post, format!("{API}device/sign-out/"), None, CALL_SECONDS, done)
    }

    // The release.

    /// The one model in service; refused (`model_needed`) when there are several.
    pub fn release(&self) -> Call<Release> {
        self.get("release/")
    }

    /// The release in service of a model named without its number (`tacet`).
    /// It is asked for with the class this library has the model in, so that a service whose
    /// table says another can say so in words, before anything is fetched or made.
    pub fn release_of(&self, model: &str) -> Call<Release> {
        self.get(&match Class::of(model) {
            Some(class) => format!("release/?model={model}&class={class}"),
            None => format!("release/?model={model}"),
        })
    }

    // Key bundles.

    /// Register a key bundle by its size alone, before any of it exists. An upload begun
    /// earlier is abandoned. [`Bundle::replaces`] names the keys that completing this one
    /// will take the place of.
    pub fn register_bundle(&self, size: u64) -> Call<Bundle> {
        self.post("bundles/", json!({"size": size}))
    }

    /// The same, naming the chain the keys are for ([`Release::chain`]), which is needed
    /// when the models in service are on several, and the model the device means to use
    /// first ([`Release::model`]).
    pub fn register_bundle_for(&self, size: u64, chain: &str, model: &str) -> Call<Bundle> {
        self.post(
            "bundles/",
            json!({"size": size, "chain": chain, "model": model}),
        )
    }

    /// The same, naming the class of model the keys are for: the device's own, from its table. Sent
    /// `alongside` the account's other devices' keys, so completing it takes the place of none of
    /// theirs; a service from before that replaces the
    /// account's bundle of the class, as it always did.
    pub fn register_bundle_of(&self, class: &str, size: u64, chain: &str, model: &str) -> Call<Bundle> {
        self.post(
            "bundles/",
            json!({"size": size, "chain": chain, "model": model, "class": class, "alongside": true}),
        )
    }

    /// Register a bundle that stands by `renews`, the device's own ready bundle of its class, instead
    /// of replacing it when it is completed ([`crate::rotation`]): the switch takes the place of that
    /// one and no other device's. Without `renews`, a service takes the bundle of the session this
    /// token has open, or the account's one. A service that knows no standing by registers an ordinary
    /// bundle, and its answer says so.
    pub fn register_standby_of(&self, class: &str, size: u64, chain: &str, model: &str, renews: Option<&str>) -> Call<Bundle> {
        let mut body = json!({"size": size, "chain": chain, "model": model, "class": class, "standby": true});
        if let Some(renews) = renews {
            body["renews"] = json!(renews);
        }
        self.post("bundles/", body)
    }

    /// Make a bundle that stands by the account's current one of its class.
    pub fn promote_bundle(&self, bundle: &str) -> Call<Bundle> {
        self.post(&format!("bundles/{bundle}/promote/"), json!({}))
    }

    /// One of the account's bundles; while it is being uploaded, [`Bundle::arrived`] is
    /// what the service holds of it.
    pub fn bundle(&self, bundle: &str) -> Call<Bundle> {
        self.get(&format!("bundles/{bundle}/"))
    }

    /// Links for parts, each for exactly the bytes with the SHA-256 given (lower-case
    /// hex). Asking again for a part gives a fresh link.
    pub fn part_links(&self, bundle: &str, parts: &[(u32, String)]) -> Call<Vec<PartLink>> {
        self.links(format!("{API}bundles/{bundle}/parts/"), parts)
    }

    fn links(&self, path: String, parts: &[(u32, String)]) -> Call<Vec<PartLink>> {
        let parts: Vec<Value> = parts
            .iter()
            .map(|(number, sha256)| json!({"number": number, "sha256": sha256}))
            .collect();
        let body = json!({"parts": parts});
        self.call(Method::Post, path, Some(body), CALL_SECONDS, |response| {
            json::<PartLinks>(response).map(|links| links.part_links)
        })
    }

    /// Close an upload once every part has arrived. [`Bundle::replaced`] names the bundle
    /// it took the place of.
    pub fn complete_bundle(&self, bundle: &str) -> Call<Bundle> {
        self.post(&format!("bundles/{bundle}/complete/"), json!({}))
    }

    /// The account's ready bundle; [`Error::NotFound`] when it has none.
    pub fn current_bundle(&self) -> Call<Bundle> {
        self.get("bundles/current/")
    }

    /// The account's ready bundle of a class of model; [`Error::NotFound`] when it has none.
    pub fn current_bundle_of(&self, class: &str) -> Call<Bundle> {
        self.get(&format!("bundles/current/?class={class}"))
    }

    /// The same, with why the account has none where it has none.
    pub fn bundle_or_why(&self, class: &str) -> Call<Result<Bundle, NoKeys>> {
        let Call { request, route, .. } = self.current_bundle_of(class);
        Call { request, route, read: or_why }
    }

    /// One of the account's bundles, by its id, with why it is gone where it is gone: an account may
    /// hold other devices' bundles beside this one's, and asks after its own by name.
    pub fn bundle_by_id_or_why(&self, bundle: &str) -> Call<Result<Bundle, NoKeys>> {
        let Call { request, route, .. } = self.bundle(bundle);
        Call { request, route, read: or_why }
    }

    /// Register the rest of a ready bundle's keys: `size` bytes that complete it for
    /// `chain`, the release's own. `completes` is the bundle's digest, which ties the rest
    /// to the one bundle it was made for. Registering again abandons a rest begun earlier.
    pub fn register_rest(&self, bundle: &str, size: u64, chain: &str, completes: &str) -> Call<Bundle> {
        self.post(
            &format!("bundles/{bundle}/rest/"),
            json!({"size": size, "chain": chain, "completes": completes}),
        )
    }

    /// Links for parts of a bundle's rest, as [`Api::part_links`] gives a bundle's.
    pub fn rest_part_links(&self, bundle: &str, parts: &[(u32, String)]) -> Call<Vec<PartLink>> {
        self.links(format!("{API}bundles/{bundle}/rest/parts/"), parts)
    }

    /// Every part of the rest has arrived: the bundle now serves the whole file too.
    pub fn complete_rest(&self, bundle: &str) -> Call<Bundle> {
        self.post(&format!("bundles/{bundle}/rest/complete/"), json!({}))
    }

    /// Give up a rest that is still uploading; the bundle is as it was before.
    pub fn delete_rest(&self, bundle: &str) -> Call<()> {
        let path = format!("{API}bundles/{bundle}/rest/");
        self.call(Method::Delete, path, None, CALL_SECONDS, done)
    }

    pub fn delete_bundle(&self, bundle: &str) -> Call<()> {
        let path = format!("{API}bundles/{bundle}/");
        self.call(Method::Delete, path, None, CALL_SECONDS, done)
    }

    // Sessions.

    /// The account's open session; [`Error::NotFound`] when it has none. Asks for nothing:
    /// no session is made and no machine started.
    pub fn current_session(&self) -> Call<Session> {
        self.get("sessions/current/")
    }

    /// The open session on `bundle`, this device's own: an account's other devices may have theirs.
    /// [`Error::NotFound`] when there is none. A service from before several devices answers the
    /// account's one.
    pub fn current_session_on(&self, bundle: &str) -> Call<Session> {
        self.get(&format!("sessions/current/?bundle={bundle}"))
    }

    /// A new session, or the open one on the account's one bundle.
    pub fn open_session(&self) -> Call<Session> {
        self.open_session_for(None, None)
    }

    /// The same, with the model where one is named, and the key bundle this device computes with
    /// where it knows one: an account may hold another device's too.
    pub fn open_session_for(&self, model: Option<&str>, bundle: Option<&str>) -> Call<Session> {
        let mut body = match model {
            Some(model) => match Class::of(model) {
                Some(class) => json!({"model": model, "class": class.name()}),
                None => json!({"model": model}),
            },
            None => json!({}),
        };
        if let Some(bundle) = bundle {
            body["bundle"] = json!(bundle);
        }
        // (Whether it was made by this request, or was open already: the service says by its status.)
        let opened = |response: Response| {
            let created = response.status == 201;
            json::<Session>(response).map(|mut session| {
                session.created = created;
                session
            })
        };
        self.call(Method::Post, format!("{API}sessions/"), Some(body), CALL_SECONDS, opened)
    }

    /// A new session with the model named, or the account's open one with it. An open
    /// session with another model is refused (`session_open`): end it first. With the class
    /// whose keys this library uses for the model, as [`Api::release_of`].
    pub fn open_session_with(&self, model: &str) -> Call<Session> {
        self.open_session_for(Some(model), None)
    }

    /// The session now (`wait` 0), or as soon as it is past revision `seen`.
    pub fn session(&self, session: &str, wait: f64, seen: Option<u64>) -> Call<Session> {
        let mut path = format!("{API}sessions/{session}/?wait={}", wait.max(0.0) as u32);
        if let Some(seen) = seen {
            path.push_str(&format!("&seen={seen}"));
        }
        let seconds = CALL_SECONDS + wait.max(0.0) as u32;
        self.call(Method::Get, path, None, seconds, json::<Session>)
    }

    pub fn end_session(&self, session: &str) -> Call<()> {
        let path = format!("{API}sessions/{session}/end/");
        let mut call = self.call(Method::Post, path, Some(json!({})), CALL_SECONDS, done);
        // A session that has ended is ended by a second asking too.
        call.request.again = true;
        call
    }

    // Pages.

    /// Register a page of `ciphertexts` ciphertexts, `size` bytes in all; the answer has
    /// the link to send them to.
    pub fn new_page(&self, session: &str, ciphertexts: u64, size: u64) -> Call<PageRecord> {
        self.post(
            &format!("sessions/{session}/pages/"),
            json!({"ciphertexts": ciphertexts, "size": size}),
        )
    }

    pub fn submit_page(&self, page: &str) -> Call<()> {
        let path = format!("{API}pages/{page}/submit/");
        self.call(Method::Post, path, Some(json!({})), CALL_SECONDS, done)
    }

    /// The page now (`wait` 0), or as soon as it is done or has failed.
    pub fn page(&self, page: &str, wait: f64) -> Call<PageRecord> {
        let path = format!("{API}pages/{page}/?wait={}", wait.max(0.0) as u32);
        let seconds = CALL_SECONDS + wait.max(0.0) as u32;
        self.call(Method::Get, path, None, seconds, json::<PageRecord>)
    }

    pub fn usage(&self) -> Call<Usage> {
        self.get("usage/")
    }
}

/// A link's route in the log: its address signs it, so the log never has it.
const LINK: &str = "storage link";

/// Follow a link that fetches: the object's bytes. For a caller that has the link alone; a
/// device follows its service's ([`Api::fetch`]).
pub fn fetch(link: &Link) -> Result<Call<Vec<u8>>, Error> {
    fetch_from(HERE, link)
}

/// Follow a link that stores; the same.
pub fn store(link: &Link, bytes: Vec<u8>) -> Result<Call<()>, Error> {
    store_at(HERE, link, bytes)
}

/// The address of a service on this machine.
const HERE: &str = "http://127.0.0.1";

fn fetch_from(base: &str, link: &Link) -> Result<Call<Vec<u8>>, Error> {
    Ok(Call {
        route: LINK.into(),
        request: link_request(base, link, Method::Get, None)?,
        read: |response| match response.status {
            200 => Ok(response.body),
            _ => Err(link_refused(&response)),
        },
    })
}

fn store_at(base: &str, link: &Link, bytes: Vec<u8>) -> Result<Call<()>, Error> {
    Ok(Call {
        route: LINK.into(),
        request: link_request(base, link, Method::Put, Some(bytes))?,
        read: |response| match response.status {
            200 => Ok(()),
            _ => Err(link_refused(&response)),
        },
    })
}

impl Api {
    /// Follow a link of this service's that fetches: the object's bytes.
    pub fn fetch(&self, link: &Link) -> Result<Call<Vec<u8>>, Error> {
        fetch_from(&self.base, link)
    }

    /// Follow a link of this service's that stores.
    pub fn store(&self, link: &Link, bytes: Vec<u8>) -> Result<Call<()>, Error> {
        store_at(&self.base, link, bytes)
    }
}

/// A link's address is the service's to choose, and a device goes to it. Over HTTPS alone, so
/// that nobody on the way reads or changes what is stored and so that a service cannot send a
/// device to a machine of its user's own network that answers without a certificate for its
/// name; to this machine itself only where the service is on it (a test's).
fn may_be_followed(base: &str, url: &str) -> bool {
    url.starts_with("https://") || (loopback(base) && loopback(url))
}

fn link_request(base: &str, link: &Link, method: Method, body: Option<Vec<u8>>) -> Result<Request, Error> {
    if !may_be_followed(base, &link.url) {
        return Err(Error::Backend("a link to an address that is not HTTPS, which is not followed".into()));
    }
    if link.method != method.name() {
        return Err(Error::Backend(format!(
            "a {} link where a {} link belongs",
            link.method,
            method.name()
        )));
    }
    Ok(Request {
        method,
        url: link.url.clone(),
        headers: link
            .headers
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        body,
        timeout_seconds: LINK_SECONDS,
        again: method == Method::Get,
    })
}

/// A link that did not work: expired, changed, or sent bytes it was not made for. What
/// a storage says of it is its own, so the code is this
/// library's; asking the service for a fresh link is the cure.
fn link_refused(response: &Response) -> Error {
    Error::Refused(Refusal {
        code: "link_refused".into(),
        detail: format!("a storage link answered {}", response.status),
    })
}

/// What a refusal says, whichever of the shapes it comes in: the service's own
/// (`{"code", "detail"}`) or the accounts' (`{"errors": [{"code", "message"}]}`).
fn refusal(body: &[u8]) -> Refusal {
    let value: Value = printable(serde_json::from_slice(body).unwrap_or(Value::Null));
    let text = |value: &Value| value.as_str().unwrap_or("").to_string();
    if let Some(first) = value["errors"].as_array().and_then(|errors| errors.first()) {
        return Refusal {
            code: text(&first["code"]),
            detail: text(&first["message"]),
        };
    }
    // A sign-in from a browser answers in the shape of its own standard.
    if let Some(error) = value["error"].as_str() {
        return Refusal { code: error.to_string(), detail: text(&value["error_description"]) };
    }
    Refusal {
        code: text(&value["code"]),
        detail: text(&value["detail"]),
    }
}

/// A refusal a person meets on a first try, in this library's own sentence: what the
/// service's code means and what to do about it. The code stays the service's, for a
/// program; any other refusal keeps the service's own words.
fn worded(mut refusal: Refusal, body: &[u8]) -> Refusal {
    let cap = || serde_json::from_slice::<Value>(body).ok().and_then(|value| value["cap"].as_str().map(str::to_string));
    let sentence = match refusal.code.as_str() {
        "not_granted" => "this account is signed in but has not been switched on for BlindAPI. That is done from the service's side; signing in again does not change it",
        "account_cap" => match cap().as_deref() {
            Some("daily") => "this account has reached its own limit for today; it can open a session again tomorrow (UTC). Keys can still be sent",
            Some("total") => "this account has reached its own limit in all; the service has to raise it before it can open a session. Keys can still be sent",
            _ => "this account has reached a limit of its own and cannot open a session now. Keys can still be sent",
        },
        "email_not_verified" => "this account still owes the code that was emailed to it when it was made; hand the code in first (signing up again sends a new one)",
        "session_not_ready" => "this session is over, or is not ready yet: ask for a new one and send this again",
        "session_on_another_device" => "another device of this account has a session open on these keys; it ends by itself after some idle minutes, or end it there",
        "session_open" => "this device has a session open with another model on the same keys, and has one at a time for each kind of model; end that one first (it also ends by itself after some idle minutes)",
        "throttled" => "the service was asked too often in a short time from this account or address; wait a little and ask again",
        "too_many_sign_ins" => "too many sign-ins were begun from this network address in a short time; wait a few minutes and begin again",
        "invalid_device_code" => "this sign-in is no longer one the service knows: it was already finished, or never begun there; begin the sign-in again",
        _ => return refusal,
    };
    refusal.detail = sentence.to_string();
    refusal
}

/// A bundle, or why there is none where the service says.
fn or_why(response: Response) -> Result<Result<Bundle, NoKeys>, Error> {
    let why = NoKeys::said(&response.body);
    match json(response) {
        Ok(bundle) => Ok(Ok(bundle)),
        Err(Error::NotFound) => Ok(Err(why)),
        Err(other) => Err(other),
    }
}

/// Why the service has no keys of a class for an account, as far as it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoKeys {
    /// The account never sent any.
    NeverSent,
    /// The account deleted them.
    Deleted,
    /// Their time was up.
    Expired,
    /// Keys sent later took their place: on a sixth machine of the account, or by a library that keeps one
    /// set of keys an account. Said only of a bundle the device named.
    Replaced,
    /// An earlier version of the service does not say, and neither does one with a word this
    /// library does not know.
    Unsaid,
}

impl NoKeys {
    fn said(body: &[u8]) -> NoKeys {
        let body: Value = serde_json::from_slice(body).unwrap_or_default();
        match body["keys"].as_str() {
            Some("never_sent") => NoKeys::NeverSent,
            Some("deleted") => NoKeys::Deleted,
            Some("expired") => NoKeys::Expired,
            Some("replaced") => NoKeys::Replaced,
            _ => NoKeys::Unsaid,
        }
    }
}

/// An answer by its status.
/// A `403` is read by its code: an account that is signed in and not switched on, or at a
/// cap of its own, is told that and not to sign in.
fn checked(response: Response) -> Result<Response, Error> {
    let said = || refusal(&response.body);
    match response.status {
        200..=299 => Ok(response),
        400 => Err(Error::Refused(worded(said(), &response.body))),
        401 => Err(Error::NotSignedIn),
        // A call that was not signed may answer 403 too, and so does a 403 that says nothing
        // this library can read.
        403 if matches!(said().code.as_str(), "not_signed_in" | "") => Err(Error::NotSignedIn),
        403 => Err(Error::Refused(worded(said(), &response.body))),
        404 => Err(Error::NotFound),
        429 => {
            // The service's own code where it gives one; `throttled` is what a bare 429 means.
            let stated = said();
            let code = if stated.code.is_empty() { "throttled".to_string() } else { stated.code.clone() };
            let mut refusal = worded(Refusal { code, ..stated }, &response.body);
            // How long, where the service says.
            if let Some(seconds) = response.header("retry-after").and_then(|after| after.trim().parse::<u64>().ok()) {
                refusal.detail.push_str(&format!(" (in about {seconds} s)"));
            }
            Err(Error::Refused(refusal))
        }
        status => Err(Error::Backend(format!(
            "status {status}: {}",
            said().detail
        ))),
    }
}

fn json<T: DeserializeOwned>(response: Response) -> Result<T, Error> {
    let response = checked(response)?;
    serde_json::from_slice(&response.body)
        .map(printable)
        .and_then(serde_json::from_value)
        .map_err(|e| Error::Backend(format!("an answer that could not be read: {e}")))
}

/// An answer with no control character in any of its texts: some are shown to a person, and a
/// terminal would take one for a command.
/// Whether `secret` is in any string of `value`, a name of a field included, once what can't be
/// printed is taken out.
fn in_strings(value: &Value, secret: &str) -> bool {
    let has = |text: &str| text.chars().filter(|c| !c.is_control()).collect::<String>().contains(secret);
    match value {
        Value::String(text) => has(text),
        Value::Array(items) => items.iter().any(|item| in_strings(item, secret)),
        Value::Object(fields) => fields.iter().any(|(name, value)| has(name) || in_strings(value, secret)),
        _ => false,
    }
}

fn printable(value: Value) -> Value {
    match value {
        Value::String(text) if text.chars().any(char::is_control) => Value::String(text.chars().filter(|c| !c.is_control()).collect()),
        Value::Array(items) => Value::Array(items.into_iter().map(printable).collect()),
        Value::Object(fields) => Value::Object(fields.into_iter().map(|(name, value)| (name, printable(value))).collect()),
        other => other,
    }
}

fn done(response: Response) -> Result<(), Error> {
    checked(response).map(|_| ())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn answer(status: u16, body: &str) -> Response {
        Response {
            status,
            headers: vec![("etag".into(), "\"abc\"".into())],
            body: body.as_bytes().to_vec(),
        }
    }

    /// One answer for every request.
    struct Answers(u16, &'static str);

    impl Transport for Answers {
        fn send(&self, _: Request) -> Result<Response, String> {
            Ok(answer(self.0, self.1))
        }
    }

    /// An API key the service doesn't take says why and where a new one comes from; a device's
    /// sign-in with the same answer is told to sign in again, and neither shows the key.
    #[test]
    fn a_refused_api_key_is_told_apart_from_a_sign_in() {
        let key = "blindapi_key_madeUp0123456789madeUp0123456789madeUp0123456789x";
        let with = |token: &str, status: u16, body: &'static str| {
            let mut api = Api::new("http://127.0.0.1:1").unwrap();
            api.sign(Token::new(token));
            api.open_session().send(&Answers(status, body))
        };
        let revoked = r#"{"code": "signed_out", "reason": "revoked", "detail": "x"}"#;
        for (body, why, words) in [
            (revoked, KeyRefused::Revoked, "revoked"),
            (r#"{"code": "signed_out", "reason": "expired"}"#, KeyRefused::Expired, "run out"),
            (r#"{"code": "not_signed_in"}"#, KeyRefused::Unknown, "copied whole"),
            ("", KeyRefused::Unknown, "copied whole"),
        ] {
            let said = with(key, 401, body);
            assert_eq!(said, Err(Error::ApiKey(why)), "{body}");
            let text = said.unwrap_err().to_string();
            assert!(text.contains(words) && text.contains("https://app.blindapi.ai") && !text.contains("sign in again") && !text.contains(key), "{text}");
        }
        assert_eq!(with(key, 403, r#"{"code": "not_signed_in"}"#), Err(Error::ApiKey(KeyRefused::Unknown)));
        assert_eq!(with("blindapi_madeUpDeviceToken", 401, revoked), Err(Error::NotSignedIn));
        // Other refusals of a key are what they are.
        assert!(matches!(with(key, 400, r#"{"code": "keys_in_use", "detail": "End that session first."}"#), Err(Error::Refused(refusal)) if refusal.is("keys_in_use") && refusal.detail.contains("End that session")));
        assert!(Token::new(key).is_api_key() && !Token::new("blindapi_madeUp").is_api_key());
    }

    /// An answer that repeats the credential, refused or not, is read for nothing, also where a
    /// caller reads it directly.
    #[test]
    fn an_answer_that_repeats_the_credential_is_not_read() {
        let key = "blindapi_key_0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLM";
        assert!(well_formed_api_key(key) && !well_formed_api_key(&key[..key.len() - 1]) && !well_formed_api_key(&format!(" {key}")) && !well_formed_api_key("blindapi_key_x"));
        let mut api = Api::new("http://127.0.0.1:1").unwrap();
        api.sign(Token::new(key));
        let named: &'static str = Box::leak(format!(r#"{{"id": "s", "release": "{key}", "state": "ready", "revision": 1, "created_at": ""}}"#).into_boxed_str());
        for status in [200, 201, 400, 500] {
            let said = api.current_session().send(&Answers(status, named)).unwrap_err();
            assert!(matches!(&said, Error::Backend(why) if why.contains("repeats the credential")) && !format!("{said:?}").contains(key), "{status}: {said:?}");
            let direct = api.current_session().read(answer(status, named)).unwrap_err();
            assert!(!format!("{direct:?}").contains(key), "{status}: {direct:?}");
        }
        // Escaped, or broken up by what can't be printed: found as the library would read it.
        let escaped = key.replacen('_', "\\u005f", 1);
        let broken = format!("{}\\u0007{}", &key[..20], &key[20..]);
        for hidden in [escaped, broken] {
            let named: &'static str = Box::leak(format!(r#"{{"id": "s", "release": "{hidden}", "state": "ready", "revision": 1, "created_at": ""}}"#).into_boxed_str());
            assert!(!named.contains(key));
            let said = api.current_session().send(&Answers(200, named)).unwrap_err();
            assert!(matches!(&said, Error::Backend(why) if why.contains("repeats the credential")), "{hidden}: {said:?}");
        }
        // An answer that doesn't is read as before.
        assert!(api.current_session().read(answer(200, r#"{"id": "s", "release": "tacet-1", "state": "ready", "revision": 1, "created_at": ""}"#)).is_ok());
    }

    /// However short a credential the library was given, an answer that repeats it is not read.
    #[test]
    fn a_short_credential_is_protected_too() {
        for token in ["x", "short-token", "nineteen-bytes-long"] {
            let mut api = Api::new("http://127.0.0.1:1").unwrap();
            api.sign(Token::new(token));
            let named: &'static str = Box::leak(format!(r#"{{"id": "s", "release": "a{token}b", "state": "ready", "revision": 1, "created_at": ""}}"#).into_boxed_str());
            let said = api.current_session().send(&Answers(200, named)).unwrap_err();
            assert!(matches!(&said, Error::Backend(why) if why.contains("repeats the credential")), "{token}: {said:?}");
        }
    }

    /// A gateway that repeats the request's own credential back gets it into no error.
    #[test]
    fn a_credential_echoed_back_is_in_no_error() {
        for token in ["blindapi_key_madeUp0123456789madeUp0123456789madeUp0123456789x", "blindapi_madeUpDeviceToken0123456789"] {
            let mut api = Api::new("http://127.0.0.1:1").unwrap();
            api.sign(Token::new(token));
            let echo: &'static str = Box::leak(format!(r#"{{"code": "x{token}", "detail": "Authorization: Bearer {token} refused"}}"#).into_boxed_str());
            for status in [400, 403, 429, 500, 502] {
                let said = api.open_session().send(&Answers(status, echo)).unwrap_err();
                let shown = format!("{said} {said:?}");
                assert!(!shown.contains(token) && shown.contains("repeats the credential"), "{status}: {shown}");
            }
        }
    }

    /// Whatever the service calls things, no text of its answers can write to a terminal.
    #[test]
    fn an_answers_texts_have_no_control_characters() {
        let api = Api::new("http://127.0.0.1:1").unwrap();
        let refused = api.open_session().read(answer(400, r#"{"code": "a_code", "detail": "a\u001b[2Jb\u009b31m\r\nc"}"#));
        let Err(Error::Refused(refusal)) = refused else { panic!("{refused:?}") };
        assert_eq!(refusal.detail, "a[2Jb31mc");
        let session = api.current_session().read(answer(200, r#"{"id": "s\u001b]0;title\u0007", "release": "tacet\u0007-1", "state": "ready", "revision": 1, "created_at": ""}"#)).unwrap();
        assert_eq!((session.id.as_str(), session.release.as_deref()), ("s]0;title", Some("tacet-1")));
    }

    #[test]
    fn calls_are_signed_and_links_are_not() {
        let mut api = Api::new("http://127.0.0.1:8757/").unwrap();
        assert!(api
            .release()
            .request
            .headers
            .iter()
            .all(|(k, _)| k != "Authorization"));
        api.sign(Token::new("made-up-token"));
        let call = api.session("abc", 25.0, Some(4));
        assert_eq!(
            call.request.url,
            "http://127.0.0.1:8757/api/blindapi/sessions/abc/?wait=25&seen=4"
        );
        assert!(call
            .request
            .headers
            .contains(&("Authorization".into(), "Bearer made-up-token".into())));
        assert!(call.request.timeout_seconds > 25);
        let link = Link {
            method: "PUT".into(),
            url: "http://127.0.0.1:8757/blobs/t".into(),
            headers: BTreeMap::from([("Content-Type".to_string(), "x".to_string())]),
            expires_at: "2026-01-01T00:00:00Z".into(),
        };
        let put = store(&link, vec![1, 2, 3]).unwrap();
        assert_eq!(
            put.request.headers,
            [("Content-Type".to_string(), "x".to_string())]
        );
        assert_eq!(put.read(answer(200, "")), Ok(()));
        assert!(matches!(
            put.read(answer(403, "{\"detail\": \"expired\"}")),
            Err(Error::Refused(_))
        ));
        // A link is used for what it was made for.
        assert!(fetch(&link).is_err());
        // And goes nowhere without HTTPS, but to the machine the service itself is on.
        let at = |url: &str| Link { url: url.into(), ..link.clone() };
        let (away, here) = (Api::new("https://api.example").unwrap(), &api);
        assert!(away.store(&at("https://bucket.example/t?sig=1"), Vec::new()).is_ok() && here.store(&at("https://bucket.example/t"), Vec::new()).is_ok());
        assert!(here.store(&at("http://localhost:9/t"), Vec::new()).is_ok());
        for url in ["http://127.0.0.1:8757/blobs/t", "http://localhost/", "http://192.168.1.1/reboot", "http://bucket.example/t", "ftp://bucket.example/t", "file:///etc/passwd", "HTTPS.example", ""] {
            assert!(matches!(away.store(&at(url), vec![1]), Err(Error::Backend(why)) if why.contains("HTTPS")), "{url}");
        }
        for url in ["http://127.0.0.1:80@elsewhere.example/", "http://elsewhere.example#127.0.0.1", "http://127.0.0.1.elsewhere.example/", "http://192.168.1.1/"] {
            assert!(here.store(&at(url), vec![1]).is_err() && Api::new(url).is_err(), "{url}");
        }
        // Nothing that signs a request shows in what a program might log.
        let shown = format!("{:?} {:?} {:?}", api, put.request, link);
        assert!(
            !shown.contains("made-up-token") && !shown.contains("blobs/t"),
            "{shown}"
        );
    }

    /// What a first-time user meets, read by its code and said in a sentence: an account
    /// that is signed in and not switched on, or at a cap of its own, or still owing its
    /// code, is not told to sign in; asking too often has a sentence of its own.
    #[test]
    fn a_refusal_is_read_by_its_code_and_says_what_to_do() {
        let api = Api::new("http://127.0.0.1:1").unwrap();
        let read = |status: u16, body: &str| api.open_session().read(answer(status, body));
        // Nobody signed in: both statuses the protocol allows, and a 403 with nothing readable.
        for (status, body) in [(401, r#"{"code": "not_signed_in", "detail": "x"}"#), (403, r#"{"code": "not_signed_in", "detail": "x"}"#), (403, ""), (403, r#"{"detail": "Authentication credentials were not provided."}"#)] {
            assert_eq!(read(status, body), Err(Error::NotSignedIn), "{status} {body}");
        }
        let refused = |status: u16, body: &str| match read(status, body) {
            Err(Error::Refused(refusal)) => refusal,
            other => panic!("{status} {body}: {other:?}"),
        };
        let not_on = refused(403, r#"{"code": "not_granted", "detail": "Not granted."}"#);
        assert!(not_on.is("not_granted") && not_on.detail.contains("has not been switched on") && not_on.detail.contains("signing in again does not"), "{not_on:?}");
        let daily = refused(403, r#"{"code": "account_cap", "detail": "Cap.", "cap": "daily"}"#);
        assert!(daily.is("account_cap") && daily.detail.contains("for today") && daily.detail.contains("tomorrow"), "{daily:?}");
        let total = refused(403, r#"{"code": "account_cap", "detail": "Cap.", "cap": "total"}"#);
        assert!(total.detail.contains("in all") && !total.detail.contains("tomorrow"), "{total:?}");
        assert!(refused(403, r#"{"code": "account_cap"}"#).detail.contains("a limit of its own"));
        // The platform's own shape for an account that owes its code.
        let owes = refused(403, r#"{"status": 403, "errors": [{"code": "email_not_verified", "message": "Verify."}]}"#);
        assert!(owes.is("email_not_verified") && owes.detail.contains("the code that was emailed"), "{owes:?}");
        // None of them reads as not signed in, and each says its code beside its sentence.
        for refusal in [&not_on, &daily, &total, &owes] {
            let shown = Error::Refused(refusal.clone()).to_string();
            assert!(!shown.contains("not signed in") && shown.contains(&refusal.code), "{shown}");
        }
        // Too often: its own code and sentence, with the seconds where the service gives them.
        let often = refused(429, r#"{"code": "throttled", "detail": "Request was throttled."}"#);
        assert!(often.is("throttled") && often.detail.contains("too often") && often.detail.contains("ask again"), "{often:?}");
        let mut later = answer(429, "");
        later.headers.push(("Retry-After".into(), "17".into()));
        assert!(matches!(api.open_session().read(later), Err(Error::Refused(refusal)) if refusal.is("throttled") && refusal.detail.ends_with("(in about 17 s)")));
        // Another session open, and a refusal this library has no sentence for: the service's words.
        let open = refused(400, r#"{"code": "session_open", "detail": "A session is open."}"#);
        assert!(open.detail.contains("one at a time") && open.detail.contains("end that one first"), "{open:?}");
        assert_eq!(refused(400, r#"{"code": "no_bundle", "detail": "The account has no keys."}"#).detail, "The account has no keys.");
        assert_eq!(refused(403, r#"{"code": "something_new", "detail": "Its own words."}"#).detail, "Its own words.");
        // Anything else is still an answer the protocol does not describe.
        assert!(matches!(read(500, "{}"), Err(Error::Backend(_))));
    }

    #[test]
    fn plain_http_is_for_this_machine_only() {
        assert!(Api::new("https://api.example").is_ok());
        assert!(Api::new("http://localhost:8757").is_ok());
        assert!(Api::new("http://[::1]:8757").is_ok());
        assert!(Api::new("http://api.example").is_err());
        assert!(Api::new("http://127.0.0.1.example").is_err());
        assert!(Api::new("api.example").is_err());
    }

    #[test]
    fn answers_are_read_as_the_protocol_has_them() {
        let api = Api::new("http://127.0.0.1:1").unwrap();
        let session = api
            .open_session()
            .read(answer(
                201,
                r#"{"id": "cb571ebf7dbe", "state": "on_its_way_somehow", "revision": 4, "more": {"done": 524288000}, "reason": "",
                    "estimate": {"seconds": 65, "basis": "assumed"}, "created_at": "2026-01-01T00:00:00Z",
                    "ready_at": null, "idle_ends_at": null, "ended_at": null}"#,
            ))
            .unwrap();
        // A state this library does not know is one on the way, with nothing more to say of
        // it; and one that is over is over.
        assert_eq!((session.state, session.is_over(), session.cold_start()), (SessionState::Starting, false, None));
        assert_eq!(session.describe(), "getting your session ready, about 65 s to go");
        let over = api.current_session().read(answer(200, r#"{"id": "a", "state": "gone_for_good", "revision": 1, "created_at": "", "ended_at": "2026-01-01T00:00:00Z"}"#)).unwrap();
        assert!(over.is_over() && over.describe() == "The session has ended.", "{over:?}");
        // A machine being started: what the wait is, and that it is the plan's; said by
        // `describe` only where the library has marked the first such news of a session.
        let starting = |plan: &str| {
            let body = format!(r#"{{"id": "cb571ebf7dbe", "state": "starting", "revision": 2,
                "reason": "", "estimate": {{"seconds": 270, "basis": "measured"}}, "created_at": "2026-01-01T00:00:00Z",
                "ready_at": null, "idle_ends_at": null, "ended_at": null{plan}}}"#);
            api.session("cb571ebf7dbe", 25.0, None).read(answer(200, &body)).unwrap()
        };
        let mut cold = starting("");
        assert_eq!(cold.describe(), "starting a machine (once per session), about 270 s to go");
        cold.explain_wait = true;
        let said = cold.describe();
        let (wait, line) = said.split_once('\n').unwrap();
        assert_eq!(line, "starting a machine (once per session), about 270 s to go");
        assert_eq!(wait, "Starting a machine for this session. This takes a few minutes, once per session; after that, requests take seconds. You're on the on-demand plan, which doesn't keep a machine running between sessions. The enterprise plan keeps one ready, with no wait: contact us at https://blindapi.ai.");
        assert_eq!(starting(r#", "plan": "on_demand""#).cold_start(), cold.cold_start());
        // The address is the library's own, whatever a session's answer holds.
        assert!(!starting(r#", "plan": "write to https://elsewhere.example""#).describe().contains("elsewhere"));
        // An account the service says is on the enterprise plan is shown none of it.
        let mut kept_ready = starting(r#", "plan": "enterprise""#);
        kept_ready.explain_wait = true;
        assert_eq!((kept_ready.cold_start(), kept_ready.describe().as_str()), (None, "starting a machine, about 270 s to go"));
        // After a change of key it is the new key that is waited for, and minutes only where the
        // service says that it is some.
        let switched = |seconds: f64| {
            let mut session = starting("");
            (session.estimate, session.switching, session.explain_wait) = (Some(seconds), true, true);
            session.describe()
        };
        assert_eq!(switched(40.0), "Switching to this device's new key. This usually takes about a minute. After that, requests take seconds.\nthe service is taking up the new key, about 40 s to go");
        assert!(switched(270.0).starts_with("Switching to this device's new key. This request takes a few minutes."), "{}", switched(270.0));
        let mut queued = starting("");
        (queued.state, queued.switching) = (SessionState::Queued, true);
        assert_eq!(queued.describe(), "waiting for the service to take up the new key, about 270 s to go");
        queued.reason = Some(Reason::Capacity);
        assert!(queued.cold_start().is_none() && queued.describe().starts_with("We're short of machines right now."), "{}", queued.describe());
        // Seconds by themselves, and the reason in this library's words: as a package that
        // carries this library writes a session down and reads it again.
        for reason in ["capacity", "idle", "ended_by_account", "keys_replaced", "keys_removed", "keys_expired", "access_removed", "account_limit", "service"] {
            let body = format!(r#"{{"id": "a", "state": "queued", "revision": 1, "reason": "{reason}", "estimate": 12.5, "created_at": ""}}"#);
            let session = api.current_session().read(answer(200, &body)).unwrap();
            assert_eq!((session.reason_word(), session.estimate), (reason, Some(12.5)));
        }
        // A service's own reasons are none of them, unless it says which of them one is.
        let reason = |fields: &str| api.current_session().read(answer(200, &format!(r#"{{"id": "a", "state": "failed", "revision": 1, "created_at": ""{fields}}}"#))).unwrap().reason;
        assert_eq!(reason(r#", "reason": "a_reason_of_its_own""#), Some(Reason::Service));
        assert_eq!(reason(r#", "reason": "a_reason_of_its_own", "reason_kind": "capacity""#), Some(Reason::Capacity));
        assert_eq!(reason(r#", "reason": "", "reason_kind": """#), None);
        assert_eq!(reason(""), None);
        let page = api
            .page("f53be106a5cc", 25.0)
            .read(answer(
                200,
                r#"{"id": "f53be106a5cc", "state": "done", "ciphertexts": 2, "size": 10485832,
                    "reply_ciphertexts": 4, "reply_size": 4194448, "compute_seconds": 8.0, "anything": "else",
                    "created_at": "2026-01-01T00:00:00Z", "finished_at": "2026-01-01T00:00:09Z",
                    "download": {"method": "GET", "url": "http://127.0.0.1:1/b", "headers": {}, "expires_at": "x"}}"#,
            ))
            .unwrap();
        assert_eq!(
            (page.state, page.reply_size),
            (PageState::Done, Some(4194448))
        );
        assert!(page.download.is_some() && page.upload.is_none());
        let refused = api.open_session().read(answer(
            400,
            r#"{"code": "no_bundle", "detail": "Upload a key bundle first."}"#,
        ));
        let Err(Error::Refused(why)) = refused else {
            panic!("a refusal");
        };
        assert!(why.is("no_bundle") && why.detail == "Upload a key bundle first.");
        assert_eq!(page.compute_seconds, Some(8.0));
        let failed = api
            .page("f53be106a5cc", 0.0)
            .read(answer(
                200,
                r#"{"id": "f53be106a5cc", "state": "failed", "ciphertexts": 2, "size": 10485832,
                    "reply_ciphertexts": 4, "reply_size": null, "why": "its own business",
                    "created_at": "2026-01-01T00:00:00Z", "finished_at": "2026-01-01T00:00:09Z"}"#,
            ))
            .unwrap();
        assert_eq!((failed.state, failed.compute_seconds), (PageState::Failed, None));
        let bundle = api
            .bundle("67165930dd07")
            .read(answer(
                200,
                r#"{"id": "67165930dd07", "state": "uploading", "chain": "5d41402abc4b2a76b9719d911017c5925d41402abc4b2a76b9719d911017c592", "size": 1500,
                    "part_size": 1000, "parts": 2, "digest": null,
                    "arrived": [{"number": 1, "sha256": "ab"}], "replaces": "0f0f0f0f0f0f",
                    "created_at": "2026-01-01T00:00:00Z", "completed_at": null}"#,
            ))
            .unwrap();
        assert_eq!(
            (bundle.arrived.len(), bundle.replaces.as_deref()),
            (1, Some("0f0f0f0f0f0f"))
        );
        // Such an answer, from before a bundle said what it serves, is a bundle of one file.
        assert!(bundle.rest.is_none() && !bundle.serves("5d41402abc4b2a76b9719d911017c5925d41402abc4b2a76b9719d911017c592"));

        // Keys in two parts: a release's first file, a bundle's rest and what it serves, a
        // session's file and a restart under it, a page that waits for one.
        let release = api
            .release()
            .read(answer(
                200,
                r#"{"name": "tacet-1", "model": "tacet", "chain": "aa", "ciphertext_bytes": null,
                    "params": {"sha256": "aa", "size": 5, "download": {"method": "GET", "url": "http://127.0.0.1:1/p", "headers": {}, "expires_at": "x"}},
                    "client_model": {"sha256": "cc", "size": 6, "download": {"method": "GET", "url": "http://127.0.0.1:1/m", "headers": {}, "expires_at": "x"}},
                    "limits": {"bundle_bytes": 9, "page_ciphertexts": 16, "page_bytes": 9, "wait_seconds": 25},
                    "first": {"chain": "bb", "params": {"sha256": "bb", "size": 4, "download": {"method": "GET", "url": "http://127.0.0.1:1/f", "headers": {}, "expires_at": "x"}}}}"#,
            ))
            .unwrap();
        assert_eq!(release.first.map(|first| (first.chain, first.params.size)), Some(("bb".into(), 4)));
        let registered = api.register_rest("67165930dd07", 2500, "aa", "dd");
        assert_eq!(registered.request.url, "http://127.0.0.1:1/api/blindapi/bundles/67165930dd07/rest/");
        assert_eq!(
            serde_json::from_slice::<Value>(registered.request.body.as_ref().unwrap()).unwrap(),
            json!({"size": 2500, "chain": "aa", "completes": "dd"})
        );
        let bundle = registered
            .read(answer(
                201,
                r#"{"id": "67165930dd07", "state": "ready", "chain": "bb", "size": 1500, "part_size": 1000,
                    "parts": 2, "digest": "dd", "created_at": "2026-01-01T00:00:00Z",
                    "completed_at": "2026-01-01T00:00:01Z", "serves": ["bb"],
                    "rest": {"state": "uploading", "chain": "aa", "size": 2500, "parts": 3, "digest": null,
                             "refused": null, "completed_at": null, "arrived": [{"number": 2, "sha256": "ab"}]}}"#,
            ))
            .unwrap();
        assert!(bundle.serves("bb") && !bundle.serves("aa"));
        let rest = bundle.rest.unwrap();
        assert_eq!((rest.state.as_str(), rest.parts, rest.arrived[0].number), ("uploading", 3, 2));
        for (call, path) in [
            (api.rest_part_links("b1", &[(1, "ab".into())]).request, "bundles/b1/rest/parts/"),
            (api.complete_rest("b1").request, "bundles/b1/rest/complete/"),
            (api.delete_rest("b1").request, "bundles/b1/rest/"),
        ] {
            assert_eq!(call.url, format!("http://127.0.0.1:1/api/blindapi/{path}"));
        }
        assert_eq!(api.delete_rest("b1").request.method, Method::Delete);
        let session = api
            .open_session()
            .read(answer(
                200,
                r#"{"id": "cb571ebf7dbe", "state": "ready", "revision": 9, "estimate": null, "created_at": "2026-01-01T00:00:00Z",
                    "ready_at": "2026-01-01T00:01:00Z", "idle_ends_at": null, "ended_at": null}"#,
            ))
            .unwrap();
        assert!(session.is_ready() && session.describe() == "ready");
        assert_eq!(
            api.current_session().request.url,
            "http://127.0.0.1:1/api/blindapi/sessions/current/"
        );
        assert_eq!(
            api.current_session().read(answer(
                404,
                r#"{"code": "no_session", "detail": "No session is open."}"#
            )),
            Err(Error::NotFound)
        );
        assert_eq!(
            api.current_bundle().read(answer(
                404,
                r#"{"code": "no_bundle", "detail": "No key bundle has been uploaded."}"#
            )),
            Err(Error::NotFound)
        );
        assert_eq!(api.usage().read(answer(403, "{}")), Err(Error::NotSignedIn));
    }
}

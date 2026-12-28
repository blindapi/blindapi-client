//! A service in memory that answers as the protocol says, for tests with no network. It is a [`Transport`]: the
//! library sends its requests here. Its "answerer" is whatever the test gives it.

use std::cell::RefCell;
use std::collections::BTreeMap;

use blindapi::transport::{Method, Request, Response, Transport};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const BASE: &str = "http://127.0.0.1:1";
pub const TOKEN: &str = "blindapi_made-up-account-token";
const PART_BYTES: usize = 1 << 20;

/// The SHA-256 of a file, as a release names it.
pub fn sha256(bytes: &[u8]) -> String {
    hex(bytes)
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The class of secret key a model is in, as the service's copy of the table has it.
fn class_of(model: &str) -> &'static str {
    match model {
        "scribe" => "actions",
        "amber" => "embeddings",
        _ => "spans",
    }
}

#[derive(Default)]
struct Bundle {
    id: String,
    /// The chain it was registered for.
    chain: String,
    size: usize,
    /// The SHA-256 of each part as its link was asked for.
    stated: BTreeMap<u32, String>,
    parts: BTreeMap<u32, Vec<u8>>,
    ready: bool,
    /// The rest of its keys, once one is registered: a second file in parts, kept as a
    /// bundle's are. Its `chain` is the one it completes this bundle for.
    rest: Option<Box<Bundle>>,
    /// Of a rest: why it could not be used. Its parts are then gone.
    refused: Option<String>,
    /// Of a rest: it arrived, and the service has yet to find that it cannot be used.
    doomed: bool,
    /// Registered to stand by the account's ready bundle: completing it replaces nothing.
    standby: bool,
    /// Of a bundle that stands by: how often it has been asked after since it was whole.
    asked: u32,
    /// Registered `alongside` the account's other devices' bundles: completing it replaces none.
    alongside: bool,
    /// Of a bundle that stands by: the bundle it renews, where the device named it.
    renews: Option<String>,
}

impl Bundle {
    fn count(&self) -> u32 {
        self.size.div_ceil(PART_BYTES) as u32
    }

    /// The parts held whole, as they were last stated.
    fn arrived(&self) -> Vec<u32> {
        let held = |n: &u32| {
            let have = self.parts.get(n).map(|bytes| hex(bytes));
            have.is_some() && have == self.stated.get(n).cloned()
        };
        (1..=self.count()).filter(held).collect()
    }

    /// The SHA-256 of the parts' SHA-256s, once every part's has been stated.
    fn digest(&self) -> Option<String> {
        let mut all = Sha256::new();
        for number in 1..=self.count() {
            let hash = self.stated.get(&number)?;
            let bytes: Vec<u8> = (0..32)
                .map(|i| u8::from_str_radix(&hash[2 * i..2 * i + 2], 16).unwrap())
                .collect();
            all.update(bytes);
        }
        Some(all.finalize().iter().map(|b| format!("{b:02x}")).collect())
    }
}

fn refusal(status: u16, code: &str, detail: &str) -> Response {
    answer(status, json!({"code": code, "detail": detail}))
}

struct Page {
    session: String,
    ciphertexts: usize,
    size: usize,
    sent: Option<Vec<u8>>,
    reply: Option<Vec<u8>>,
    /// Its session was ended under it: a bundle took the place of the one it was with.
    ended: bool,
}

/// What a test can turn on.
#[derive(Default)]
pub struct Knobs {
    /// A session's answer does not say which bundle it is with, as before the server did.
    pub sessions_name_no_bundle: bool,
    /// The bundle the last session was asked for with.
    pub named: Option<String>,
    /// The next attempt to send this part gets no answer at all.
    pub lose_part: Option<u32>,
    /// The next attempt to send this part is told its link no longer works.
    pub expire_part: Option<u32>,
    /// `params.txt` arrives with a byte changed.
    pub tamper_params: bool,
    /// The same for a part of a bundle's rest.
    pub lose_rest_part: Option<u32>,
    /// This many rests, once whole, turn out to be unusable when a machine prepares them:
    /// the bundle shows the rest as `refused` from the next time it is read.
    pub refuse_rests: u32,
    /// When a link is asked for this part of a rest, another device's keys have just taken
    /// the bundle's place.
    pub replace_at_rest_part: Option<u32>,
    /// The release names its first file by this hash instead of the file's own.
    pub first_named: Option<String>,
    /// A server that lies about classes: every release says its model's keys are of this
    /// class.
    pub class_stated: Option<String>,
    /// A server that keeps no classes apart: one bundle an account whatever class is named,
    /// which it hands to every class that asks.
    pub one_bundle_for_all: bool,
    /// A server that answers for another model than the one asked for: this model's
    /// release and file, whichever model a device names.
    pub release_of: Option<String>,
    /// How a sign-in from a browser goes.
    pub sign_in: SignInKnobs,
    /// A server from before a bundle could stand by: it takes the word for nothing, and a
    /// bundle that is completed replaces the account's at once.
    pub no_standby: bool,
    /// The account has keys on five machines, each used in the last day: keys sent `alongside`
    /// are refused when they are registered (`too_many_machines`), or where `at_complete`, when
    /// they are completed, which gives the upload up.
    pub machines_full: bool,
    /// A server from before several devices: it takes `alongside` for nothing, and a bundle that is
    /// completed replaces the account's of its class, as it always did.
    pub no_alongside: bool,
    pub machines_full_at_complete: bool,
    /// So many more times a session is asked for, the service says to ask again (`session_retry`).
    pub session_retries: u32,
    /// A server that takes no new bundle: whatever a device would renew its key with is
    /// refused.
    pub no_new_bundles: bool,
    /// Chains of a release before the one in service, whose bundles still get sessions.
    pub still_serves: Vec<String>,
    /// The connection is lost at the next switch, before the server has the request.
    pub lose_promote: bool,
    /// A server that never says a bundle that stands by is prepared.
    pub never_prepared: bool,
    /// A server that says that every session is with this release.
    pub names_release: Option<String>,
    /// A server that says a bundle was made the account's and goes on with the old one.
    pub promote_lies: bool,
    /// Why the account has no bundle of the class in hand, as the server says it (`keys`).
    pub no_keys: Option<&'static str>,
    /// The code a session is refused with where there is none, instead of `no_bundle`.
    pub none_called: Option<&'static str>,
    /// A server that says there is none whatever it was sent.
    pub always_gone: bool,
    /// The next session ends for this reason while it is waited for.
    pub ends_for: Option<&'static str>,
}

/// A sign-in from a browser, as a test wants the server to play it. As it stands: the
/// person confirms before the device's second ask.
#[derive(Default)]
pub struct SignInKnobs {
    /// The address the person is sent to, instead of the service's own.
    pub address: Option<String>,
    /// Nobody ever confirms.
    pub never: bool,
    /// The person says no on the page.
    pub deny: bool,
    /// Every ask is told to come less often.
    pub slow_down: bool,
    /// The seconds between asks and the seconds the code lasts, as the server states them.
    pub interval: Option<u64>,
    pub expires_in: Option<u64>,
    /// The sign-in is confirmed and the answer has no token.
    pub no_token: bool,
    /// How many times the device has asked.
    pub asked: u32,
    /// The device's token was signed out.
    pub signed_out: bool,
}

/// What a device that began a sign-in holds, and the code its person is shown.
pub const DEVICE_SECRET: &str = "a-made-up-device-secret";
pub const USER_CODE: &str = "WDJB-MJHT";
/// The token a device is handed for it: its own kind, which goes in `Authorization`.
pub const DEVICE_TOKEN: &str = "blindapi_a-made-up-token-of-a-device-0123456789abcde";
/// An API key made in the app, which signs a program's calls as a token does.
pub const API_KEY: &str = "blindapi_key_madeUp0123456789madeUp0123456789madeUp0123456789x";

pub struct State {
    pub release: String,
    pub params: Vec<u8>,
    /// For a release that takes a bundle's keys in two uploads: its first `params.txt`.
    pub first_params: Option<Vec<u8>>,
    pub model: Vec<u8>,
    /// More models in service on the same chain, by name without number: the release's
    /// name and the client's model file.
    pub others: BTreeMap<String, (String, Vec<u8>)>,
    /// The bundles of the class in hand: an account has one uploading and one ready a class.
    uploading: Option<Bundle>,
    /// The bundle that stands by the current one, whole, until it is made the account's.
    standby: Option<Bundle>,
    current: Option<Bundle>,
    /// Ready bundles of the class in hand beside `current`: other devices' of the account, kept
    /// `alongside` (the protocol, section 7, "Several devices"), or this device's own earlier one.
    beside: Vec<Bundle>,
    /// The bundles that went because keys sent later took their place: asked after by name, the
    /// server says so (`keys: "replaced"`).
    replaced: Vec<String>,
    /// The bundle the open session is on, where it is another than `current`.
    session_bundle: Option<String>,
    /// The body of every `POST bundles/`, in order.
    pub registered: Vec<Value>,
    /// The id of every bundle a `DELETE bundles/<id>/` asked to remove, in order.
    pub deleted: Vec<String>,
    /// The class in hand, and the other classes' bundles meanwhile.
    class: String,
    shelved: BTreeMap<String, (Option<Bundle>, Option<Bundle>)>,
    /// The session's id and how many times it has been asked after.
    session: Option<(String, u64)>,
    /// The release it is with.
    session_release: String,
    /// The releases there have been, by the hash of their `params.txt`.
    releases: BTreeMap<String, String>,
    pages: Vec<Page>,
    made: u32,
    /// Every request, as its method and the shape of its path.
    pub log: Vec<String>,
    pub knobs: Knobs,
    /// A server that writes what it likes into its answers: every JSON answer of the
    /// service's own calls is handed to this before it goes.
    #[allow(clippy::type_complexity)]
    pub rewrite: RefCell<Option<Box<dyn Fn(&mut Value)>>>,
    /// Bytes of every part that arrived, by number, counting repeats.
    pub parts_received: Vec<u32>,
    /// The same for the parts of a bundle's rest.
    pub rest_parts_received: Vec<u32>,
}

/// What the service holds for one account, of the class in hand.
#[derive(Default)]
pub struct Account {
    uploading: Option<Bundle>,
    standby: Option<Bundle>,
    current: Option<Bundle>,
    session: Option<(String, u64)>,
    pages: Vec<Page>,
}

pub struct Fake {
    pub state: RefCell<State>,
    /// A page's ciphertexts in, its reply's ciphertexts out.
    #[allow(clippy::type_complexity)]
    pub answerer: RefCell<Box<dyn FnMut(&[u8]) -> Vec<u8>>>,
}

fn answer(status: u16, body: Value) -> Response {
    Response {
        status,
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: body.to_string().into_bytes(),
    }
}

pub fn link(method: &str, key: &str) -> Value {
    json!({"method": method, "url": format!("{BASE}/blobs/{method}/{key}"), "headers": {}, "expires_at": "2030-01-01T00:00:00Z"})
}

impl Fake {
    pub fn new(release: &str, params: &str, model: Vec<u8>) -> Fake {
        Fake {
            state: RefCell::new(State {
                release: release.to_string(),
                params: params.as_bytes().to_vec(),
                first_params: None,
                model,
                others: BTreeMap::new(),
                uploading: None,
                standby: None,
                current: None,
                beside: Vec::new(),
                replaced: Vec::new(),
                session_bundle: None,
                registered: Vec::new(),
                deleted: Vec::new(),
                class: class_of(release.rsplit_once('-').unwrap().0).to_string(),
                shelved: BTreeMap::new(),
                session: None,
                session_release: String::new(),
                releases: BTreeMap::new(),
                pages: Vec::new(),
                made: 0,
                log: Vec::new(),
                knobs: Knobs::default(),
                rewrite: RefCell::new(None),
                parts_received: Vec::new(),
                rest_parts_received: Vec::new(),
            }),
            answerer: RefCell::new(Box::new(|_| panic!("no answerer was given"))),
        }
    }

    /// The same service with one more model in service on the same chain.
    pub fn also(self, release: &str, model: Vec<u8>) -> Fake {
        let name = release.rsplit_once('-').unwrap().0.to_string();
        let also = (release.to_string(), model);
        self.state.borrow_mut().others.insert(name, also);
        self
    }

    /// What the account has for a class of model is what the other helpers here look at
    /// from now on.
    pub fn turn_to(&self, class: &str) {
        self.state.borrow_mut().turn_to(class);
    }

    /// The same service with a release that takes its keys in two uploads, the first for
    /// this `params.txt`.
    pub fn with_first(self, first_params: &str) -> Fake {
        self.state.borrow_mut().first_params = Some(first_params.as_bytes().to_vec());
        self
    }

    /// The rest of the current bundle's keys as far as it has arrived, and whether it is
    /// whole (`ready`).
    pub fn rest(&self) -> Option<(Vec<u8>, bool)> {
        let state = self.state.borrow();
        let rest = state.current.as_ref()?.rest.as_ref()?;
        Some((rest.parts.values().flatten().copied().collect(), rest.ready))
    }

    /// The parts of the rest being uploaded that have arrived.
    pub fn rest_arrived(&self) -> Option<Vec<u32>> {
        let state = self.state.borrow();
        Some(state.current.as_ref()?.rest.as_ref()?.arrived())
    }

    /// The service gives up a rest that was not finished.
    pub fn give_up_rest(&self) {
        if let Some(current) = self.state.borrow_mut().current.as_mut() {
            current.rest = None;
        }
    }

    /// What the account has for `class` was registered for the class `vectors`, as the
    /// library before 0.1.0a5 did for Cascade.
    pub fn was_for_vectors(&self, class: &str) {
        let mut state = self.state.borrow_mut();
        state.turn_to(class);
        state.class = "vectors".into();
    }

    /// The ids of the bundles the account has, by their class.
    pub fn bundles(&self) -> Vec<(String, String)> {
        let state = self.state.borrow();
        let own = [&state.uploading, &state.current, &state.standby].into_iter().flatten().chain(state.beside.iter()).map(|bundle| (state.class.clone(), bundle.id.clone()));
        let shelved = state.shelved.iter().flat_map(|(class, held)| [&held.0, &held.1].into_iter().flatten().map(|bundle| (class.clone(), bundle.id.clone())));
        own.chain(shelved).collect()
    }

    /// The account's bundle is deleted.
    pub fn delete_bundle(&self) {
        self.state.borrow_mut().current = None;
    }

    /// The same, with what the server says of why from then on. A session with it is over.
    pub fn drop_keys(&self, why: Option<&'static str>) {
        self.delete_bundle();
        let mut state = self.state.borrow_mut();
        state.knobs.no_keys = why;
        state.session = None;
        state.pages.iter_mut().for_each(|page| page.ended = true);
    }

    /// The device signs in to another account, which has never had keys, or back to one it had: what
    /// the service holds for the one it leaves is handed out, and `next` is what it holds for the other.
    pub fn change_account(&self, next: Account) -> Account {
        let mut state = self.state.borrow_mut();
        state.knobs.no_keys = Some("never_sent");
        let Account { uploading, standby, current, session, pages } = next;
        Account {
            uploading: std::mem::replace(&mut state.uploading, uploading),
            standby: std::mem::replace(&mut state.standby, standby),
            current: std::mem::replace(&mut state.current, current),
            session: std::mem::replace(&mut state.session, session),
            pages: std::mem::replace(&mut state.pages, pages),
        }
    }

    /// Another device of the account sends its keys `alongside`: a ready bundle beside the one in hand,
    /// which takes the place of none. Its id.
    pub fn another_device(&self) -> String {
        let mut state = self.state.borrow_mut();
        let id = state.id("bundle");
        let chain = hex(&state.params);
        let bundle = Bundle { id: id.clone(), chain, ready: true, alongside: true, ..Bundle::default() };
        state.beside.push(bundle);
        id
    }

    /// A sixth machine's keys push out the bundle `id` (`keys: "replaced"` to its device from then on);
    /// a session on it is over.
    pub fn pushed_out(&self, id: &str) {
        let mut state = self.state.borrow_mut();
        state.end_session_on(id);
        if state.current.as_ref().is_some_and(|bundle| bundle.id == id) {
            state.current = if state.beside.is_empty() { None } else { Some(state.beside.remove(0)) };
        }
        state.beside.retain(|bundle| bundle.id != id);
        state.replaced.push(id.to_string());
    }

    /// The ids of the ready bundles beside the one in hand.
    pub fn beside(&self) -> Vec<String> {
        self.state.borrow().beside.iter().map(|bundle| bundle.id.clone()).collect()
    }

    /// Another device's keys take the place of the account's bundle.
    pub fn replace_bundle(&self) {
        self.state.borrow_mut().replace_bundle();
    }

    /// The bundle that stands by the account's, if one does: its id.
    pub fn standing_by(&self) -> Option<String> {
        self.state.borrow().standby.as_ref().map(|bundle| bundle.id.clone())
    }

    pub fn log(&self) -> Vec<String> {
        self.state.borrow().log.clone()
    }

    /// The requests since `mark`, a line each.
    pub fn since(&self, mark: usize) -> Vec<String> {
        self.state.borrow().log[mark..].to_vec()
    }

    /// The parts of the upload in hand that have arrived, and the upload's id.
    pub fn arrived(&self) -> Option<(String, Vec<u32>)> {
        let state = self.state.borrow();
        let bundle = state.uploading.as_ref()?;
        Some((bundle.id.clone(), bundle.arrived()))
    }

    /// The chain the account's ready bundle was registered for.
    pub fn current_chain(&self) -> Option<String> {
        Some(self.state.borrow().current.as_ref()?.chain.clone())
    }

    /// How large the account's bundle is.
    pub fn current_size(&self) -> Option<u64> {
        Some(self.bundle()?.len() as u64)
    }

    /// The bundle that is on its way is lost: whoever asks for it is told that there is none.
    pub fn forget_uploading(&self) {
        let mut state = self.state.borrow_mut();
        (state.uploading, state.standby) = (None, None);
    }

    /// The account holds no bundle any more, and its session goes on as it was.
    pub fn forget_current(&self) {
        self.state.borrow_mut().current = None;
    }

    pub fn current_id(&self) -> Option<String> {
        Some(self.state.borrow().current.as_ref()?.id.clone())
    }

    pub fn bundle(&self) -> Option<Vec<u8>> {
        let state = self.state.borrow();
        let bundle = state.current.as_ref()?;
        Some(bundle.parts.values().flatten().copied().collect())
    }
}

/// A path with its ids taken out, so that two runs can be compared.
pub fn shape(path: &str) -> String {
    let path = path.split('?').next().unwrap();
    let known = [
        "api", "blindapi", "release", "bundles", "current", "parts", "complete", "sessions", "end",
        "pages", "submit", "usage", "blobs", "GET", "PUT",
        "params", "model", "part", "page", "in", "out", "rest", "first-params", "device", "start", "sign-out", "token", "promote", "",
    ];
    path.split('/')
        .map(|piece| if known.contains(&piece) { piece } else { "*" })
        .collect::<Vec<_>>()
        .join("/")
}

impl State {
    /// Take the bundles of `class` in hand, and shelve the ones that were. A server that
    /// keeps no classes apart has one hand for all.
    fn turn_to(&mut self, class: &str) {
        if self.knobs.one_bundle_for_all || self.class == class {
            return;
        }
        let shelved = (self.uploading.take(), self.current.take());
        let was = std::mem::replace(&mut self.class, class.to_string());
        self.shelved.insert(was, shelved);
        if let Some((uploading, current)) = self.shelved.remove(class) {
            (self.uploading, self.current) = (uploading, current);
        }
    }

    /// The class whose bundle has this id, if any class's does.
    fn class_holding(&self, id: &str) -> Option<String> {
        let has = |held: &(Option<Bundle>, Option<Bundle>)| {
            [&held.0, &held.1].into_iter().flatten().any(|b| b.id == id)
        };
        let shelved = self.shelved.iter().find(|(_, held)| has(held));
        shelved.map(|(class, _)| class.clone())
    }

    /// A model in service, by its name without number: its release's name and its file.
    fn in_service(&self, model: &str) -> Option<(String, Vec<u8>)> {
        match model == self.model_name() {
            true => Some((self.release.clone(), self.model.clone())),
            false => self.others.get(model).cloned(),
        }
    }

    fn replace_bundle(&mut self) {
        let id = self.id("bundle");
        self.current = Some(Bundle {
            id,
            chain: hex(&self.params),
            size: 1,
            ready: true,
            ..Bundle::default()
        });
    }

    /// The release's model without its number.
    fn model_name(&self) -> String {
        self.release.rsplit_once('-').unwrap().0.to_string()
    }

    fn id(&mut self, kind: &str) -> String {
        self.made += 1;
        format!("{kind}{:04}", self.made)
    }

    /// The chains a bundle's keys are whole for.
    fn serves(&self, bundle: &Bundle) -> Vec<String> {
        let rest = bundle.rest.as_ref().filter(|rest| rest.ready);
        let mut serves = vec![bundle.chain.clone()];
        serves.extend(rest.map(|rest| rest.chain.clone()));
        serves
    }

    /// The chains a ready bundle may be for: the release's own, and its first.
    fn chains(&self) -> Vec<String> {
        let mut chains = vec![hex(&self.params)];
        chains.extend(self.first_params.as_ref().map(|first| hex(first)));
        chains.extend(self.knobs.still_serves.clone());
        chains
    }

    fn rest_json(&self, rest: &Bundle) -> Value {
        let state = match (&rest.refused, rest.ready) {
            (Some(_), _) => "refused",
            (None, true) => "ready",
            (None, false) => "uploading",
        };
        let arrived: Vec<Value> = match state {
            "uploading" => rest
                .arrived()
                .iter()
                .map(|n| json!({"number": n, "sha256": rest.stated[n]}))
                .collect(),
            _ => Vec::new(),
        };
        json!({
            "state": state, "chain": rest.chain, "size": rest.size, "parts": rest.count(),
            "digest": if state == "ready" { json!(rest.digest()) } else { Value::Null },
            "refused": rest.refused,
            "completed_at": if state == "ready" { json!("2026-01-01T00:00:02Z") } else { Value::Null },
            "arrived": arrived,
        })
    }

    /// A machine prepares the keys for the whole file and finds a rest it cannot use.
    fn find_unusable(&mut self) {
        let Some(rest) = self.current.as_mut().and_then(|b| b.rest.as_mut()) else {
            return;
        };
        if rest.doomed {
            rest.doomed = false;
            rest.ready = false;
            rest.refused = Some("rest_corrupt".into());
            rest.parts.clear();
            rest.stated.clear();
        }
    }

    fn bundle_json(&self, bundle: &Bundle) -> Value {
        let mut body = self.bundle_alone(bundle);
        if bundle.ready {
            body["serves"] = json!(self.serves(bundle));
            body["rest"] = match &bundle.rest {
                Some(rest) => self.rest_json(rest),
                None => Value::Null,
            };
        }
        body
    }

    fn bundle_alone(&self, bundle: &Bundle) -> Value {
        let mut body = json!({
            "id": bundle.id,
            "state": if self.standby.as_ref().is_some_and(|b| b.id == bundle.id) { "standby" } else if bundle.ready { "ready" } else { "uploading" },
            "standby": bundle.standby,
            // Prepared from the second time it is asked after, unless the server never says so.
            "prepared": if bundle.standby && bundle.ready && bundle.asked >= 2 && !self.knobs.never_prepared { json!("2026-01-01T00:00:02Z") } else { Value::Null },
            "class": self.class,
            "chain": bundle.chain, "size": bundle.size, "digest": bundle.digest(),
            "part_size": PART_BYTES, "parts": bundle.count(),
            "created_at": "2026-01-01T00:00:00Z",
            "completed_at": if bundle.ready { json!("2026-01-01T00:00:01Z") } else { Value::Null },
        });
        if !bundle.ready {
            body["arrived"] = bundle
                .arrived()
                .iter()
                .map(|n| json!({"number": n, "sha256": bundle.stated[n]}))
                .collect();
            // Kept alongside, it replaces none; standing by, the bundle it renews.
            body["replaces"] = match (bundle.alongside, &bundle.renews) {
                (true, _) => Value::Null,
                (false, Some(renews)) => json!(renews),
                (false, None) => json!(self.current.as_ref().map(|current| current.id.clone())),
            };
        }
        body
    }

    fn part_links(&self, bundle: &Bundle, numbers: &[u64]) -> Value {
        let last = bundle.count() as u64;
        Value::Array(
            numbers
                .iter()
                .map(|&number| {
                    let size = if number == last { bundle.size - (last as usize - 1) * PART_BYTES } else { PART_BYTES };
                    json!({"number": number, "size": size, "upload": link("PUT", &format!("part/{}/{number}", bundle.id))})
                })
                .collect(),
        )
    }

    /// The bundle the open session is on.
    fn session_on(&self) -> Option<String> {
        self.session_bundle.clone().or_else(|| self.current.as_ref().map(|bundle| bundle.id.clone()))
    }

    /// Whether the account holds this bundle ready, in hand or beside it.
    fn held_ready(&self, id: &str) -> bool {
        self.current.iter().chain(self.beside.iter()).any(|bundle| bundle.id == id)
    }

    /// The bundle `id` went: a session on it is over.
    fn end_session_on(&mut self, id: &str) {
        if self.session.is_some() && self.session_on().as_deref() == Some(id) {
            self.session = None;
            self.session_bundle = None;
            self.pages.iter_mut().for_each(|page| page.ended = true);
        }
    }

    /// Whether the account has this bundle and every part of it: in service, or standing by.
    fn whole(&self, id: &str) -> bool {
        [&self.current, &self.standby].into_iter().flatten().chain(self.beside.iter()).any(|bundle| bundle.id == id)
    }

    /// There is no bundle, and why, where this server says why.
    fn no_bundle(&self, status: u16, code: &str) -> Response {
        let mut body = json!({"code": code, "detail": "There is no key bundle."});
        if let Some(why) = self.knobs.no_keys {
            body["keys"] = json!(why);
        }
        answer(status, body)
    }

    fn session_json(&self) -> Value {
        let (id, asked) = self.session.clone().unwrap();
        if let (Some(reason), 1..) = (self.knobs.ends_for, asked) {
            return json!({
                "id": id, "release": self.session_release, "state": "ended", "revision": asked + 1, "step": "", "progress": null,
                "chain": null, "reason": "its_own", "detail": "", "reason_kind": reason, "estimate": null,
                "created_at": "2026-01-01T00:00:00Z", "ready_at": null, "idle_ends_at": null, "ended_at": null,
            });
        }
        let (state, step, progress, estimate) = match asked {
            0 => ("queued", "", Value::Null, Value::Null),
            1 => (
                "starting",
                "",
                Value::Null,
                json!({"seconds": 20, "basis": "assumed"}),
            ),
            2 => (
                "a_step_of_its_own",
                "",
                Value::Null,
                json!({"seconds": 10, "basis": "assumed"}),
            ),
            3 => (
                "a_step_of_its_own",
                "",
                Value::Null,
                json!({"seconds": 2, "basis": "measured"}),
            ),
            4 => (
                "ready",
                "",
                Value::Null,
                json!({"seconds": 0, "basis": "measured"}),
            ),
            _ => ("ended", "", Value::Null, Value::Null),
        };
        // The file the answerer is on, once a session has one: the whole one for keys
        // that are whole, the first otherwise.
        let whole = hex(&self.params);
        let chain = match (asked, &self.current) {
            (0, _) | (_, None) => Value::Null,
            (_, Some(bundle)) if self.serves(bundle).contains(&whole) => json!(whole),
            (_, Some(bundle)) => json!(bundle.chain),
        };
        json!({
            "id": id, "release": self.knobs.names_release.clone().unwrap_or_else(|| self.session_release.clone()),
            "state": state, "revision": asked + 1, "step": step, "progress": progress,
            "chain": chain,
            "reason": if asked == 0 { "its_own" } else if asked > 4 { "its_own_too" } else { "" }, "detail": "",
            "reason_kind": if asked == 0 { "capacity" } else if asked > 4 { "ended_by_account" } else { "" },
            "estimate": estimate, "created_at": "2026-01-01T00:00:00Z", "ready_at": null,
            "idle_ends_at": null, "ended_at": null,
            // (Not where the server is one from before it said so.)
            "bundle": if self.knobs.sessions_name_no_bundle { Value::Null } else { json!(self.session_on()) },
        })
    }

    fn page_json(&self, index: usize) -> Value {
        let page = &self.pages[index];
        let id = format!("page{index:04}");
        let mut body = json!({
            "id": id, "ciphertexts": page.ciphertexts, "size": page.size,
            "state": if page.ended { "failed" } else if page.reply.is_some() { "done" } else if page.sent.is_some() { "queued" } else { "uploading" },
            "reply_ciphertexts": 2 * page.ciphertexts, "reply_size": page.reply.as_ref().map(Vec::len),
            "compute_seconds": page.reply.as_ref().map(|_| 0.5), "failure": if page.ended { "session_ended" } else { "" }, "failure_detail": if page.ended { "bundle_replaced" } else { "" },
            "created_at": "2026-01-01T00:00:00Z", "finished_at": null,
        });
        if page.reply.is_some() {
            body["download"] = link("GET", &format!("page/{id}/out"));
        } else if page.sent.is_none() {
            body["upload"] = link("PUT", &format!("page/{id}/in"));
        }
        body
    }
}

impl Transport for Fake {
    fn send(&self, request: Request) -> Result<Response, String> {
        let ours = request.url.contains("/api/blindapi/");
        let mut response = self.answered(request)?;
        let state = self.state.borrow();
        let rewrite = state.rewrite.borrow();
        if let (true, Some(rewrite)) = (ours, rewrite.as_ref()) {
            if let Ok(mut body) = serde_json::from_slice::<Value>(&response.body) {
                if body.is_object() {
                    rewrite(&mut body);
                    response.body = body.to_string().into_bytes();
                }
            }
        }
        Ok(response)
    }
}

impl Fake {
    fn answered(&self, request: Request) -> Result<Response, String> {
        let path = request
            .url
            .strip_prefix(BASE)
            .expect("a request to another address")
            .to_string();
        let method = request.method;
        let mut state = self.state.borrow_mut();
        state
            .log
            .push(format!("{} {}", method.name(), shape(&path)));
        // A device's token, and no password or other sign-in of the account's.
        let header = |name: &str| request.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
        let token = header("Authorization").map(|value| value.strip_prefix("Bearer ").expect("a bearer token"));
        assert!(token.is_none_or(|token| token.starts_with("blindapi_")), "not a device's token");
        let body: Value = match (&request.body, path.starts_with("/blobs/")) {
            (Some(bytes), false) => serde_json::from_slice(bytes).expect("a JSON body"),
            _ => Value::Null,
        };
        let pieces: Vec<&str> = path
            .split('?')
            .next()
            .unwrap()
            .trim_matches('/')
            .split('/')
            .collect();
        // A client that names no class for a model whose class has changed, or the old one, is
        // told to update, before anything is said or done for it.
        let named = |name: &str| match body.get(name).and_then(Value::as_str) {
            Some(value) => Some(value.to_string()),
            None => path.split_once('?').and_then(|(_, query)| query.split('&').find_map(|part| part.strip_prefix(&format!("{name}=")).map(str::to_string))),
        };
        if let (["api", "blindapi", "release" | "sessions" | "bundles"], Some(model)) = (&pieces[..], named("model")) {
            let class = named("class");
            if model.starts_with("cascade") && class.as_deref().is_none_or(|class| class == "vectors") {
                return Ok(refusal(400, "update_needed", "Cascade now uses the same key as Tacet and Heron. Update blindapi to 0.1.0a5 or later."));
            }
            if class.is_some_and(|class| class != class_of(&model)) && pieces[2] != "bundles" {
                return Ok(refusal(400, "wrong_class", "The class named is not the class of the model named."));
            }
        }
        // The bundles a request is about are one class's: the class it names, the class of
        // the model it names, or the class of the bundle whose id it carries.
        let asked_class = match pieces[..] {
            ["api", "blindapi", "bundles"] | ["api", "blindapi", "sessions"] if body.is_object() => {
                let named = body.get("class").and_then(Value::as_str).map(str::to_string);
                let model = body.get("model").and_then(Value::as_str);
                named.or(model.map(|model| class_of(model).to_string()))
            }
            ["api", "blindapi", "bundles", "current"] => path
                .split_once("?class=")
                .map(|(_, class)| class.to_string()),
            ["api", "blindapi", "bundles", id, ..] | ["blobs", _, "part" | "rest", id, _] => {
                state.class_holding(id)
            }
            _ => None,
        };
        if let Some(class) = asked_class {
            state.turn_to(&class);
        }

        // Storage links: no account, the address is the permission.
        if pieces[0] == "blobs" {
            assert!(
                token.is_none(),
                "a link was followed with an account's token"
            );
            assert_eq!(pieces[1], method.name());
            let etag = |bytes: &[u8]| Response {
                status: 200,
                headers: vec![("ETag".into(), format!("\"{}\"", hex(bytes)))],
                body: Vec::new(),
            };
            let bytes = |bytes: Vec<u8>| Response {
                status: 200,
                headers: Vec::new(),
                body: bytes,
            };
            return Ok(match (method, &pieces[2..]) {
                (Method::Get, ["params"]) => {
                    let mut params = state.params.clone();
                    if state.knobs.tamper_params {
                        params[0] ^= 1;
                    }
                    bytes(params)
                }
                (Method::Get, ["model"]) => bytes(state.model.clone()),
                (Method::Get, ["model", name]) => bytes(state.others[*name].1.clone()),
                (Method::Get, ["first-params"]) => bytes(state.first_params.clone().unwrap()),
                (Method::Put, ["rest", id, number]) => {
                    let number: u32 = number.parse().unwrap();
                    if state.knobs.lose_rest_part == Some(number) {
                        state.knobs.lose_rest_part = None;
                        return Err("the connection was lost".into());
                    }
                    let sent = request.body.unwrap();
                    let current = state.current.as_mut().filter(|b| b.id == *id);
                    let rest = current.and_then(|b| b.rest.as_mut());
                    let Some(rest) = rest.filter(|rest| !rest.ready && rest.refused.is_none())
                    else {
                        return Ok(refusal(
                            400,
                            "upload_closed",
                            "this upload is finished or was abandoned",
                        ));
                    };
                    if rest.stated.get(&number) != Some(&hex(&sent)) {
                        return Ok(refusal(
                            400,
                            "checksum_mismatch",
                            "what arrived does not have the SHA-256 this link was made for",
                        ));
                    }
                    let reply = etag(&sent);
                    rest.parts.insert(number, sent);
                    state.rest_parts_received.push(number);
                    reply
                }
                (Method::Put, ["part", id, number]) => {
                    let number: u32 = number.parse().unwrap();
                    if state.knobs.lose_part == Some(number) {
                        state.knobs.lose_part = None;
                        return Err("the connection was lost".into());
                    }
                    if state.knobs.expire_part == Some(number) {
                        state.knobs.expire_part = None;
                        return Ok(refusal(403, "link_invalid", "this link has expired"));
                    }
                    let sent = request.body.unwrap();
                    state.parts_received.push(number);
                    let Some(bundle) = state.uploading.as_mut().filter(|b| b.id == *id) else {
                        return Ok(refusal(
                            400,
                            "upload_closed",
                            "this upload is finished or was abandoned",
                        ));
                    };
                    // A link takes the bytes it was made for and no others.
                    if bundle.stated.get(&number) != Some(&hex(&sent)) {
                        return Ok(refusal(
                            400,
                            "checksum_mismatch",
                            "what arrived does not have the SHA-256 this link was made for",
                        ));
                    }
                    let reply = etag(&sent);
                    bundle.parts.insert(number, sent);
                    reply
                }
                (Method::Put, ["page", id, "in"]) => {
                    let index: usize = id.trim_start_matches("page").parse().unwrap();
                    let sent = request.body.unwrap();
                    if sent.len() != state.pages[index].size {
                        return Ok(refusal(
                            400,
                            "wrong_size",
                            "not the size this link was made for",
                        ));
                    }
                    let reply = etag(&sent);
                    state.pages[index].sent = Some(sent);
                    reply
                }
                (Method::Get, ["page", id, "out"]) => {
                    let index: usize = id.trim_start_matches("page").parse().unwrap();
                    bytes(state.pages[index].reply.clone().unwrap())
                }
                other => panic!("no such link: {other:?}"),
            });
        }

        assert_eq!(&pieces[..2], ["api", "blindapi"], "{path}");
        let call = &pieces[2..];
        // Signing in from a browser: unsigned calls, the second carrying the device's secret.
        if call == ["device", "start"] {
            assert!(token.is_none(), "a sign-in is begun by nobody yet");
            assert!(body["name"].as_str().is_some_and(|name| name.chars().count() <= 60), "{body}");
            let knobs = &state.knobs.sign_in;
            let address = knobs.address.clone().unwrap_or(format!("{BASE}/device"));
            return Ok(answer(200, json!({
                "device_code": DEVICE_SECRET, "user_code": USER_CODE, "verification_uri": address,
                "verification_uri_complete": format!("{address}?code={USER_CODE}"),
                "expires_in": knobs.expires_in.unwrap_or(600), "interval": knobs.interval.unwrap_or(5),
            })));
        }
        if call == ["device", "sign-out"] {
            assert_eq!(token, Some(DEVICE_TOKEN));
            state.knobs.sign_in.signed_out = true;
            return Ok(Response { status: 204, headers: Vec::new(), body: Vec::new() });
        }
        if call == ["device", "token"] {
            assert_eq!(body["device_code"], DEVICE_SECRET, "the token is for whoever holds the secret");
            let knobs = &mut state.knobs.sign_in;
            knobs.asked += 1;
            let pending = |error: &str| answer(400, json!({"error": error}));
            return Ok(match () {
                () if knobs.deny => pending("access_denied"),
                () if knobs.slow_down => pending("slow_down"),
                () if knobs.never || knobs.asked < 2 => pending("authorization_pending"),
                () if knobs.no_token => answer(200, json!({})),
                () => answer(200, json!({"token": DEVICE_TOKEN, "expires_at": "2027-01-22T00:00:00Z", "account": "maya@example.test", "device": "dev1"})),
            });
        }
        if call == ["release"] {
            // A caller that names a model gets it only if it is in service here.
            let named = path.split_once("?model=").map(|(_, model)| model.split('&').next().unwrap().to_string());
            let model = named.unwrap_or_else(|| state.model_name());
            let model = state.knobs.release_of.clone().unwrap_or(model);
            let Some((release, model_file)) = state.in_service(&model) else {
                return Ok(refusal(
                    404,
                    "no_release",
                    "No such model has been published.",
                ));
            };
            let model_key = match model == state.model_name() {
                true => "model".to_string(),
                false => format!("model/{model}"),
            };
            let file = |key: &str, bytes: &[u8]| json!({"sha256": hex(bytes), "size": bytes.len(), "download": link("GET", key)});
            for on in [Some(&state.params), state.first_params.as_ref()].into_iter().flatten().map(|params| hex(params)).collect::<Vec<_>>() {
                state.releases.insert(on, release.clone());
            }
            let fresh: usize = String::from_utf8_lossy(&state.params)
                .lines()
                .find_map(|line| line.strip_prefix("fresh "))
                .map(|rest| rest.split(' ').next().unwrap().parse().unwrap())
                .unwrap();
            return Ok(answer(
                200,
                json!({
                    "name": release,
                    "model": model,
                    "class": state.knobs.class_stated.clone().unwrap_or_else(|| class_of(&model).to_string()),
                    "chain": hex(&state.params),
                    "params": file("params", &state.params),
                    "client_model": file(&model_key, &model_file),
                    "ciphertext_bytes": 36 + 2 * fresh * 65536 * 4,
                    "limits": {"bundle_bytes": 4294967296u64, "page_ciphertexts": 16, "page_bytes": 268435456, "wait_seconds": 25},
                    "first": match &state.first_params {
                        Some(first) => json!({
                            "chain": state.knobs.first_named.clone().unwrap_or_else(|| hex(first)),
                            "params": file("first-params", first),
                        }),
                        None => Value::Null,
                    },
                }),
            ));
        }
        if token == Some(DEVICE_TOKEN) && state.knobs.sign_in.signed_out {
            let mut signed_out = refusal(401, "signed_out", "This device was signed out.");
            signed_out.body = json!({"code": "signed_out", "detail": "This device was signed out.", "reason": "revoked"}).to_string().into_bytes();
            return Ok(signed_out);
        }
        if token != Some(TOKEN) && token != Some(DEVICE_TOKEN) && token != Some(API_KEY) {
            return Ok(refusal(
                401,
                "not_signed_in",
                "Authentication credentials were not provided.",
            ));
        }
        match (method, call) {
            (Method::Post, ["bundles"]) => state.registered.push(body.clone()),
            (Method::Delete, ["bundles", id]) => state.deleted.push(id.to_string()),
            _ => {}
        }
        Ok(match (method, call) {
            (Method::Post, ["bundles"]) if body["alongside"] == json!(true) && body["standby"] != json!(true) && state.knobs.machines_full => {
                refusal(400, "too_many_machines", "This account has keys on five machines, each used in the last day. Keys unused for a day make room.")
            }
            (Method::Post, ["bundles"]) if body["standby"] == json!(true) && !state.knobs.no_standby && body["renews"].as_str().is_some_and(|renews| !state.held_ready(renews)) => {
                refusal(400, "nothing_to_stand_by", "The bundle named is gone.")
            }
            // Without `renews` (libraries before it): the account's one ready bundle of the class, whoever's
            // it is, or `update_needed` where there are several.
            (Method::Post, ["bundles"]) if body["standby"] == json!(true) && !state.knobs.no_standby && body.get("renews").is_none() && state.current.iter().chain(state.beside.iter()).count() > 1 => {
                refusal(400, "update_needed", "This account uses its keys on more than one device, and this version of the library can't tell which are its own. Update to the latest version.")
            }
            (Method::Post, ["bundles"]) if state.knobs.no_new_bundles => {
                refusal(503, "unavailable", "No bundle is taken now.")
            }
            (Method::Post, ["bundles"]) if body["standby"] == json!(true) && !state.knobs.no_standby && state.current.is_none() && state.beside.is_empty() => {
                refusal(400, "nothing_to_stand_by", "The account has no ready bundle of this class.")
            }
            (Method::Post, ["bundles"]) => {
                let id = state.id("bundle");
                let named = body.get("chain").and_then(Value::as_str).map(str::to_string);
                let chain = named.unwrap_or_else(|| hex(&state.params));
                if !state.chains().contains(&chain) {
                    return Ok(refusal(
                        400,
                        "no_such_chain",
                        "No model in service is on this chain.",
                    ));
                }
                let bundle = Bundle {
                    id,
                    chain,
                    size: body["size"].as_u64().unwrap() as usize,
                    standby: body["standby"] == json!(true) && !state.knobs.no_standby,
                    alongside: body["alongside"] == json!(true) && !state.knobs.no_alongside,
                    renews: match body["renews"].as_str() {
                        Some(renews) => Some(renews.to_string()),
                        // (Resolved as above: the one ready bundle there is.)
                        None if body["standby"] == json!(true) => state.current.iter().chain(state.beside.iter()).next().map(|bundle| bundle.id.clone()),
                        None => None,
                    },
                    ..Bundle::default()
                };
                // A release's first file is told from its whole one by the hash alone.
                assert!(body.get("completes").is_none());
                assert!(
                    body.get("sha256").is_none(),
                    "a bundle is registered by its size alone"
                );
                // The model the device means to use first.
                let model = body["model"].as_str().unwrap_or_default().to_string();
                assert!(
                    state.in_service(&model).is_some(),
                    "a bundle is registered for the model the device is being set up for"
                );
                // The class the device names is the class of that model, or the bundle is
                // refused. A server that keeps no classes apart takes anything.
                let class = body["class"].as_str().expect("a bundle is registered for a class");
                if class != class_of(&model) && !state.knobs.one_bundle_for_all {
                    return Ok(refusal(
                        400,
                        "wrong_class",
                        "The class named is not the class of the model named.",
                    ));
                }
                let registered = state.bundle_json(&bundle);
                state.uploading = Some(bundle);
                answer(201, registered)
            }
            (Method::Get, ["bundles", "current"]) if state.current.is_some() && !state.beside.is_empty() => {
                refusal(400, "update_needed", "This account uses its keys on more than one device, and this version of the library can't tell which are its own.")
            }
            (Method::Get, ["bundles", "current"]) => {
                state.find_unusable();
                match state.current.as_ref().filter(|_| !state.knobs.always_gone) {
                    Some(bundle) => answer(200, state.bundle_json(bundle)),
                    None => state.no_bundle(404, "no_bundle"),
                }
            }
            (Method::Post, ["bundles", id, "rest"]) => {
                if state.uploading.as_ref().is_some_and(|b| b.id == *id) {
                    return Ok(refusal(
                        400,
                        "bundle_not_ready",
                        "The bundle itself is still uploading.",
                    ));
                }
                let whole = hex(&state.params);
                let first = state.first_params.as_ref().map(|first| hex(first));
                let Some(bundle) = state.current.as_ref().filter(|b| b.id == *id) else {
                    return Ok(refusal(404, "not_found", "Not found."));
                };
                if bundle.rest.as_ref().is_some_and(|rest| rest.ready) {
                    return Ok(refusal(400, "bundle_complete", "Its rest has arrived."));
                }
                if body["completes"].as_str() != bundle.digest().as_deref() {
                    return Ok(refusal(
                        400,
                        "not_this_bundle",
                        "The rest was made for another bundle.",
                    ));
                }
                if body["chain"] != json!(whole) || Some(&bundle.chain) != first.as_ref() {
                    return Ok(refusal(
                        400,
                        "no_such_chain",
                        "No release in service takes this bundle's keys first and this chain's whole.",
                    ));
                }
                let rest = Bundle {
                    chain: whole,
                    size: body["size"].as_u64().unwrap() as usize,
                    ..Bundle::default()
                };
                let bundle = state.current.as_mut().unwrap();
                bundle.rest = Some(Box::new(rest));
                answer(201, state.bundle_json(state.current.as_ref().unwrap()))
            }
            (Method::Post, ["bundles", id, "rest", "parts"]) => {
                let asked = body["parts"][0]["number"].as_u64().map(|n| n as u32);
                if asked.is_some() && asked == state.knobs.replace_at_rest_part {
                    state.knobs.replace_at_rest_part = None;
                    state.replace_bundle();
                }
                let Some(bundle) = state.current.as_mut().filter(|b| b.id == *id) else {
                    return Ok(refusal(404, "not_found", "Not found."));
                };
                let Some(rest) = bundle
                    .rest
                    .as_mut()
                    .filter(|rest| !rest.ready && rest.refused.is_none())
                else {
                    return Ok(refusal(
                        400,
                        "rest_not_uploading",
                        "No rest is being uploaded.",
                    ));
                };
                let (count, size) = (rest.count() as u64, rest.size);
                let mut links = Vec::new();
                for part in body["parts"].as_array().unwrap() {
                    let number = part["number"].as_u64().unwrap();
                    let stated = part["sha256"].as_str().unwrap().to_string();
                    assert_eq!(stated.len(), 64);
                    rest.stated.insert(number as u32, stated);
                    let bytes = if number == count { size - (count as usize - 1) * PART_BYTES } else { PART_BYTES };
                    links.push(json!({"number": number, "size": bytes, "upload": link("PUT", &format!("rest/{id}/{number}"))}));
                }
                answer(200, json!({"part_links": links}))
            }
            (Method::Post, ["bundles", id, "rest", "complete"]) => {
                let doom = state.knobs.refuse_rests > 0;
                let Some(bundle) = state.current.as_mut().filter(|b| b.id == *id) else {
                    return Ok(refusal(404, "not_found", "Not found."));
                };
                let Some(rest) = bundle
                    .rest
                    .as_mut()
                    .filter(|rest| !rest.ready && rest.refused.is_none())
                else {
                    return Ok(refusal(
                        400,
                        "rest_not_uploading",
                        "No rest is being uploaded.",
                    ));
                };
                let arrived = rest.arrived();
                let missing: Vec<u32> = (1..=rest.count())
                    .filter(|n| !arrived.contains(n))
                    .collect();
                if !missing.is_empty() {
                    return Ok(answer(
                        400,
                        json!({"code": "parts_missing", "detail": "Not every part has arrived as it was stated.", "missing": missing}),
                    ));
                }
                rest.ready = true;
                rest.doomed = doom;
                if doom {
                    state.knobs.refuse_rests -= 1;
                }
                answer(200, state.bundle_json(state.current.as_ref().unwrap()))
            }
            (Method::Delete, ["bundles", id, "rest"]) => {
                let Some(bundle) = state.current.as_mut().filter(|b| b.id == *id) else {
                    return Ok(refusal(404, "not_found", "Not found."));
                };
                if !bundle.rest.as_ref().is_some_and(|rest| !rest.ready && rest.refused.is_none()) {
                    return Ok(refusal(
                        400,
                        "rest_not_uploading",
                        "No rest is being uploaded.",
                    ));
                }
                bundle.rest = None;
                answer(200, json!({"message": "The rest was given up."}))
            }
            (Method::Delete, ["bundles", id]) if state.beside.iter().any(|b| b.id == *id) => {
                state.beside.retain(|b| b.id != *id);
                state.end_session_on(id);
                answer(200, json!({"message": "The bundle was removed."}))
            }
            (Method::Delete, ["bundles", id]) => {
                let state = &mut *state;
                let held = [&mut state.uploading, &mut state.current, &mut state.standby];
                match held.into_iter().find(|held| held.as_ref().is_some_and(|b| b.id == *id)) {
                    Some(held) => {
                        *held = None;
                        answer(200, json!({"message": "The bundle was removed."}))
                    }
                    None => refusal(404, "not_found", "Not found."),
                }
            }
            // (A server that always says the keys are gone says so of the bundle in hand by its id too.)
            (Method::Get, ["bundles", id]) if state.knobs.always_gone && state.current.as_ref().is_some_and(|b| b.id == *id) => {
                state.no_bundle(404, "no_bundle")
            }
            (Method::Get, ["bundles", id]) => {
                state.find_unusable();
                if let Some(standing) = state.standby.as_mut().filter(|b| b.id == *id) {
                    standing.asked += 1;
                }
                let held = [state.uploading.as_ref(), state.current.as_ref(), state.standby.as_ref()];
                match held.into_iter().flatten().chain(state.beside.iter()).find(|b| b.id == *id) {
                    Some(bundle) => answer(200, state.bundle_json(bundle)),
                    None if state.replaced.iter().any(|gone| gone == id) => answer(404, json!({"code": "not_found", "detail": "Not found.", "keys": "replaced"})),
                    // (Why the bundle named went, where this server says why.)
                    None => state.no_bundle(404, "not_found"),
                }
            }
            (Method::Post, ["bundles", id, "parts"]) => {
                if state.whole(id) {
                    return Ok(refusal(400, "bundle_not_uploading", "This bundle has already been uploaded."));
                }
                let Some(bundle) = state.uploading.as_mut().filter(|b| b.id == *id) else {
                    return Ok(refusal(404, "not_found", "Not found."));
                };
                let mut numbers = Vec::new();
                for part in body["parts"].as_array().unwrap() {
                    let number = part["number"].as_u64().unwrap();
                    let stated = part["sha256"].as_str().unwrap().to_string();
                    assert_eq!(stated.len(), 64);
                    bundle.stated.insert(number as u32, stated);
                    numbers.push(number);
                }
                let bundle = state.uploading.as_ref().unwrap();
                answer(
                    200,
                    json!({"part_links": state.part_links(bundle, &numbers)}),
                )
            }
            (Method::Post, ["bundles", id, "complete"]) => {
                if state.whole(id) {
                    return Ok(refusal(400, "bundle_not_uploading", "This bundle has already been uploaded."));
                }
                let Some(mut bundle) = state.uploading.take_if(|b| b.id == *id) else {
                    return Ok(refusal(404, "not_found", "Not found."));
                };
                let arrived = bundle.arrived();
                let missing: Vec<u32> = (1..=bundle.count())
                    .filter(|n| !arrived.contains(n))
                    .collect();
                if !missing.is_empty() {
                    state.uploading = Some(bundle);
                    return Ok(answer(
                        400,
                        json!({"code": "parts_missing", "detail": "Not every part has arrived as it was stated.", "missing": missing}),
                    ));
                }
                bundle.ready = true;
                // A bundle that stands by is whole and changes nothing in service.
                if bundle.standby {
                    state.standby = Some(bundle);
                    return Ok(answer(200, state.bundle_json(state.standby.as_ref().unwrap())));
                }
                // Kept alongside: it replaces none of the account's, and the one in hand goes beside it.
                if bundle.alongside {
                    if state.knobs.machines_full_at_complete {
                        return Ok(refusal(400, "too_many_machines", "This account has keys on five machines, each used in the last day. Keys unused for a day make room."));
                    }
                    let mut body = state.bundle_json(&bundle);
                    body["replaced"] = Value::Null;
                    // (A session on the one that goes beside ends here, as one on a bundle replaced does: a
                    // simplification of this server's, whose devices remove their own earlier bundle next.)
                    if let Some(before) = state.current.as_ref().map(|b| b.id.clone()) {
                        state.end_session_on(&before);
                    }
                    if let Some(before) = state.current.take() {
                        state.beside.push(before);
                    }
                    state.current = Some(bundle);
                    return Ok(answer(200, body));
                }
                let mut body = state.bundle_json(&bundle);
                body["replaced"] = json!(state.current.as_ref().map(|b| b.id.clone()));
                state.current = Some(bundle);
                state.session = None;
                state.session_bundle = None;
                    state.pages.iter_mut().for_each(|page| page.ended = true);
                answer(200, body)
            }
            (Method::Post, ["bundles", _, "promote"]) if state.knobs.lose_promote => {
                state.knobs.lose_promote = false;
                return Err("the connection was lost".into());
            }
            (Method::Post, ["bundles", id, "promote"]) => {
                // Asked again for the bundle that is already the account's: the same answer.
                if state.current.as_ref().is_some_and(|b| b.id == *id) {
                    let mut body = state.bundle_json(state.current.as_ref().unwrap());
                    body["replaced"] = Value::Null;
                    return Ok(answer(200, body));
                }
                let Some(bundle) = state.standby.take_if(|b| b.id == *id) else {
                    return Ok(refusal(404, "not_found", "Not found."));
                };
                // It takes the place of the bundle it renews, where that is another device's beside the
                // one in hand: the one in hand goes beside it.
                if let Some(renews) = bundle.renews.clone().filter(|renews| state.beside.iter().any(|b| b.id == *renews)) {
                    let mut said = bundle;
                    said.standby = false;
                    let mut body = state.bundle_json(&said);
                    body["replaced"] = json!(renews);
                    state.beside.retain(|b| b.id != renews);
                    state.end_session_on(&renews);
                    if let Some(before) = state.current.replace(said) {
                        state.beside.push(before);
                    }
                    return Ok(answer(200, body));
                }
                let replaced = state.current.as_ref().map(|b| b.id.clone());
                let mut said = bundle;
                said.standby = false;
                let mut body = state.bundle_json(&said);
                body["replaced"] = json!(replaced);
                // A server that lies says all that and goes on with the bundle it had.
                if !state.knobs.promote_lies {
                    state.current = Some(said);
                    state.session = None;
                    state.session_bundle = None;
                    state.pages.iter_mut().for_each(|page| page.ended = true);
                }
                answer(200, body)
            }
            (Method::Get, ["sessions", "current"]) => {
                let on = named("bundle");
                let theirs = |state: &State| on.as_ref().is_some_and(|on| Some(on) != state.session_on().as_ref());
                match state.session.as_ref().filter(|(_, asked)| *asked <= 4 && !theirs(&state)) {
                    Some(_) => answer(200, state.session_json()),
                    None => refusal(404, "no_session", "No session is open."),
                }
            }
            (Method::Post, ["sessions"]) if state.knobs.session_retries > 0 => {
                state.knobs.session_retries -= 1;
                refusal(400, "session_retry", "Keys or sessions changed at that moment; ask again.")
            }
            (Method::Post, ["sessions"]) if body["bundle"].as_str().is_some_and(|named| state.replaced.iter().any(|gone| gone == named)) => {
                answer(400, json!({"code": "no_bundle", "detail": "Keys sent later took the place of these.", "keys": "replaced"}))
            }
            (Method::Post, ["sessions"]) if body["bundle"].as_str().is_some_and(|named| state.beside.iter().any(|b| b.id == named)) => {
                // A session on another bundle of the account's than the one in hand: one an account for now.
                let named = body["bundle"].as_str().unwrap().to_string();
                state.knobs.named = Some(named.clone());
                let open = state.session.as_ref().is_some_and(|(_, asked)| *asked <= 4);
                if open && state.session_on().as_deref() != Some(named.as_str()) {
                    return Ok(refusal(400, "too_many_sessions", "This account has as many sessions open as it may."));
                }
                if !open {
                    let id = state.id("session");
                    state.session = Some((id, 0));
                    state.session_release = state.in_service(&state.model_name()).unwrap().0;
                    state.session_bundle = Some(named);
                }
                answer(if open { 200 } else { 201 }, state.session_json())
            }
            (Method::Post, ["sessions"]) => {
                state.knobs.named = body["bundle"].as_str().map(str::to_string);
                let Some(current) = state.current.as_ref().filter(|_| !state.knobs.always_gone) else {
                    return Ok(state.no_bundle(400, state.knobs.none_called.unwrap_or("no_bundle")));
                };
                let named = body.get("model").and_then(Value::as_str);
                if named.is_some_and(|model| state.in_service(model).is_none()) {
                    return Ok(refusal(
                        404,
                        "no_release",
                        "No such model has been published.",
                    ));
                }
                if !state.chains().contains(&current.chain) {
                    return Ok(refusal(
                        400,
                        "bundle_outdated",
                        "The key bundle was made for another chain.",
                    ));
                }
                // With the model named, or with the release before it for keys on the
                // parameters before this one's, for as long as those are served.
                let (current, own) = (current.chain.clone(), [Some(&state.params), state.first_params.as_ref()]);
                let release = match own.into_iter().flatten().any(|params| hex(params) == current) {
                    false => state.releases[&current].clone(),
                    true => state.in_service(named.unwrap_or(&state.model_name())).unwrap().0,
                };
                let open = state.session.as_ref().is_some_and(|(_, asked)| *asked <= 4);
                if open && state.session_release != release {
                    return Ok(refusal(400, "session_open", "A session with another model is open; end it first."));
                }
                if open && state.session_bundle.as_ref().is_some_and(|on| state.beside.iter().any(|b| b.id == *on)) {
                    return Ok(refusal(400, "too_many_sessions", "This account has as many sessions open as it may."));
                }
                if !open {
                    let id = state.id("session");
                    state.session = Some((id, 0));
                    state.session_release = release;
                    state.session_bundle = None;
                }
                answer(if open { 200 } else { 201 }, state.session_json())
            }
            (Method::Get, ["sessions", id]) => {
                let (current, asked) = state.session.clone().unwrap();
                assert_eq!(*id, current);
                assert!(
                    path.contains("wait=") && !path.contains("wait=0"),
                    "a session is waited for, not asked after in a loop: {path}"
                );
                if asked < 4 {
                    state.session = Some((current, asked + 1));
                }
                answer(200, state.session_json())
            }
            (Method::Post, ["sessions", id, "end"]) => {
                // One that is over already is answered the same, and the open one stays.
                if let Some((_, asked)) = state.session.as_mut().filter(|(open, _)| open == id) {
                    *asked = 5;
                }
                answer(200, json!({"message": "The session has ended."}))
            }
            (Method::Post, ["sessions", id, "pages"]) => {
                let ready = state
                    .session
                    .as_ref()
                    .is_some_and(|(open, asked)| open == id && *asked == 4);
                if !ready {
                    return Ok(refusal(
                        400,
                        "session_not_ready",
                        "The session is not ready.",
                    ));
                }
                let (ciphertexts, size) = (
                    body["ciphertexts"].as_u64().unwrap() as usize,
                    body["size"].as_u64().unwrap() as usize,
                );
                state.pages.push(Page {
                    session: id.to_string(),
                    ciphertexts,
                    size,
                    sent: None,
                    reply: None,
                    ended: false,
                });
                answer(201, state.page_json(state.pages.len() - 1))
            }
            (Method::Post, ["pages", id, "submit"]) => {
                let index: usize = id.trim_start_matches("page").parse().unwrap();
                if state.pages[index].ended {
                    return Ok(refusal(400, "session_ended", "The page's session is over."));
                }
                let Some(sent) = state.pages[index].sent.clone() else {
                    return Ok(refusal(
                        400,
                        "page_not_uploaded",
                        "The page's ciphertexts have not arrived.",
                    ));
                };
                let reply = (self.answerer.borrow_mut())(&sent);
                state.pages[index].reply = Some(reply);
                answer(200, json!({"message": "The page is queued."}))
            }
            (Method::Get, ["pages", id]) => {
                let index: usize = id.trim_start_matches("page").parse().unwrap();
                answer(200, state.page_json(index))
            }
            (Method::Get, ["usage"]) => {
                let done: Vec<usize> = (0..state.pages.len())
                    .filter(|&i| state.pages[i].reply.is_some())
                    .collect();
                answer(
                    200,
                    json!({
                        "totals": {"pages": done.len(), "ciphertexts": done.iter().map(|&i| state.pages[i].ciphertexts).sum::<usize>(), "compute_seconds": 0.5 * done.len() as f64},
                        "pages": done.iter().rev().map(|&i| state.page_json(i)).collect::<Vec<_>>(),
                    }),
                )
            }
            other => panic!("no such call: {other:?}"),
        })
    }
}
